//! Workspace Trust in the workbench: the model, the context keys, the Restricted Mode status
//! entry and banner, the commands, and the transition when the user decides.
mod support;

use gpui::{AnyWindowHandle, TestAppContext};
use nv_shell::trust::{self, StatusKind, strings};
use nv_workspace::Storage;
use std::path::{Path, PathBuf};
use support::{Harness, setup_with};

/// A temp directory with its canonical path (the shell canonicalises folders).
struct Dirs {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Dirs {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        Dirs { _dir: dir, root }
    }
    fn folder(&self, name: &str) -> PathBuf {
        let p = self.root.join(name);
        std::fs::create_dir_all(&p).unwrap();
        p
    }
    fn storage_path(&self) -> PathBuf {
        self.root.join("state").join("storage.json")
    }
    /// A `storage.json` that trusts `paths`.
    fn trusting(&self, paths: &[&Path]) -> PathBuf {
        let mut s = Storage::default();
        s.workspace_trust.set_paths_trust(
            &paths.iter().map(|p| p.to_path_buf()).collect::<Vec<_>>(),
            true,
        );
        let path = self.storage_path();
        s.save(&path).unwrap();
        path
    }
}

/// A workbench whose `storage.json` is `storage` (the harness would otherwise trust its
/// whole temp directory).
fn start(cx: &mut TestAppContext, storage: PathBuf) -> Harness {
    setup_with(cx, move |cx| nv_shell::load_storage(cx, storage))
}

fn open_folder(h: &Harness, cx: &mut TestAppContext, dir: &Path) {
    let dir = dir.to_path_buf();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn trusted(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window
        .update(cx, |wb, _, _| wb.is_workspace_trusted())
        .unwrap()
}

fn entry(h: &Harness, cx: &mut TestAppContext) -> Option<trust::StatusEntry> {
    h.window
        .update(cx, |wb, _, _| trust::status_entry(wb))
        .unwrap()
}

fn set_user_settings(h: &Harness, cx: &mut TestAppContext, text: &str) {
    let text = text.to_string();
    h.window
        .update(cx, |wb, window, cx| {
            wb.settings.set_user(Some(&text)).unwrap();
            wb.refresh_trust(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn no_storage_file_means_restricted_mode(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let ws = d.folder("ws");
    let h = start(cx, d.storage_path());
    open_folder(&h, cx, &ws);
    assert!(!trusted(&h, cx));
    let ctx = h.context(cx);
    assert!(!ctx.is_true("isWorkspaceTrusted"));
    assert!(ctx.is_true("isWorkspaceTrustEnabled"));
    let e = entry(&h, cx).expect("the Restricted Mode entry shows");
    assert_eq!(e.text, "$(shield) Restricted Mode");
    assert_eq!(e.command, "workbench.trust.manage");
    assert_eq!(e.kind, StatusKind::Prominent);
    assert_eq!(e.id, "status.workspaceTrust");
    assert_eq!(e.name, "Workspace Trust");
}

#[gpui::test]
fn a_trusted_parent_makes_the_folder_trusted_and_hides_the_entry(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let ws = d.folder("ws");
    let h = start(cx, d.trusting(&[&d.root]));
    open_folder(&h, cx, &ws);
    assert!(trusted(&h, cx));
    assert!(h.context(cx).is_true("isWorkspaceTrusted"));
    assert!(entry(&h, cx).is_none());
}

#[gpui::test]
fn a_canonicalise_failure_is_untrusted(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let ws = d.folder("ws");
    let h = start(cx, d.trusting(&[&ws]));
    open_folder(&h, cx, &ws);
    assert!(trusted(&h, cx));
    std::fs::remove_dir_all(&ws).unwrap();
    h.window
        .update(cx, |wb, window, cx| wb.refresh_trust(window, cx))
        .unwrap();
    assert!(
        !trusted(&h, cx),
        "a folder that cannot be resolved is not trusted"
    );
    assert!(entry(&h, cx).is_some());
}

#[gpui::test]
fn an_empty_window_is_trusted_by_default_and_not_when_the_setting_says_so(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let h = start(cx, d.storage_path());
    assert!(trusted(&h, cx));
    assert!(entry(&h, cx).is_none());
    set_user_settings(&h, cx, r#"{"security.workspace.trust.emptyWindow": false}"#);
    assert!(!trusted(&h, cx));
    let e = entry(&h, cx).unwrap();
    assert!(e.tooltip.starts_with(
        "Running in Restricted Mode\n\nSome [features are disabled](command:workbench.trust.manage) because this [window is not trusted](command:workbench.trust.manage)."
    ), "{}", e.tooltip);
    assert_eq!(e.aria_label, strings::RESTRICTED_ARIA_WINDOW);
    assert_eq!(
        e.aria_label,
        "Restricted Mode: Some features are disabled because this window is not trusted."
    );
}

#[gpui::test]
fn the_folder_tooltip_and_aria_are_the_bundle_strings(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let ws = d.folder("ws");
    let h = start(cx, d.storage_path());
    open_folder(&h, cx, &ws);
    let e = entry(&h, cx).unwrap();
    assert_eq!(
        e.tooltip,
        "Running in Restricted Mode\n\nSome [features are disabled](command:workbench.trust.manage) because this [folder is not trusted](command:workbench.trust.manage)."
    );
    assert_eq!(
        e.aria_label,
        "Restricted Mode: Some features are disabled because this folder is not trusted."
    );
}

#[gpui::test]
fn trust_disabled_by_setting_or_flag_trusts_everything(cx: &mut TestAppContext) {
    // The setting, in the user layer.
    let d = Dirs::new();
    let ws = d.folder("ws");
    let h = start(cx, d.storage_path());
    open_folder(&h, cx, &ws);
    assert!(!trusted(&h, cx));
    set_user_settings(&h, cx, r#"{"security.workspace.trust.enabled": false}"#);
    assert!(trusted(&h, cx));
    assert!(!h.context(cx).is_true("isWorkspaceTrustEnabled"));
    assert!(entry(&h, cx).is_none());
    assert!(
        h.window
            .update(cx, |wb, _, cx| trust::banner(wb, cx))
            .unwrap()
            .is_none()
    );
    assert!(
        !h.window
            .update(cx, |wb, _, _| wb.is_workspace_trust_enabled())
            .unwrap()
    );

    // `--disable-workspace-trust`.
    let d = Dirs::new();
    let ws = d.folder("ws");
    let storage = d.storage_path();
    let h = setup_with(cx, move |cx| {
        nv_shell::load_storage(cx, storage);
        trust::disable_workspace_trust(cx);
    });
    open_folder(&h, cx, &ws);
    assert!(trusted(&h, cx));
    assert!(!h.context(cx).is_true("isWorkspaceTrustEnabled"));
    assert!(entry(&h, cx).is_none());
    assert!(
        h.window
            .update(cx, |wb, _, cx| trust::banner(wb, cx))
            .unwrap()
            .is_none()
    );
    // The user setting cannot turn trust back on, nor the store distrust the folder.
    set_user_settings(&h, cx, r#"{"security.workspace.trust.enabled": true}"#);
    assert!(trusted(&h, cx));
}

#[gpui::test]
fn the_banner_shows_only_for_always_while_untrusted_on_desktop(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let ws = d.folder("ws");
    let h = start(cx, d.storage_path());
    open_folder(&h, cx, &ws);
    let banner = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| trust::banner(wb, cx))
            .unwrap()
    };
    for (setting, shows) in [
        ("always", true),
        ("untilDismissed", false),
        ("never", false),
    ] {
        set_user_settings(
            &h,
            cx,
            &format!(r#"{{"security.workspace.trust.banner": "{setting}"}}"#),
        );
        assert_eq!(banner(&h, cx).is_some(), shows, "{setting} untrusted");
    }
    set_user_settings(&h, cx, r#"{"security.workspace.trust.banner": "always"}"#);
    // Dismissal applies to `untilDismissed`, which desktop never uses.
    let folder = ws.clone();
    cx.update(|cx| {
        nv_shell::folder::update_storage(cx, |s| {
            s.flags_mut(&folder).restricted_banner_dismissed = true
        })
    });
    let b = banner(&h, cx).expect("always still shows after a dismissal");
    assert_eq!(b.message, strings::BANNER_MESSAGE_FOLDER);
    assert_eq!(
        b.message,
        "Restricted Mode is intended for safe code browsing. Trust this folder to enable all features."
    );
    assert_eq!(
        b.aria_label,
        "Restricted Mode is intended for safe code browsing. Trust this folder to enable all features. Use navigation keys to access banner actions."
    );
    assert_eq!(b.icon, "shield");
    assert_eq!(
        b.actions,
        [
            ("Manage", "command:workbench.trust.manage"),
            ("Learn More", "https://aka.ms/vscode-workspace-trust"),
        ]
    );
    // Trusted: never.
    h.window
        .update(cx, |wb, window, cx| {
            wb.set_workspace_trust(true, window, cx)
        })
        .unwrap();
    assert!(banner(&h, cx).is_none());
}

#[gpui::test]
fn the_trust_commands_are_registered_with_their_titles_and_preconditions(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let h = start(cx, d.storage_path());
    let any: AnyWindowHandle = h.any;
    let listed = |h: &Harness, cx: &mut TestAppContext| -> Vec<String> {
        cx.simulate_keystrokes(any, "cmd-shift-p");
        cx.simulate_input(any, "workspace trust");
        let labels = h
            .window
            .update(cx, |wb, _, cx| {
                wb.quick
                    .as_ref()
                    .map(|q| {
                        q.picker
                            .read(cx)
                            .items()
                            .iter()
                            .map(|i| i.label.clone())
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .unwrap();
        cx.simulate_keystrokes(any, "escape");
        labels
    };
    let labels = listed(&h, cx);
    assert!(
        labels.contains(&"Workspaces: Manage Workspace Trust".to_string())
            && labels.contains(&"Workspaces: Configure Workspace Trust Settings".to_string()),
        "{labels:?}"
    );
    assert!(
        nv_shell::palette_commands::REQUIRES_CONTEXT
            .iter()
            .any(|(id, key)| *id == "workbench.trust.manage" && *key == "isWorkspaceTrustEnabled")
    );
    assert!(
        nv_shell::palette_commands::REQUIRES_CONTEXT
            .iter()
            .any(
                |(id, key)| *id == "workbench.trust.configure" && *key == "isWorkspaceTrustEnabled"
            )
    );
    set_user_settings(&h, cx, r#"{"security.workspace.trust.enabled": false}"#);
    let labels = listed(&h, cx);
    assert!(
        !labels.iter().any(|l| l.contains("Workspace Trust")),
        "disabled trust hides the commands: {labels:?}"
    );
}

#[gpui::test]
fn set_workspace_trust_persists_and_flips_the_settings_view(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let ws = d.folder("ws");
    std::fs::create_dir_all(ws.join(".vscode")).unwrap();
    std::fs::write(
        ws.join(".vscode/settings.json"),
        r#"{"terminal.integrated.cwd": "/tmp/somewhere"}"#,
    )
    .unwrap();
    let storage = d.storage_path();
    let h = start(cx, storage.clone());
    open_folder(&h, cx, &ws);
    let cwd = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.settings.settings().terminal.cwd.clone())
            .unwrap()
    };
    assert_eq!(cwd(&h, cx), None);

    h.window
        .update(cx, |wb, window, cx| {
            wb.set_workspace_trust(true, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(trusted(&h, cx));
    assert_eq!(cwd(&h, cx).as_deref(), Some("/tmp/somewhere"));
    assert!(h.context(cx).is_true("isWorkspaceTrusted"));
    cx.update(nv_shell::folder::flush_storage);
    let on_disk = Storage::load(&storage);
    assert_eq!(
        on_disk.workspace_trust.trusted_paths(),
        std::slice::from_ref(&ws)
    );

    h.window
        .update(cx, |wb, window, cx| {
            wb.set_workspace_trust(false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!trusted(&h, cx));
    assert_eq!(cwd(&h, cx), None);
    assert!(!h.context(cx).is_true("isWorkspaceTrusted"));
    cx.update(nv_shell::folder::flush_storage);
    assert!(
        Storage::load(&storage)
            .workspace_trust
            .trusted_paths()
            .is_empty()
    );
}

#[gpui::test]
fn set_workspace_trust_is_a_noop_when_unchanged(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let ws = d.folder("ws");
    let h = start(cx, d.trusting(&[&ws]));
    open_folder(&h, cx, &ws);
    let applied = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.settings_applied())
            .unwrap()
    };
    let before = applied(&h, cx);
    h.window
        .update(cx, |wb, window, cx| {
            wb.set_workspace_trust(true, window, cx);
            wb.refresh_trust(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        applied(&h, cx),
        before,
        "nothing changed, nothing re-applied"
    );
    h.window
        .update(cx, |wb, window, cx| {
            wb.set_workspace_trust(false, window, cx)
        })
        .unwrap();
    assert_eq!(applied(&h, cx), before + 1);
}

#[gpui::test]
fn the_decision_survives_a_hostile_storage_file(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let ws = d.folder("ws");
    let path = d.storage_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        r#"{"workspaceTrust": {"uriTrustInfo": [{"uri": 7, "trusted": true}, "x"]}}"#,
    )
    .unwrap();
    let h = start(cx, path);
    open_folder(&h, cx, &ws);
    assert!(!trusted(&h, cx));
}

#[gpui::test]
fn the_status_entry_and_the_banner_are_drawn_while_untrusted(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let ws = d.folder("ws");
    let h = start(cx, d.storage_path());
    open_folder(&h, cx, &ws);
    assert!(
        h.bounds(cx, "status-restricted-mode").is_some(),
        "the entry shows"
    );
    assert!(
        h.bounds(cx, "restricted-banner").is_none(),
        "untilDismissed shows no banner on desktop"
    );
    set_user_settings(&h, cx, r#"{"security.workspace.trust.banner": "always"}"#);
    let banner = h
        .bounds(cx, "restricted-banner")
        .expect("always shows the banner");
    assert_eq!(f32::from(banner.size.height), trust::BANNER_LINE_HEIGHT);
    assert!(h.bounds(cx, "restricted-banner-action-0").is_some());
    h.window
        .update(cx, |wb, window, cx| {
            wb.set_workspace_trust(true, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(h.bounds(cx, "status-restricted-mode").is_none());
    assert!(h.bounds(cx, "restricted-banner").is_none());
}

#[gpui::test]
fn trusting_a_folder_opened_through_a_symlink_trusts_it(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let ws = d.folder("ws");
    let link = d.root.join("link");
    std::os::unix::fs::symlink(&ws, &link).unwrap();
    let storage = d.storage_path();
    let h = start(cx, storage.clone());
    open_folder(&h, cx, &link);
    assert!(!trusted(&h, cx));
    h.window
        .update(cx, |wb, window, cx| {
            wb.set_workspace_trust(true, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(
        trusted(&h, cx),
        "the decision is stored under the real path"
    );
    let store = Storage::load(&storage).workspace_trust;
    assert!(store.is_path_trusted(&ws));
    assert_eq!(store.trusted_paths(), vec![ws]);
}
