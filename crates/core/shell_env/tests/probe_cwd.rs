//! The probe shell does not run in the process's directory: started as `notvscode .` from
//! inside an untrusted repository, the user's rc files would otherwise read that
//! repository's files (tool version files, direnv-like hooks) before any trust decision.
#![cfg(unix)]
use std::{fs, os::unix::fs::PermissionsExt, time::Duration};

#[test]
fn the_login_shell_probe_runs_in_the_neutral_directory() {
    let dir = tempfile::tempdir().unwrap();
    let mark = nv_shell_env::MARK;
    let shell = dir.path().join("shell");
    fs::write(
        &shell,
        format!(
            "#!/bin/sh\n[ -n \"$NV_WARM\" ] && exit 0\n\
             printf '%s' {mark}; printf 'NV_CWD=%s\\0' \"$(pwd -P)\"; printf '%s' {mark}\n"
        ),
    )
    .unwrap();
    fs::set_permissions(&shell, fs::Permissions::from_mode(0o755)).unwrap();
    // macOS scans a new executable on its first run.
    let _ = std::process::Command::new(&shell)
        .env("NV_WARM", "1")
        .status();
    let env = nv_shell_env::resolve(&shell, Duration::from_secs(30)).expect("resolved");
    let neutral = nv_shell_env::neutral_dir().canonicalize().unwrap();
    assert_eq!(env.get("NV_CWD").map(String::as_str), neutral.to_str());
    // And that is not where the test (the process) runs.
    assert_ne!(
        neutral,
        std::env::current_dir().unwrap().canonicalize().unwrap()
    );
}
