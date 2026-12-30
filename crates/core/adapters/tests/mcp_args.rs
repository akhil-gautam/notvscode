use nv_acp::schema::v1::{
    EnvVariable, HttpHeader, McpServer, McpServerHttp, McpServerSse, McpServerStdio,
};
use nv_adapters::{
    mcp_args::{
        McpExec, claude_config_json, codex_args_in, sweep_stale_configs_in, toml_key, toml_string,
        write_claude_config_in,
    },
    mcp_exec::{EXEC_MCP_ARG, McpExecSpec, load},
};
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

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
    let args = cfg.claude_args().unwrap();
    assert_eq!(args[0], "--mcp-config");
    assert_eq!(args[1], path.to_str().unwrap());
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

/// The shim Codex is told to run: a stand-in path (the app crate's tests run the real one).
fn exec_in(dir: &Path) -> McpExec {
    McpExec {
        dir: dir.to_path_buf(),
        shim: PathBuf::from("/stand-in/notvscode"),
    }
}

/// The spec Codex's entry for `key` names, checked to be `<shim> --exec-mcp-server <spec>`.
fn spec_of(args: &[String], key: &str) -> McpExecSpec {
    let command = format!("mcp_servers.{key}.command=\"/stand-in/notvscode\"");
    let ix = args.iter().position(|a| *a == command).expect("the shim");
    let list = args[ix + 2]
        .strip_prefix(&format!("mcp_servers.{key}.args=[\"{EXEC_MCP_ARG}\",\""))
        .and_then(|l| l.strip_suffix("\"]"))
        .expect("the spec path is the only operand");
    load(Path::new(list)).expect("a valid spec")
}

fn env(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[test]
fn codex_args_start_a_server_with_env_through_the_exec_shim() {
    let dir = tempfile::tempdir().unwrap();
    let servers = vec![
        McpServer::Stdio(
            McpServerStdio::new("fs", "/opt/server")
                .args(vec!["-y".into(), "it's \"x\"".into()])
                .env(vec![EnvVariable::new(
                    "API_TOKEN",
                    "top-secret 'value'\n$HOME",
                )]),
        ),
        McpServer::Stdio(
            McpServerStdio::new("plain", "npx").args(vec!["a\"b".into(), "ctrl\x07x".into()]),
        ),
    ];

    let mcp = codex_args_in(Some(&exec_in(dir.path())), &servers).unwrap();
    assert!(mcp.notices.is_empty(), "{:?}", mcp.notices);
    assert_eq!(mcp.specs.len(), 1);
    let spec = mcp.specs[0].path().to_path_buf();
    assert_eq!(spec.parent(), Some(dir.path()));
    assert_eq!(
        mcp.args,
        vec![
            "-c".to_string(),
            r#"mcp_servers.fs.command="/stand-in/notvscode""#.to_string(),
            "-c".to_string(),
            format!(
                "mcp_servers.fs.args=[{},{}]",
                toml_string(EXEC_MCP_ARG),
                toml_string(&spec.to_string_lossy())
            ),
            "-c".to_string(),
            r#"mcp_servers.plain.command="npx""#.to_string(),
            "-c".to_string(),
            r#"mcp_servers.plain.args=["a\"b","ctrl\u0007x"]"#.to_string(),
        ]
    );
    // Pre-audit T18-04: the value is in the 0600 spec only, never in argv.
    for arg in &mcp.args {
        assert!(!arg.contains("top-secret"), "secret leaked in argv: {arg}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&spec).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "expected 0600, got {mode:o}");
    }
    assert_eq!(
        spec_of(&mcp.args, "fs"),
        McpExecSpec {
            command: "/opt/server".into(),
            args: vec!["-y".into(), "it's \"x\"".into()],
            env: env(&[("API_TOKEN", "top-secret 'value'\n$HOME")]),
        }
    );

    // Non-bare TOML keys are quoted (pre-audit T18-04).
    assert_eq!(toml_key("ok_name-1"), "ok_name-1");
    assert_eq!(toml_key("has.dot"), "\"has.dot\"");
    assert_eq!(toml_string("a\nb\tc\x01"), r#""a\nb\tc\u0001""#);

    // Dropping the handle removes the spec.
    drop(mcp);
    assert!(!spec.exists(), "spec should be removed on drop");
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

    let dir = tempfile::tempdir().unwrap();
    let mcp = codex_args_in(Some(&exec_in(dir.path())), &servers).unwrap();
    assert_eq!(
        mcp.args,
        vec!["-c", r#"mcp_servers.h.url="https://example.test/mcp""#]
    );
    assert!(mcp.specs.is_empty());
    for arg in &mcp.args {
        assert!(
            !arg.contains("secret-header"),
            "header leaked in argv: {arg}"
        );
    }
    assert_eq!(
        mcp.notices,
        vec![
            "MCP server 'h' was sent to Codex without HTTP headers because Codex does not support MCP HTTP headers.",
            r#"Codex does not support SSE MCP servers: skipped "s""#,
        ]
    );
}

#[test]
fn codex_servers_each_get_only_their_own_env() {
    let dir = tempfile::tempdir().unwrap();
    let servers = vec![
        McpServer::Stdio(McpServerStdio::new("a", "/opt/server").env(vec![
            EnvVariable::new("PATH", "/usr/bin:/bin:/a/bin"),
            EnvVariable::new("OPENAI_BASE_URL", "http://localhost:1"),
            EnvVariable::new("SHARED", "from-a"),
            EnvVariable::new("ONLY_A", "1"),
            EnvVariable::new("BAD-NAME", "x"),
        ])),
        McpServer::Stdio(McpServerStdio::new("b", "/opt/server").env(vec![
            EnvVariable::new("SHARED", "from-b"),
            EnvVariable::new("ONLY_B", "2"),
        ])),
    ];

    let mcp = codex_args_in(Some(&exec_in(dir.path())), &servers).unwrap();
    assert_eq!(mcp.specs.len(), 2);
    assert_eq!(
        spec_of(&mcp.args, "a").env,
        env(&[
            ("PATH", "/usr/bin:/bin:/a/bin"),
            ("OPENAI_BASE_URL", "http://localhost:1"),
            ("SHARED", "from-a"),
            ("ONLY_A", "1"),
        ])
    );
    assert_eq!(
        spec_of(&mcp.args, "b").env,
        env(&[("SHARED", "from-b"), ("ONLY_B", "2")])
    );
    // A name that is not `[A-Za-z_][A-Za-z0-9_]*` is not set, and the user is told.
    assert_eq!(
        mcp.notices,
        vec![
            "MCP server 'a' environment variable 'BAD-NAME' was not passed because it is not a valid variable name."
        ]
    );
}

#[test]
fn a_server_the_shim_cannot_run_exactly_is_skipped_and_a_bad_variable_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let servers = vec![
        McpServer::Stdio(
            McpServerStdio::new("nul-arg", "/opt/server")
                .args(vec!["a\0b".into()])
                .env(vec![EnvVariable::new("K", "v")]),
        ),
        McpServer::Stdio(McpServerStdio::new("nul-plain", "npx").args(vec!["\0".into()])),
        McpServer::Stdio(McpServerStdio::new("empty", "")),
        McpServer::Stdio(McpServerStdio::new("nul-value", "/opt/server").env(vec![
            EnvVariable::new("BAD", "x\0y"),
            EnvVariable::new("UID", "4242"),
        ])),
    ];
    let mcp = codex_args_in(Some(&exec_in(dir.path())), &servers).unwrap();
    assert_eq!(mcp.specs.len(), 1);
    assert_eq!(spec_of(&mcp.args, "nul-value").env, env(&[("UID", "4242")]));
    assert!(
        !mcp.args
            .iter()
            .any(|a| a.contains("nul-arg") || a.contains("nul-plain") || a.contains("empty"))
    );
    assert_eq!(
        mcp.notices,
        vec![
            "MCP server 'nul-arg' was not started because one of its arguments contains a NUL character.",
            "MCP server 'nul-plain' was not started because one of its arguments contains a NUL character.",
            "MCP server 'empty' was not started because its command is empty.",
            "MCP server 'nul-value' environment variable 'BAD' was not passed because its value contains a NUL character.",
        ]
    );
}

#[test]
fn the_shims_process_is_the_specs_command_args_and_env_as_they_are() {
    let spec = McpExecSpec {
        command: "-echo".into(),
        args: vec!["--x".into(), "ち".into()],
        env: env(&[("SHELLOPTS", "braceexpand"), ("DIR", "/Users/u/データー")]),
    };
    assert_eq!(spec.validate(), Ok(()));
    let cmd = spec.command();
    assert_eq!(cmd.get_program(), "-echo");
    let args: Vec<_> = cmd.get_args().collect();
    assert_eq!(args, ["--x", "ち"]);
    let envs: Vec<_> = cmd.get_envs().collect();
    assert_eq!(
        envs,
        [
            ("DIR".as_ref(), Some("/Users/u/データー".as_ref())),
            ("SHELLOPTS".as_ref(), Some("braceexpand".as_ref())),
        ]
    );

    let refused = |spec: McpExecSpec| spec.validate().unwrap_err();
    let base = || McpExecSpec {
        command: "/bin/echo".into(),
        ..McpExecSpec::default()
    };
    assert!(
        refused(McpExecSpec {
            command: String::new(),
            ..base()
        })
        .contains("empty")
    );
    assert!(
        refused(McpExecSpec {
            env: env(&[("A", "\0")]),
            ..base()
        })
        .contains("NUL")
    );
    assert!(
        refused(McpExecSpec {
            env: env(&[("1A", "x")]),
            ..base()
        })
        .contains("valid")
    );
}

#[test]
fn the_shim_needs_exactly_one_spec_path() {
    assert_eq!(nv_adapters::mcp_exec::parse_and_load(&[]).unwrap_err().0, 2);
    assert_eq!(
        nv_adapters::mcp_exec::parse_and_load(&["a".into(), "b".into()])
            .unwrap_err()
            .0,
        2
    );
    let dir = tempfile::tempdir().unwrap();
    let not_a_spec = dir.path().join("x.json");
    fs::write(&not_a_spec, r#"{"command":"/bin/echo"}"#).unwrap();
    assert_eq!(
        nv_adapters::mcp_exec::parse_and_load(&[not_a_spec.into()])
            .unwrap_err()
            .0,
        1
    );
    let valid_spec = dir.path().join("ok.json");
    fs::write(&valid_spec, r#"{"command":"/bin/echo","args":[],"env":{}}"#).unwrap();
    assert_eq!(
        nv_adapters::mcp_exec::parse_and_load(&[valid_spec.into()])
            .unwrap()
            .command,
        "/bin/echo"
    );
}

#[test]
fn sweep_removes_stale_codex_specs_and_launchers_and_keeps_live_ones() {
    let dir = tempfile::tempdir().unwrap();
    let servers = vec![McpServer::Stdio(
        McpServerStdio::new("fs", "npx").env(vec![EnvVariable::new("K", "v")]),
    )];
    let live = codex_args_in(Some(&exec_in(dir.path())), &servers).unwrap();
    let stale = dir
        .path()
        .join("mcp-999999-11111111-2222-3333-4444-555555555555.json");
    fs::write(&stale, "{}").unwrap();
    let stale_launcher = dir
        .path()
        .join("mcp-999999-11111111-2222-3333-4444-666666666666.sh");
    fs::write(&stale_launcher, "#!/bin/sh\n").unwrap();
    let unrelated = dir.path().join("mcp-custom-name.sh");
    fs::write(&unrelated, "keep").unwrap();

    assert_eq!(sweep_stale_configs_in(dir.path()), 2);
    assert!(!stale.exists(), "stale spec must be swept");
    assert!(!stale_launcher.exists(), "stale launcher must be swept");
    assert!(live.specs[0].path().exists(), "live spec must not be swept");
    assert!(unrelated.exists(), "unrelated file must not be swept");
}

#[cfg(unix)]
#[test]
fn non_utf8_shim_or_spec_dir_refuses_with_visible_notice() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let dir = tempfile::tempdir().unwrap();
    let servers = vec![McpServer::Stdio(
        McpServerStdio::new("fs", "/usr/bin/printenv").env(vec![EnvVariable::new("K", "v")]),
    )];

    // Non-UTF-8 shim path must not emit a lossy U+FFFD command; it must refuse with a notice.
    let bad_shim = McpExec {
        dir: dir.path().to_path_buf(),
        shim: PathBuf::from(OsString::from_vec(b"/non-utf8-\xff/notvscode".to_vec())),
    };
    let mcp = codex_args_in(Some(&bad_shim), &servers).unwrap();
    assert!(
        mcp.args.is_empty(),
        "must not emit lossy shim args: {:?}",
        mcp.args
    );
    assert!(mcp.specs.is_empty(), "must not write a spec file");
    assert_eq!(mcp.notices.len(), 1, "{:?}", mcp.notices);
    assert!(
        mcp.notices[0].contains("was not started") && mcp.notices[0].contains("UTF-8"),
        "{:?}",
        mcp.notices
    );

    // Non-UTF-8 spec dir path must also refuse with a visible notice.
    let bad_dir = McpExec {
        dir: dir
            .path()
            .join(OsString::from_vec(b"mcp-cfg-\xff".to_vec())),
        shim: PathBuf::from("/stand-in/notvscode"),
    };
    let mcp = codex_args_in(Some(&bad_dir), &servers).unwrap();
    assert!(
        mcp.args.is_empty(),
        "must not emit lossy spec args: {:?}",
        mcp.args
    );
    assert!(mcp.specs.is_empty(), "must not write a spec file");
    assert_eq!(mcp.notices.len(), 1, "{:?}", mcp.notices);
    assert!(
        mcp.notices[0].contains("was not started") && mcp.notices[0].contains("UTF-8"),
        "{:?}",
        mcp.notices
    );
}

#[cfg(unix)]
#[test]
fn process_launch_sets_the_agents_own_env_over_the_login_env() {
    use nv_adapters::{Launch, ProcessLaunch};
    use std::{collections::BTreeMap, io::Read, os::unix::fs::PermissionsExt};

    let dir = tempfile::tempdir().unwrap();
    let cli = dir.path().join("cli");
    fs::write(&cli, "#!/bin/sh\necho \"path=$PATH agent=$AGENT_OWN\"\n").unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).unwrap();

    let launch = ProcessLaunch {
        binary: cli,
        args: Vec::new(),
        env: BTreeMap::from([("AGENT_OWN".to_string(), "agent-val".to_string())]),
        path_var: "/agent/bin:/usr/bin:/bin".to_string(),
    };
    let mut transport = launch.launch(&[], dir.path()).expect("started");
    let mut out = String::new();
    transport.reader.read_to_string(&mut out).unwrap();
    assert_eq!(
        out.trim_end(),
        "path=/agent/bin:/usr/bin:/bin agent=agent-val"
    );
}
