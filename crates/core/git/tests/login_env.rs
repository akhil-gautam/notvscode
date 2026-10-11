//! X2-I3: git runs in the login shell's environment, so a hook finds the tools the user's
//! `PATH` has (`node` for husky, Homebrew's `git-lfs` and `gpg`), not only the Dock's short
//! one. The capture is the process's one, so this test binary has it to itself.
#![cfg(unix)]
mod support;

use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command, time::Duration};

fn script(dir: &Path, name: &str, body: &str) -> std::path::PathBuf {
    let p = dir.join(name);
    fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    p
}

#[test]
fn git_runs_with_the_login_shells_path_and_environment() {
    support::isolate();
    let dir = tempfile::tempdir().unwrap();
    let tools = dir.path().join("login-bin");
    fs::create_dir(&tools).unwrap();
    // A tool only the login shell's PATH has, and the hook-style use of it from git.
    let tool = script(&tools, "node-like", "echo from-the-login-path");
    let _ = Command::new(&tool).output();
    let mark = nv_shell_env::MARK;
    let shell = script(
        dir.path(),
        "shell",
        &format!(
            "[ -n \"$NV_WARM\" ] && exit 0\n\
             printf '%s' {mark}; printf 'PATH={}:/usr/bin:/bin\\0NV_LOGIN_ONLY=from-login\\0'; printf '%s' {mark}",
            tools.display()
        ),
    );
    let _ = Command::new(&shell).env("NV_WARM", "1").output();
    let env = nv_shell_env::resolve(&shell, Duration::from_secs(30)).expect("resolved");
    nv_shell_env::global().finish(Ok(env));

    let repo = dir.path().join("repo");
    fs::create_dir(&repo).unwrap();
    // `!` aliases run through the shell with git's own environment, as hooks do.
    let out = nv_git::output(
        Some(&repo),
        &[
            "-c",
            "alias.probe=!node-like; echo $NV_LOGIN_ONLY $GIT_TERMINAL_PROMPT",
            "probe",
        ],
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
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "from-the-login-path\nfrom-login 0\n"
    );
}
