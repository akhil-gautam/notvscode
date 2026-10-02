//! X2-I2: the Claude Code and Codex CLIs the bridges start get the login shell's environment
//! (`ANTHROPIC_API_KEY`, a proxy, `AWS_PROFILE` from the user's rc files), as in a terminal
//! tab. The capture is the process's one, so this test binary has it to itself.
#![cfg(unix)]
use nv_adapters::{Launch, ProcessLaunch};
use std::{
    collections::BTreeMap, fs, io::Read, os::unix::fs::PermissionsExt, path::Path,
    process::Command, time::Duration,
};

fn script(dir: &Path, name: &str, body: &str) -> std::path::PathBuf {
    let p = dir.join(name);
    fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    p
}

#[test]
fn a_bridged_cli_starts_with_the_login_environment_and_not_its_probe_markers() {
    let dir = tempfile::tempdir().unwrap();
    let mark = nv_shell_env::MARK;
    let shell = script(
        dir.path(),
        "shell",
        &format!(
            "[ -n \"$NV_WARM\" ] && exit 0\n\
             printf '%s' {mark}; printf 'NV_LOGIN_ONLY=from-login\\0'; /usr/bin/env -0; printf '%s' {mark}"
        ),
    );
    let cli = script(
        dir.path(),
        "cli",
        "echo \"login=$NV_LOGIN_ONLY spec=$NV_SPEC_VAR markers=[$VSCODE_RESOLVING_ENVIRONMENT$NV_RESOLVING_ENVIRONMENT] path=$PATH\"",
    );
    // macOS scans a new executable on its first run.
    for f in [&shell, &cli] {
        let _ = Command::new(f).env("NV_WARM", "1").output();
    }
    let env = nv_shell_env::resolve(&shell, Duration::from_secs(30)).expect("resolved");
    nv_shell_env::global().finish(Ok(env));

    let launch = ProcessLaunch {
        binary: cli,
        args: Vec::new(),
        env: BTreeMap::from([("NV_SPEC_VAR".to_string(), "set".to_string())]),
        path_var: "/agent/path:/usr/bin:/bin".to_string(),
    };
    let mut transport = launch.launch(&[], dir.path()).expect("started");
    let mut out = String::new();
    transport.reader.read_to_string(&mut out).unwrap();
    assert_eq!(
        out.trim_end(),
        "login=from-login spec=set markers=[] path=/agent/path:/usr/bin:/bin"
    );
}
