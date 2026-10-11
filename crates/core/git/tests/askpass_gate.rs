//! `git.useIntegratedAskPass` and `git.useEditorAsCommitInput` (bundle: `getEnv` of the askpass
//! and the editor, offsets 724683 and 732502): each half of the environment applies only
//! while its setting is on; off, the user's own askpass or editor (the login shell's) stays.
//! `askpass::set`, the gate and the login environment are process-wide: this binary has one
//! test.
#![cfg(unix)]
mod support;

use std::{ffi::OsStr, fs, os::unix::fs::PermissionsExt, path::Path, time::Duration};

use nv_git::askpass::{Askpass, set_enabled};

fn script(dir: &Path, name: &str, body: &str) -> std::path::PathBuf {
    let p = dir.join(name);
    fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    p
}

const PROBE: &str = r#"alias.v=!printf '%s
' "$GIT_ASKPASS" "$SSH_ASKPASS" "$SSH_ASKPASS_REQUIRE" "$GIT_EDITOR""#;

fn probe(dir: &Path) -> Vec<String> {
    let out = nv_git::output(
        Some(dir),
        &[OsStr::new("-c"), OsStr::new(PROBE), OsStr::new("v")],
        &[],
        None,
        Duration::from_secs(60),
    )
    .expect("ran");
    assert!(out.status.success());
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
fn each_half_applies_only_while_its_setting_is_on() {
    support::isolate();
    let dir = tempfile::tempdir().unwrap();
    let mark = nv_shell_env::MARK;
    let shell = script(
        dir.path(),
        "shell",
        &format!(
            "printf '%s' {mark}; printf 'PATH=/usr/bin:/bin\\0GIT_ASKPASS=/usr/bin/mine\\0SSH_ASKPASS=/usr/bin/my-ssh\\0GIT_EDITOR=vim\\0'; printf '%s' {mark}"
        ),
    );
    let env = nv_shell_env::resolve(&shell, Duration::from_secs(30)).expect("resolved");
    nv_shell_env::global().finish(Ok(env));
    let askpass = Askpass::install(&dir.path().join("data")).unwrap();
    nv_git::askpass::set(askpass.clone());
    let d = askpass.dir().display().to_string();

    // Both on (the defaults): the empty askpass and editor.
    set_enabled(true, true);
    assert_eq!(
        probe(dir.path()),
        [
            format!("{d}/askpass-empty.sh"),
            format!("{d}/ssh-askpass-empty.sh"),
            "force".to_string(),
            format!("\"{d}/git-editor-empty.sh\""),
        ]
    );
    // No integrated askpass: the user's own askpass programs are left alone.
    set_enabled(false, true);
    assert_eq!(
        probe(dir.path()),
        [
            "/usr/bin/mine".to_string(),
            "/usr/bin/my-ssh".to_string(),
            String::new(),
            format!("\"{d}/git-editor-empty.sh\""),
        ]
    );
    // No editor as commit input: the user's own editor.
    set_enabled(true, false);
    assert_eq!(
        probe(dir.path()),
        [
            format!("{d}/askpass-empty.sh"),
            format!("{d}/ssh-askpass-empty.sh"),
            "force".to_string(),
            "vim".to_string(),
        ]
    );
}
