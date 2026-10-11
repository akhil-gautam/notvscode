//! The compare commands (VS Code's `fileActions`): with saved, clipboard, another file,
//! two new untitled files, and the Explorer's select-for-compare pair.
mod support;

use gpui::{ClipboardItem, TestAppContext};
use nv_shell::compare::{compare_with_clipboard_title, compare_with_saved_title};
use support::Harness;

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

/// The active tab's label and, when it is a diff, its panes' texts.
fn active(h: &Harness, cx: &mut TestAppContext) -> (String, Option<(String, String)>) {
    h.window
        .update(cx, |wb, _, cx| {
            let doc = wb.active_document().expect("a tab");
            let panes = doc.diff.as_ref().map(|d| {
                let d = d.editor.read(cx);
                (
                    d.original.read(cx).editor().text(),
                    d.modified.read(cx).editor().text(),
                )
            });
            (doc.file_name(), panes)
        })
        .unwrap()
}

fn groups(h: &Harness, cx: &mut TestAppContext) -> usize {
    h.window
        .update(cx, |wb, _, _| wb.groups.groups().len())
        .unwrap()
}

fn diffs(h: &Harness, cx: &mut TestAppContext) -> usize {
    h.window
        .update(cx, |wb, _, _| {
            wb.documents.iter().filter(|d| d.diff.is_some()).count()
        })
        .unwrap()
}

fn dirty_tabs(h: &Harness, cx: &mut TestAppContext) -> usize {
    h.window
        .update(cx, |wb, _, cx| {
            wb.documents.iter().filter(|d| d.is_dirty(cx)).count()
        })
        .unwrap()
}

#[test]
fn the_titles_are_the_bundles() {
    assert_eq!(
        compare_with_saved_title("a.rs"),
        "a.rs (in file) \u{2194} a.rs"
    );
    assert_eq!(
        compare_with_clipboard_title("a.rs"),
        "Clipboard \u{2194} a.rs"
    );
}

#[gpui::test]
fn compare_with_saved_diffs_disk_text_against_the_buffer_with_the_bundle_label(
    cx: &mut TestAppContext,
) {
    let h = support::setup(cx);
    let p = h.file("a.rs", "one\ntwo\n");
    h.open(cx, &p);
    cx.simulate_input(h.any, "X");
    run(&h, cx, "workbench.files.action.compareWithSaved");
    let (label, panes) = active(&h, cx);
    assert_eq!(label, "a.rs (in file) \u{2194} a.rs");
    let (original, modified) = panes.expect("a diff");
    assert!(
        original.contains("one") && !original.contains("Xone"),
        "{original:?}"
    );
    assert!(modified.contains("Xone"), "{modified:?}");
    // The disk is untouched.
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "one\ntwo\n");
}

#[gpui::test]
fn compare_with_saved_is_available_for_a_clean_file_too(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let p = h.file("a.rs", "one\ntwo\n");
    h.open(cx, &p);
    assert!(
        nv_shell::palette_commands::when_of("workbench.files.action.compareWithSaved").is_none(),
        "registered with no `when`"
    );
    run(&h, cx, "workbench.files.action.compareWithSaved");
    let (_, panes) = active(&h, cx);
    let (original, modified) = panes.expect("a diff");
    assert_eq!(original, modified);
}

#[gpui::test]
fn compare_with_saved_on_an_untitled_document_does_nothing(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    run(&h, cx, "workbench.action.files.newUntitledFile");
    run(&h, cx, "workbench.files.action.compareWithSaved");
    assert_eq!(diffs(&h, cx), 0);
    assert_eq!(active(&h, cx).0, "Untitled-1");
}

#[gpui::test]
fn compare_with_clipboard_puts_the_clipboard_on_the_left_with_the_label(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let p = h.file("a.rs", "one\n");
    h.open(cx, &p);
    cx.write_to_clipboard(ClipboardItem::new_string("x".into()));
    run(&h, cx, "workbench.files.action.compareWithClipboard");
    let (label, panes) = active(&h, cx);
    assert_eq!(label, "Clipboard \u{2194} a.rs");
    let (original, modified) = panes.unwrap();
    assert!(
        original.contains('x') && !original.contains("one"),
        "{original:?}"
    );
    assert!(modified.contains("one"), "{modified:?}");
}

#[gpui::test]
fn the_clipboard_side_is_never_written_to_disk_and_is_not_dirty(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let p = h.file("a.rs", "one\n");
    h.open(cx, &p);
    cx.write_to_clipboard(ClipboardItem::new_string("clip".into()));
    let before: Vec<_> = std::fs::read_dir(&h.dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    run(&h, cx, "workbench.files.action.compareWithClipboard");
    assert_eq!(dirty_tabs(&h, cx), 0);
    let mut after: Vec<_> = std::fs::read_dir(&h.dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    let mut before = before;
    before.sort();
    after.sort();
    assert_eq!(before, after, "no file appeared");
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "one\n");
}

#[gpui::test]
fn compare_with_clipboard_works_for_an_untitled_document(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    run(&h, cx, "workbench.action.files.newUntitledFile");
    cx.simulate_input(h.any, "typed");
    cx.write_to_clipboard(ClipboardItem::new_string("clip".into()));
    run(&h, cx, "workbench.files.action.compareWithClipboard");
    let (label, panes) = active(&h, cx);
    let (original, modified) = panes.unwrap();
    assert!(label.starts_with("Clipboard \u{2194} "), "{label}");
    assert!(original.contains("clip"));
    assert!(modified.contains("typed"));
}

#[gpui::test]
fn compare_new_untitled_text_files_opens_two_untitled_documents_side_by_side(
    cx: &mut TestAppContext,
) {
    let h = support::setup(cx);
    run(&h, cx, "workbench.files.action.compareNewUntitledTextFiles");
    let names: Vec<Option<u32>> = h
        .window
        .update(cx, |wb, _, _| {
            wb.documents.iter().map(|d| d.untitled).collect()
        })
        .unwrap();
    assert_eq!(names, [Some(1), Some(2)]);
    assert_eq!(groups(&h, cx), 2);
}

#[gpui::test]
fn select_for_compare_sets_the_context_key_and_compare_with_selected_puts_the_remembered_file_on_the_left(
    cx: &mut TestAppContext,
) {
    let h = support::setup(cx);
    let a = h.file("a.rs", "left\n");
    let b = h.file("b.rs", "right\n");
    assert!(!h.context_true(cx, "resourceSelectedForCompare"));
    h.window
        .update(cx, |wb, _, cx| wb.select_for_compare(a.clone(), cx))
        .unwrap();
    assert!(h.context_true(cx, "resourceSelectedForCompare"));
    h.window
        .update(cx, |wb, window, cx| {
            wb.compare_with_selected(b.clone(), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let (label, panes) = active(&h, cx);
    assert_eq!(label, "a.rs \u{2194} b.rs");
    let (original, modified) = panes.unwrap();
    assert!(original.contains("left") && modified.contains("right"));
}

#[gpui::test]
fn compare_selected_diffs_two_selected_files_in_selection_order(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let a = h.file("a.rs", "first\n");
    let b = h.file("b.rs", "second\n");
    h.window
        .update(cx, |wb, window, cx| {
            wb.compare_two(b.clone(), a.clone(), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let (label, panes) = active(&h, cx);
    assert_eq!(label, "b.rs \u{2194} a.rs");
    let (original, modified) = panes.unwrap();
    assert!(original.contains("second") && modified.contains("first"));
}

#[gpui::test]
fn compare_file_with_puts_the_active_file_on_the_left_and_the_picked_one_on_the_right(
    cx: &mut TestAppContext,
) {
    let h = support::setup(cx);
    let a = h.file("a.rs", "active\n");
    let _b = h.file("b.rs", "picked\n");
    h.open(cx, &a);
    // The folder's file list.
    support::git::open_folder(&h, cx, &h.dir.clone());
    h.open(cx, &a);
    run(&h, cx, "workbench.files.action.compareFileWith");
    assert!(h.window.update(cx, |wb, _, _| wb.quick.is_some()).unwrap());
    cx.simulate_input(h.any, "b.rs");
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    let (label, panes) = active(&h, cx);
    assert_eq!(label, "a.rs \u{2194} b.rs");
    let (original, modified) = panes.unwrap();
    assert!(original.contains("active") && modified.contains("picked"));
}

#[gpui::test]
fn the_git_diff_sides_still_behave(cx: &mut TestAppContext) {
    use support::git::{changed_repo, open_folder};
    let h = support::setup(cx);
    changed_repo(&h, cx);
    h.click(cx, "scm-row-3");
    let (label, panes) = active(&h, cx);
    assert!(label.contains("(Working Tree)"), "{label}");
    assert!(panes.is_some());
    let _ = open_folder;
}

#[gpui::test]
fn cmd_k_c_and_cmd_k_d_are_bound_and_listed_in_the_palette(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let p = h.file("a.rs", "one\n");
    h.open(cx, &p);
    cx.write_to_clipboard(ClipboardItem::new_string("x".into()));
    cx.simulate_keystrokes(h.any, "cmd-k c");
    cx.run_until_parked();
    assert_eq!(active(&h, cx).0, "Clipboard \u{2194} a.rs");
    h.open(cx, &p);
    cx.simulate_keystrokes(h.any, "cmd-k d");
    cx.run_until_parked();
    assert_eq!(active(&h, cx).0, "a.rs (in file) \u{2194} a.rs");
    // And the palette lists the four.
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    cx.simulate_input(h.any, "compare active");
    let labels: Vec<String> = h
        .window
        .update(cx, |wb, _, cx| {
            wb.quick
                .as_ref()
                .unwrap()
                .picker
                .read(cx)
                .items()
                .iter()
                .map(|i| i.label.clone())
                .collect()
        })
        .unwrap();
    for want in [
        "File: Compare Active File with Clipboard",
        "File: Compare Active File with Saved",
        "File: Compare Active File With...",
    ] {
        assert!(labels.iter().any(|l| l == want), "{want}: {labels:?}");
    }
}
