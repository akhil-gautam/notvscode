use nv_agents::{Protocol, Registry, SearchPath, builtin_agents, install_page, parse_version};
use std::{ffi::OsStr, path::PathBuf, time::Duration};

#[test]
fn builtins_cover_the_popular_agents() {
    let agents = builtin_agents();
    let ids: Vec<_> = agents.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids[..4], ["claude", "codex", "gemini", "opencode"]);
    for id in ["copilot", "cursor", "antigravity", "kimi", "goose", "qwen"] {
        assert!(ids.contains(&id), "{id}");
    }
    let mut unique: Vec<_> = agents.iter().map(|a| (&a.id, &a.command)).collect();
    unique.sort();
    unique.dedup_by(|a, b| a.0 == b.0 || a.1 == b.1);
    assert_eq!(unique.len(), agents.len(), "an id or a program twice");
    for a in &agents {
        // The agent itself runs, not a package runner that stays beside it.
        assert!(
            !["npx", "uvx", "node"].contains(&a.command.as_str()),
            "{}",
            a.id
        );
        assert!(
            install_page(&a.id).is_some_and(|p| p.starts_with("https://")),
            "{}",
            a.id
        );
    }
    let r = Registry::default();
    assert_eq!(
        r.get("gemini").map(|a| a.args.clone()),
        Some(vec!["--acp".into()])
    );
    assert_eq!(r.get("opencode").map(|a| a.protocol), Some(Protocol::Acp));
    assert_eq!(
        r.get("claude").map(|a| a.protocol),
        Some(Protocol::ClaudeStreamJson)
    );
    assert_eq!(
        r.get("codex").map(|a| a.args.clone()),
        Some(vec!["app-server".into()])
    );
}

#[test]
fn agents_json_overrides_adds_and_disables() {
    let mut r = Registry::default();
    let mut warnings = Vec::new();
    r.apply_config(
        r#"{
            // point gemini at a wrapper
            "gemini": { "command": "/opt/gemini-wrapper", "env": { "GEMINI_MODEL": "flash" } },
            "codex": { "disabled": true },
            "mine": { "name": "Mine", "command": "mine", "args": ["acp"] },
            "broken": { "name": "No command" },
            "typo": { "comand": "x" },
        }"#,
        &mut warnings,
    );
    let gemini = r.get("gemini").expect("gemini");
    assert_eq!(gemini.command, "/opt/gemini-wrapper");
    assert_eq!(gemini.args, ["--acp"], "unset fields keep the built-in's");
    assert_eq!(
        gemini.env.get("GEMINI_MODEL").map(String::as_str),
        Some("flash")
    );
    assert!(r.get("codex").is_none());
    let mine = r.get("mine").expect("mine");
    assert_eq!(
        (mine.name.as_str(), mine.protocol, mine.builtin),
        ("Mine", Protocol::Acp, false)
    );
    assert!(r.get("broken").is_none() && r.get("typo").is_none());
    assert_eq!(warnings.len(), 2, "{warnings:?}");
}

#[test]
fn bad_config_files_keep_the_builtins() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("agents.json");
    let (r, warnings) = Registry::load(Some(&path));
    assert_eq!(
        (r, warnings.len()),
        (Registry::default(), 0),
        "missing file"
    );
    std::fs::write(&path, "[1, 2]").expect("write");
    let (r, warnings) = Registry::load(Some(&path));
    assert_eq!(r, Registry::default());
    assert_eq!(warnings.len(), 1);
    std::fs::write(&path, "{ nope").expect("write");
    assert_eq!(Registry::load(Some(&path)).1.len(), 1);
}

#[test]
fn versions_parse_from_each_cli() {
    for (out, v) in [
        ("2.1.285 (Claude Code)\n", "2.1.285"),
        ("codex-cli 0.153.4\n", "0.153.4"),
        ("0.46.0\n", "0.46.0"),
        ("opencode v1.18.33\n", "1.18.33"),
        ("tool version 3.0.0-beta.2,\n", "3.0.0-beta.2"),
    ] {
        assert_eq!(parse_version(out).as_deref(), Some(v), "{out:?}");
    }
    assert_eq!(parse_version("no digits here"), None);
}

#[test]
fn search_path_dedups_in_order() {
    let a = OsStr::new("/a:/b:/a");
    let b = OsStr::new("/c:/b");
    let s = SearchPath::new([a, b], [PathBuf::from("/d"), PathBuf::from("/a")]);
    let dirs: Vec<_> = s
        .dirs
        .iter()
        .map(|d| d.to_string_lossy().into_owned())
        .collect();
    assert_eq!(dirs, ["/a", "/b", "/c", "/d"]);
    assert_eq!(s.to_var(), "/a:/b:/c:/d");
}

#[cfg(unix)]
mod unix {
    use super::*;
    use nv_agents::{login_shell_path, output_with_timeout};
    use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command, time::Instant};

    /// How long a command that should succeed may take: only a hang reaches it, so it is
    /// generous (a loaded machine, or macOS scanning a new executable, can take seconds).
    const PATIENT: Duration = Duration::from_secs(60);

    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let p = dir.join(name);
        fs::write(&p, format!("#!/bin/sh\n{body}\n")).expect("write");
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).expect("chmod");
        p
    }

    /// Run a freshly written script once, untimed, so macOS's first-run scan is not charged to
    /// a timed run. `NV_WARM` lets a script that would hang return at once.
    fn warm(script: &Path) {
        let _ = Command::new(script)
            .env("NV_WARM", "1")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }

    /// Whether process `pid` exists (a zombie counts).
    fn alive(pid: u32) -> bool {
        Command::new("/bin/ps")
            .args(["-o", "pid=", "-p", &pid.to_string()])
            .output()
            .is_ok_and(|o| !String::from_utf8_lossy(&o.stdout).trim().is_empty())
    }

    /// XFIX-2 R-I1: detection with its probe injected runs nothing of its own: with only an
    /// empty directory searched no binary is found and no probe is made, so a test can search
    /// where it likes without ever running an installed CLI.
    #[test]
    fn detection_with_nothing_to_find_probes_nothing() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let dir = tempfile::tempdir().expect("tempdir");
        let search = SearchPath::new([dir.path().as_os_str()], []);
        let probed = std::sync::Arc::new(AtomicUsize::new(0));
        let seen = probed.clone();
        let found = Registry::default().detect_with(&search, move |_| {
            seen.fetch_add(1, Ordering::SeqCst);
            Some("9.9.9".to_string())
        });
        assert_eq!(found.len(), builtin_agents().len());
        assert!(
            found
                .iter()
                .all(|d| d.binary.is_none() && d.version.is_none())
        );
        assert_eq!(probed.load(Ordering::SeqCst), 0, "no process was started");
        // And what is found is the only thing probed.
        let bin = script(dir.path(), "claude", "echo 1.0.0");
        let probed_paths = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = probed_paths.clone();
        let found = Registry::default().detect_with(&search, move |binary| {
            seen.lock().expect("lock").push(binary.to_path_buf());
            Some("2.0.0".to_string())
        });
        assert_eq!(*probed_paths.lock().expect("lock"), vec![bin.clone()]);
        let claude = found
            .iter()
            .find(|d| d.spec.id == "claude")
            .expect("claude");
        assert_eq!(claude.binary.as_deref(), Some(bin.as_path()));
        assert_eq!(claude.version.as_deref(), Some("2.0.0"));
    }

    #[test]
    fn resolve_finds_executables_only() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bin = dir.path().join("bin");
        fs::create_dir(&bin).expect("mkdir");
        let agent = script(&bin, "opencode", "echo 1.18.33");
        fs::write(bin.join("gemini"), "not executable").expect("write");
        let s = SearchPath::new([bin.as_os_str()], []);
        assert_eq!(s.resolve("opencode"), Some(agent.clone()));
        assert_eq!(s.resolve("gemini"), None);
        assert_eq!(s.resolve("missing"), None);
        assert_eq!(s.resolve(""), None);
        assert_eq!(s.resolve(&agent.to_string_lossy()), Some(agent));
    }

    #[test]
    fn detect_reports_binaries_and_versions() {
        let dir = tempfile::tempdir().expect("tempdir");
        script(dir.path(), "opencode", "echo 'opencode v1.18.33'");
        // Needs `PATH` to reach `helper`, as an npm agent needs it to reach node.
        script(dir.path(), "helper", "echo 0.46.0");
        script(dir.path(), "gemini", "helper");
        // Hang on `--version` only, so the warm-up below returns.
        script(
            dir.path(),
            "claude",
            "[ \"$1\" = --version ] && sleep 120; true",
        );
        script(
            dir.path(),
            "codex",
            "[ \"$1\" = --version ] && sleep 120; true",
        );
        // macOS scans a freshly written executable on its first run, which can take seconds
        // on a busy machine; run each once so the timed probes measure only themselves.
        let warm: Vec<_> = ["opencode", "helper", "gemini", "claude", "codex"]
            .iter()
            .filter_map(|name| {
                Command::new(dir.path().join(name))
                    .env("PATH", dir.path())
                    .stdout(std::process::Stdio::null())
                    .spawn()
                    .ok()
            })
            .collect();
        for mut child in warm {
            let _ = child.wait();
        }
        let s = SearchPath::new(
            [dir.path().as_os_str()],
            [PathBuf::from("/bin"), PathBuf::from("/usr/bin")],
        );
        // Long enough for the quick probes on a loaded machine; the hung ones take all of it.
        let timeout = Duration::from_secs(10);
        let started = Instant::now();
        let found = Registry::default().detect(&s, timeout);
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "hung probes are cut off"
        );
        let get = |id: &str| found.iter().find(|d| d.spec.id == id).expect(id);
        assert_eq!(get("opencode").version.as_deref(), Some("1.18.33"));
        assert_eq!(get("gemini").version.as_deref(), Some("0.46.0"));
        assert!(
            get("claude").installed(),
            "a hung --version still counts as installed"
        );
        assert_eq!(get("claude").version, None);
        assert_eq!(get("codex").version, None);
    }

    #[test]
    fn agent_commands_carry_args_env_and_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bin = script(dir.path(), "agent", "echo \"$1 $NV_TEST_VAR $PATH\"; pwd");
        let mut r = Registry::default();
        let mut w = Vec::new();
        r.apply_config(
            r#"{"custom": {"command": "agent", "args": ["acp"], "env": {"NV_TEST_VAR": "set"}}}"#,
            &mut w,
        );
        let spec = r.get("custom").expect("custom");
        let cwd = dir.path().canonicalize().expect("canonical");
        warm(&bin);
        let out =
            output_with_timeout(spec.command(&bin, &cwd, "/usr/bin:/bin"), PATIENT).expect("ran");
        let text = String::from_utf8_lossy(&out.stdout);
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("acp set /usr/bin:/bin"));
        assert_eq!(lines.next().map(PathBuf::from), Some(cwd));
    }

    #[test]
    fn a_login_shell_path_ignores_rc_noise() {
        let dir = tempfile::tempdir().expect("tempdir");
        // A "shell" that prints banner noise, then runs the command it is given.
        let shell = script(
            dir.path(),
            "noisy-shell",
            "echo 'Welcome!'; PATH=/custom/bin:/usr/bin; export PATH; shift 3; eval \"$1\"; echo bye",
        );
        warm(&shell);
        assert_eq!(
            login_shell_path(&shell, PATIENT).as_deref(),
            Some("/custom/bin:/usr/bin")
        );
        let hung = script(dir.path(), "hung-shell", "[ -n \"$NV_WARM\" ] || sleep 120");
        warm(&hung);
        let started = Instant::now();
        assert_eq!(login_shell_path(&hung, Duration::from_secs(2)), None);
        assert!(started.elapsed() < Duration::from_secs(30));
    }

    /// Whether any process of the group led by `leader` is alive.
    fn group_alive(leader: u32) -> bool {
        Command::new("kill")
            .args(["-0", "--", &format!("-{leader}")])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    /// The agent CLI search follows the login shell's `PATH` with the shared capture's
    /// deadline: a shell that hangs, or that exits with a job holding its output, ends the
    /// search at the deadline, which falls back to this process's `PATH`, and nothing of
    /// the shell's process group is left.
    #[test]
    fn a_login_shell_that_never_answers_ends_the_search_by_its_deadline() {
        let process_path = std::env::var_os("PATH").expect("PATH");
        let first = std::env::split_paths(&process_path)
            .next()
            .expect("a PATH entry");
        for (name, body) in [
            ("hangs", "sleep 100 &\nsleep 100"),
            ("holds-stdout", "sleep 100 &\nexit 0"),
        ] {
            let dir = tempfile::tempdir().expect("tempdir");
            let pid = dir.path().join("pid");
            let shell = script(
                dir.path(),
                name,
                &format!("echo $$ > '{}'\n{body}", pid.display()),
            );
            let started = Instant::now();
            let search = SearchPath::detect_from(&shell, Duration::from_secs(3));
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "{name}: {:?}",
                started.elapsed()
            );
            assert!(search.dirs.contains(&first), "{name}: {:?}", search.dirs);
            assert!(
                !search.dirs.iter().any(|d| d.starts_with("/custom")),
                "{name}"
            );
            let leader: u32 = fs::read_to_string(&pid)
                .expect("the shell ran")
                .trim()
                .parse()
                .expect("pid");
            let until = Instant::now() + Duration::from_secs(10);
            while group_alive(leader) {
                assert!(Instant::now() < until, "{name}: the group is alive");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    #[test]
    fn a_timed_out_command_is_killed_with_what_it_started() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("pid");
        let mut cmd = Command::new("/bin/sh");
        // Not `exec`: the shell waits on a child that holds the pipes, as a wrapper does.
        cmd.arg("-c").arg(format!(
            "sleep 120 & echo $! > '{}'; sleep 120; true",
            file.display()
        ));
        let started = Instant::now();
        // Long enough for the shell to start the background sleep even on a loaded machine.
        assert!(output_with_timeout(cmd, Duration::from_secs(5)).is_none());
        assert!(started.elapsed() < Duration::from_secs(40));
        let background: u32 = fs::read_to_string(&file)
            .expect("started")
            .trim()
            .parse()
            .expect("pid");
        let deadline = Instant::now() + Duration::from_secs(5);
        while alive(background) {
            assert!(
                Instant::now() < deadline,
                "the background sleep was left running"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        let mut cmd = Command::new("/bin/sh");
        cmd.arg("-c").arg("echo out; echo err >&2; exit 4");
        let out = output_with_timeout(cmd, PATIENT).expect("ran");
        assert_eq!(
            (out.status.code(), &out.stdout[..], &out.stderr[..]),
            (Some(4), &b"out\n"[..], &b"err\n"[..])
        );
    }
}
