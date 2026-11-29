//! Shell Command: Install / Uninstall 'notvscode' command in PATH (plan 7E Task 8; pre-audit
//! T8-01, T8-02, T8-03, T8-07, T8-08). Every test sets its own `ShellCommandEnv` rooted in the
//! harness's temp dir, with a recording `Elevate`: nothing runs `osascript` or touches
//! `/usr/local/bin`.
use crate::support::{self, Harness};
use gpui::TestAppContext;
use nv_launch::install::Elevate;
use nv_shell::{
    dialog::strip_mnemonic,
    shell_command::{INSTALL, ShellCommandEnv, UNINSTALL, privileges_dialog, set_env},
};
use nv_workspace::notifications::{NotificationId, Severity};
use std::{
    io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct Recorder {
    scripts: Mutex<Vec<String>>,
    fail: bool,
}

impl Elevate for Recorder {
    fn run(&self, shell_script: &str) -> io::Result<()> {
        self.scripts.lock().unwrap().push(shell_script.to_string());
        if self.fail {
            Err(io::Error::other("the user cancelled the password prompt"))
        } else {
            Ok(())
        }
    }
}

struct Setup {
    h: Harness,
    link_dir: PathBuf,
    link: PathBuf,
    target: PathBuf,
    elevate: Arc<Recorder>,
}

/// A fake bundle with its launcher and an empty link dir, both under the harness's temp dir.
fn setup(cx: &mut TestAppContext, fail: bool, with_launcher: bool) -> Setup {
    let h = support::setup(cx);
    let app = h.dir.join("notvscode.app");
    let target = app.join("Contents/Resources/bin/notvscode");
    if with_launcher {
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(&target, "#!/bin/sh\n").unwrap();
    }
    let link_dir = h.dir.join("usr-local-bin");
    std::fs::create_dir_all(&link_dir).unwrap();
    let elevate = Arc::new(Recorder {
        fail,
        ..Recorder::default()
    });
    let env = ShellCommandEnv {
        link_dir: link_dir.clone(),
        app_root: app,
        elevate: elevate.clone(),
    };
    cx.update(|cx| set_env(env, cx));
    Setup {
        link: link_dir.join("notvscode"),
        h,
        link_dir,
        target,
        elevate,
    }
}

fn settle(cx: &mut TestAppContext) {
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn run(s: &Setup, id: &str, cx: &mut TestAppContext) {
    s.h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    settle(cx);
}

fn notifications(s: &Setup, cx: &mut TestAppContext) -> Vec<(Severity, String)> {
    s.h.window
        .update(cx, |wb, _, _| {
            wb.notifications()
                .items()
                .iter()
                .map(|n| (n.severity(), n.raw_message().to_string()))
                .collect()
        })
        .unwrap()
}

fn newest_id(s: &Setup, cx: &mut TestAppContext) -> Option<NotificationId> {
    s.h.window
        .update(cx, |wb, _, _| {
            wb.notifications().items().first().map(|n| n.id())
        })
        .unwrap()
}

fn dialog_message(s: &Setup, cx: &mut TestAppContext) -> Option<String> {
    s.h.window
        .update(cx, |wb, _, cx| wb.dialog_message_for_test(cx))
        .unwrap()
}

fn scripts(s: &Setup) -> Vec<String> {
    s.elevate.scripts.lock().unwrap().clone()
}

/// Makes `dir` read-only for the test and restores it after.
struct ReadOnly<'a>(&'a Path);

impl<'a> ReadOnly<'a> {
    fn new(dir: &'a Path) -> Self {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        ReadOnly(dir)
    }
}

impl Drop for ReadOnly<'_> {
    fn drop(&mut self) {
        let _ = std::fs::set_permissions(self.0, std::fs::Permissions::from_mode(0o755));
    }
}

fn is_root() -> bool {
    // SAFETY: geteuid has no preconditions.
    unsafe { libc::geteuid() == 0 }
}

/// T8-01: the ids, titles and category (`{0}` = applicationName).
#[gpui::test]
fn install_command_shows_the_titles(cx: &mut TestAppContext) {
    let _h = support::setup(cx);
    for (id, title) in [
        (INSTALL, "Install 'notvscode' command in PATH"),
        (UNINSTALL, "Uninstall 'notvscode' command from PATH"),
    ] {
        let found = cx.update(|cx| {
            cx.global::<nv_shell::Commands>()
                .0
                .get(id)
                .map(|e| (e.meta.title, e.meta.category))
        });
        assert_eq!(found, Some((title, Some("Shell Command"))), "{id}");
    }
}

/// T8-02: success is an info notification with the bundle string; T8-03: a second install
/// finds the link in place and says the same.
#[gpui::test]
fn success_is_an_info_notification(cx: &mut TestAppContext) {
    let s = setup(cx, false, true);
    run(&s, INSTALL, cx);
    assert_eq!(std::fs::read_link(&s.link).unwrap(), s.target);
    let installed = (
        Severity::Info,
        "Shell command 'notvscode' successfully installed in PATH.".to_string(),
    );
    assert_eq!(notifications(&s, cx), std::slice::from_ref(&installed));
    let first = newest_id(&s, cx);
    run(&s, INSTALL, cx);
    // The same message again replaces the first (newest first, equal ones merge).
    assert_eq!(notifications(&s, cx), [installed]);
    assert_ne!(newest_id(&s, cx), first, "shown again");

    run(&s, UNINSTALL, cx);
    assert!(
        std::fs::symlink_metadata(&s.link).is_err(),
        "the link is gone"
    );
    assert_eq!(
        notifications(&s, cx).first(),
        Some(&(
            Severity::Info,
            "Shell command 'notvscode' successfully uninstalled from PATH.".to_string()
        ))
    );
    assert!(scripts(&s).is_empty(), "no privileges were needed");
    assert!(dialog_message(&s, cx).is_none());
}

/// T8-02, T8-04: an unwritable link dir asks first; Cancel is silent, OK runs the privileged
/// script and then says it worked.
#[gpui::test]
fn needs_privileges_asks_first_and_cancel_is_silent(cx: &mut TestAppContext) {
    if is_root() {
        return;
    }
    let s = setup(cx, false, true);
    let _ro = ReadOnly::new(&s.link_dir);
    run(&s, INSTALL, cx);
    assert_eq!(
        dialog_message(&s, cx).as_deref(),
        Some(
            "notvscode will now prompt with 'osascript' for Administrator privileges to install the shell command."
        )
    );
    cx.simulate_keystrokes(s.h.any, "escape");
    settle(cx);
    assert!(dialog_message(&s, cx).is_none());
    assert!(scripts(&s).is_empty(), "Cancel runs nothing");
    assert!(notifications(&s, cx).is_empty(), "Cancel is silent");

    run(&s, INSTALL, cx);
    assert!(dialog_message(&s, cx).is_some());
    cx.simulate_keystrokes(s.h.any, "enter");
    settle(cx);
    assert_eq!(
        scripts(&s),
        [format!(
            "mkdir -p '{}' && ln -sf '{}' '{}'",
            s.link_dir.display(),
            s.target.display(),
            s.link.display()
        )]
    );
    assert_eq!(
        notifications(&s, cx),
        [(
            Severity::Info,
            "Shell command 'notvscode' successfully installed in PATH.".to_string()
        )]
    );
}

/// The uninstall box, and a failed privileged script is an error notification.
#[gpui::test]
fn a_failed_privileged_uninstall_is_an_error(cx: &mut TestAppContext) {
    if is_root() {
        return;
    }
    let s = setup(cx, true, true);
    std::os::unix::fs::symlink(&s.target, &s.link).unwrap();
    let _ro = ReadOnly::new(&s.link_dir);
    run(&s, UNINSTALL, cx);
    assert_eq!(
        dialog_message(&s, cx).as_deref(),
        Some(
            "notvscode will now prompt with 'osascript' for Administrator privileges to uninstall the shell command."
        )
    );
    cx.simulate_keystrokes(s.h.any, "enter");
    settle(cx);
    assert_eq!(scripts(&s), [format!("rm '{}'", s.link.display())]);
    assert_eq!(
        notifications(&s, cx),
        [(
            Severity::Error,
            format!(
                "Unable to uninstall the shell command '{}'.",
                s.link.display()
            )
        )]
    );
}

/// No launcher (a dev binary outside a bundle): an error notification, never a panic.
#[gpui::test]
fn a_missing_launcher_is_an_error(cx: &mut TestAppContext) {
    let s = setup(cx, false, false);
    run(&s, INSTALL, cx);
    assert_eq!(
        notifications(&s, cx),
        [(
            Severity::Error,
            format!("Unable to find shell script in '{}'", s.target.display())
        )]
    );
    assert!(std::fs::symlink_metadata(&s.link).is_err());
}

/// T8-04: `&&OK` and `Cancel`; macOS shows no mnemonic.
#[test]
fn the_privileges_box_has_ok_and_cancel() {
    let spec = privileges_dialog(false);
    let labels: Vec<String> = spec
        .buttons
        .iter()
        .map(|b| strip_mnemonic(&b.label))
        .collect();
    assert_eq!(labels, ["OK", "Cancel"]);
    assert_eq!(spec.cancel.map(|b| b.id), Some(1));
}
