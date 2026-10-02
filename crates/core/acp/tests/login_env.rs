//! X2-I2: the commands an agent runs through `terminal/create` start from the login shell's
//! environment, as a terminal tab does (`JAVA_HOME` for `mvn`, a proxy). The capture is the
//! process's one, so this test binary has it to itself.
#![cfg(unix)]
use nv_acp::{Terminals, schema::v1::CreateTerminalRequest};
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command, time::Duration};

#[test]
fn an_agents_terminal_command_runs_in_the_login_environment() {
    let dir = tempfile::tempdir().unwrap();
    let mark = nv_shell_env::MARK;
    let shell = dir.path().join("shell");
    fs::write(
        &shell,
        format!(
            "#!/bin/sh\n[ -n \"$NV_WARM\" ] && exit 0\n\
             printf '%s' {mark}; printf 'NV_LOGIN_ONLY=from-login\\0'; /usr/bin/env -0; printf '%s' {mark}\n"
        ),
    )
    .unwrap();
    fs::set_permissions(&shell, fs::Permissions::from_mode(0o755)).unwrap();
    // macOS scans a new executable on its first run.
    let _ = Command::new(&shell).env("NV_WARM", "1").output();
    let env = nv_shell_env::resolve(&shell, Duration::from_secs(30)).expect("resolved");
    nv_shell_env::global().finish(Ok(env));

    let terminals = Terminals::with_path("/agent/path:/usr/bin:/bin");
    let id = terminals
        .create(
            &CreateTerminalRequest::new(
                "s",
                "echo \"login=$NV_LOGIN_ONLY markers=[$VSCODE_RESOLVING_ENVIRONMENT$NV_RESOLVING_ENVIRONMENT] path=$PATH\"",
            ),
            Path::new("/tmp"),
        )
        .expect("spawned");
    terminals.wait(&id).unwrap();
    assert_eq!(
        terminals.output(&id).unwrap().output,
        "login=from-login markers=[] path=/agent/path:/usr/bin:/bin\n"
    );
}
