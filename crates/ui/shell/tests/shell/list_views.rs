//! The Changes tree, the Problems tree and the terminal tabs are lists of the list service:
//! `list.*` acts on whichever of them has the focus and `listFocus` holds there.
use crate::support;

use gpui::TestAppContext;
use nv_scm::GroupKind;
use nv_shell::problems::ProblemRow;
use support::{Harness, git::changed_repo};

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn scm_focus(h: &Harness, cx: &mut TestAppContext) -> (Option<GroupKind>, Option<String>) {
    h.window
        .update(cx, |wb, _, _| {
            let v = wb.scm.view.as_ref().unwrap();
            (
                v.selected_group,
                v.selected
                    .as_ref()
                    .map(|(_, p)| p.file_name().unwrap().to_string_lossy().into_owned()),
            )
        })
        .unwrap()
}

#[gpui::test]
fn the_changes_tree_takes_the_list_commands(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    changed_repo(&h, cx);
    // Rows: 0 Staged Changes, 1 c.txt, 2 Changes, 3 a.txt, 4 b.txt, 5 d/e.txt.
    assert!(!h.context_true(cx, "listFocus"));
    h.click(cx, "scm-row-3");
    assert!(
        h.context_true(cx, "listFocus"),
        "the Changes list owns the keyboard"
    );
    assert_eq!(scm_focus(&h, cx).1.as_deref(), Some("a.txt"));
    run(&h, cx, "list.focusDown");
    assert_eq!(scm_focus(&h, cx).1.as_deref(), Some("b.txt"));
    run(&h, cx, "list.focusLast");
    assert_eq!(scm_focus(&h, cx).1.as_deref(), Some("e.txt"));
    run(&h, cx, "list.focusFirst");
    assert_eq!(
        scm_focus(&h, cx),
        (Some(GroupKind::Index), None),
        "group rows take the focus"
    );
    run(&h, cx, "list.collapse");
    assert_eq!(
        h.window.update(cx, |wb, _, _| wb.scm_rows().len()).unwrap(),
        5
    );
    run(&h, cx, "list.expand");
    assert_eq!(
        h.window.update(cx, |wb, _, _| wb.scm_rows().len()).unwrap(),
        6
    );
    // Left on a file goes to its group.
    run(&h, cx, "list.focusDown");
    run(&h, cx, "list.collapse");
    assert_eq!(scm_focus(&h, cx), (Some(GroupKind::Index), None));
    // Enter on a file opens it.
    run(&h, cx, "list.focusDown");
    run(&h, cx, "list.select");
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.active_document().is_some())
            .unwrap()
    );
}

#[gpui::test]
fn the_problems_tree_takes_the_list_commands(cx: &mut TestAppContext) {
    let h = support::fake::setup(cx, &[]);
    let a = h.file("a.rs", "fine\nsome warning here\nan error\n");
    h.open(cx, &a);
    support::fake::until(cx, "diagnostics", |cx| {
        support::fake::counts(&h, cx).total() == 2
    });
    h.click(cx, "status-problems");
    h.click(cx, "problem-row-0");
    assert!(h.context_true(cx, "listFocus"), "a click focuses the tree");
    // The click folded the file; Right opens it again.
    run(&h, cx, "list.expand");
    run(&h, cx, "list.focusDown");
    let selected = h
        .window
        .update(cx, |wb, _, _| wb.problems.selected.clone())
        .unwrap();
    assert_eq!(selected, Some((a.clone(), Some(0))));
    run(&h, cx, "list.focusLast");
    let selected = h
        .window
        .update(cx, |wb, _, _| wb.problems.selected.clone())
        .unwrap();
    assert_eq!(selected, Some((a.clone(), Some(1))));
    // Left on a problem goes to its file; again, it folds.
    run(&h, cx, "list.collapse");
    run(&h, cx, "list.collapse");
    let rows = h.window.update(cx, |wb, _, _| wb.problem_rows()).unwrap();
    assert_eq!(rows, vec![ProblemRow::File(a.clone())]);
    run(&h, cx, "list.expand");
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.problem_rows().len())
            .unwrap(),
        3
    );
}

#[gpui::test]
fn the_terminal_tabs_take_the_list_commands(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    run(&h, cx, "workbench.action.terminal.new");
    run(&h, cx, "workbench.action.terminal.new");
    let ids: Vec<u32> = h
        .window
        .update(cx, |wb, _, _| wb.terminals.all().map(|i| i.id).collect())
        .unwrap();
    assert_eq!(ids.len(), 2);
    assert!(!h.context_true(cx, "listFocus"));
    run(&h, cx, "workbench.action.terminal.focusTabs");
    assert!(
        h.context_true(cx, "listFocus"),
        "the tabs list owns the keyboard"
    );
    let cursor = |h: &Harness, cx: &mut TestAppContext| {
        h.window.update(cx, |wb, _, _| wb.tabs_cursor).unwrap()
    };
    assert_eq!(cursor(&h, cx), Some(ids[1]), "on the active terminal");
    run(&h, cx, "list.focusUp");
    assert_eq!(cursor(&h, cx), Some(ids[0]));
    run(&h, cx, "list.focusUp");
    assert_eq!(cursor(&h, cx), Some(ids[0]), "the first row stays");
    run(&h, cx, "list.select");
    let active = h
        .window
        .update(cx, |wb, _, _| wb.terminals.active().map(|i| i.id))
        .unwrap();
    assert_eq!(active, Some(ids[0]));
    assert!(
        !h.context_true(cx, "listFocus"),
        "the terminal has the focus now"
    );
}
