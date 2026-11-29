//! X2-I2: the commands an agent runs through `terminal/create` start from the login shell's
//! environment, as a terminal tab does (`JAVA_HOME` for `mvn`, a proxy). The capture is the
//! process's one, so this test binary has it to itself. Unfused (the app) that is read from the
//! environment the terminals build; armed (here) the test fuse runs a command in its own fixed
//! environment instead, so none of the login shell's reaches it.
#![cfg(unix)]
use nv_acp::{
    Terminals,
    schema::v1::{CreateTerminalRequest, EnvVariable},
};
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
             printf '%s' {mark}; printf 'NV_LOGIN_ONLY=from-login\\0GREETING=from-login\\0'; \
             /usr/bin/env -0; printf '%s' {mark}\n"
        ),
    )
    .unwrap();
    fs::set_permissions(&shell, fs::Permissions::from_mode(0o755)).unwrap();
    // macOS scans a new executable on its first run.
    let _ = Command::new(&shell).env("NV_WARM", "1").output();
    let env = nv_shell_env::resolve(&shell, Duration::from_secs(30)).expect("resolved");
    nv_shell_env::global().finish(Ok(env));

    let terminals = Terminals::with_path("/agent/path:/usr/bin:/bin");
    // Unfused: the login shell's variables, then the terminals' `PATH`, then the request's
    // (a later one wins); the probe's own markers are not passed on.
    let vars = terminals.environment(
        &CreateTerminalRequest::new("s", "pwd")
            .env(vec![EnvVariable::new("GREETING", "from-agent")]),
    );
    let last = |name: &str| {
        vars.iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    };
    assert_eq!(last("NV_LOGIN_ONLY"), Some("from-login"));
    assert_eq!(last("PATH"), Some("/agent/path:/usr/bin:/bin"));
    assert_eq!(last("GREETING"), Some("from-agent"));
    assert_eq!(last("VSCODE_RESOLVING_ENVIRONMENT"), None);
    assert_eq!(last("NV_RESOLVING_ENVIRONMENT"), None);

    // Armed: the login shell's `GREETING` does not reach the command; the request's does.
    for (req, shown) in [
        (CreateTerminalRequest::new("s", "echo $GREETING"), "\n"),
        (
            CreateTerminalRequest::new("s", "echo $GREETING")
                .env(vec![EnvVariable::new("GREETING", "from-agent")]),
            "from-agent\n",
        ),
    ] {
        let id = terminals.create(&req, Path::new("/tmp")).expect("spawned");
        terminals.wait(&id).unwrap();
        assert_eq!(terminals.output(&id).unwrap().output, shown);
    }
}
