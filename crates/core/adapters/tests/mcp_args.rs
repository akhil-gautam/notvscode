use nv_acp::schema::v1::{
    EnvVariable, HttpHeader, McpServer, McpServerHttp, McpServerSse, McpServerStdio,
};
use nv_adapters::mcp_args::{
    claude_config_json, codex_args, sweep_stale_configs_in, toml_key, toml_string,
    write_claude_config_in,
};
use serde_json::json;
use std::fs;

#[test]
fn claude_config_json_shape_and_empty() {
    assert_eq!(claude_config_json(&[]), None);

    let servers = vec![
        McpServer::Stdio(
            McpServerStdio::new("fs", "npx")
                .args(vec!["-y".into(), "a\"b\\c".into()])
                .env(vec![EnvVariable::new("TOKEN", "s3cr3t\nline")]),
        ),
        McpServer::Http(
            McpServerHttp::new("remote", "https://example.test/mcp")
                .headers(vec![HttpHeader::new("Authorization", "Bearer tok")]),
        ),
        McpServer::Sse(
            McpServerSse::new("events", "https://example.test/sse")
                .headers(vec![HttpHeader::new("X-Key", "v")]),
        ),
    ];

    let raw = claude_config_json(&servers).expect("json");
    let parsed: serde_json::Value = serde_json::from_str(&raw).expect("valid json");
    assert_eq!(
        parsed,
        json!({
            "mcpServers": {
                "fs": {
                    "type": "stdio",
                    "command": "npx",
                    "args": ["-y", "a\"b\\c"],
                    "env": { "TOKEN": "s3cr3t\nline" }
                },
                "remote": {
                    "type": "http",
                    "url": "https://example.test/mcp",
                    "headers": { "Authorization": "Bearer tok" }
                },
                "events": {
                    "type": "sse",
                    "url": "https://example.test/sse",
                    "headers": { "X-Key": "v" }
                }
            }
        })
    );
}

#[test]
fn write_claude_config_uses_0600_and_cleans_up_on_drop() {
    let dir = tempfile::tempdir().unwrap();
    assert!(write_claude_config_in(dir.path(), &[]).unwrap().is_none());

    let servers = vec![
        McpServer::Stdio(
            McpServerStdio::new("fs", "npx")
                .env(vec![EnvVariable::new("API_KEY", "super-secret-env")]),
        ),
        McpServer::Http(
            McpServerHttp::new("api", "https://example.test").headers(vec![HttpHeader::new(
                "Authorization",
                "Bearer super-secret-hdr",
            )]),
        ),
    ];

    let cfg = write_claude_config_in(dir.path(), &servers)
        .unwrap()
        .expect("config file");
    let path = cfg.path().to_path_buf();
    assert!(path.exists());

    // Pre-audit T18-04: file permissions are 0600 on Unix.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "expected 0600, got {mode:o}");
    }

    // Secrets never appear in argv.
    let args = cfg.claude_args();
    assert_eq!(args[0], "--mcp-config");
    assert_eq!(args[1], path.to_string_lossy());
    for arg in &args {
        assert!(!arg.contains("super-secret-env"));
        assert!(!arg.contains("super-secret-hdr"));
    }

    let body: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        body["mcpServers"]["fs"]["env"]["API_KEY"],
        "super-secret-env"
    );
    assert_eq!(
        body["mcpServers"]["api"]["headers"]["Authorization"],
        "Bearer super-secret-hdr"
    );

    // Dropping the handle removes the file.
    drop(cfg);
    assert!(!path.exists(), "config file should be removed on drop");
}

#[test]
fn sweep_removes_only_stale_app_files_and_keeps_live_and_unrelated() {
    let dir = tempfile::tempdir().unwrap();
    let servers = vec![McpServer::Stdio(McpServerStdio::new("fs", "npx"))];

    // Live file created by this process: must survive the sweep.
    let live = write_claude_config_in(dir.path(), &servers)
        .unwrap()
        .expect("live config");

    // Stale file from a dead PID and a legacy (pre-PID) app file: both must be swept.
    let dead_pid_file = dir
        .path()
        .join("mcp-999999-11111111-2222-3333-4444-555555555555.json");
    fs::write(&dead_pid_file, "{}").unwrap();
    let legacy_file = dir
        .path()
        .join("mcp-aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee.json");
    fs::write(&legacy_file, "{}").unwrap();

    // Unrelated files, malformed names, subdirectories, and symlinks must never be touched.
    let unrelated = dir.path().join("notes.json");
    fs::write(&unrelated, "keep").unwrap();
    let non_uuid = dir.path().join("mcp-custom-name.json");
    fs::write(&non_uuid, "keep").unwrap();
    let subdir = dir
        .path()
        .join("mcp-999999-66666666-7777-8888-9999-000000000000.json");
    fs::create_dir(&subdir).unwrap();

    let outside = tempfile::tempdir().unwrap();
    let outside_target = outside.path().join("secret.txt");
    fs::write(&outside_target, "do-not-delete").unwrap();
    #[cfg(unix)]
    let link = {
        let p = dir
            .path()
            .join("mcp-999999-99999999-8888-7777-6666-555555555555.json");
        std::os::unix::fs::symlink(&outside_target, &p).unwrap();
        p
    };

    let removed = sweep_stale_configs_in(dir.path());
    assert_eq!(removed, 2, "expected only the 2 stale app files swept");
    assert!(!dead_pid_file.exists(), "dead-PID app file must be swept");
    assert!(!legacy_file.exists(), "legacy app file must be swept");
    assert!(
        live.path().exists(),
        "live process config must not be swept"
    );
    assert!(unrelated.exists(), "unrelated file must not be swept");
    assert!(non_uuid.exists(), "non-UUID mcp file must not be swept");
    assert!(subdir.is_dir(), "directory must not be swept");
    #[cfg(unix)]
    {
        assert!(
            fs::symlink_metadata(&link).is_ok(),
            "symlink must not be swept"
        );
        assert!(outside_target.exists(), "symlink target must not be swept");
    }
}

#[test]
fn codex_args_use_toml_literals_and_never_put_env_values_in_argv() {
    let servers = vec![
        McpServer::Stdio(
            McpServerStdio::new("fs", "npx")
                .args(vec!["-y".into(), "a\"b".into(), "ctrl\x07x".into()])
                .env(vec![EnvVariable::new("API_TOKEN", "top-secret-value")]),
        ),
        McpServer::Stdio(McpServerStdio::new("plain", "/bin/echo")),
    ];

    let mcp = codex_args(&servers);
    assert!(mcp.notices.is_empty());
    assert_eq!(
        mcp.args,
        vec![
            "-c",
            r#"mcp_servers.fs.command="npx""#,
            "-c",
            r#"mcp_servers.fs.args=["-y","a\"b","ctrl\u0007x"]"#,
            "-c",
            r#"mcp_servers.fs.env_vars=["API_TOKEN"]"#,
            "-c",
            r#"mcp_servers.plain.command="/bin/echo""#,
        ]
    );
    // Secret value lives ONLY in child env, never in argv (pre-audit T18-04).
    assert_eq!(
        mcp.env,
        vec![("API_TOKEN".to_string(), "top-secret-value".to_string())]
    );
    for arg in &mcp.args {
        assert!(
            !arg.contains("top-secret-value"),
            "secret leaked in argv: {arg}"
        );
    }

    // Non-bare TOML keys are quoted (pre-audit T18-04).
    assert_eq!(toml_key("ok_name-1"), "ok_name-1");
    assert_eq!(toml_key("has.dot"), "\"has.dot\"");
    assert_eq!(toml_string("a\nb\tc\x01"), r#""a\nb\tc\u0001""#);
}

#[test]
fn codex_skips_sse_and_drops_headers_with_notices() {
    let servers = vec![
        McpServer::Http(
            McpServerHttp::new("h", "https://example.test/mcp").headers(vec![HttpHeader::new(
                "Authorization",
                "Bearer secret-header",
            )]),
        ),
        McpServer::Sse(McpServerSse::new("s", "https://example.test/sse")),
    ];

    let mcp = codex_args(&servers);
    assert_eq!(
        mcp.args,
        vec!["-c", r#"mcp_servers.h.url="https://example.test/mcp""#]
    );
    assert!(mcp.env.is_empty());
    for arg in &mcp.args {
        assert!(
            !arg.contains("secret-header"),
            "header leaked in argv: {arg}"
        );
    }
    assert_eq!(
        mcp.notices,
        vec![
            r#"Codex does not take MCP headers; sent "h" without them"#,
            r#"Codex does not support SSE MCP servers: skipped "s""#,
        ]
    );
}
