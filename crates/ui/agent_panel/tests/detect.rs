//! X2-I9: agent detection looks again when the login shell's capture finishes after the
//! detection gave up waiting for it, and when the window is activated. The capture is the
//! process's one, so this test binary has it to itself.
//!
//! XFIX-2 R-I1: nothing here can reach a CLI installed on the machine. The agents are renamed
//! to `nv-test-*` by an `agents.json` of the test's own, the directories searched after the
//! `PATH`s are the test's, and every binary detection runs is recorded and checked to be one
//! of the test's scripts.
#![cfg(unix)]
mod support;

use gpui::TestAppContext;
use nv_agent_panel::Detection;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};
use support::{setup_with, steps};

fn script(path: &Path, body: &str) {
    fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn installed(h: &mut support::Harness, id: &'static str) -> Option<PathBuf> {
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
    let bin = root.join("bin");
    fs::create_dir(&bin).unwrap();
    // The four built-in agents under names no real CLI has.
    let config = root.join("agents.json");
    fs::write(
        &config,
        r#"{"claude": {"command": "nv-test-claude"}, "codex": {"command": "nv-test-codex"},
            "gemini": {"command": "nv-test-gemini"}, "opencode": {"command": "nv-test-opencode"}}"#,
    )
    .unwrap();
    script(&bin.join("nv-test-claude"), "echo 1.2.3");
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
    // Not under a terminal's stdin: the app then has the shell's environment already and
    // reads none, so there would be no slow capture to test.
    assert!(
        nv_shell_env::start(|| Some(shell.to_string_lossy().into_owned())).is_some(),
        "stdin is a terminal, so no login shell is read: run this test with `< /dev/null`"
    );

    let probed: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
    let detection = |refresh_every| {
        let record = probed.clone();
        Detection {
            fallback: Some(Vec::new()),
            config: Some(config.clone()),
            probe: Some(Arc::new(move |binary: &Path| {
                record.lock().unwrap().push(binary.to_path_buf());
                nv_agents::probe_version(binary, "/usr/bin:/bin", Duration::from_secs(10))
            })),
            refresh_every,
        }
    };
    let mut h = setup_with(cx, steps(serde_json::json!([])), None, None);
    h.panel.update(&mut h.cx, |p, cx| {
        p.set_detection(detection(Duration::from_secs(3600)));
        p.detect_agents(cx)
    });
    // The first look gives up waiting for the shell at 3 s, without its PATH; the shell ends
    // at 4 s and detection runs again with it.
    h.until("claude is found with the login shell's PATH", |p, _| {
        p.agents()
            .and_then(|a| a.get("claude"))
            .is_some_and(|d| d.installed())
    });
    assert_eq!(
        installed(&mut h, "claude"),
        Some(bin.join("nv-test-claude"))
    );
    let path_var = h.read(|p, _| p.agents().unwrap().path_var.clone());
    assert!(
        path_var.starts_with(&bin.to_string_lossy().into_owned()),
        "{path_var}"
    );

    // A CLI installed while the app runs is not looked for on every activation ...
    script(&bin.join("nv-test-codex"), "echo 0.9.0");
    h.cx.deactivate_window();
    h.cx.update(|window, _| window.activate_window());
    h.cx.run_until_parked();
    std::thread::sleep(Duration::from_millis(500));
    h.cx.run_until_parked();
    assert_eq!(installed(&mut h, "codex"), None, "debounced");
    // ... but once the interval has passed, it is found.
    h.panel
        .update(&mut h.cx, |p, _| p.set_detection(detection(Duration::ZERO)));
    h.cx.deactivate_window();
    h.cx.update(|window, _| window.activate_window());
    h.until("the detection on activation", |p, _| {
        p.agents()
            .and_then(|a| a.get("codex"))
            .is_some_and(|d| d.installed())
    });

    // Only the test's own scripts were ever run.
    let probed = probed.lock().unwrap();
    assert!(!probed.is_empty());
    for binary in probed.iter() {
        assert!(
            binary.starts_with(&bin),
            "{} is not the test's",
            binary.display()
        );
    }
}
