//! A process that never installs the scripts still never prompts.
#![cfg(unix)]
mod support;

use std::{ffi::OsStr, time::Duration};

#[test]
fn without_install_the_fallback_still_never_prompts() {
    support::isolate();
    let dir = tempfile::tempdir().unwrap();
    let out = nv_git::output(
        Some(dir.path()),
        &[
            OsStr::new("-c"),
            OsStr::new(
                r#"alias.v=!printf '%s\n' "$GIT_ASKPASS" "$SSH_ASKPASS" "$SSH_ASKPASS_REQUIRE" "$GIT_EDITOR""#,
            ),
            OsStr::new("v"),
        ],
        &[],
        None,
        Duration::from_secs(60),
    )
    .expect("ran");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "true\ntrue\nforce\ntrue\n"
    );
}

/// git's own prompt path: a credential request for a host with no stored credentials asks
/// the askpass program for a username and a password. In this binary nothing installs the
/// scripts, so the askpass is the fallback `true`, which answers both with nothing at once
/// (without one, `GIT_TERMINAL_PROMPT=0` would make git fail instead). The installed
/// `askpass-empty.sh` is checked the same way in `askpass_env.rs`. No network is touched:
/// `credential fill` never connects.
#[test]
fn git_asking_for_a_credential_gets_an_empty_answer_at_once() {
    support::isolate();
    let dir = tempfile::tempdir().unwrap();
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
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "protocol=https\nhost=example.invalid\nusername=\npassword=\n"
    );
}

#[test]
fn messages_are_english_whatever_the_login_shell_says() {
    support::isolate();
    // git's gettext prefers LANGUAGE over LC_ALL: `command()` sets all three.
    let cmd = nv_git::command(None);
    let env = |name: &str| {
        cmd.get_envs()
            .find(|(k, _)| *k == OsStr::new(name))
            .and_then(|(_, v)| v)
    };
    assert_eq!(env("LANGUAGE"), Some(OsStr::new("en")));
    assert_eq!(env("LC_ALL"), Some(OsStr::new("en_US.UTF-8")));
}
