//! The Problems view, the panel tab's badge and the status bar's problems item.
use crate::support;

use gpui::TestAppContext;
use nv_shell::panel::PanelView;
use nv_shell::problems::{ProblemRow, line_col};
use support::fake::{counts, marked, setup, until};

#[gpui::test]
fn problems_list_files_and_markers_and_open_them(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "fine\nsome warning here\nan error\n");
    let b = h.file("b.rs", "info\n");
    h.open(cx, &a);
    h.open(cx, &b);
    until(cx, "diagnostics", |cx| counts(&h, cx).total() == 3);
    let rows = h.window.update(cx, |wb, _, _| wb.problem_rows()).unwrap();
    assert_eq!(
        rows,
        vec![
            ProblemRow::File(a.clone()),
            ProblemRow::Marker(a.clone(), 0),
            ProblemRow::Marker(a.clone(), 1),
            ProblemRow::File(b.clone()),
            ProblemRow::Marker(b.clone(), 0),
        ],
        "a.rs has the error, so it comes first; its error before its warning"
    );
    // The status bar's item toggles the Problems view; its tab shows the count.
    h.click(cx, "status-problems");
    let (visible, view) = h
        .window
        .update(cx, |wb, _, _| (wb.panel_visible, wb.panel_view))
        .unwrap();
    assert!(visible);
    assert_eq!(view, PanelView::Problems);
    assert!(h.bounds(cx, "panel-badge-problems").is_some());
    assert!(h.bounds(cx, "problem-row-1").is_some(), "the tree is drawn");
    // A marker row opens its file at the problem.
    h.assert_row_fills(
        cx,
        "problem-row-2",
        "problems-view",
        nv_shell::layout::LIST_ROW_INSET,
    );
    h.click(cx, "problem-row-2");
    cx.run_until_parked();
    assert_eq!(
        marked(&h, cx),
        "fine\nsome «warning|» here\nan error\n",
        "a.rs is active with the warning selected"
    );
    // A file row collapses its markers.
    h.click(cx, "problem-row-0");
    let rows = h.window.update(cx, |wb, _, _| wb.problem_rows()).unwrap();
    assert_eq!(rows.len(), 3);
    h.click(cx, "status-problems");
    assert!(!h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
}

#[gpui::test]
fn without_problems_the_view_says_so_and_the_tab_has_no_badge(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "fine\n");
    h.open(cx, &a);
    cx.simulate_keystrokes(h.any, "shift-cmd-m");
    cx.run_until_parked();
    assert!(h.bounds(cx, "panel-badge-problems").is_none());
    assert!(h.bounds(cx, "problems-view").is_none());
    assert!(h.bounds(cx, "panel-body").is_some());
}

#[test]
fn positions_read_like_vs_code() {
    use nv_lsp::lsp::{Position, Range};
    let r = Range::new(Position::new(0, 4), Position::new(0, 9));
    assert_eq!(line_col(&r), "[Ln 1, Col 5]");
}

#[gpui::test]
fn the_view_sorts_once_per_change_of_the_diagnostics(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "an error\n");
    h.open(cx, &a);
    until(cx, "diagnostics", |cx| counts(&h, cx).total() == 1);
    let sorts = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| {
                // Every way the view reads its rows, several times over.
                for _ in 0..5 {
                    let rows = wb.problem_rows();
                    assert_eq!(rows.len(), 2);
                }
                wb.problems.sorts.get()
            })
            .unwrap()
    };
    let first = sorts(cx);
    assert_eq!(sorts(cx), first, "the same diagnostics sort again");
    // Folding a file changes the rows, not the sorted files.
    h.click(cx, "status-problems");
    h.click(cx, "problem-row-0");
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.problem_rows().len())
            .unwrap(),
        1
    );
    assert_eq!(sorts_now(&h, cx), first);
    // New diagnostics do.
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    ed.apply_edits(&[nv_text::TextEdit {
                        range: 0..0,
                        new_text: "error ".into(),
                    }])
                    .unwrap()
                })
            })
        })
        .unwrap();
    until(cx, "new diagnostics", |cx| sorts_now(&h, cx) > first);
}

fn sorts_now(h: &support::Harness, cx: &mut TestAppContext) -> u32 {
    h.window
        .update(cx, |wb, _, _| {
            wb.problem_rows();
            wb.problems.sorts.get()
        })
        .unwrap()
}
