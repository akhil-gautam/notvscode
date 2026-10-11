//! Reopen Closed Editor, the close commands that feed it, and what a reopened file shows.
use crate::support;

use gpui::TestAppContext;
use nv_command::Args;
use nv_workspace::OpenMode;
use support::{Harness, setup};

/// The active group's tabs: `*` the active one, `~` a preview, `^` a pinned one; the active
/// group is `>`.
fn show(h: &Harness, cx: &mut TestAppContext) -> String {
    h.window
        .update(cx, |wb, _, _| {
            wb.groups
                .groups()
                .iter()
                .enumerate()
                .map(|(gi, g)| {
                    let tabs: Vec<String> = g
                        .tabs()
                        .iter()
                        .enumerate()
                        .map(|(i, t)| {
                            let active = if g.active_index() == Some(i) { "*" } else { "" };
                            let preview = if t.preview { "~" } else { "" };
                            let pinned = if g.is_sticky(i) { "^" } else { "" };
                            let name = wb.doc(t.doc).map(|d| d.file_name()).unwrap_or_default();
                            format!("{active}{preview}{pinned}{name}")
                        })
                        .collect();
                    let mark = if gi == wb.groups.active_index() {
                        ">"
                    } else {
                        ""
                    };
                    format!("{mark}[{}]", tabs.join(" "))
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap()
}

fn open_with(h: &Harness, cx: &mut TestAppContext, name: &str, mode: OpenMode) {
    let path = h.file(name, name);
    open_path(h, cx, path, mode);
}

fn open_path(h: &Harness, cx: &mut TestAppContext, path: std::path::PathBuf, mode: OpenMode) {
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_path_with(path, mode, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
}

fn open_all(h: &Harness, cx: &mut TestAppContext, names: &[&str]) {
    for n in names {
        open_with(h, cx, n, OpenMode::Pinned);
    }
}

fn keys(h: &Harness, cx: &mut TestAppContext, keys: &str) {
    cx.simulate_keystrokes(h.any, keys);
    cx.run_until_parked();
}

fn run(h: &Harness, cx: &mut TestAppContext, command: &'static str) {
    h.window
        .update(cx, |_, window, cx| {
            nv_shell::globals::dispatch_command(command, &Args::none(), window, cx);
        })
        .unwrap();
    cx.run_until_parked();
}

/// Make the tab named `name` of the active group the active one.
fn activate(h: &Harness, cx: &mut TestAppContext, name: &str) {
    h.window
        .update(cx, |wb, window, cx| {
            let g = wb.groups.active_index();
            let at = wb
                .groups
                .active_group()
                .tabs()
                .iter()
                .position(|t| wb.doc(t.doc).is_some_and(|d| d.file_name() == name))
                .expect("a tab of that name");
            wb.activate(g, at, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn can_reopen(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.context_true(cx, "canReopenClosedEditor")
}

#[gpui::test]
fn reopen_closed_editor_restores_the_last_closed_tab_pinned_at_its_index(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_with(&h, cx, "a.txt", OpenMode::Pinned);
    open_with(&h, cx, "b.txt", OpenMode::Preview);
    open_with(&h, cx, "c.txt", OpenMode::Pinned);
    assert_eq!(show(&h, cx), ">[a.txt ~b.txt *c.txt]");
    activate(&h, cx, "b.txt");
    keys(&h, cx, "cmd-w");
    assert_eq!(show(&h, cx), ">[a.txt *c.txt]");
    keys(&h, cx, "cmd-shift-t");
    assert_eq!(show(&h, cx), ">[a.txt *b.txt c.txt]", "pinned, not italic");
    assert_eq!(h.text(cx), "b.txt");
}

#[gpui::test]
fn close_others_reopens_as_one_batch(cx: &mut TestAppContext) {
    // `doCloseEditors` closes the other tabs most recently used first (d, b, a, with c
    // active) and each is remembered at the index it had when its turn came (3, 1, 0); the
    // batch opens oldest first, so a lands at 0 last and is the active tab.
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt", "d.txt"]);
    activate(&h, cx, "c.txt");
    run(&h, cx, "workbench.action.closeOtherEditors");
    assert_eq!(show(&h, cx), ">[*c.txt]");
    keys(&h, cx, "cmd-shift-t");
    assert_eq!(show(&h, cx), ">[*a.txt c.txt b.txt d.txt]");
    keys(&h, cx, "cmd-shift-t");
    assert_eq!(
        show(&h, cx),
        ">[*a.txt c.txt b.txt d.txt]",
        "nothing more to reopen"
    );
}

#[gpui::test]
fn closing_all_editors_in_a_group_reopens_them_together(cx: &mut TestAppContext) {
    // Left to right, the active tab last: a at 0, b at 0, c at 0; reopened in that order each
    // goes to 0, which reverses the tabs, as VS Code does.
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    run(&h, cx, "workbench.action.closeEditorsInGroup");
    assert_eq!(show(&h, cx), ">[]");
    keys(&h, cx, "cmd-shift-t");
    assert_eq!(show(&h, cx), ">[*c.txt b.txt a.txt]");
}

#[gpui::test]
fn close_all_editors_is_one_batch_too(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    run(&h, cx, "workbench.action.closeAllEditors");
    assert_eq!(show(&h, cx), ">[]");
    assert!(can_reopen(&h, cx));
    keys(&h, cx, "cmd-shift-t");
    assert_eq!(show(&h, cx), ">[*b.txt a.txt]");
    assert!(!can_reopen(&h, cx));
}

#[gpui::test]
fn a_preview_replaced_by_another_preview_is_not_remembered(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_with(&h, cx, "a.txt", OpenMode::Preview);
    open_with(&h, cx, "b.txt", OpenMode::Preview);
    assert_eq!(show(&h, cx), ">[*~b.txt]");
    assert!(!can_reopen(&h, cx));
    keys(&h, cx, "cmd-shift-t");
    assert_eq!(show(&h, cx), ">[*~b.txt]");
}

#[gpui::test]
fn moving_a_tab_to_another_group_is_not_a_close(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    keys(&h, cx, "cmd-\\");
    run(&h, cx, "workbench.action.moveEditorToPreviousGroup");
    assert!(!can_reopen(&h, cx), "{}", show(&h, cx));
}

#[gpui::test]
fn at_most_twenty_closed_editors_are_remembered(cx: &mut TestAppContext) {
    let h = setup(cx);
    for n in 0..25 {
        open_with(&h, cx, &format!("f{n:02}.txt"), OpenMode::Pinned);
        keys(&h, cx, "cmd-w");
    }
    assert_eq!(show(&h, cx), ">[]");
    for _ in 0..20 {
        keys(&h, cx, "cmd-shift-t");
    }
    assert_eq!(h.tabs(cx), 20);
    assert!(
        h.text(cx).starts_with("f05"),
        "the oldest five are gone: {}",
        show(&h, cx)
    );
    keys(&h, cx, "cmd-shift-t");
    assert_eq!(h.tabs(cx), 20);
    assert!(!can_reopen(&h, cx));
}

#[gpui::test]
fn a_file_already_open_in_the_group_makes_reopen_try_the_previous_batch(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "keep.txt"]);
    activate(&h, cx, "a.txt");
    keys(&h, cx, "cmd-w");
    activate(&h, cx, "b.txt");
    keys(&h, cx, "cmd-w");
    open_with(&h, cx, "b.txt", OpenMode::Pinned);
    keys(&h, cx, "cmd-shift-t");
    assert_eq!(show(&h, cx), ">[*a.txt keep.txt b.txt]", "{}", show(&h, cx));
}

#[gpui::test]
fn a_file_deleted_from_disk_is_skipped_and_the_next_batch_is_tried(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "keep.txt"]);
    activate(&h, cx, "a.txt");
    keys(&h, cx, "cmd-w");
    activate(&h, cx, "b.txt");
    keys(&h, cx, "cmd-w");
    std::fs::remove_file(h.dir.join("b.txt")).unwrap();
    keys(&h, cx, "cmd-shift-t");
    assert!(show(&h, cx).contains("a.txt"), "{}", show(&h, cx));
    assert!(!show(&h, cx).contains("b.txt"));
}

#[gpui::test]
fn untitled_documents_and_panes_are_not_reopenable(cx: &mut TestAppContext) {
    let h = setup(cx);
    run(&h, cx, "workbench.action.files.newUntitledFile");
    keys(&h, cx, "cmd-w");
    run(&h, cx, "workbench.trust.manage");
    assert!(show(&h, cx).contains("Workspace Trust"), "{}", show(&h, cx));
    keys(&h, cx, "cmd-w");
    assert_eq!(show(&h, cx), ">[]");
    assert!(!can_reopen(&h, cx));
}

#[gpui::test]
fn can_reopen_closed_editor_follows_the_list(cx: &mut TestAppContext) {
    let h = setup(cx);
    assert!(!can_reopen(&h, cx));
    open_all(&h, cx, &["a.txt"]);
    assert!(!can_reopen(&h, cx));
    keys(&h, cx, "cmd-w");
    assert!(can_reopen(&h, cx));
    keys(&h, cx, "cmd-shift-t");
    assert!(!can_reopen(&h, cx));
}

#[gpui::test]
fn the_pinned_flag_is_restored_for_a_pinned_tab(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    activate(&h, cx, "b.txt");
    run(&h, cx, "workbench.action.pinEditor");
    assert_eq!(show(&h, cx), ">[*^b.txt a.txt c.txt]");
    h.window
        .update(cx, |wb, window, cx| {
            let doc = wb.groups.active_doc().unwrap();
            wb.close(0, doc, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    keys(&h, cx, "cmd-shift-t");
    assert_eq!(show(&h, cx), ">[*^b.txt a.txt c.txt]");
}

/// The line of the active editor's cursor (zero based).
fn cursor_line(h: &Harness, cx: &mut TestAppContext) -> usize {
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap().read(cx);
            let e = view.editor();
            e.rope().offset_to_point(e.selections().primary().head).row
        })
        .unwrap()
}

fn lines_file(h: &Harness, name: &str) -> std::path::PathBuf {
    let text: String = (0..60).map(|n| format!("line {n}\n")).collect();
    h.file(name, &text)
}

#[gpui::test]
fn a_reopened_file_comes_back_where_its_cursor_was(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = lines_file(&h, "a.txt");
    open_path(&h, cx, a.clone(), OpenMode::Pinned);
    keys(&h, cx, &"down ".repeat(12));
    assert_eq!(cursor_line(&h, cx), 12);
    keys(&h, cx, "cmd-w");
    keys(&h, cx, "cmd-shift-t");
    assert_eq!(cursor_line(&h, cx), 12, "Reopen Closed Editor");
    keys(&h, cx, "cmd-w");
    // A plain open of the file again does as well.
    open_path(&h, cx, a, OpenMode::Pinned);
    assert_eq!(cursor_line(&h, cx), 12, "a plain open");
}

#[gpui::test]
fn the_view_state_is_not_restored_when_the_setting_is_off(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, r#"{ "workbench.editor.restoreViewState": false }"#).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
    let a = lines_file(&h, "a.txt");
    open_path(&h, cx, a, OpenMode::Pinned);
    keys(&h, cx, &"down ".repeat(12));
    keys(&h, cx, "cmd-w");
    keys(&h, cx, "cmd-shift-t");
    assert_eq!(cursor_line(&h, cx), 0);
}

#[gpui::test]
fn a_deleted_file_is_forgotten_by_the_memento_and_the_list(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = lines_file(&h, "a.txt");
    open_path(&h, cx, a.clone(), OpenMode::Pinned);
    keys(&h, cx, &"down ".repeat(5));
    keys(&h, cx, "cmd-w");
    assert!(can_reopen(&h, cx));
    std::fs::remove_file(&a).unwrap();
    let paths = vec![a.clone()];
    h.window
        .update(cx, |wb, window, cx| {
            wb.on_disk_changes(&paths, false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!can_reopen(&h, cx));
    // The file comes back as a new one: nothing of the old view is applied.
    lines_file(&h, "a.txt");
    open_path(&h, cx, a, OpenMode::Pinned);
    assert_eq!(cursor_line(&h, cx), 0);
}

#[gpui::test]
fn close_editors_to_the_left_keeps_pinned_tabs_and_the_target(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["p.txt", "a.txt", "b.txt", "c.txt"]);
    activate(&h, cx, "p.txt");
    run(&h, cx, "workbench.action.pinEditor");
    activate(&h, cx, "c.txt");
    assert_eq!(show(&h, cx), ">[^p.txt a.txt b.txt *c.txt]");
    run(&h, cx, "workbench.action.closeEditorsToTheLeft");
    assert_eq!(show(&h, cx), ">[^p.txt *c.txt]");
}

#[gpui::test]
fn close_pinned_editor_closes_a_pinned_tab_that_close_editor_leaves(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    activate(&h, cx, "a.txt");
    run(&h, cx, "workbench.action.pinEditor");
    assert_eq!(show(&h, cx), ">[*^a.txt b.txt]");
    keys(&h, cx, "cmd-w");
    assert!(
        show(&h, cx).contains("a.txt"),
        "closeActiveEditor leaves it: {}",
        show(&h, cx)
    );
    activate(&h, cx, "a.txt");
    run(&h, cx, "workbench.action.closeActivePinnedEditor");
    assert_eq!(show(&h, cx), ">[*b.txt]");
}

fn decoration(
    h: &Harness,
    cx: &mut TestAppContext,
) -> Option<nv_shell::tab_decorations::TabDecoration> {
    h.window
        .update(cx, |wb, _, cx| {
            let doc = wb.groups.active_doc().unwrap();
            wb.tab_decoration(doc, cx)
        })
        .unwrap()
}

fn check_disk(h: &Harness, cx: &mut TestAppContext) {
    h.window
        .update(cx, |wb, window, cx| {
            wb.check_documents_on_disk(None, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn a_deleted_file_keeps_its_tab_with_a_strikethrough_and_the_error_colour(cx: &mut TestAppContext) {
    use nv_shell::tab_decorations::TabDecoration;
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    assert_eq!(decoration(&h, cx), None);
    std::fs::remove_file(h.dir.join("a.txt")).unwrap();
    check_disk(&h, cx);
    assert_eq!(show(&h, cx), ">[*a.txt]");
    assert_eq!(
        decoration(&h, cx),
        Some(TabDecoration {
            color: Some("list.errorForeground"),
            strikethrough: true,
            badge: None,
            tooltip: Some("Deleted".into()),
        })
    );
}

#[gpui::test]
fn recreating_the_file_clears_the_deleted_marker(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    std::fs::remove_file(h.dir.join("a.txt")).unwrap();
    check_disk(&h, cx);
    assert!(decoration(&h, cx).is_some());
    h.file("a.txt", "back again");
    check_disk(&h, cx);
    assert_eq!(decoration(&h, cx), None);
}

fn set_user_settings(h: &Harness, cx: &mut TestAppContext, json: &str) {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, json).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
}

#[gpui::test]
fn close_on_file_delete_is_off_by_default_and_closes_a_clean_tab_when_on(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    std::fs::remove_file(h.dir.join("b.txt")).unwrap();
    check_disk(&h, cx);
    assert_eq!(
        show(&h, cx),
        ">[a.txt *b.txt]",
        "default false keeps the tab"
    );
    h.file("b.txt", "b.txt");
    check_disk(&h, cx);
    set_user_settings(&h, cx, r#"{ "workbench.editor.closeOnFileDelete": true }"#);
    std::fs::remove_file(h.dir.join("a.txt")).unwrap();
    check_disk(&h, cx);
    assert_eq!(show(&h, cx), ">[*b.txt]", "a clean deleted tab closes");
}

#[gpui::test]
fn close_on_file_delete_keeps_a_dirty_tab(cx: &mut TestAppContext) {
    let h = setup(cx);
    set_user_settings(&h, cx, r#"{ "workbench.editor.closeOnFileDelete": true }"#);
    open_all(&h, cx, &["a.txt"]);
    keys(&h, cx, "x");
    std::fs::remove_file(h.dir.join("a.txt")).unwrap();
    check_disk(&h, cx);
    assert_eq!(show(&h, cx), ">[*a.txt]");
    assert!(decoration(&h, cx).is_some_and(|d| d.strikethrough));
}

#[gpui::test]
fn a_read_only_deleted_file_reads_deleted_read_only(cx: &mut TestAppContext) {
    use nv_shell::tab_decorations::{Badge, TabDecoration};
    let h = setup(cx);
    let path = h.dir.join("bin.txt");
    std::fs::write(&path, [0xff, 0xfe, b'a', 0x80, b'\n']).unwrap();
    open_path(&h, cx, path.clone(), OpenMode::Pinned);
    assert_eq!(
        decoration(&h, cx).and_then(|d| d.tooltip),
        Some("Read-only".into())
    );
    std::fs::remove_file(&path).unwrap();
    check_disk(&h, cx);
    assert_eq!(
        decoration(&h, cx),
        Some(TabDecoration {
            color: Some("list.errorForeground"),
            strikethrough: true,
            badge: Some(Badge::Icon("lock-small")),
            tooltip: Some("Deleted, Read-only".into()),
        })
    );
}
