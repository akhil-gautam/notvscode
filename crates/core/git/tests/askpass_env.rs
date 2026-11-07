//! `askpass::set` is process-wide, and so is the login environment: this binary has both to
//! itself.
#![cfg(unix)]
mod support;

use std::{ffi::OsStr, fs, os::unix::fs::PermissionsExt, path::Path, time::Duration};

use nv_git::askpass::Askpass;

fn script(dir: &Path, name: &str, body: &str) -> std::path::PathBuf {
    let p = dir.join(name);
    fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    p
}

const PROBE: &str = r#"alias.v=!printf '%s
' "$GIT_ASKPASS" "$SSH_ASKPASS" "$SSH_ASKPASS_REQUIRE" "$GIT_EDITOR" "$GIT_TERMINAL_PROMPT" "$SSH_AUTH_SOCK""#;

#[test]
fn every_git_process_gets_the_empty_askpass_whatever_the_login_shell_exports() {
    support::isolate();
    let dir = tempfile::tempdir().unwrap();
    // The login shell exports its own askpass and editor, and an agent socket.
    let mark = nv_shell_env::MARK;
    let shell = script(
        dir.path(),
        "shell",
        &format!(
            "printf '%s' {mark}; printf 'PATH=/usr/bin:/bin\\0GIT_ASKPASS=/usr/bin/evil\\0GIT_EDITOR=vim\\0SSH_AUTH_SOCK=/tmp/agent.sock\\0'; printf '%s' {mark}"
        ),
    );
    let env = nv_shell_env::resolve(&shell, Duration::from_secs(30)).expect("resolved");
    nv_shell_env::global().finish(Ok(env));

    let base = dir.path().join("data");
    let askpass = Askpass::install(&base).unwrap();
    nv_git::askpass::set(askpass.clone());
    // A second set does not replace the first.
    nv_git::askpass::set(Askpass::install(&dir.path().join("other")).unwrap());

    let out = nv_git::output(
        Some(dir.path()),
        &[OsStr::new("-c"), OsStr::new(PROBE), OsStr::new("v")],
        &[],
        None,
        Duration::from_secs(60),
    )
    .expect("ran");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let lines: Vec<&str> = text.lines().collect();
    let d = askpass.dir().display();
    assert_eq!(
        lines,
        [
            format!("{d}/askpass-empty.sh"),
            format!("{d}/ssh-askpass-empty.sh"),
            "force".to_string(),
            format!("\"{d}/git-editor-empty.sh\""),
            "0".to_string(),
            "/tmp/agent.sock".to_string(),
        ]
    );

    // FW-8 (C1 N-4): git's prompt path through the installed script: a credential request
    // for a host with no stored credentials asks `askpass-empty.sh` for a username and a
    // password, and it answers both with nothing at once. No network: `credential fill`
    // never connects.
    let started = std::time::Instant::now();
    let out = nv_git::output(
        Some(dir.path()),
        &["-c", "credential.helper=", "credential", "fill"],
        &[],
        Some(b"protocol=https\nhost=example.invalid\n\n"),
        Duration::from_secs(20),
    )
    .expect("git finished instead of waiting for input");
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "protocol=https\nhost=example.invalid\nusername=\npassword=\n"
    );
}
