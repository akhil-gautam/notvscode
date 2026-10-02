//! X2-I2: an agent CLI starts from the login shell's environment, as the terminals do. The
//! capture is the process's one, so this test binary has it to itself.
#![cfg(unix)]
use nv_agents::Registry;
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command, time::Duration};

fn script(dir: &Path, name: &str, body: &str) -> std::path::PathBuf {
    let p = dir.join(name);
    fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    p
}

/// Make the app's capture what a login shell with `export NV_LOGIN_ONLY=...` would leave.
fn capture_login_shell(dir: &Path) {
    let mark = nv_shell_env::MARK;
    let shell = script(
        dir,
        "shell",
        &format!(
            "[ -n \"$NV_WARM\" ] && exit 0\n\
             printf '%s' {mark}; printf 'NV_LOGIN_ONLY=from-login\\0'; /usr/bin/env -0; printf '%s' {mark}"
        ),
    );
    // Run once first: macOS scans a new executable on its first run.
    let _ = Command::new(&shell).env("NV_WARM", "1").status();
    let env = nv_shell_env::resolve(&shell, Duration::from_secs(30)).expect("resolved");
    nv_shell_env::global().finish(Ok(env));
}

#[test]
fn an_agent_starts_with_the_login_environment_and_not_its_probe_markers() {
    let dir = tempfile::tempdir().unwrap();
    capture_login_shell(dir.path());
    let agent = script(
        dir.path(),
        "agent",
        "echo \"login=$NV_LOGIN_ONLY spec=$NV_SPEC_VAR\"; \
         echo \"markers=[$VSCODE_RESOLVING_ENVIRONMENT$NV_RESOLVING_ENVIRONMENT]\"; echo \"path=$PATH\"",
    );
    let mut registry = Registry::default();
    let mut warnings = Vec::new();
    registry.apply_config(
        r#"{"custom": {"command": "agent", "env": {"NV_SPEC_VAR": "set"}}}"#,
        &mut warnings,
    );
    let spec = registry.get("custom").unwrap();
    let out = nv_agents::output_with_timeout(
        spec.command(&agent, dir.path(), "/agent/path:/usr/bin:/bin"),
        Duration::from_secs(60),
    )
    .expect("ran");
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        text.lines().collect::<Vec<_>>(),
        [
            "login=from-login spec=set",
            "markers=[]",
            "path=/agent/path:/usr/bin:/bin"
        ],
        "the agent's PATH and the spec's variables win over the login shell's"
    );
}

#[test]
fn the_version_probe_runs_in_the_neutral_directory() {
    let dir = tempfile::tempdir().unwrap();
    let binary = script(
        dir.path(),
        "agent",
        "pwd -P > \"$(dirname \"$0\")/cwd\"; echo 1.2.3",
    );
    let version = nv_agents::probe_version(&binary, "/usr/bin:/bin", Duration::from_secs(30));
    assert_eq!(version.as_deref(), Some("1.2.3"));
    let cwd = fs::read_to_string(dir.path().join("cwd")).unwrap();
    let neutral = nv_shell_env::neutral_dir().canonicalize().unwrap();
    assert_eq!(cwd.trim(), neutral.to_str().unwrap());
}
