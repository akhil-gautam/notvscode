//! The References view (shift+alt+F12, Find All Implementations) over the fake server.
use crate::support;

use gpui::TestAppContext;
use nv_shell::references_view::RefRow;
use support::Harness;
use support::fake::{marked, ready, setup, until};

fn cursor_at(h: &Harness, cx: &mut TestAppContext, offset: usize) {
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(
                        offset,
                    )))
                })
            });
        })
        .unwrap();
}

fn keys(h: &Harness, cx: &mut TestAppContext, keys: &str) {
    cx.simulate_keystrokes(h.any, keys);
    cx.run_until_parked();
}

fn command(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

/// The view's title, message, rows with their labels, and selection.
type ViewState = (
    String,
    Option<String>,
    Vec<(RefRow, String)>,
    Option<RefRow>,
);

fn view(h: &Harness, cx: &mut TestAppContext) -> ViewState {
    h.window
        .update(cx, |wb, _, _| {
            let v = wb.references_view().expect("the view is active");
            let rows = v.rows().into_iter().map(|r| (r, v.label(r))).collect();
            (v.title().to_string(), v.message(), rows, v.selected())
        })
        .unwrap()
}

fn has_message(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window
        .update(cx, |wb, _, _| {
            wb.references_view().is_some_and(|v| v.message().is_some())
        })
        .unwrap()
}

/// b.rs `use foo`, then a.rs `fn foo / foo` active with the cursor on the second `foo`.
fn two_files(cx: &mut TestAppContext) -> Harness {
    let h = setup(cx, &[]);
    let b = h.file("b.rs", "use foo\n");
    let a = h.file("a.rs", "fn foo\nfoo\n");
    h.open(cx, &b);
    h.open(cx, &a);
    ready(&h, cx);
    cursor_at(&h, cx, 8);
    h
}

#[gpui::test]
fn find_all_references_lists_the_files_with_the_nearest_expanded_and_selected(
    cx: &mut TestAppContext,
) {
    let h = two_files(cx);
    assert!(h.bounds(cx, "activity-references").is_none());
    keys(&h, cx, "shift-alt-f12");
    until(cx, "the result", |cx| has_message(&h, cx));
    let (title, message, rows, selected) = view(&h, cx);
    assert_eq!(title, "References");
    assert_eq!(message.as_deref(), Some("3 results in 2 files"));
    assert_eq!(
        rows,
        vec![
            (RefRow::File(0), "a.rs".to_string()),
            (RefRow::Reference(0), "fn foo".to_string()),
            (RefRow::Reference(1), "foo".to_string()),
            (RefRow::File(1), "b.rs".to_string()),
        ]
    );
    assert_eq!(selected, Some(RefRow::Reference(1)));
    assert!(h.context_true(cx, "reference-list.isActive"));
    assert!(h.context_true(cx, "reference-list.hasResult"));
    assert!(h.context_true(cx, "references-view.canNavigate"));
    assert!(h.bounds(cx, "references-view").is_some());
    assert!(h.bounds(cx, "activity-references").is_some());
    assert!(h.bounds(cx, "references-refresh").is_some());
    // A click on a collapsed file expands it.
    h.assert_row_fills(
        cx,
        "references-row-3",
        "references-view",
        nv_shell::layout::LIST_ROW_INSET,
    );
    h.click(cx, "references-row-3");
    let (_, _, rows, selected) = view(&h, cx);
    assert_eq!(rows.len(), 5);
    assert_eq!(rows[4], (RefRow::Reference(2), "use foo".to_string()));
    assert_eq!(selected, Some(RefRow::File(1)));
}

#[gpui::test]
fn f4_walks_the_locations_from_the_selection_and_opens_them(cx: &mut TestAppContext) {
    let h = two_files(cx);
    keys(&h, cx, "shift-alt-f12");
    until(cx, "the result", |cx| has_message(&h, cx));
    keys(&h, cx, "f4");
    until(cx, "b.rs", |cx| marked(&h, cx) == "use |foo\n");
    let (_, _, rows, selected) = view(&h, cx);
    assert_eq!(selected, Some(RefRow::Reference(2)));
    assert_eq!(rows.len(), 5, "the location's file expanded");
    assert!(
        h.context_true(cx, "editorTextFocus"),
        "the editor has the focus"
    );
    keys(&h, cx, "shift-f4");
    until(cx, "back in a.rs", |cx| marked(&h, cx) == "fn foo\n|foo\n");
    keys(&h, cx, "shift-f4");
    until(cx, "the first", |cx| marked(&h, cx) == "fn |foo\nfoo\n");
}

#[gpui::test]
fn the_keyboard_moves_through_the_tree_and_enter_opens(cx: &mut TestAppContext) {
    let h = two_files(cx);
    keys(&h, cx, "shift-alt-f12");
    until(cx, "the result", |cx| has_message(&h, cx));
    keys(&h, cx, "up");
    assert_eq!(view(&h, cx).3, Some(RefRow::Reference(0)));
    keys(&h, cx, "left");
    assert_eq!(view(&h, cx).3, Some(RefRow::File(0)));
    keys(&h, cx, "left");
    assert_eq!(view(&h, cx).2.len(), 2, "both files collapsed");
    keys(&h, cx, "right");
    keys(&h, cx, "down");
    keys(&h, cx, "enter");
    until(cx, "the first location", |cx| {
        marked(&h, cx) == "fn |foo\nfoo\n"
    });
    assert!(h.context_true(cx, "editorTextFocus"));
}

#[gpui::test]
fn clear_empties_the_view_and_refresh_searches_again(cx: &mut TestAppContext) {
    let h = two_files(cx);
    keys(&h, cx, "shift-alt-f12");
    until(cx, "the result", |cx| has_message(&h, cx));
    h.click(cx, "references-clear");
    let (title, message, rows, _) = view(&h, cx);
    assert_eq!(title, "References");
    assert_eq!(message.as_deref(), Some("No results."));
    assert!(rows.is_empty());
    assert!(!h.context_true(cx, "reference-list.hasResult"));
    assert!(h.context_true(cx, "reference-list.isActive"));
    assert!(h.bounds(cx, "references-refresh").is_none());
    // F4 is Search's again (nothing to walk here).
    keys(&h, cx, "f4");
    assert_eq!(marked(&h, cx), "fn foo\nf|oo\n");
    // Another search, then Refresh runs it again.
    h.click(cx, "activity-references");
    assert!(
        h.bounds(cx, "references-view").is_none(),
        "a click on the shown view hides the side bar"
    );
    command(&h, cx, "references-view.findReferences");
    until(cx, "the result", |cx| view(&h, cx).2.len() == 4);
    h.click(cx, "references-refresh");
    until(cx, "the result again", |cx| {
        view(&h, cx).1.as_deref() == Some("3 results in 2 files")
    });
}

#[gpui::test]
fn find_all_implementations_titles_the_view_and_empty_says_no_results(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "struct Foo\nimpl Foo\nFoo\n \n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 21);
    command(&h, cx, "references-view.findImplementations");
    until(cx, "the result", |cx| has_message(&h, cx));
    let (title, message, rows, selected) = view(&h, cx);
    assert_eq!(title, "References: Implementations");
    assert_eq!(message.as_deref(), Some("1 result in 1 file"));
    assert_eq!(rows[1], (RefRow::Reference(0), "impl Foo".to_string()));
    // Nothing at the cursor: the first location of the file.
    assert_eq!(selected, Some(RefRow::Reference(0)));
    // No word at the cursor.
    cursor_at(&h, cx, 24);
    command(&h, cx, "references-view.findReferences");
    until(cx, "no result", |cx| {
        view(&h, cx).1.as_deref() == Some("No results.")
    });
    assert_eq!(view(&h, cx).0, "References");
}

fn label(h: &Harness, cx: &mut TestAppContext, row: RefRow) -> String {
    h.window
        .update(cx, |wb, _, _| wb.references_view().unwrap().label(row))
        .unwrap()
}

#[gpui::test]
fn files_that_are_not_open_fill_in_their_previews_when_read_in_the_background(
    cx: &mut TestAppContext,
) {
    let h = setup(cx, &["--scan-siblings"]);
    let a = h.file("a.rs", "fn foo\nfoo\n");
    h.file("b.rs", "use foo\n");
    // Over the size a preview reads: its location is listed, without a line.
    let big = h.file("big.rs", "foo\n");
    std::fs::OpenOptions::new()
        .append(true)
        .open(&big)
        .unwrap()
        .set_len(nv_shell::peek::MAX_PREVIEW_BYTES + 1)
        .unwrap();
    h.open(cx, &a);
    ready(&h, cx);
    cursor_at(&h, cx, 8);
    keys(&h, cx, "shift-alt-f12");
    until(cx, "the result", |cx| has_message(&h, cx));
    let (_, message, _, _) = view(&h, cx);
    assert_eq!(message.as_deref(), Some("4 results in 3 files"));
    // The open file's lines are there at once; b.rs's arrive once it is read.
    assert_eq!(label(&h, cx, RefRow::Reference(0)), "fn foo");
    until(cx, "b.rs's line", |cx| {
        label(&h, cx, RefRow::Reference(2)) == "use foo"
    });
    assert_eq!(label(&h, cx, RefRow::Reference(3)), "");
}

#[gpui::test]
fn clear_and_refresh_are_in_the_palette_while_the_view_has_a_result(cx: &mut TestAppContext) {
    let h = two_files(cx);
    let listed = |cx: &mut TestAppContext| -> Vec<String> {
        keys(&h, cx, "cmd-shift-p");
        cx.simulate_input(h.any, "references: ");
        let labels = h
            .window
            .update(cx, |wb, _, cx| {
                let p = wb.quick.as_ref().unwrap().picker.read(cx);
                p.items().iter().map(|i| i.label.clone()).collect()
            })
            .unwrap();
        keys(&h, cx, "escape");
        labels
    };
    let before = listed(cx);
    assert!(
        !before.iter().any(|l| l == "References: Clear"),
        "{before:?}"
    );
    keys(&h, cx, "shift-alt-f12");
    until(cx, "the result", |cx| has_message(&h, cx));
    let after = listed(cx);
    assert!(after.iter().any(|l| l == "References: Clear"), "{after:?}");
    assert!(
        after.iter().any(|l| l == "References: Refresh"),
        "{after:?}"
    );
}

#[gpui::test]
fn the_references_view_counts_as_the_side_bar_for_the_side_bar_focus_key(cx: &mut TestAppContext) {
    // F6 and Cmd+0 already treat the References view as the side bar (`focused_part`); the
    // `sideBarFocus` key (what `sideBarFocus`-gated bindings read) must agree.
    let h = two_files(cx);
    assert!(
        !h.context_true(cx, "sideBarFocus"),
        "the editor has the focus"
    );
    keys(&h, cx, "shift-alt-f12");
    until(cx, "the result", |cx| has_message(&h, cx));
    assert!(h.context_true(cx, "sideBarFocus"), "the view has the focus");
    command(&h, cx, "workbench.action.focusActiveEditorGroup");
    assert!(!h.context_true(cx, "sideBarFocus"), "and gives it back");
}
