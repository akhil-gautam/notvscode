//! A shell in a pseudoterminal: output reaches the grid, input reaches the process, the size
//! follows resizes and the exit code is reported. And the in-process test terminal the UI
//! tests drive.
use nv_terminal::{Launch, Played, Terminal, TerminalEvent, TerminalOptions, TerminalSize};
use std::time::{Duration, Instant};

fn size(cols: u16, rows: u16) -> TerminalSize {
    TerminalSize {
        cols,
        rows,
        cell_width: 7.0,
        cell_height: 14.0,
    }
}

fn sh(script: &str, cwd: &std::path::Path) -> Launch {
    Launch {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
        cwd: Some(cwd.to_path_buf()),
        ..Launch::default()
    }
}

/// Polls the terminal's events until `done` holds for the events seen so far and the screen,
/// or 10 s pass.
fn wait(term: &mut Terminal, done: impl Fn(&[TerminalEvent], &str) -> bool) -> Vec<TerminalEvent> {
    let start = Instant::now();
    let mut seen = Vec::new();
    loop {
        seen.extend(term.poll_events());
        if done(&seen, &term.screen_text()) {
            return seen;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "timed out; events {seen:?}, screen:\n{}",
            term.screen_text()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn exited(events: &[TerminalEvent]) -> Option<Option<i32>> {
    events.iter().find_map(|e| match e {
        TerminalEvent::Exited(code) => Some(*code),
        _ => None,
    })
}

#[test]
fn output_reaches_the_grid_and_the_exit_code_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let mut term = Terminal::spawn(
        &sh("printf 'hello\\nworld'; exit 3", dir.path()),
        size(80, 24),
        TerminalOptions::default(),
    )
    .unwrap();
    let events = wait(&mut term, |e, _| exited(e).is_some());
    assert_eq!(exited(&events), Some(Some(3)));
    let text = term.screen_text();
    assert!(text.starts_with("hello\nworld"), "{text:?}");
    assert!(term.has_exited());
}

#[test]
fn the_shell_starts_in_the_given_folder() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().canonicalize().unwrap();
    let mut term =
        Terminal::spawn(&sh("pwd", &cwd), size(200, 24), TerminalOptions::default()).unwrap();
    wait(&mut term, |e, _| exited(e).is_some());
    assert_eq!(term.screen_text().lines().next(), cwd.to_str());
}

#[test]
fn input_reaches_the_process() {
    let dir = tempfile::tempdir().unwrap();
    let mut term = Terminal::spawn(
        &sh("read line; echo \"got:$line\"", dir.path()),
        size(80, 24),
        TerminalOptions::default(),
    )
    .unwrap();
    term.write(b"abc\r".to_vec());
    wait(&mut term, |_, s| s.contains("got:abc"));
}

#[test]
fn the_process_sees_the_size_and_resizes() {
    let dir = tempfile::tempdir().unwrap();
    let mut term = Terminal::spawn(
        &sh("stty size; read x; stty size", dir.path()),
        size(80, 24),
        TerminalOptions::default(),
    )
    .unwrap();
    wait(&mut term, |_, s| s.contains("24 80"));
    term.resize(size(100, 30));
    term.write(b"\r".to_vec());
    wait(&mut term, |_, s| s.contains("30 100"));
    assert_eq!(term.size().cols, 100);
}

#[test]
fn environment_is_passed_and_alacritty_variables_are_not() {
    let dir = tempfile::tempdir().unwrap();
    let mut launch = sh(
        "echo \"t=$TERM c=$COLORTERM x=$NV_TEST_VAR a=${ALACRITTY_WINDOW_ID-unset} w=${WINDOWID-unset}\"",
        dir.path(),
    );
    launch.env.insert("NV_TEST_VAR".into(), "42".into());
    launch.env.insert("TERM".into(), "xterm-256color".into());
    launch.env.insert("COLORTERM".into(), "truecolor".into());
    let mut term = Terminal::spawn(&launch, size(120, 24), TerminalOptions::default()).unwrap();
    wait(&mut term, |e, _| exited(e).is_some());
    assert_eq!(
        term.screen_text().lines().next(),
        Some("t=xterm-256color c=truecolor x=42 a=unset w=unset")
    );
}

#[test]
fn removed_variables_are_not_inherited() {
    let dir = tempfile::tempdir().unwrap();
    let mut launch = sh("echo \"h=${HOME-unset}\"", dir.path());
    launch.env_remove.push("HOME".into());
    let mut term = Terminal::spawn(&launch, size(80, 24), TerminalOptions::default()).unwrap();
    wait(&mut term, |e, _| exited(e).is_some());
    assert_eq!(term.screen_text().lines().next(), Some("h=unset"));
}

#[test]
fn a_missing_shell_or_folder_is_an_error_not_a_panic() {
    let dir = tempfile::tempdir().unwrap();
    let launch = Launch {
        program: "/definitely/not/a/shell".into(),
        cwd: Some(dir.path().to_path_buf()),
        ..Launch::default()
    };
    let err = Terminal::spawn(&launch, size(80, 24), TerminalOptions::default()).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Path to shell executable \"/definitely/not/a/shell\" does not exist"
    );
    let launch = Launch {
        program: "definitely-not-a-shell-on-path".into(),
        cwd: Some(dir.path().to_path_buf()),
        ..Launch::default()
    };
    let err = Terminal::spawn(&launch, size(80, 24), TerminalOptions::default()).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Path to shell executable \"definitely-not-a-shell-on-path\" does not exist"
    );
    let missing = dir.path().join("gone");
    let err = Terminal::spawn(
        &sh("true", &missing),
        size(80, 24),
        TerminalOptions::default(),
    )
    .unwrap_err();
    assert_eq!(
        err.to_string(),
        format!(
            "Starting directory (cwd) \"{}\" does not exist",
            missing.display()
        )
    );
    let file = dir.path().join("file");
    std::fs::write(&file, "").unwrap();
    let err =
        Terminal::spawn(&sh("true", &file), size(80, 24), TerminalOptions::default()).unwrap_err();
    assert_eq!(
        err.to_string(),
        format!(
            "Starting directory (cwd) \"{}\" is not a directory",
            file.display()
        )
    );
}

#[test]
fn the_foreground_process_and_its_folder_are_known() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().canonicalize().unwrap();
    let launch = Launch {
        program: "cat".into(),
        cwd: Some(cwd.clone()),
        ..Launch::default()
    };
    let mut term = Terminal::spawn(&launch, size(80, 24), TerminalOptions::default()).unwrap();
    let start = Instant::now();
    while term.process_name().as_deref() != Some("cat") {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{:?}",
            term.process_name()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(term.process_cwd(), Some(cwd));
    // Ctrl+D at the start of a line ends `cat`.
    term.write(b"\x04".to_vec());
    wait(&mut term, |e, _| exited(e).is_some());
    assert_eq!(term.process_name(), None);
}

#[test]
fn the_test_terminal_parses_fed_bytes_and_records_writes() {
    let mut term = Terminal::new_test(size(20, 4), TerminalOptions::default());
    term.feed(b"\x1b]0;my title\x07one\r\ntwo");
    assert_eq!(term.screen_text(), "one\ntwo");
    let events = term.poll_events();
    assert!(
        events.contains(&TerminalEvent::Title("my title".into())),
        "{events:?}"
    );
    assert!(events.contains(&TerminalEvent::Wakeup));
    term.write(b"ls\r".to_vec());
    assert_eq!(term.take_written(), b"ls\r");
    // A device status report is answered through the terminal's own input.
    term.feed(b"\x1b[6n");
    term.poll_events();
    assert_eq!(term.take_written(), b"\x1b[2;4R");
    term.resize(size(30, 5));
    assert_eq!((term.size().cols, term.size().rows), (30, 5));
}

#[test]
fn scrollback_is_limited_by_the_option() {
    let mut term = Terminal::new_test(
        size(10, 2),
        TerminalOptions {
            scrollback: 3,
            ..TerminalOptions::default()
        },
    );
    for i in 0..10 {
        term.feed(format!("{i}\r\n").as_bytes());
    }
    assert_eq!(term.history_size(), 3);
}

#[test]
fn a_test_terminal_can_exit() {
    let size = TerminalSize {
        cols: 10,
        rows: 2,
        cell_width: 7.0,
        cell_height: 14.0,
    };
    let mut t = Terminal::new_test(size, TerminalOptions::default());
    t.simulate_exit(Some(3));
    assert_eq!(t.poll_events(), vec![TerminalEvent::Exited(Some(3))]);
    assert!(t.has_exited());
    t.write(&b"ignored"[..]);
    assert_eq!(t.take_written(), b"");
    let mut killed = Terminal::new_test(size, TerminalOptions::default());
    killed.simulate_exit(None);
    assert_eq!(killed.poll_events(), vec![TerminalEvent::Exited(None)]);
}

#[test]
fn the_shell_is_found_on_the_launchs_own_path() {
    // A PATH from the settings or the login shell finds the program, not only the app's.
    let dir = tempfile::tempdir().unwrap();
    let shell = dir.path().join("myshell");
    std::fs::write(&shell, "#!/bin/sh\necho found\n").unwrap();
    std::fs::set_permissions(&shell, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let mut launch = Launch {
        program: "myshell".into(),
        cwd: Some(dir.path().to_path_buf()),
        ..Launch::default()
    };
    launch.env.insert(
        "PATH".into(),
        format!("{}:/usr/bin:/bin", dir.path().display()),
    );
    let mut t =
        Terminal::spawn(&launch, size(40, 5), TerminalOptions::default()).expect("found on PATH");
    wait(&mut t, |_, text| text.contains("found"));
}

#[test]
fn a_relative_shell_is_found_in_the_launchs_folder() {
    // VS Code `findExecutable` joins a relative path with a folder onto the launch's cwd.
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("bin")).unwrap();
    let shell = dir.path().join("bin/run");
    std::fs::write(&shell, "#!/bin/sh\necho relative\n").unwrap();
    std::fs::set_permissions(&shell, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let launch = Launch {
        program: "bin/run".into(),
        cwd: Some(dir.path().to_path_buf()),
        ..Launch::default()
    };
    let mut t = Terminal::spawn(&launch, size(40, 5), TerminalOptions::default())
        .expect("found in the launch's folder");
    wait(&mut t, |_, text| text.contains("relative"));
}

#[test]
fn a_bad_variable_name_does_not_stop_the_shell() {
    let dir = tempfile::tempdir().unwrap();
    let mut launch = sh("echo started", dir.path());
    launch.env_remove = vec!["A=B".into(), String::new(), "C\0D".into()];
    launch.env.insert("E=F".into(), "1".into());
    launch.env.insert("G\0".into(), "1".into());
    let mut t = Terminal::spawn(&launch, size(40, 5), TerminalOptions::default()).unwrap();
    wait(&mut t, |_, text| text.contains("started"));
}

#[test]
fn only_a_missing_folder_is_reported_as_missing() {
    // VS Code reports ENOENT only; a folder it cannot read goes on to the spawn.
    let dir = tempfile::tempdir().unwrap();
    let locked = dir.path().join("locked");
    std::fs::create_dir_all(locked.join("inner")).unwrap();
    std::fs::set_permissions(&locked, std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();
    let result = Terminal::spawn(
        &sh("true", &locked.join("inner")),
        size(40, 5),
        TerminalOptions::default(),
    );
    std::fs::set_permissions(&locked, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    assert!(
        !matches!(result, Err(nv_terminal::SpawnError::CwdDoesNotExist(_))),
        "{:?}",
        result.err()
    );
}

#[test]
fn closing_a_terminal_ends_its_shell() {
    // No orphan shells: dropping the terminal hangs up the PTY (SIGHUP).
    let dir = tempfile::tempdir().unwrap();
    let mut t = Terminal::spawn(
        &sh("echo pid=$$; exec sleep 100", dir.path()),
        size(40, 5),
        TerminalOptions::default(),
    )
    .unwrap();
    wait(&mut t, |_, text| text.contains("pid="));
    let text = t.screen_text();
    let pid: i32 = text
        .split("pid=")
        .nth(1)
        .and_then(|s| s.split_whitespace().next())
        .and_then(|s| s.parse().ok())
        .expect("pid");
    drop(t);
    let start = Instant::now();
    // SAFETY: signal 0 only checks that the process exists.
    while unsafe { libc::kill(pid, 0) } == 0 {
        assert!(start.elapsed() < Duration::from_secs(5), "{pid} still runs");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_held_terminal_keeps_its_output_until_a_key() {
    let dir = tempfile::tempdir().unwrap();
    let mut launch = sh("echo built; exit 3", dir.path());
    launch.banner = "what runs\r\n".into();
    let mut term = Terminal::spawn(&launch, size(40, 6), TerminalOptions::default()).unwrap();
    assert!(term.pid().is_some());
    let seen = wait(&mut term, |e, _| exited(e).is_some());
    assert_eq!(exited(&seen), Some(Some(3)));
    term.hold("press a key");
    wait(&mut term, |_, screen| screen.contains("press a key"));
    let screen = term.screen_text();
    let at = |text: &str| screen.find(text).unwrap();
    assert!(at("what runs") < at("built") && at("built") < at("press a key"));
    term.write(b"x".to_vec());
    assert_eq!(exited(&term.poll_events()), Some(Some(3)));
    term.write(b"x".to_vec());
    assert_eq!(exited(&term.poll_events()), None, "once");
}

#[test]
fn a_played_terminal_passes_on_what_it_gets() {
    let (tx, mut rx) = futures::channel::mpsc::unbounded();
    let mut term = Terminal::new_played(size(40, 6), TerminalOptions::default(), tx);
    term.feed(b"hello");
    assert!(term.screen_text().contains("hello"));
    term.write(b"a".to_vec());
    term.resize(size(50, 6));
    assert_eq!(rx.try_recv().unwrap(), Played::Input(b"a".to_vec()));
    assert_eq!(rx.try_recv().unwrap(), Played::Size(size(50, 6)));
}
