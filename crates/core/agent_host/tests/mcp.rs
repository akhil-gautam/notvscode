mod support;

use nv_agent_host::mcp::{
    MCP_WORKSPACE_TRUST_MESSAGE, McpDef, load, to_acp, user_config_path, workspace_config_path,
};
use std::{collections::HashMap, fs, path::Path};

fn no_env(_: &str) -> Option<String> {
    None
}

fn map_env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: HashMap<String, String> = pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
    move |k: &str| map.get(k).cloned()
}

fn write_file(path: &Path, text: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, text).unwrap();
}

#[test]
fn config_paths_match_settings_layout() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(
        user_config_path(tmp.path()),
        tmp.path()
            .join("Library/Application Support/notvscode/mcp.json")
    );
    assert_eq!(
        workspace_config_path(tmp.path()),
        tmp.path().join(".vscode/mcp.json")
    );
}

#[test]
fn reads_the_vscode_shape() {
    let tmp = tempfile::tempdir().unwrap();
    let user = user_config_path(tmp.path());
    write_file(
        &user,
        r#"{
            "servers": {
                "fs": {
                    "command": "npx",
                    "args": ["-y", "x"],
                    "env": { "A": "1", "B": 2, "UNSET": null }
                }
            }
        }"#,
    );
    let loaded = load(Some(&user), &[], true, &no_env);
    assert!(loaded.notices.is_empty(), "notices: {:?}", loaded.notices);
    assert!(!loaded.trust_required);
    assert_eq!(
        loaded.servers,
        vec![McpDef::Stdio {
            name: "fs".into(),
            command: "npx".into(),
            args: vec!["-y".into(), "x".into()],
            env: vec![("A".into(), "1".into()), ("B".into(), "2".into())],
        }]
    );
}

#[test]
fn reads_only_servers_and_inputs_no_root_or_mcpservers_fallback() {
    // Pre-audit T17-01: mcp.json is `{ servers, inputs, sandbox }`. No root-map or
    // `mcpServers` fallback; `{"inputs": [...]}` must not become a server named "inputs".
    let tmp = tempfile::tempdir().unwrap();
    let user_inputs = tmp.path().join("inputs_only.json");
    write_file(
        &user_inputs,
        r#"{"inputs":[{"id":"k","type":"promptString"}]}"#,
    );
    let loaded = load(Some(&user_inputs), &[], true, &no_env);
    assert!(loaded.servers.is_empty());
    assert!(loaded.notices.is_empty(), "notices: {:?}", loaded.notices);

    let user_mcp_servers = tmp.path().join("mcp_servers.json");
    write_file(&user_mcp_servers, r#"{"mcpServers":{"a":{"command":"c"}}}"#);
    let loaded = load(Some(&user_mcp_servers), &[], true, &no_env);
    assert!(loaded.servers.is_empty());
    assert!(loaded.notices.is_empty());

    let user_bare = tmp.path().join("bare.json");
    write_file(&user_bare, r#"{"a":{"command":"c"}}"#);
    let loaded = load(Some(&user_bare), &[], true, &no_env);
    assert!(loaded.servers.is_empty());
    assert!(loaded.notices.is_empty());
}

#[test]
fn type_inference_matches_the_bundle() {
    let tmp = tempfile::tempdir().unwrap();
    let user = user_config_path(tmp.path());
    write_file(
        &user,
        r#"{
            "servers": {
                "h1": { "url": "https://x" },
                "s1": { "type": "sse", "url": "https://x/sse" },
                "s2": { "transport": "sse", "url": "https://x/t" },
                "h2": { "type": "streamable-http", "url": "https://x/sh" },
                "w1": { "type": "ws", "url": "wss://x" },
                "bad": {},
                "bad_stdio": { "type": "stdio" }
            }
        }"#,
    );
    let loaded = load(Some(&user), &[], true, &no_env);
    assert_eq!(
        loaded.servers,
        vec![
            McpDef::Http {
                name: "h1".into(),
                url: "https://x".into(),
                headers: vec![],
            },
            McpDef::Sse {
                name: "s1".into(),
                url: "https://x/sse".into(),
                headers: vec![],
            },
            McpDef::Sse {
                name: "s2".into(),
                url: "https://x/t".into(),
                headers: vec![],
            },
            McpDef::Http {
                name: "h2".into(),
                url: "https://x/sh".into(),
                headers: vec![],
            },
        ]
    );
    assert!(
        loaded
            .notices
            .iter()
            .any(|n| n == r#"Skipped MCP server "w1": the "ws" transport is not supported"#),
        "notices: {:?}",
        loaded.notices
    );
    assert!(
        loaded
            .notices
            .iter()
            .any(|n| n == r#"Skipped MCP server "bad": it has neither a command nor a url"#),
        "notices: {:?}",
        loaded.notices
    );
    assert!(
        loaded
            .notices
            .iter()
            .any(|n| n == r#"Skipped MCP server "bad_stdio": it has neither a command nor a url"#),
        "notices: {:?}",
        loaded.notices
    );
}

#[test]
fn non_string_args_and_headers_are_dropped() {
    let tmp = tempfile::tempdir().unwrap();
    let user = user_config_path(tmp.path());
    write_file(
        &user,
        r#"{
            "servers": {
                "a": { "command": "run", "args": ["a", 1, null, true] },
                "b": { "url": "https://x", "headers": { "X": "1", "Y": 2, "Z": null } }
            }
        }"#,
    );
    let loaded = load(Some(&user), &[], true, &no_env);
    assert!(loaded.notices.is_empty());
    assert_eq!(
        loaded.servers,
        vec![
            McpDef::Stdio {
                name: "a".into(),
                command: "run".into(),
                args: vec!["a".into()],
                env: vec![],
            },
            McpDef::Http {
                name: "b".into(),
                url: "https://x".into(),
                headers: vec![("X".into(), "1".into())],
            },
        ]
    );
}

#[test]
fn variables_are_expanded() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("proj");
    fs::create_dir_all(&ws).unwrap();
    let ws_cfg = workspace_config_path(&ws);
    write_file(
        &ws_cfg,
        r#"{
            "servers": {
                "local": {
                    "command": "~/bin/x",
                    "args": ["${workspaceFolder}/sub", "${env:NOPE}"],
                    "env": { "H": "${env:HOME}", "W": "${workspaceFolder}" }
                },
                "remote": {
                    "url": "https://example.test/${env:TOKEN}",
                    "headers": { "X-Root": "${workspaceFolder}", "X-Empty": "${env:NOPE}" }
                }
            }
        }"#,
    );
    let env = map_env(&[("HOME", "/fake/home"), ("TOKEN", "tok")]);
    let loaded = load(None, std::slice::from_ref(&ws), true, &env);
    assert!(loaded.notices.is_empty(), "notices: {:?}", loaded.notices);
    let ws_str = ws.to_string_lossy().into_owned();
    assert_eq!(
        loaded.servers,
        vec![
            McpDef::Stdio {
                name: "local".into(),
                command: "/fake/home/bin/x".into(),
                args: vec![format!("{ws_str}/sub"), String::new()],
                env: vec![
                    ("H".into(), "/fake/home".into()),
                    ("W".into(), ws_str.clone())
                ],
            },
            McpDef::Http {
                name: "remote".into(),
                url: "https://example.test/tok".into(),
                headers: vec![("X-Root".into(), ws_str), ("X-Empty".into(), String::new())],
            },
        ]
    );
}

#[test]
fn input_variables_env_files_and_cwd_skip_the_server() {
    let tmp = tempfile::tempdir().unwrap();
    let user = user_config_path(tmp.path());
    write_file(
        &user,
        r#"{
            "servers": {
                "ask": { "command": "run", "env": { "KEY": "${input:apiKey}" } },
                "ef": { "command": "run", "envFile": ".env" },
                "with_cwd": { "command": "run", "cwd": "/some/dir" },
                "ok": { "command": "echo" }
            }
        }"#,
    );
    let loaded = load(Some(&user), &[], true, &no_env);
    assert_eq!(
        loaded.servers,
        vec![McpDef::Stdio {
            name: "ok".into(),
            command: "echo".into(),
            args: vec![],
            env: vec![],
        }]
    );
    assert!(
        loaded
            .notices
            .iter()
            .any(|n| n == r#"Skipped MCP server "ask": it needs an input prompt (${input:...})"#),
        "notices: {:?}",
        loaded.notices
    );
    assert!(
        loaded
            .notices
            .iter()
            .any(|n| n == r#"Skipped MCP server "ef": envFile is not supported"#),
        "notices: {:?}",
        loaded.notices
    );
    // Pre-audit T17-03: ACP McpServerStdio has no cwd.
    assert!(
        loaded
            .notices
            .iter()
            .any(|n| n == r#"Skipped MCP server "with_cwd": cwd is not supported"#),
        "notices: {:?}",
        loaded.notices
    );
}

#[test]
fn untrusted_workspace_mcp_is_not_passed_and_flags_trust_required() {
    let tmp = tempfile::tempdir().unwrap();
    let user = user_config_path(tmp.path());
    let ws = tmp.path().join("ws");
    let ws_cfg = workspace_config_path(&ws);
    write_file(&user, r#"{"servers":{"u":{"command":"u-cmd"}}}"#);
    write_file(&ws_cfg, r#"{"servers":{"w":{"command":"w-cmd"}}}"#);

    let untrusted = load(Some(&user), std::slice::from_ref(&ws), false, &no_env);
    assert_eq!(untrusted.servers.len(), 1);
    assert_eq!(untrusted.servers[0].name(), "u");
    assert!(untrusted.trust_required);
    assert_eq!(
        untrusted.notices,
        vec![format!(
            "Workspace MCP servers in {} were not started because the workspace is not trusted.",
            ws_cfg.display()
        )]
    );
    assert_eq!(
        MCP_WORKSPACE_TRUST_MESSAGE,
        "This MCP server definition is defined in your workspace files."
    );

    let trusted = load(Some(&user), std::slice::from_ref(&ws), true, &no_env);
    assert_eq!(trusted.servers.len(), 2);
    assert!(!trusted.trust_required);
    assert!(trusted.notices.is_empty());
}

#[test]
fn workspace_overrides_user_by_name() {
    let tmp = tempfile::tempdir().unwrap();
    let user = user_config_path(tmp.path());
    let ws = tmp.path().join("ws");
    write_file(
        &user,
        r#"{"servers":{"shared":{"command":"user-cmd"},"only_user":{"command":"u"}}}"#,
    );
    write_file(
        &workspace_config_path(&ws),
        r#"{"servers":{"shared":{"command":"ws-cmd"}}}"#,
    );

    let loaded = load(Some(&user), &[ws], true, &no_env);
    assert!(loaded.notices.is_empty());
    assert_eq!(loaded.servers.len(), 2);
    let shared = loaded
        .servers
        .iter()
        .find(|s| s.name() == "shared")
        .unwrap();
    assert_eq!(
        shared,
        &McpDef::Stdio {
            name: "shared".into(),
            command: "ws-cmd".into(),
            args: vec![],
            env: vec![],
        }
    );
}

#[test]
fn names_are_made_safe_and_unique() {
    let tmp = tempfile::tempdir().unwrap();
    let user = user_config_path(tmp.path());
    write_file(
        &user,
        r#"{
            "servers": {
                "my server!": { "command": "c1" },
                "x a": { "command": "c2" },
                "x/a": { "command": "c3" }
            }
        }"#,
    );
    let loaded = load(Some(&user), &[], true, &no_env);
    let names: Vec<&str> = loaded.servers.iter().map(McpDef::name).collect();
    assert_eq!(names, vec!["my_server_", "x_a", "x_a_2"]);
}

#[test]
fn bad_json_is_a_notice_not_a_panic_and_jsonc_is_accepted() {
    let tmp = tempfile::tempdir().unwrap();
    let bad = tmp.path().join("bad.json");
    write_file(&bad, "{");
    let loaded = load(Some(&bad), &[], true, &no_env);
    assert!(loaded.servers.is_empty());
    assert_eq!(loaded.notices.len(), 1);
    assert!(
        loaded.notices[0].starts_with(&format!("MCP file {} is not valid JSON: ", bad.display())),
        "notice: {}",
        loaded.notices[0]
    );

    let jsonc = tmp.path().join("good.json");
    write_file(
        &jsonc,
        r#"{
            // comment
            "servers": {
                "a": { "command": "echo", "args": ["hi",], },
            },
        }"#,
    );
    let loaded = load(Some(&jsonc), &[], true, &no_env);
    assert!(loaded.notices.is_empty());
    assert_eq!(loaded.servers.len(), 1);
}

#[test]
fn missing_files_are_silent() {
    let tmp = tempfile::tempdir().unwrap();
    let loaded = load(
        Some(&tmp.path().join("nope.json")),
        &[tmp.path().join("ws")],
        true,
        &no_env,
    );
    assert!(loaded.servers.is_empty());
    assert!(loaded.notices.is_empty());
    assert!(!loaded.trust_required);
}

#[test]
fn to_acp_filters_by_capability_and_serializes_to_schema_shape() {
    let defs = vec![
        McpDef::Stdio {
            name: "fs".into(),
            command: "npx".into(),
            args: vec!["-y".into(), "x".into()],
            env: vec![("A".into(), "1".into())],
        },
        McpDef::Http {
            name: "h".into(),
            url: "https://x".into(),
            headers: vec![("X".into(), "1".into())],
        },
        McpDef::Sse {
            name: "s".into(),
            url: "https://x/sse".into(),
            headers: vec![],
        },
    ];

    let (none_http, notices) = to_acp(&defs, "Fake", false, false);
    assert_eq!(none_http.len(), 1);
    assert_eq!(
        notices,
        vec![
            r#"Fake does not support http MCP servers: skipped "h""#,
            r#"Fake does not support sse MCP servers: skipped "s""#,
        ]
    );

    let (all, notices) = to_acp(&defs, "Fake", true, true);
    assert!(notices.is_empty());
    assert_eq!(all.len(), 3);
    assert_eq!(
        serde_json::to_value(&all[0]).unwrap(),
        serde_json::json!({
            "name": "fs",
            "command": "npx",
            "args": ["-y", "x"],
            "env": [{"name": "A", "value": "1"}]
        })
    );
    assert_eq!(
        serde_json::to_value(&all[1]).unwrap(),
        serde_json::json!({
            "type": "http",
            "name": "h",
            "url": "https://x",
            "headers": [{"name": "X", "value": "1"}]
        })
    );
    assert_eq!(
        serde_json::to_value(&all[2]).unwrap(),
        serde_json::json!({
            "type": "sse",
            "name": "s",
            "url": "https://x/sse",
            "headers": []
        })
    );
}
