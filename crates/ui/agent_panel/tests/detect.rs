//! X2-I9: agent detection looks again when the login shell's capture finishes after the
//! detection gave up waiting for it, and when the window is activated. The capture is the
//! process's one, and this test sets the process's `HOME` and `PATH`, so it has its binary
//! to itself. Only fake CLIs are run.
#![cfg(unix)]
mod support;

use gpui::TestAppContext;
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};
use support::{setup_with, steps};

fn script(path: &Path, body: &str) {
    fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn installed(h: &mut support::Harness, id: &'static str) -> Option<std::path::PathBuf> {
    h.read(|p, _| {
        p.agents()
            .and_then(|a| a.get(id))
            .and_then(|d| d.binary.clone())
    })
}

#[gpui::test]
fn detection_runs_again_after_a_slow_capture_and_when_the_window_is_activated(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (home, bin, empty) = (root.join("home"), root.join("bin"), root.join("empty"));
    for d in [&home, &bin, &empty] {
        fs::create_dir(d).unwrap();
    }
    script(&bin.join("claude"), "echo 1.2.3");
    // A login shell whose startup takes longer than the detection waits (3 s).
    let shell = root.join("shell");
    script(
        &shell,
        &format!(
            "[ -n \"$NV_WARM\" ] && exit 0\n/bin/sleep 4\n\
             printf '%s' {m}; printf 'PATH=%s\\0' '{bin}:/usr/bin:/bin'; printf '%s' {m}",
            m = nv_shell_env::MARK,
            bin = bin.display()
        ),
    );
    // Run once first: macOS scans a new executable on its first run.
    let _ = Command::new(&shell).env("NV_WARM", "1").status();
    // SAFETY: this binary's one test sets the environment before anything reads it.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("PATH", &empty);
    }
    if nv_shell_env::start(|| Some(shell.to_string_lossy().into_owned())).is_none() {
        eprintln!("skipped: stdin is a terminal, so no login shell is read");
        return;
    }

    let mut h = setup_with(cx, steps(serde_json::json!([])), None, None);
    h.panel.update(&mut h.cx, |p, cx| p.detect_agents(cx));
    // The first look gives up waiting for the shell at 3 s, without its PATH; the shell ends
    // at 4 s and detection runs again with it.
    h.until("claude is found with the login shell's PATH", |p, _| {
        p.agents()
            .and_then(|a| a.get("claude"))
            .is_some_and(|d| d.installed())
    });
    assert_eq!(installed(&mut h, "claude"), Some(bin.join("claude")));
    let path_var = h.read(|p, _| p.agents().unwrap().path_var.clone());
    assert!(
        path_var.starts_with(&bin.to_string_lossy().into_owned()),
        "{path_var}"
    );

    // A CLI installed while the app runs is found when the window is activated.
    script(&bin.join("codex"), "echo 0.9.0");
    assert_eq!(installed(&mut h, "codex"), None);
    h.cx.deactivate_window();
    h.cx.update(|window, _| window.activate_window());
    h.until("the detection on activation", |p, _| {
        p.agents()
            .and_then(|a| a.get("codex"))
            .is_some_and(|d| d.installed())
    });
}
