//! A launch that Workspace Trust did not allow never reaches the pseudoterminal.
use nv_terminal::{Launch, SpawnError, Terminal, TerminalOptions, TerminalSize};
use std::time::Duration;

fn size() -> TerminalSize {
    TerminalSize {
        cols: 80,
        rows: 24,
        cell_width: 7.0,
        cell_height: 14.0,
    }
}

#[test]
fn an_unallowed_launch_is_refused_before_a_process_exists() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("ran");
    let launch = Launch {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), format!("touch '{}'", marker.display())],
        cwd: Some(dir.path().to_path_buf()),
        ..Launch::default()
    }
    .allowed(false);
    let err = Terminal::spawn(&launch, size(), TerminalOptions::default()).unwrap_err();
    assert!(matches!(err, SpawnError::Untrusted), "{err:?}");
    assert_eq!(
        err.to_string(),
        "Cannot launch a terminal process in an untrusted workspace"
    );
    std::thread::sleep(Duration::from_millis(300));
    assert!(!marker.exists(), "no process ran");
}

#[test]
fn the_refusal_comes_before_the_launch_is_checked() {
    // A missing program would otherwise be reported as such; trust is asked first.
    let launch = Launch {
        program: "/no/such/shell".into(),
        cwd: Some("/no/such/folder".into()),
        ..Launch::default()
    }
    .allowed(false);
    let err = Terminal::spawn(&launch, size(), TerminalOptions::default()).unwrap_err();
    assert!(matches!(err, SpawnError::Untrusted), "{err:?}");
}

#[test]
fn an_allowed_launch_runs() {
    let launch = Launch {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), "exit 0".into()],
        ..Launch::default()
    }
    .allowed(true);
    assert!(Terminal::spawn(&launch, size(), TerminalOptions::default()).is_ok());
    // The default for core callers is allowed: the shell sets it from the trust decision.
    assert!(Launch::default().is_allowed());
}
