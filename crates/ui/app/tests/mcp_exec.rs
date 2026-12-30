//! Codex MCP servers started through the app binary's exec shim (P7E-C2-F1 I-1): each entry
//! Codex gets is run here as Codex runs it (`command` and `args` from its `-c` overrides), and
//! the server (`printenv` or `echo`) shows what it received. No shell parses any value, so the
//! bytes arrive as written whatever the locale.
#![cfg(unix)]

use nv_acp::schema::v1::{EnvVariable, McpServer, McpServerStdio};
use nv_adapters::{
    mcp_args::{McpExec, codex_args_in},
    mcp_exec::EXEC_MCP_ARG,
};
use nv_workspace::instance::{Claim, Request, claim};
use std::{
    io::Read,
    path::Path,
    process::{Command, Output, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

const PAYLOAD: &str = "$(echo INJECTED-RAN >&2)";
const SHIM_DEADLINE: Duration = Duration::from_secs(10);

/// The TOML basic string at the start of `s` (as `toml_string` writes it), and the rest.
fn toml_basic(s: &str) -> (String, &str) {
    let mut chars = s.strip_prefix('"').expect("a TOML string").char_indices();
    let mut out = String::new();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return (out, &s[i + 2..]),
            '\\' => match chars.next().expect("an escape").1 {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'b' => out.push('\u{08}'),
                'f' => out.push('\u{0C}'),
                'u' => {
                    let hex: String = (0..4).map(|_| chars.next().unwrap().1).collect();
                    out.push(char::from_u32(u32::from_str_radix(&hex, 16).unwrap()).unwrap());
                }
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    panic!("unterminated TOML string: {s}");
}

/// Server `key`'s `command` and `args`, from Codex's `-c` overrides.
fn entry(args: &[String], key: &str) -> (String, Vec<String>) {
    let mut command = None;
    let mut list = Vec::new();
    for a in args {
        if let Some(v) = a.strip_prefix(&format!("mcp_servers.{key}.command=")) {
            command = Some(toml_basic(v).0);
        } else if let Some(v) = a.strip_prefix(&format!("mcp_servers.{key}.args=")) {
            let mut rest = v.strip_prefix('[').unwrap();
            while rest.starts_with('"') {
                let (item, after) = toml_basic(rest);
                list.push(item);
                rest = after.strip_prefix(',').unwrap_or(after);
            }
        }
    }
    (command.expect("a command"), list)
}

/// Spawn `cmd` with a hard deadline in its own process group: if the shim ever falls through
/// into the GUI app, kill the group (so what it started dies too) and panic with what the
/// readers captured so far, never joining past a bounded grace when a stray pipe holder stays.
fn run_with_deadline(cmd: &mut Command) -> Output {
    run_with_deadline_within(cmd, SHIM_DEADLINE)
}

fn reader_output(
    handle: std::thread::JoinHandle<()>,
    buf: &std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
    grace: Duration,
) -> Vec<u8> {
    let started = Instant::now();
    while !handle.is_finished() && started.elapsed() < grace {
        std::thread::sleep(Duration::from_millis(5));
    }
    if handle.is_finished() {
        let _ = handle.join();
    }
    buf.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn run_with_deadline_within(cmd: &mut Command, deadline_limit: Duration) -> Output {
    use std::os::unix::process::CommandExt;
    use std::sync::{Arc, Mutex};

    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .expect("the shim process starts");
    let mut stdout_pipe = child.stdout.take().unwrap();
    let mut stderr_pipe = child.stderr.take().unwrap();
    let out_buf = Arc::new(Mutex::new(Vec::new()));
    let err_buf = Arc::new(Mutex::new(Vec::new()));
    let (out_buf_w, err_buf_w) = (Arc::clone(&out_buf), Arc::clone(&err_buf));
    let out_reader = std::thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        while let Ok(n) = stdout_pipe.read(&mut chunk) {
            if n == 0 {
                break;
            }
            out_buf_w
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .extend_from_slice(&chunk[..n]);
        }
    });
    let err_reader = std::thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        while let Ok(n) = stderr_pipe.read(&mut chunk) {
            if n == 0 {
                break;
            }
            err_buf_w
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .extend_from_slice(&chunk[..n]);
        }
    });
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if started.elapsed() > deadline_limit {
            let pid = child.id();
            // SAFETY: `process_group(0)` made `pid` the leader of a new process group of
            // processes we started; `pid` is not reaped yet, so it still names that group.
            unsafe { libc::killpg(pid as libc::pid_t, libc::SIGKILL) };
            let _ = child.kill();
            let _ = child.wait();
            let grace = Duration::from_secs(1);
            let stdout = reader_output(out_reader, &out_buf, grace);
            let stderr = reader_output(err_reader, &err_buf, grace);
            panic!(
                "shim child {pid} did not exit within {deadline_limit:?} \
                 (stdout={:?}, stderr={:?})",
                String::from_utf8_lossy(&stdout),
                String::from_utf8_lossy(&stderr),
            );
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    let grace = Duration::from_secs(2);
    let stdout = reader_output(out_reader, &out_buf, grace);
    let stderr = reader_output(err_reader, &err_buf, grace);
    Output {
        status,
        stdout,
        stderr,
    }
}

/// Isolated `HOME` and `TMPDIR` inside a tempdir (never `/tmp`, never real `HOME`), plus the
/// `NOTVSCODE_WINDOW_BOUNDS` fuse so a regressed dispatch cannot claim an instance, forward to a
/// running one, or create logs. Inherits the rest of the environment so cargo's forced test
/// fuses (`NV_TEST_NO_REAL_*`) stay armed in the child rather than `env_clear` dropping them.
fn configure_isolated_shim(cmd: &mut Command, home: &Path, tmp: &Path, with_fuse: bool) {
    cmd.env("PATH", "/usr/bin:/bin")
        .env("HOME", home)
        .env("TMPDIR", tmp)
        .env(nv_shell::window::BACKGROUND_ENV, "1");
    if with_fuse {
        cmd.env(nv_shell::window::BOUNDS_ENV, "36,41,800,600");
    }
}

/// Run server `key` as Codex does, with isolated `HOME`/`TMPDIR`, the no-primary fuse, and
/// optional `locale` (as `LANG`).
fn run_as_codex(args: &[String], key: &str, locale: Option<&str>) -> Output {
    let sandbox = tempfile::tempdir().unwrap();
    let home = sandbox.path().join("home");
    let tmp = sandbox.path().join("tmp");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&tmp).unwrap();
    let (command, argv) = entry(args, key);
    let mut cmd = Command::new(command);
    cmd.args(argv);
    configure_isolated_shim(&mut cmd, &home, &tmp, true);
    if let Some(locale) = locale {
        cmd.env("LANG", locale);
    }
    run_with_deadline(&mut cmd)
}

fn stdio(name: &str, command: &str, args: &[&str], env: &[(&str, &str)]) -> McpServer {
    McpServer::Stdio(
        McpServerStdio::new(name, command)
            .args(args.iter().map(|a| a.to_string()).collect())
            .env(env.iter().map(|(k, v)| EnvVariable::new(*k, *v)).collect()),
    )
}

/// The shim under test: this build's app binary, never an installed app.
fn exec_in(dir: &Path) -> McpExec {
    McpExec {
        dir: dir.to_path_buf(),
        shim: env!("CARGO_BIN_EXE_notvscode").into(),
    }
}

fn codex_entries(dir: &Path, servers: &[McpServer]) -> nv_adapters::mcp_args::CodexMcp {
    codex_args_in(Some(&exec_in(dir)), servers).unwrap()
}

fn assert_exact(out: &Output, expected: &str) {
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr.contains("INJECTED-RAN"),
        "a value ran as code: {stderr}"
    );
    assert!(out.status.success(), "{out:?}");
    assert!(
        stderr.is_empty(),
        "expected empty stderr on shim success, got: {stderr}"
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), expected, "{stderr}");
}

/// `names`' lines (`NAME=value`) of a plain `printenv` server's output, in that order (BSD
/// `printenv` takes one name at most).
fn assert_printed(out: &Output, names: &[&str], expected: &[&str]) {
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr.contains("INJECTED-RAN"),
        "a value ran as code: {stderr}"
    );
    assert!(out.status.success(), "{out:?}");
    assert!(
        stderr.is_empty(),
        "expected empty stderr on shim success, got: {stderr}"
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let printed: Vec<&str> = names
        .iter()
        .map(|n| {
            stdout
                .lines()
                .find_map(|l| l.strip_prefix(&format!("{n}=")))
                .unwrap_or("<unset>")
        })
        .collect();
    assert_eq!(printed, expected, "{stdout}{stderr}");
}

#[test]
fn values_and_args_ending_in_cjk_bytes_arrive_byte_exact_under_euc_locales() {
    let dir = tempfile::tempdir().unwrap();
    let env = [("A", "ち"), ("B", PAYLOAD), ("C", "ち")];
    let with_locale = [("LC_ALL", "ko_KR.eucKR"), env[0], env[1], env[2]];
    let servers = vec![
        stdio("inherited", "/usr/bin/printenv", &[], &env),
        stdio("own", "/usr/bin/printenv", &[], &with_locale),
        stdio(
            "args",
            "/bin/echo",
            &["/Users/u/データー", "--x", PAYLOAD, "ち"],
            &[("LC_ALL", "ja_JP.eucJP")],
        ),
        stdio(
            "dir",
            "/usr/bin/printenv",
            &["DIR"],
            &[("DIR", "/Users/u/データー")],
        ),
    ];
    let mcp = codex_entries(dir.path(), &servers);
    assert!(mcp.notices.is_empty(), "{:?}", mcp.notices);
    // Codex runs the shim with the spec path as its only operand; no value is in argv.
    let (command, argv) = entry(&mcp.args, "dir");
    assert_eq!(command, env!("CARGO_BIN_EXE_notvscode"));
    assert_eq!(argv.len(), 2);
    assert_eq!(argv[0], EXEC_MCP_ARG);
    assert_eq!(Path::new(&argv[1]).parent(), Some(dir.path()));
    for a in &mcp.args {
        assert!(!a.contains('ち') && !a.contains("INJECTED"), "{a}");
    }

    let expected = ["ち", PAYLOAD, "ち"];
    assert_printed(
        &run_as_codex(&mcp.args, "inherited", Some("ko_KR.eucKR")),
        &["A", "B", "C"],
        &expected,
    );
    assert_printed(
        &run_as_codex(&mcp.args, "own", None),
        &["A", "B", "C"],
        &expected,
    );
    assert_exact(
        &run_as_codex(&mcp.args, "args", Some("ja_JP.eucJP")),
        &format!("/Users/u/データー --x {PAYLOAD} ち\n"),
    );
    assert_exact(
        &run_as_codex(&mcp.args, "dir", Some("ja_JP.eucJP")),
        "/Users/u/データー\n",
    );
}

#[test]
fn bash_read_only_names_are_passed_through() {
    let dir = tempfile::tempdir().unwrap();
    let servers = vec![stdio(
        "ro",
        "/usr/bin/printenv",
        &[],
        &[
            ("SHELLOPTS", "braceexpand"),
            ("UID", "4242"),
            ("EUID", "4243"),
            ("PPID", "1"),
        ],
    )];
    let mcp = codex_entries(dir.path(), &servers);
    assert_printed(
        &run_as_codex(&mcp.args, "ro", None),
        &["SHELLOPTS", "UID", "EUID", "PPID"],
        &["braceexpand", "4242", "4243", "1"],
    );
}

/// Run the shim on its own with `args` after [`EXEC_MCP_ARG`], under an isolated `HOME`/`TMPDIR`,
/// the no-primary fuse, and a hard deadline.
fn run_shim(args: &[&Path]) -> Output {
    let sandbox = tempfile::tempdir().unwrap();
    let home = sandbox.path().join("home");
    let tmp = sandbox.path().join("tmp");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&tmp).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_notvscode"));
    cmd.arg(EXEC_MCP_ARG).args(args);
    configure_isolated_shim(&mut cmd, &home, &tmp, true);
    run_with_deadline(&mut cmd)
}

#[test]
fn the_shim_refuses_a_spec_it_cannot_run_exactly_and_starts_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let cases = [
        (
            r#"{"command":"/usr/bin/printenv","args":["A"],"env":{"A":"x\u0000y"}}"#,
            "variable 'A' cannot be set because its value contains a NUL character",
        ),
        (
            r#"{"command":"/usr/bin/printenv","args":[],"env":{"A\u0000B":"x"}}"#,
            "variable 'A\\0B' cannot be set because its name contains a NUL character",
        ),
        (
            r#"{"command":"/usr/bin/printenv","args":[],"env":{"my-key":"x"}}"#,
            "variable 'my-key' cannot be set because it is not a valid variable name",
        ),
        (
            r#"{"command":"/usr/bin/printenv\u0000x","args":[],"env":{}}"#,
            "its command contains a NUL character",
        ),
        (
            r#"{"command":"/usr/bin/printenv","args":["A\u0000"],"env":{"A":"x"}}"#,
            "one of its arguments contains a NUL character",
        ),
        (
            r#"{"command":"","args":[],"env":{}}"#,
            "its command is empty",
        ),
    ];
    for (ix, (spec, why)) in cases.iter().enumerate() {
        let path = dir.path().join(format!("spec-{ix}.json"));
        std::fs::write(&path, spec).unwrap();
        let out = run_shim(&[&path]);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{spec}: {out:?}");
        assert!(out.stdout.is_empty(), "{spec} ran: {out:?}");
        assert!(stderr.contains(why), "{spec}: {stderr}");
    }
    // Only a spec path: none, two, or a missing file start nothing.
    let missing = dir.path().join("missing.json");
    assert_eq!(run_shim(&[]).status.code(), Some(2));
    assert_eq!(run_shim(&[&missing, &missing]).status.code(), Some(2));
    let out = run_shim(&[&missing]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
}

#[test]
fn a_spec_is_a_new_0600_file_and_holds_the_values_argv_does_not() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let servers = vec![stdio(
        "fs",
        "/usr/bin/printenv",
        &["TOKEN"],
        &[("TOKEN", "top-secret")],
    )];
    let mcp = codex_entries(dir.path(), &servers);
    assert_eq!(mcp.specs.len(), 1);
    let spec = mcp.specs[0].path().to_path_buf();
    let mode = std::fs::metadata(&spec).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "expected 0600, got {mode:o}");
    for a in &mcp.args {
        assert!(!a.contains("top-secret"), "secret in argv: {a}");
    }
    assert_exact(&run_as_codex(&mcp.args, "fs", None), "top-secret\n");
    drop(mcp);
    assert!(!spec.exists(), "the spec outlived its handle");
}

#[test]
fn a_command_starting_with_a_dash_is_just_a_name_on_the_path() {
    let dir = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink("/bin/echo", bin.path().join("-echo")).unwrap();
    let path = format!("{}:/usr/bin:/bin", bin.path().display());
    let servers = vec![stdio("dash", "-echo", &["hi"], &[("PATH", &path)])];
    let mcp = codex_entries(dir.path(), &servers);
    assert_exact(&run_as_codex(&mcp.args, "dash", None), "hi\n");
}

#[test]
fn shim_runs_before_cli_parse_instance_claim_and_log_setup() {
    let dir = tempfile::tempdir().unwrap();
    let spec_dir = dir.path().join("specs");
    std::fs::create_dir_all(&spec_dir).unwrap();
    let servers = vec![stdio(
        "pin",
        "/usr/bin/printenv",
        &["PIN_PAYLOAD"],
        &[("PIN_PAYLOAD", "exact-mcp-payload")],
    )];
    let mcp = codex_entries(&spec_dir, &servers);
    let (command, argv) = entry(&mcp.args, "pin");

    // Case 1: empty isolated HOME without the BOUNDS fuse — if cli::parse/decide ran first,
    // stderr would contain the unknown-option warning; if claim_instance or primary_log_setup
    // ran first, HOME would contain an instance socket or ~/Library/Logs/notvscode.
    let home_empty = dir.path().join("home-empty");
    let tmp_empty = dir.path().join("tmp-empty");
    std::fs::create_dir_all(&home_empty).unwrap();
    std::fs::create_dir_all(&tmp_empty).unwrap();
    let mut cmd = Command::new(&command);
    cmd.args(&argv);
    configure_isolated_shim(&mut cmd, &home_empty, &tmp_empty, false);
    let out = run_with_deadline(&mut cmd);
    assert_exact(&out, "exact-mcp-payload\n");
    let created: Vec<_> = std::fs::read_dir(&home_empty)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert!(
        created.is_empty(),
        "shim must not create log dir or instance socket in HOME, found: {created:?}"
    );

    // Case 2: a running test instance holds HOME's user data folder — if claim_instance ran
    // first, the shim would forward its args to that instance instead of execing printenv.
    // Give the child this test process's own `TMPDIR`: a long HOME puts the socket in
    // `temp_dir()`, and sharing `TMPDIR` keeps the test's socket and the child's dial target
    // the same path (the listener's `serve` sends on `tx` before `reply.done()`, so the child
    // can only exit after the request has been queued).
    let home_live = dir.path().join("home-live");
    std::fs::create_dir_all(&home_live).unwrap();
    let user_data = home_live.join("Library/Application Support/notvscode");
    let mut first = match claim(&user_data, env!("CARGO_PKG_VERSION"), &Request::default()) {
        Ok(Claim::Primary(instance)) => instance,
        Ok(Claim::Forwarded) => panic!("expected primary instance, got Forwarded"),
        Err(err) => panic!("expected primary instance, got Err({err})"),
    };
    let (tx, requests) = mpsc::channel();
    first.serve(move |req, reply| {
        let _ = tx.send(req);
        reply.done();
    });

    let sock = nv_workspace::instance::socket_path(&user_data, env!("CARGO_PKG_VERSION"));
    assert!(sock.exists(), "listener socket must exist at {sock:?}");
    assert!(
        sock.starts_with(&user_data) || sock.parent() == Some(std::env::temp_dir().as_path()),
        "unexpected socket location {sock:?}"
    );
    let mut cmd = Command::new(&command);
    cmd.args(&argv);
    configure_isolated_shim(&mut cmd, &home_live, &std::env::temp_dir(), false);
    let out = run_with_deadline(&mut cmd);
    assert!(
        requests.try_recv().is_err(),
        "shim must never forward --exec-mcp-server to a running instance"
    );
    assert_exact(&out, "exact-mcp-payload\n");
    assert!(
        !home_live.join("Library/Logs").exists(),
        "shim must not create Library/Logs under HOME"
    );
}

/// Timeout on the test helper: a grandchild that shares no pipes (it closed stdout/stderr)
/// must still die when the shim times out — its group is ours (`process_group(0)`), while an
/// unrelated process of ours outside that group must survive.
#[test]
fn timeout_kills_only_the_timed_out_childs_process_group() {
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("grandchild.pid");
    let mut sentinel = Command::new("/bin/sleep").arg("30").spawn().unwrap();

    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c")
        .arg("sleep 30 >/dev/null 2>&1 & echo $! > \"$1\"; sleep 30")
        .arg("sh")
        .arg(&pid_file);
    let started = Instant::now();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_with_deadline_within(&mut cmd, Duration::from_millis(500))
    }));
    let elapsed = started.elapsed();

    // Clean up our own sentinel before asserting.
    let sentinel_alive = sentinel.try_wait().unwrap().is_none();
    let _ = sentinel.kill();
    let _ = sentinel.wait();

    let gpid: i32 = std::fs::read_to_string(&pid_file)
        .unwrap_or_default()
        .trim()
        .parse()
        .expect("grandchild pid recorded");
    assert!(result.is_err(), "the deadline did not panic");
    assert!(
        elapsed < Duration::from_secs(3),
        "deadline path took too long: {elapsed:?}"
    );
    assert!(sentinel_alive, "an unrelated process was killed");
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        // SAFETY: signal 0 only tests existence of the grandchild pid we started.
        let alive = unsafe { libc::kill(gpid, 0) } == 0;
        if !alive {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "grandchild {gpid} survived the process-group kill"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// A grandchild holding the stdout/stderr pipes open past the deadline must not make the
/// reader joins hang past the deadline.
#[test]
fn timeout_does_not_block_on_readers_while_grandchildren_hold_pipes() {
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c")
        .arg("printf 'before-hang\\n'; sleep 4 & sleep 4");
    let started = Instant::now();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_with_deadline_within(&mut cmd, Duration::from_millis(300))
    }));
    let elapsed = started.elapsed();
    assert!(result.is_err(), "the deadline did not panic");
    assert!(
        elapsed < Duration::from_secs(2),
        "reader joins blocked past the deadline: {elapsed:?}"
    );
    let payload = result.unwrap_err();
    let msg = payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied())
        .unwrap_or("");
    assert!(msg.contains("before-hang"), "lost partial stdout: {msg}");
}
