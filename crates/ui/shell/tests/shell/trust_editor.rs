//! The Manage Workspace Trust editor: its model (the bundle's strings and rules), the
//! changes it makes to the trust store, and its tab.
use crate::support;

use gpui::TestAppContext;
use nv_shell::documents::PaneKind;
use nv_shell::trust::{self, strings};
use nv_shell::trust_editor::{self, TrustEditorModel};
use nv_workspace::Storage;
use std::path::{Path, PathBuf};
use support::{Harness, setup_with};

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

fn model(h: &Harness, cx: &mut TestAppContext) -> TrustEditorModel {
    h.window
        .update(cx, |wb, _, cx| trust_editor::model(wb, cx))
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

fn on_disk(d: &Dirs) -> Vec<PathBuf> {
    Storage::load(&d.storage_path())
        .workspace_trust
        .trusted_paths()
}

#[gpui::test]
fn the_trusted_header_and_boxes_are_the_bundles(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let ws = d.folder("ws");
    let h = start(cx, d.trusting(&[&ws]));
    open_folder(&h, cx, &ws);
    let m = model(&h, cx);
    assert!(m.trusted && m.can_set && !m.forced && !m.via_parent);
    assert_eq!(m.title, "You trust this folder");
    assert_eq!(
        m.description,
        vec![
            "All features are enabled because trust has been granted to the workspace.".to_string()
        ]
    );
    assert_eq!(m.trust_box.title, "In a Trusted Folder");
    assert_eq!(
        m.trust_box.subtitle,
        "You trust the authors of the files in the current folder. All features are enabled:"
    );
    assert_eq!(
        m.trust_box.rows,
        [
            "Tasks are allowed to run",
            "Debugging is enabled",
            "All workspace settings are applied"
        ]
    );
    assert_eq!(m.trust_box.button, "Trust");
    assert!(m.trust_box.selected && !m.distrust_box.selected);
    assert_eq!(m.reason, None);
    assert_eq!(m.folders_title, "Trusted Folders & Workspaces");
    assert_eq!(
        m.folders_description,
        "You trust the following folders, their subfolders, and workspace files."
    );
}

#[gpui::test]
fn the_restricted_header_and_boxes_are_the_bundles(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let ws = d.folder("ws");
    let h = start(cx, d.storage_path());
    open_folder(&h, cx, &ws);
    let m = model(&h, cx);
    assert!(!m.trusted && m.can_set);
    assert_eq!(m.title, "You are in Restricted Mode");
    assert_eq!(
        m.description,
        vec![
            "notvscode is in a restricted mode intended for safe code browsing.".to_string(),
            "[Configure your settings](command:workbench.trust.configure) or [learn more](https://aka.ms/vscode-workspace-trust).".to_string(),
        ]
    );
    assert_eq!(m.distrust_box.title, "In Restricted Mode");
    assert_eq!(
        m.distrust_box.subtitle,
        "You do not trust the authors of the files in the current folder. The following features are disabled:"
    );
    assert_eq!(m.distrust_box.rows[0], "Tasks are not allowed to run");
    assert_eq!(m.distrust_box.rows[1], "Debugging is disabled");
    let n = nv_settings::restricted_count_for_ui();
    assert!(n > 0);
    assert_eq!(
        m.distrust_box.rows[2],
        format!("[{n} workspace settings](command:workbench.trust.configure) are not applied")
    );
    assert_eq!(m.distrust_box.button, "Don't Trust");
    assert!(m.distrust_box.selected && !m.trust_box.selected);
    assert_eq!(
        m.folders_description,
        "You haven't trusted any folders or workspace files yet."
    );
    assert!(m.rows.is_empty());
}

#[gpui::test]
fn the_empty_window_uses_the_window_wording(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let h = start(cx, d.storage_path());
    let m = model(&h, cx);
    assert!(m.trusted);
    assert_eq!(m.title, "You trust this window");
    assert_eq!(m.trust_box.title, "In a Trusted Window");
    assert_eq!(
        m.trust_box.subtitle,
        "You trust the authors of the files in the current window. All features are enabled:"
    );
    set_user_settings(
        &h,
        cx,
        r#"{ "security.workspace.trust.emptyWindow": false }"#,
    );
    let m = model(&h, cx);
    assert!(!m.trusted);
    assert_eq!(
        m.distrust_box.subtitle,
        "You do not trust the authors of the files in the current window. The following features are disabled:"
    );
}

#[gpui::test]
fn a_folder_trusted_through_its_parent_shows_the_reason_and_cannot_be_toggled(
    cx: &mut TestAppContext,
) {
    let d = Dirs::new();
    let ws = d.folder("ws");
    let h = start(cx, d.trusting(&[&d.root]));
    open_folder(&h, cx, &ws);
    let m = model(&h, cx);
    assert!(m.trusted && m.via_parent && !m.can_set);
    assert_eq!(
        m.reason.as_deref(),
        Some("This folder is trusted via the bolded entries in the trusted folders below.")
    );
    assert_eq!(m.rows.len(), 1);
    assert_eq!(m.rows[0].path, d.root);
    assert!(m.rows[0].emphasized);
    // The buttons do nothing.
    h.window
        .update(cx, |wb, window, cx| wb.trust_editor_set(false, window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(model(&h, cx).trusted);
}

#[gpui::test]
fn trust_forced_by_the_flag_disables_the_buttons_and_shows_the_forced_reason(
    cx: &mut TestAppContext,
) {
    let d = Dirs::new();
    let ws = d.folder("ws");
    let storage = d.storage_path();
    let h = setup_with(cx, move |cx| {
        nv_shell::load_storage(cx, storage);
        trust::disable_workspace_trust(cx);
    });
    open_folder(&h, cx, &ws);
    let m = model(&h, cx);
    assert!(m.trusted && m.forced && !m.can_set);
    assert_eq!(m.title, "This window is trusted");
    assert_eq!(
        m.reason.as_deref(),
        Some("This window is trusted by nature of the workspace that is opened.")
    );
    h.window
        .update(cx, |wb, window, cx| wb.trust_editor_set(false, window, cx))
        .unwrap();
    assert!(model(&h, cx).trusted);
}

#[gpui::test]
fn rows_sort_by_path_and_the_matching_entry_is_emphasized(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let ws = d.folder("ws");
    let extra = [
        PathBuf::from("/b"),
        PathBuf::from("/A/x"),
        PathBuf::from("/a/y"),
    ];
    let mut paths: Vec<&Path> = extra.iter().map(PathBuf::as_path).collect();
    paths.push(&ws);
    let h = start(cx, d.trusting(&paths));
    open_folder(&h, cx, &ws);
    let m = model(&h, cx);
    let order: Vec<_> = m.rows.iter().map(|r| r.path.clone()).collect();
    assert_eq!(
        order,
        vec![
            PathBuf::from("/A/x"),
            PathBuf::from("/a/y"),
            PathBuf::from("/b"),
            ws.clone()
        ]
    );
    assert_eq!(m.rows[2].aria_label, "/b, trusted");
    assert_eq!(m.rows[2].host, "Local");
    let emphasized: Vec<_> = m
        .rows
        .iter()
        .filter(|r| r.emphasized)
        .map(|r| &r.path)
        .collect();
    assert_eq!(emphasized, vec![&ws]);
}

#[gpui::test]
fn add_edit_and_delete_change_the_store_and_persist(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let ws = d.folder("ws");
    let other = d.folder("other");
    let moved = d.folder("moved");
    let h = start(cx, d.storage_path());
    open_folder(&h, cx, &ws);
    let add = |h: &Harness, cx: &mut TestAppContext, p: &Path| {
        let p = p.to_path_buf();
        h.window
            .update(cx, |wb, window, cx| wb.add_trusted_folder(p, window, cx))
            .unwrap();
        cx.run_until_parked();
    };
    add(&h, cx, &other);
    assert_eq!(on_disk(&d), vec![other.clone()]);
    assert_eq!(model(&h, cx).rows.len(), 1);
    assert!(
        !model(&h, cx).trusted,
        "an unrelated folder trusts nothing here"
    );

    // A relative path is refused with a message.
    add(&h, cx, Path::new("relative/dir"));
    assert_eq!(on_disk(&d), vec![other.clone()]);
    assert!(h.status_message(cx).is_some());

    // Edit replaces; a relative replacement changes nothing.
    let (from, to) = (other.clone(), moved.clone());
    h.window
        .update(cx, |wb, window, cx| {
            wb.edit_trusted_path(&from, to, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(on_disk(&d), vec![moved.clone()]);
    let from = moved.clone();
    h.window
        .update(cx, |wb, window, cx| {
            wb.edit_trusted_path(&from, PathBuf::from("rel"), window, cx)
        })
        .unwrap();
    assert_eq!(on_disk(&d), vec![moved.clone()]);

    // Trusting the folder's parent through the list trusts the folder, and deleting it
    // takes that away again.
    add(&h, cx, &d.root);
    assert!(model(&h, cx).trusted);
    let root = d.root.clone();
    h.window
        .update(cx, |wb, window, cx| {
            wb.delete_trusted_path(&root, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!model(&h, cx).trusted);
    assert_eq!(on_disk(&d), vec![moved]);
}

#[gpui::test]
fn the_trust_button_trusts_and_the_dont_trust_button_distrusts(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let ws = d.folder("ws");
    let h = start(cx, d.storage_path());
    open_folder(&h, cx, &ws);
    let set = |h: &Harness, cx: &mut TestAppContext, trusted: bool| {
        h.window
            .update(cx, |wb, window, cx| {
                wb.trust_editor_set(trusted, window, cx)
            })
            .unwrap();
        cx.run_until_parked();
    };
    set(&h, cx, true);
    let m = model(&h, cx);
    assert!(m.trusted);
    assert_eq!(m.title, "You trust this folder");
    assert_eq!(on_disk(&d), vec![ws.clone()]);
    set(&h, cx, false);
    assert!(!model(&h, cx).trusted);
    assert!(on_disk(&d).is_empty());

    // Cmd+Enter toggles with the editor focused.
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_pane(PaneKind::WorkspaceTrust, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "cmd-enter");
    cx.run_until_parked();
    assert!(model(&h, cx).trusted);
    cx.simulate_keystrokes(h.any, "cmd-enter");
    cx.run_until_parked();
    assert!(!model(&h, cx).trusted);
}

#[gpui::test]
fn cmd_enter_does_nothing_when_trust_cannot_be_set(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let ws = d.folder("ws");
    let h = start(cx, d.trusting(&[&d.root]));
    open_folder(&h, cx, &ws);
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_pane(PaneKind::WorkspaceTrust, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "cmd-enter");
    cx.run_until_parked();
    assert!(model(&h, cx).trusted);
    assert_eq!(on_disk(&d), vec![d.root.clone()]);
}

#[gpui::test]
fn opening_the_command_twice_focuses_the_same_tab(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let ws = d.folder("ws");
    let h = start(cx, d.storage_path());
    open_folder(&h, cx, &ws);
    let file = h.file("a.txt", "x\n");
    let run = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, window, cx| {
                wb.run_command("workbench.trust.manage", window, cx)
            })
            .unwrap();
        cx.run_until_parked();
    };
    run(&h, cx);
    let panes = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| {
                wb.documents.iter().filter(|d| d.pane.is_some()).count()
            })
            .unwrap()
    };
    assert_eq!(panes(&h, cx), 1);
    let active_is_pane = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| {
                wb.active_document().is_some_and(|d| d.pane.is_some())
            })
            .unwrap()
    };
    assert!(active_is_pane(&h, cx));
    // The tab: named, with no path, never dirty.
    let (name, dirty, path) = h
        .window
        .update(cx, |wb, _, cx| {
            let d = wb.active_document().unwrap();
            (d.file_name(), d.is_dirty(cx), d.path.clone())
        })
        .unwrap();
    assert_eq!(name, "Workspace Trust");
    assert!(!dirty && path.is_none());
    h.open(cx, &file);
    assert!(!active_is_pane(&h, cx));
    run(&h, cx);
    assert_eq!(panes(&h, cx), 1, "the same tab");
    assert!(active_is_pane(&h, cx));
}

#[gpui::test]
fn the_pane_is_drawn_and_its_buttons_work(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let ws = d.folder("ws");
    let h = start(cx, d.storage_path());
    open_folder(&h, cx, &ws);
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.trust.manage", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    h.bounds(cx, "trust-editor").expect("the editor is drawn");
    h.bounds(cx, "trust-editor-header").expect("header");
    h.bounds(cx, "trust-editor-trust-box")
        .expect("the trust box");
    h.bounds(cx, "trust-editor-distrust-box")
        .expect("the restricted box");
    h.bounds(cx, "trust-editor-add-folder").expect("Add Folder");
    h.click(cx, "trust-editor-trust-button");
    cx.run_until_parked();
    assert!(model(&h, cx).trusted);
    // The rows appear, and Delete takes the entry away.
    h.bounds(cx, "trust-editor-row-0").expect("the entry's row");
    h.click(cx, "trust-editor-delete-0");
    cx.run_until_parked();
    assert!(!model(&h, cx).trusted);
    h.click(cx, "trust-editor-trust-button");
    cx.run_until_parked();
    assert!(model(&h, cx).trusted);
    h.click(cx, "trust-editor-distrust-button");
    cx.run_until_parked();
    assert!(!model(&h, cx).trusted);
}

#[test]
fn the_editor_metrics_are_the_bundles() {
    use trust_editor::metrics::*;
    assert_eq!(MAX_WIDTH, 1600.0);
    assert_eq!(PAD_TOP, 12.0);
    assert_eq!(HEADER_PADDING, (16.0, 24.0));
    assert_eq!(TITLE_FONT, 24.0);
    assert_eq!(TITLE_LINE_HEIGHT, 32.0);
    assert_eq!(TITLE_ICON, 32.0);
    assert_eq!(DESCRIPTION_MAX_WIDTH, 600.0);
    assert_eq!(DESCRIPTION_LINE_HEIGHT, 20.0);
    assert_eq!(FEATURES_PADDING, 24.0);
    assert_eq!(FEATURES_GAP, 16.0);
    assert_eq!(BOX_PADDING, (8.0, 36.0));
    assert_eq!(BOX_WIDTH_PERCENT, 50.0);
    assert_eq!(BOX_MAX_WIDTH, 400.0);
    assert_eq!(BOX_MIN_WIDTH, 250.0);
    assert_eq!(ITEM_FONT, 14.0);
    assert_eq!(ITEM_LINE_HEIGHT, 24.0);
    assert_eq!(ITEM_ICON, 16.0);
    assert_eq!(BOX_TITLE_FONT, 16.0);
    assert_eq!(BOX_TITLE_LINE_HEIGHT, 24.0);
    assert_eq!(BOX_TITLE_PADDING, 16.0);
    assert_eq!(FOLDERS_PADDING, (24.0, 36.0));
    assert_eq!(FOLDERS_MARGIN_TOP, 8.0);
    assert_eq!(ROW_HEIGHT, 24.0);
    assert_eq!(HEADER_ROW_HEIGHT, 30.0);
    assert_eq!(BUTTON_ROW_PADDING, (5.0, 0.0, 10.0));
    assert_eq!(SELECTED_OUTLINE, 2.0);
    assert_eq!(SELECTED_OUTLINE_OFFSET, -2.0);
    assert_eq!(strings::EDITOR_TITLE, "Workspace Trust Editor");
}

#[gpui::test]
fn a_symlinked_folder_is_stored_by_its_real_path(cx: &mut TestAppContext) {
    let d = Dirs::new();
    let ws = d.folder("ws");
    let real = d.folder("real");
    let link = d.root.join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let h = start(cx, d.storage_path());
    open_folder(&h, cx, &ws);
    let p = link.clone();
    h.window
        .update(cx, |wb, window, cx| wb.add_trusted_folder(p, window, cx))
        .unwrap();
    cx.run_until_parked();
    // What `evaluate` looks up is the real path, so that is what is stored.
    assert_eq!(on_disk(&d), vec![real.clone()]);
    // Editing a row to a link does the same; a path that does not exist stays as typed.
    let (from, to) = (real.clone(), link);
    h.window
        .update(cx, |wb, window, cx| {
            wb.edit_trusted_path(&from, to, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(on_disk(&d), vec![real]);
    let missing = d.root.join("not-yet");
    let p = missing.clone();
    h.window
        .update(cx, |wb, window, cx| wb.add_trusted_folder(p, window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(on_disk(&d).contains(&missing));
}
