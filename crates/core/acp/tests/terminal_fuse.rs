//! P7-FU-1: while the test fuse is armed, a terminal request that runs anything off the fuse's
//! allowlist (an agent CLI, or any other program) is refused and nothing is spawned; one it
//! allows runs in the fuse's fixed environment, whose `PATH` is `/bin:/usr/bin`. Every
//! program here that is not on the allowlist is a marker script under the temp dir that
//! records that it ran; no command names a real agent's path, and the terminals' `PATH` holds
//! only the markers and the system directories, so even an unfused run starts only the
//! markers. The
//! static guard in `nv_agents` allows this file's refused literals one by one
//! (`ALLOWED_IN_FUSE_TEST` in `agents/tests/guard.rs`).
#![cfg(unix)]
use nv_acp::{
    AcpClient, ClientEvent, Terminals, classify, decode,
    schema::v1::{
        ContentBlock, CreateTerminalRequest, EnvVariable, InitializeResponse, NewSessionResponse,
        SessionUpdate,
    },
    text_block,
};
use nv_jsonrpc::Peer;
use serde_json::json;
use std::{
    io::Write,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// A temp dir with marker scripts `bin/claude`, `bin/codex`, `bin/helper` (no agent, not on
/// the allowlist), `usr/local/bin/codex`, and `shadow/sleep` and `shadow/sh` shadow markers;
/// each writes `ran-<dir>-<name>` next to `bin` when it runs. The shadow markers prove a
/// bare `sleep` or `sh` never resolves through a non-system `PATH`.
struct Markers {
    dir: tempfile::TempDir,
}

impl Markers {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        for (sub, name) in [
            ("bin", "claude"),
            ("bin", "codex"),
            ("bin", "helper"),
            ("shadow", "sleep"),
            ("shadow", "sh"),
            ("usr/local/bin", "codex"),
        ] {
            let d = root.join(sub);
            std::fs::create_dir_all(&d).unwrap();
            let file = d.join(name);
            let stamp = root.join(format!("ran-{}", sub.replace('/', "-") + "-" + name));
            std::fs::write(
                &file,
                format!("#!/bin/sh\necho ran > '{}'\n", stamp.display()),
            )
            .unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        Markers { dir }
    }
    /// Run an allowlisted control through `t` in the same nested shell shape as the slowest
    /// refused request (`sh -c 'x; claude'` is `/bin/sh` -> `sh` -> a `/bin/sh` marker script;
    /// the control `sh -c 'echo x; sh -c :'` is `/bin/sh` -> `sh` -> `sh`), wait (20 s at
    /// most, then panic) until it has exited, stamp `settled`, and then keep polling `ran` for
    /// a grace window (`max(10 * control_elapsed, 200 ms)`, capped at 5 s) so any leaked
    /// spawn that finished after the control is still observed.
    fn settle(&self, t: &Terminals) {
        let req = CreateTerminalRequest::new("s", "sh -c 'echo x; sh -c :'");
        let started = Instant::now();
        let id = t.create(&req, &self.root()).expect("the control runs");
        let deadline = started + Duration::from_secs(20);
        while t.output(&id).unwrap().exit_status.is_none() {
            assert!(Instant::now() < deadline, "the control never exited");
            std::thread::sleep(Duration::from_millis(5));
        }
        let elapsed = started.elapsed();
        std::fs::write(self.root().join("settled"), "ok\n").unwrap();
        let grace = (elapsed * 10)
            .max(Duration::from_millis(200))
            .min(Duration::from_secs(5));
        let grace_end = Instant::now() + grace;
        while Instant::now() < grace_end {
            if !self.ran().is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    fn root(&self) -> PathBuf {
        self.dir.path().canonicalize().unwrap()
    }
    fn terminals(&self) -> Terminals {
        Terminals::with_path(format!(
            "{}:/usr/bin:/bin",
            self.root().join("bin").display()
        ))
    }
    /// The markers that ran.
    fn ran(&self) -> Vec<String> {
        let mut ran: Vec<String> = std::fs::read_dir(self.root())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("ran-"))
            .collect();
        ran.sort();
        ran
    }
}

/// The variable that arms the fuse.
const FUSE_VAR: &str = "NV_TEST_NO_REAL_AGENTS";

fn armed() -> bool {
    std::env::var(FUSE_VAR).as_deref() == Ok("1")
}

#[test]
fn armed_an_agent_terminal_command_is_refused_and_nothing_runs() {
    assert!(armed(), "cargo's config arms the fuse for tests");
    let m = Markers::new();
    let t = m.terminals();
    let local_codex = m.root().join("usr/local/bin/codex");
    for (req, name) in [
        (
            CreateTerminalRequest::new("s", "claude --version"),
            "claude",
        ),
        (
            CreateTerminalRequest::new("s", "sh -c 'x; claude'"),
            "claude",
        ),
        (
            CreateTerminalRequest::new("s", "sh").args(vec!["-c".into(), "x; claude".into()]),
            "claude",
        ),
        (
            CreateTerminalRequest::new("s", local_codex.to_string_lossy().into_owned())
                .args(vec!["--version".into()]),
            "codex",
        ),
        (
            CreateTerminalRequest::new("s", local_codex.to_string_lossy().into_owned()),
            "codex",
        ),
    ] {
        let shown = req.command.clone();
        let err = t
            .create(&req, &m.root())
            .expect_err(&format!("{shown:?} was refused"));
        assert_eq!(err.code, -32603, "{err:?}");
        assert!(
            err.message.contains("the test fuse refused")
                && err.message.contains(&format!("agent CLI `{name}`"))
                && err.message.contains("NV_TEST_NO_REAL_AGENTS=1"),
            "{err:?}"
        );
    }
    m.settle(&t);
    assert_eq!(m.ran(), Vec::<String>::new());
}

/// Fix 3: the fuse is an allowlist, so a program that is no agent but is not on it either
/// (the `helper` marker, on the markers' `PATH`) is refused too, and nothing runs.
#[test]
fn armed_a_command_off_the_allowlist_is_refused_and_nothing_runs() {
    let m = Markers::new();
    let t = m.terminals();
    for req in [
        CreateTerminalRequest::new("s", "helper"),
        CreateTerminalRequest::new("s", "env helper"),
        CreateTerminalRequest::new("s", "echo hi; helper"),
    ] {
        let shown = req.command.clone();
        let err = t
            .create(&req, &m.root())
            .expect_err(&format!("{shown:?} was refused"));
        assert!(
            err.message.contains("the test fuse refused")
                && err.message.contains("which is not on the fuse's allowlist")
                && err.message.contains("NV_TEST_NO_REAL_AGENTS=1"),
            "{err:?}"
        );
    }
    m.settle(&t);
    assert_eq!(m.ran(), Vec::<String>::new());
}

/// The request's environment goes through the fuse too: a variable off its allowlist (one that
/// could make the shell run code of its own, or look a bare name up elsewhere) is refused.
#[test]
fn armed_a_request_whose_environment_is_off_the_allowlist_is_refused() {
    let m = Markers::new();
    let t = m.terminals();
    let bin = m.root().join("bin").display().to_string();
    for (name, value) in [("BASH_ENV", bin.as_str()), ("PATH", bin.as_str())] {
        let req =
            CreateTerminalRequest::new("s", "echo hi").env(vec![EnvVariable::new(name, value)]);
        let err = t
            .create(&req, &m.root())
            .expect_err(&format!("{name} was refused"));
        assert!(
            err.message.contains(&format!("it sets `{name}`")),
            "{err:?}"
        );
    }
    let allowed =
        CreateTerminalRequest::new("s", "echo hi").env(vec![EnvVariable::new("GREETING", "hi")]);
    let id = t
        .create(&allowed, &m.root())
        .expect("an allowed variable runs");
    assert_eq!(t.wait(&id).unwrap().exit_code, Some(0));
    m.settle(&t);
    assert_eq!(m.ran(), Vec::<String>::new());
}

/// Armed, a bare name is looked up in `/bin` and `/usr/bin` only (review I1), not on the
/// terminals' own `PATH`: here that is the markers' dir, which plants shadow `sleep` and
/// `sh` markers, so a bare `sleep` or `sh` runs from `/bin` or `/usr/bin` only if the fuse's
/// fixed environment is used — otherwise the markers stamp `ran-bin-sleep` / `ran-bin-sh`.
#[test]
fn armed_a_bare_name_is_found_only_in_bin_and_usr_bin() {
    let m = Markers::new();
    let t = Terminals::with_path(m.root().join("shadow").display().to_string());
    for req in [
        CreateTerminalRequest::new("s", "sleep").args(vec!["0".into()]),
        CreateTerminalRequest::new("s", "sleep 0 && sh -c 'sleep 0'"),
    ] {
        let shown = req.command.clone();
        let id = t
            .create(&req, &m.root())
            .unwrap_or_else(|e| panic!("{shown:?} did not start: {e:?}"));
        assert_eq!(
            t.wait(&id).unwrap().exit_code,
            Some(0),
            "{shown:?}: {:?}",
            t.output(&id).unwrap().output
        );
    }
    m.settle(&t);
    assert_eq!(m.ran(), Vec::<String>::new());
}

/// The variable that makes [`armed_a_command_inherits_nothing_of_the_client_process`] the
/// child run.
const INHERIT_PROBE: &str = "NV_TEST_TERMINAL_INHERIT_PROBE";

/// Armed, a command inherits nothing of the client's own environment (review I1): this test
/// binary runs this test again as a child (still armed) with a `GREETING` of its own, and
/// there an allowed line that expands `$GREETING` gets nothing.
#[test]
fn armed_a_command_inherits_nothing_of_the_client_process() {
    assert!(armed(), "cargo's config arms the fuse for tests");
    if std::env::var_os(INHERIT_PROBE).is_none() {
        let mut child = KillOnDrop(
            std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "armed_a_command_inherits_nothing_of_the_client_process",
                    "--exact",
                    "--test-threads=1",
                ])
                .env(INHERIT_PROBE, "1")
                .env("GREETING", "from-the-client")
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + Duration::from_secs(60);
        while child.0.try_wait().unwrap().is_none() {
            assert!(Instant::now() < deadline, "the child test never exited");
            std::thread::sleep(Duration::from_millis(10));
        }
        let mut stdout = String::new();
        let mut stderr = String::new();
        std::io::Read::read_to_string(&mut child.0.stdout.take().unwrap(), &mut stdout).unwrap();
        std::io::Read::read_to_string(&mut child.0.stderr.take().unwrap(), &mut stderr).unwrap();
        let status = child.0.wait().unwrap();
        assert!(
            status.success() && stdout.contains("1 passed"),
            "{stdout}\n{stderr}"
        );
        return;
    }
    assert_eq!(
        std::env::var("GREETING").as_deref(),
        Ok("from-the-client"),
        "the client process has its own GREETING"
    );
    let m = Markers::new();
    let t = m.terminals();
    let id = t
        .create(
            &CreateTerminalRequest::new("s", "echo x$GREETING"),
            &m.root(),
        )
        .expect("an allowed line runs");
    assert_eq!(t.wait(&id).unwrap().exit_code, Some(0));
    assert_eq!(t.output(&id).unwrap().output, "x\n");
}

/// The refusal is logged at `warn` (review M2), with the command and the agent.
#[test]
fn armed_a_refusal_is_logged() {
    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);
    impl Write for Captured {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let m = Markers::new();
    let t = m.terminals();
    let log = Captured::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .finish();
    // Global, not scoped: with one dispatcher, tracing caches a callsite's interest from the
    // thread that reaches it first, and another test's thread has no scoped subscriber.
    tracing::subscriber::set_global_default(subscriber).expect("the only subscriber");
    let refused = t.create(
        &CreateTerminalRequest::new("s", "claude --version"),
        &m.root(),
    );
    assert!(refused.is_err());
    let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    let line = text
        .lines()
        .find(|l| l.contains("the test fuse refused the terminal command `claude --version`"))
        .unwrap_or_else(|| panic!("no refusal logged: {text:?}"));
    assert!(
        line.contains("WARN")
            && line.contains("`claude --version`")
            && line.contains("agent CLI `claude`"),
        "{line:?}"
    );
}

#[test]
fn armed_a_harmless_command_still_runs() {
    let m = Markers::new();
    let t = m.terminals();
    let id = t
        .create(
            &CreateTerminalRequest::new("s", "echo claude && echo ok"),
            &m.root(),
        )
        .expect("a command that only mentions an agent runs");
    assert_eq!(t.wait(&id).unwrap().exit_code, Some(0));
    assert_eq!(t.output(&id).unwrap().output, "claude\nok\n");
}

#[test]
fn armed_a_fake_agents_terminal_request_for_an_agent_is_answered_with_the_refusal() {
    let m = Markers::new();
    let script = serde_json::from_value(json!({"turns": [{"steps": [
        {"do": "terminal", "id": "run", "command": "sh -c 'x; claude'", "echo": true}
    ]}]}))
    .unwrap();
    let (r, w) = nv_fake_agent::in_process(script);
    let (peer, rx) = Peer::from_streams(r, w);
    let client = AcpClient::new(peer);
    let terminals = m.terminals();
    let next = || loop {
        if let Some(ev) = classify(rx.recv_blocking().unwrap()) {
            return ev;
        }
    };
    client.initialize();
    let ClientEvent::Response { result, .. } = next() else {
        panic!()
    };
    decode::<InitializeResponse>(result.unwrap()).unwrap();
    client.new_session(&m.root());
    let ClientEvent::Response { result, .. } = next() else {
        panic!()
    };
    let session = decode::<NewSessionResponse>(result.unwrap())
        .unwrap()
        .session_id;
    let prompt = client.prompt(&session, vec![text_block("run it")]);
    let mut text = String::new();
    loop {
        match next() {
            ClientEvent::Request(req) => {
                if let Some(other) = terminals.handle(req, &m.root()) {
                    panic!("{other:?}");
                }
            }
            ClientEvent::Update(n) => {
                if let SessionUpdate::AgentMessageChunk(c) = n.update
                    && let ContentBlock::Text(t) = c.content
                {
                    text.push_str(&t.text);
                }
            }
            ClientEvent::Response { id, .. } if id == prompt => break,
            other => panic!("{other:?}"),
        }
    }
    assert!(
        text.contains("terminal failed") && text.contains("the test fuse refused"),
        "{text:?}"
    );
    m.settle(&terminals);
    assert_eq!(m.ran(), Vec::<String>::new());
}

/// Review m1: `settle` polls for a grace window after the same-shape control stamps, so a
/// slower child started just before `settle` (e.g. a 3-exec `sh -c` under load) is still
/// caught by `ran()`.
#[test]
fn settle_catches_a_slower_child_within_its_grace_window() {
    let m = Markers::new();
    let t = m.terminals();
    let settled = m.root().join("settled");
    let stamp = m.root().join("ran-delayed");
    // Simulate a refused child that finishes slightly after the control marker stamps.
    let mut child = KillOnDrop(
        std::process::Command::new("/bin/sh")
            .args([
                "-c",
                &format!(
                    "i=0; while [ ! -f '{}' ] && [ $i -lt 4000 ]; do sleep 0.005; i=$((i+1)); \
                     done; sleep 0.04; echo ran > '{}'",
                    settled.display(),
                    stamp.display()
                ),
            ])
            .spawn()
            .unwrap(),
    );
    m.settle(&t);
    let ran = m.ran();
    let _ = child.0.wait();
    assert_eq!(ran, ["ran-delayed"]);
}

/// A child a test starts, killed by its own pid and reaped when the test ends, even by a
/// panic (review m7).
struct KillOnDrop(std::process::Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_child_left_by_a_panicking_test_is_killed_and_reaped() {
    let mut pid = None;
    let started = Instant::now();
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let child = KillOnDrop(
            std::process::Command::new("/bin/sh")
                .args(["-c", "sleep 30"])
                .spawn()
                .unwrap(),
        );
        pid = Some(child.0.id());
        panic!("the test fails while its child runs");
    }));
    assert!(unwound.is_err());
    // Killed, not waited for: its `sleep 30` did not run out.
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the drop waited {:?} for the child",
        started.elapsed()
    );
    let pid = pid.unwrap().to_string();
    // `kill -0` succeeds for a live or unreaped child.
    let alive = std::process::Command::new("/bin/kill")
        .args(["-0", &pid])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success();
    assert!(!alive, "the child {pid} outlived the test");
}

/// Not armed (`NV_TEST_NO_REAL_AGENTS=0`), a terminal command runs as before, even one named
/// like an agent: run in a child test process with the fuse off, against the markers by
/// absolute path only (an unfused bare name could reach a real CLI).
#[test]
fn not_armed_the_same_commands_run_unchanged() {
    if armed() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "not_armed_the_same_commands_run_unchanged",
                "--exact",
                "--test-threads=1",
            ])
            .env(FUSE_VAR, "0")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        return;
    }
    let m = Markers::new();
    let t = m.terminals();
    let claude = m.root().join("bin/claude");
    let local_codex = m.root().join("usr/local/bin/codex");
    for req in [
        CreateTerminalRequest::new("s", format!("'{}' --version", claude.display())),
        CreateTerminalRequest::new("s", format!("sh -c 'x; {}'", claude.display())),
        CreateTerminalRequest::new("s", local_codex.to_string_lossy().into_owned())
            .args(vec!["--version".into()]),
    ] {
        let id = t.create(&req, &m.root()).expect("not armed, it runs");
        t.wait(&id).unwrap();
    }
    assert_eq!(m.ran(), ["ran-bin-claude", "ran-usr-local-bin-codex"]);
}
