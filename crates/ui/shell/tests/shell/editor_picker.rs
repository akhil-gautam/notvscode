//! The editor switcher (Ctrl+Tab) and Show All Editors: row order, quick navigate, groups,
//! filtering, row buttons and the `edt` prefixes.
use crate::support;

use gpui::{Modifiers, TestAppContext, VisualTestContext};
use nv_command::Args;
use nv_workspace::OpenMode;
use support::{Harness, setup};

fn open_all(h: &Harness, cx: &mut TestAppContext, names: &[&str]) {
    for n in names {
        let path = h.file(n, n);
        h.window
            .update(cx, |wb, window, cx| {
                wb.open_path_with(path, OpenMode::Pinned, window, cx)
            })
            .unwrap();
        cx.run_until_parked();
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

fn modifiers(h: &Harness, cx: &mut TestAppContext, m: Modifiers) {
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_modifiers_change(m);
    vcx.run_until_parked();
}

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

/// (label, separator) of every row of the open quick input.
fn rows(h: &Harness, cx: &mut TestAppContext) -> Vec<(String, Option<String>)> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.quick
                .as_ref()
                .map(|q| {
                    q.picker
                        .read(cx)
                        .items()
                        .iter()
                        .map(|i| (i.label.clone(), i.separator.clone()))
                        .collect()
                })
                .unwrap_or_default()
        })
        .unwrap()
}

fn labels(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    rows(h, cx).into_iter().map(|r| r.0).collect()
}

fn active_row(h: &Harness, cx: &mut TestAppContext) -> Option<usize> {
    h.window
        .update(cx, |wb, _, cx| wb.quick.as_ref()?.picker.read(cx).active())
        .unwrap()
}

fn picker_open(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window.update(cx, |wb, _, _| wb.quick.is_some()).unwrap()
}

fn active_file(h: &Harness, cx: &mut TestAppContext) -> String {
    h.window
        .update(cx, |wb, _, _| {
            wb.active_document()
                .map(|d| d.file_name())
                .unwrap_or_default()
        })
        .unwrap()
}

/// The active group's tabs by most recent use.
fn mru(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, _| {
            wb.groups
                .active_group()
                .mru()
                .iter()
                .map(|d| wb.doc(*d).unwrap().file_name())
                .collect()
        })
        .unwrap()
}

#[gpui::test]
fn ctrl_tab_opens_the_picker_on_the_previous_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    keys(&h, cx, "ctrl-tab");
    assert_eq!(labels(&h, cx), ["c.txt", "b.txt", "a.txt"]);
    assert_eq!(active_row(&h, cx), Some(1));
}

#[gpui::test]
fn releasing_control_accepts_the_selected_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    keys(&h, cx, "ctrl-tab");
    modifiers(&h, cx, Modifiers::control());
    modifiers(&h, cx, Modifiers::default());
    assert!(!picker_open(&h, cx));
    assert_eq!(active_file(&h, cx), "b.txt");
    assert_eq!(mru(&h, cx), ["b.txt", "c.txt", "a.txt"]);
}

#[gpui::test]
fn pressing_tab_again_while_control_is_held_selects_the_next_row(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    keys(&h, cx, "ctrl-tab ctrl-tab");
    assert_eq!(active_row(&h, cx), Some(2));
    modifiers(&h, cx, Modifiers::default());
    assert_eq!(active_file(&h, cx), "a.txt");
    assert!(!picker_open(&h, cx));
}

#[gpui::test]
fn ctrl_shift_tab_opens_on_the_last_row(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    keys(&h, cx, "ctrl-shift-tab");
    assert_eq!(active_row(&h, cx), Some(2));
    modifiers(&h, cx, Modifiers::default());
    assert_eq!(active_file(&h, cx), "a.txt");
}

#[gpui::test]
fn escape_cancels_without_changing_the_active_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    keys(&h, cx, "ctrl-tab");
    keys(&h, cx, "escape");
    assert!(!picker_open(&h, cx));
    modifiers(&h, cx, Modifiers::control());
    modifiers(&h, cx, Modifiers::default());
    assert_eq!(active_file(&h, cx), "c.txt");
    assert_eq!(mru(&h, cx), ["c.txt", "b.txt", "a.txt"]);
}

#[gpui::test]
fn the_order_is_by_recent_use_not_by_tab_position(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt", "d.txt"]);
    activate(&h, cx, "a.txt");
    activate(&h, cx, "c.txt");
    keys(&h, cx, "ctrl-tab");
    assert_eq!(labels(&h, cx), ["c.txt", "a.txt", "d.txt", "b.txt"]);
}

/// Groups `[a b] [c]`, the first active.
fn two_groups(h: &Harness, cx: &mut TestAppContext) {
    open_all(h, cx, &["c.txt"]);
    keys(h, cx, "cmd-\\");
    keys(h, cx, "cmd-1");
    activate(h, cx, "c.txt");
    keys(h, cx, "cmd-w");
}

#[gpui::test]
fn show_all_editors_lists_every_group_by_appearance_with_group_separators(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    run(&h, cx, "workbench.action.showAllEditors");
    assert_eq!(
        rows(&h, cx),
        [("a.txt".into(), None), ("b.txt".into(), None)],
        "one group, no separator"
    );
    keys(&h, cx, "escape");
    two_groups(&h, cx);
    run(&h, cx, "workbench.action.showAllEditors");
    let shown = rows(&h, cx);
    let names: Vec<_> = shown.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(names, ["a.txt", "b.txt", "c.txt"], "{shown:?}");
    assert_eq!(shown[0].1.as_deref(), Some("Group 1"));
    assert_eq!(shown[1].1, None);
    assert_eq!(shown[2].1.as_deref(), Some("Group 2"));
}

#[gpui::test]
fn typing_filters_the_rows_with_the_fuzzy_scorer(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["alpha.txt", "beta.txt", "gamma.txt"]);
    run(&h, cx, "workbench.action.showAllEditors");
    keys(&h, cx, "g a m");
    assert_eq!(labels(&h, cx), ["gamma.txt"]);
    assert_eq!(active_row(&h, cx), Some(0));
}

#[gpui::test]
fn a_preview_tab_is_italic_and_a_dirty_one_has_its_close_button_always_visible(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    let path = h.file("p.txt", "p");
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_path_with(path, OpenMode::Preview, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    activate(&h, cx, "a.txt");
    keys(&h, cx, "x");
    run(&h, cx, "workbench.action.showAllEditors");
    let items = h
        .window
        .update(cx, |wb, _, cx| {
            wb.quick.as_ref().unwrap().picker.read(cx).items().to_vec()
        })
        .unwrap();
    assert_eq!(items.len(), 2);
    assert!(!items[0].italic, "a.txt is pinned");
    assert!(items[1].italic, "p.txt is a preview");
    let close = |i: usize| items[i].button.clone().unwrap();
    assert_eq!(close(1).tooltip, "Close Editor");
    assert_eq!(close(1).glyph.character, '\u{ea76}', "codicon close");
    assert_eq!(close(0).glyph.character, '\u{ea71}', "codicon close-dirty");
}

#[gpui::test]
fn a_deleted_file_row_is_struck_through(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    std::fs::remove_file(h.dir.join("a.txt")).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.check_documents_on_disk(None, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    run(&h, cx, "workbench.action.showAllEditors");
    let struck: Vec<bool> = h
        .window
        .update(cx, |wb, _, cx| {
            let p = wb.quick.as_ref().unwrap().picker.read(cx);
            p.items().iter().map(|i| i.strikethrough).collect()
        })
        .unwrap();
    assert_eq!(struck, [true, false]);
}

#[gpui::test]
fn the_close_button_closes_the_editor_and_keeps_the_picker_open(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    run(&h, cx, "workbench.action.showAllEditors");
    h.click(cx, "palette-row-1-button");
    assert!(picker_open(&h, cx), "the picker stays");
    assert_eq!(labels(&h, cx), ["a.txt", "c.txt"]);
    assert_eq!(h.tabs(cx), 2);
}

#[gpui::test]
fn the_close_button_of_an_edt_row_in_the_command_palette_closes_the_editor(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    keys(&h, cx, "cmd-p");
    keys(&h, cx, "e d t space");
    assert_eq!(labels(&h, cx), ["a.txt", "b.txt", "c.txt"]);
    h.click(cx, "palette-row-1-button");
    assert!(picker_open(&h, cx), "the picker stays");
    assert_eq!(labels(&h, cx), ["a.txt", "c.txt"]);
    assert_eq!(h.tabs(cx), 2);
}

#[gpui::test]
fn an_empty_filter_result_shows_no_matching_editors(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    run(&h, cx, "workbench.action.showAllEditors");
    keys(&h, cx, "z z z");
    assert_eq!(labels(&h, cx), ["No matching editors"]);
    keys(&h, cx, "enter");
    assert!(picker_open(&h, cx) || active_file(&h, cx) == "a.txt");
}

#[gpui::test]
fn the_prefixes_edt_edt_active_and_edt_mru_work_from_the_command_palette_input(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    activate(&h, cx, "a.txt");
    run(&h, cx, "workbench.action.showAllEditorsByMostRecentlyUsed");
    let by_command = labels(&h, cx);
    assert_eq!(by_command, ["a.txt", "c.txt", "b.txt"]);
    keys(&h, cx, "escape");
    keys(&h, cx, "cmd-p");
    keys(&h, cx, "e d t space m r u space");
    assert_eq!(labels(&h, cx), by_command);
    keys(&h, cx, "escape");
    keys(&h, cx, "cmd-p");
    keys(&h, cx, "e d t space");
    assert_eq!(labels(&h, cx), ["a.txt", "b.txt", "c.txt"], "by appearance");
    keys(&h, cx, "escape");
    keys(&h, cx, "cmd-p");
    keys(&h, cx, "e d t space a c t i v e space");
    assert_eq!(labels(&h, cx), by_command, "the active group by recent use");
}

#[gpui::test]
fn ctrl_tab_does_nothing_in_an_empty_group(cx: &mut TestAppContext) {
    let h = setup(cx);
    assert!(h.context_true(cx, "activeEditorGroupEmpty"));
    assert_eq!(h.resolves(cx, "ctrl-tab"), None);
    keys(&h, cx, "ctrl-tab");
    assert!(!picker_open(&h, cx));
}

#[gpui::test]
fn the_picker_keys_resolve_in_the_picker_context(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    assert_eq!(
        h.resolves(cx, "ctrl-tab").as_deref(),
        Some("workbench.action.quickOpenPreviousRecentlyUsedEditorInGroup")
    );
    run(&h, cx, "workbench.action.showAllEditors");
    assert!(h.context_true(cx, "inEditorsPicker"));
    assert_eq!(
        h.resolves(cx, "ctrl-tab").as_deref(),
        Some("workbench.action.quickOpenNavigateNextInEditorPicker")
    );
    assert_eq!(
        h.resolves(cx, "ctrl-shift-tab").as_deref(),
        Some("workbench.action.quickOpenNavigatePreviousInEditorPicker")
    );
    keys(&h, cx, "escape");
    assert!(!h.context_true(cx, "inEditorsPicker"));
}

#[gpui::test]
fn the_all_mru_order_follows_activation_across_groups(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    two_groups(&h, cx);
    activate(&h, cx, "a.txt");
    keys(&h, cx, "cmd-2");
    run(&h, cx, "workbench.action.showAllEditorsByMostRecentlyUsed");
    let names: Vec<_> = rows(&h, cx).into_iter().map(|r| r.0).collect();
    assert_eq!(names, ["c.txt", "a.txt", "b.txt"]);
}
