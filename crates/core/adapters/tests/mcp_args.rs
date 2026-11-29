use nv_acp::schema::v1::{
    EnvVariable, HttpHeader, McpServer, McpServerHttp, McpServerSse, McpServerStdio,
};
use nv_adapters::mcp_args::{
    claude_config_json, codex_args_in, sweep_stale_configs_in, toml_key, toml_string,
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

/// Run a Codex MCP launcher as Codex would (its path is the server's `command`), with only
/// `PATH` in its environment.
#[cfg(unix)]
fn run_launcher(path: &std::path::Path) -> String {
    let out = std::process::Command::new(path)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .output()
        .expect("launcher runs");
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}

/// A stand-in MCP server that prints the variables named in `names`.
#[cfg(unix)]
fn printing_server(dir: &std::path::Path, names: &[&str]) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("server");
    let body: String = names
        .iter()
        .map(|n| format!("echo \"{n}=${{{n}-unset}}\"\n"))
        .collect();
    fs::write(&path, format!("#!/bin/sh\necho \"args=$*\"\n{body}")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[cfg(unix)]
#[test]
fn codex_args_start_a_server_with_env_through_its_own_0700_launcher() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let server = printing_server(bin.path(), &["API_TOKEN"]);
    let servers = vec![
        McpServer::Stdio(
            McpServerStdio::new("fs", &server)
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

    let mcp = codex_args_in(dir.path(), &servers).unwrap();
    assert!(mcp.notices.is_empty(), "{:?}", mcp.notices);
    assert_eq!(mcp.launchers.len(), 1);
    let launcher = mcp.launchers[0].path().to_path_buf();
    assert_eq!(launcher.parent(), Some(dir.path()));
    assert_eq!(
        mcp.args,
        vec![
            "-c".to_string(),
            format!(
                "mcp_servers.fs.command={}",
                toml_string(&launcher.to_string_lossy())
            ),
            "-c".to_string(),
            r#"mcp_servers.plain.command="npx""#.to_string(),
            "-c".to_string(),
            r#"mcp_servers.plain.args=["a\"b","ctrl\u0007x"]"#.to_string(),
        ]
    );
    // Pre-audit T18-04: the value is in the 0700 launcher only, never in argv.
    for arg in &mcp.args {
        assert!(!arg.contains("top-secret"), "secret leaked in argv: {arg}");
    }
    let mode = fs::metadata(&launcher).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700, "expected 0700, got {mode:o}");

    // The launcher exports the server's own env and runs the server with its args.
    assert_eq!(
        run_launcher(&launcher),
        "args=-y it's \"x\"\nAPI_TOKEN=top-secret 'value'\n$HOME\n"
    );

    // Non-bare TOML keys are quoted (pre-audit T18-04).
    assert_eq!(toml_key("ok_name-1"), "ok_name-1");
    assert_eq!(toml_key("has.dot"), "\"has.dot\"");
    assert_eq!(toml_string("a\nb\tc\x01"), r#""a\nb\tc\u0001""#);

    // Dropping the handle removes the launcher.
    drop(mcp);
    assert!(!launcher.exists(), "launcher should be removed on drop");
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
    let mcp = codex_args_in(dir.path(), &servers).unwrap();
    assert_eq!(
        mcp.args,
        vec!["-c", r#"mcp_servers.h.url="https://example.test/mcp""#]
    );
    assert!(mcp.launchers.is_empty());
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

#[cfg(unix)]
#[test]
fn codex_servers_each_get_only_their_own_env() {
    let dir = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let server = printing_server(
        bin.path(),
        &["PATH", "OPENAI_BASE_URL", "SHARED", "ONLY_A", "ONLY_B"],
    );
    let servers = vec![
        McpServer::Stdio(McpServerStdio::new("a", &server).env(vec![
            EnvVariable::new("PATH", "/usr/bin:/bin:/a/bin"),
            EnvVariable::new("OPENAI_BASE_URL", "http://localhost:1"),
            EnvVariable::new("SHARED", "from-a"),
            EnvVariable::new("ONLY_A", "1"),
            EnvVariable::new("BAD-NAME", "x"),
        ])),
        McpServer::Stdio(McpServerStdio::new("b", &server).env(vec![
            EnvVariable::new("SHARED", "from-b"),
            EnvVariable::new("ONLY_B", "2"),
        ])),
    ];

    let mcp = codex_args_in(dir.path(), &servers).unwrap();
    assert_eq!(mcp.launchers.len(), 2);
    assert_eq!(
        run_launcher(mcp.launchers[0].path()),
        "args=\nPATH=/usr/bin:/bin:/a/bin\nOPENAI_BASE_URL=http://localhost:1\nSHARED=from-a\nONLY_A=1\nONLY_B=unset\n"
    );
    assert_eq!(
        run_launcher(mcp.launchers[1].path()),
        "args=\nPATH=/usr/bin:/bin\nOPENAI_BASE_URL=unset\nSHARED=from-b\nONLY_A=unset\nONLY_B=2\n"
    );
    // A name the shell cannot export is not set, and the user is told.
    assert_eq!(
        mcp.notices,
        vec![
            "MCP server 'a' environment variable 'BAD-NAME' was not passed because it is not a valid variable name."
        ]
    );
}

#[test]
fn sweep_removes_stale_codex_launchers_and_keeps_live_ones() {
    let dir = tempfile::tempdir().unwrap();
    let servers = vec![McpServer::Stdio(
        McpServerStdio::new("fs", "npx").env(vec![EnvVariable::new("K", "v")]),
    )];
    let live = codex_args_in(dir.path(), &servers).unwrap();
    let stale = dir
        .path()
        .join("mcp-999999-11111111-2222-3333-4444-555555555555.sh");
    fs::write(&stale, "#!/bin/sh\n").unwrap();
    let unrelated = dir.path().join("mcp-custom-name.sh");
    fs::write(&unrelated, "keep").unwrap();

    assert_eq!(sweep_stale_configs_in(dir.path()), 1);
    assert!(!stale.exists(), "stale launcher must be swept");
    assert!(
        live.launchers[0].path().exists(),
        "live launcher must not be swept"
    );
    assert!(unrelated.exists(), "unrelated file must not be swept");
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
