//! The login shell's environment, resolved with a fake shell.
use nv_lsp::SearchPath;
use nv_lsp::ServerCommand;
use nv_lsp::shell_env::{Env, LoginEnv, command_for, resolve};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// An executable shell script standing in for `$SHELL`; the real one is run as
/// `$SHELL -ilc <script>`, and the fake ignores its arguments.
fn fake_shell(dir: &Path, body: &str) -> PathBuf {
    let path = dir.join("fake-shell");
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn get<'a>(env: &'a Env, key: &str) -> Option<&'a str> {
    env.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

const MARKER: &str = nv_lsp::shell_env::MARKER;

#[test]
fn the_environment_between_the_markers_is_the_login_environment() {
    let dir = tempfile::tempdir().unwrap();
    // A profile that prints a banner before and after, as interactive shells do.
    let shell = fake_shell(
        dir.path(),
        &format!(
            "printf 'Welcome back\\n'; printf '%s' {MARKER}; \
             printf 'PATH=/login/bin:/usr/bin\\0HOME=/home/x\\0MULTI=a\\nb\\0'; \
             printf '%s' {MARKER}; printf 'bye\\n'"
        ),
    );
    let env = resolve(&shell, Duration::from_secs(20)).expect("resolved");
    assert_eq!(get(&env, "PATH"), Some("/login/bin:/usr/bin"));
    assert_eq!(get(&env, "HOME"), Some("/home/x"));
    assert_eq!(get(&env, "MULTI"), Some("a\nb"));
    assert_eq!(env.len(), 3);
}

#[test]
fn a_shell_that_does_not_answer_in_time_falls_back() {
    let dir = tempfile::tempdir().unwrap();
    let shell = fake_shell(dir.path(), "sleep 30");
    let start = Instant::now();
    assert_eq!(resolve(&shell, Duration::from_millis(300)), None);
    assert!(
        start.elapsed() < Duration::from_secs(20),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn a_shell_without_the_markers_or_that_fails_falls_back() {
    let dir = tempfile::tempdir().unwrap();
    let silent = fake_shell(dir.path(), "echo nothing useful");
    assert_eq!(resolve(&silent, Duration::from_secs(20)), None);
    assert_eq!(
        resolve(Path::new("/nonexistent/shell"), Duration::from_secs(20)),
        None
    );
}

#[test]
fn a_child_server_runs_in_the_login_environment() {
    let command = ServerCommand {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), "printf %s \"$PATH|$NV_LOGIN_ONLY\"".into()],
    };
    let env: Env = vec![
        ("PATH".into(), "/login/bin:/usr/bin:/bin".into()),
        ("NV_LOGIN_ONLY".into(), "yes".into()),
    ];
    let out = command_for(&command, Path::new("/"), Some(&env))
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "/login/bin:/usr/bin:/bin|yes"
    );
    // Without a login environment the child inherits ours.
    let command = ServerCommand {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), "printf %s \"$PATH\"".into()],
    };
    let out = command_for(&command, Path::new("/"), None)
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        std::env::var("PATH").unwrap()
    );
}

#[test]
fn the_variables_of_the_capture_itself_are_not_passed_on() {
    let dir = tempfile::tempdir().unwrap();
    let shell = fake_shell(
        dir.path(),
        &format!("printf '%s' {MARKER}; /usr/bin/env -0; printf '%s' {MARKER}"),
    );
    let env = resolve(&shell, Duration::from_secs(20)).expect("resolved");
    for name in ["NV_RESOLVING_ENVIRONMENT", "PWD", "OLDPWD", "SHLVL", "_"] {
        assert_eq!(
            get(&env, name),
            None,
            "{name} is the shell's, not the user's"
        );
    }
    assert!(get(&env, "PATH").is_some());
}

/// A search path that follows a login shell still running answers at once (from the
/// process's own `PATH`): the app does not wait for the shell to open its window.
#[test]
fn a_search_path_does_not_wait_for_a_slow_login_shell() {
    let dir = tempfile::tempdir().unwrap();
    let shell = fake_shell(dir.path(), "sleep 3");
    let env = LoginEnv::new(shell, Duration::from_secs(10));
    env.start();
    let search = SearchPath::login(env.clone());
    let start = Instant::now();
    assert!(search.find(Path::new("sh")).is_some());
    assert!(!env.finished());
    assert!(
        start.elapsed() < Duration::from_millis(500),
        "{:?}",
        start.elapsed()
    );
}

/// The shell runs in a group of its own, so a terminal's job control cannot stop it: its
/// group is its own pid, not ours.
#[test]
fn the_shell_runs_in_its_own_process_group() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("ids");
    let shell = fake_shell(
        dir.path(),
        &format!(
            "ps -o pid=,pgid= -p $$ > {}; printf '%s' {MARKER}; printf 'PATH=/x\\0'; printf '%s' {MARKER}",
            out.display()
        ),
    );
    resolve(&shell, Duration::from_secs(20)).expect("resolved");
    let text = std::fs::read_to_string(&out).unwrap();
    let ids: Vec<u32> = text
        .split_whitespace()
        .map(|n| n.parse().unwrap())
        .collect();
    assert_eq!(ids.len(), 2, "{text}");
    assert_eq!(ids[0], ids[1], "the shell leads its own group");
}
