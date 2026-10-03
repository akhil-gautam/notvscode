//! One document shown in several groups: one buffer, one editor view per group.
mod support;

use gpui::TestAppContext;
use nv_workspace::OpenMode;
use support::setup;

fn open(h: &support::Harness, cx: &mut TestAppContext, name: &str, text: &str) {
    let path = h.file(name, text);
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_path_with(path, OpenMode::Pinned, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
}

/// (group count, [views per document])
fn shape(h: &support::Harness, cx: &mut TestAppContext) -> (usize, Vec<usize>) {
    h.window
        .update(cx, |wb, _, _| {
            (
                wb.groups.len(),
                wb.documents.iter().map(|d| d.views().count()).collect(),
            )
        })
        .unwrap()
}

fn texts(h: &support::Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, cx| {
            let doc = wb.active_document().unwrap();
            doc.views()
                .map(|(_, v)| v.read(cx).editor().text())
                .collect()
        })
        .unwrap()
}

#[gpui::test]
fn splitting_a_lone_tab_shows_the_file_in_both_groups(cx: &mut TestAppContext) {
    let h = setup(cx);
    open(&h, cx, "a.txt", "hello\n");
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.run_until_parked();
    assert_eq!(shape(&h, cx), (2, vec![2]));
    let groups_hold_it = h
        .window
        .update(cx, |wb, _, _| {
            wb.groups.groups().iter().all(|g| g.tabs().len() == 1)
        })
        .unwrap();
    assert!(groups_hold_it, "the lone tab was copied, not moved");
}

#[gpui::test]
fn typing_in_one_group_shows_in_the_other(cx: &mut TestAppContext) {
    let h = setup(cx);
    open(&h, cx, "a.txt", "hello\n");
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.simulate_input(h.any, "x");
    cx.run_until_parked();
    assert_eq!(
        texts(&h, cx),
        vec!["xhello\n".to_string(), "xhello\n".to_string()]
    );
}

#[gpui::test]
fn undo_in_the_other_group_undoes_the_edit(cx: &mut TestAppContext) {
    let h = setup(cx);
    open(&h, cx, "a.txt", "hello\n");
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "cmd-1 cmd-z");
    cx.run_until_parked();
    assert_eq!(
        texts(&h, cx),
        vec!["hello\n".to_string(), "hello\n".to_string()]
    );
    assert!(
        !h.edited(cx),
        "back at the saved version the document reads clean"
    );
}

#[gpui::test]
fn one_save_writes_the_file_once_and_cleans_both_views(cx: &mut TestAppContext) {
    let h = setup(cx);
    open(&h, cx, "a.txt", "hello\n");
    let path = h.dir.join("a.txt");
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(path).unwrap(), "xhello\n");
    assert!(!h.edited(cx));
}

#[gpui::test]
fn each_view_keeps_its_own_cursor(cx: &mut TestAppContext) {
    let h = setup(cx);
    open(&h, cx, "a.txt", "one\ntwo\n");
    // The right group is active after the split; its cursor moves to line 2.
    cx.simulate_keystrokes(h.any, "cmd-\\ down");
    cx.run_until_parked();
    let lines: Vec<u32> = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_document()
                .unwrap()
                .views()
                .map(|(_, v)| v.read(cx).editor().cursor_position().0)
                .collect()
        })
        .unwrap();
    assert_eq!(lines, vec![1, 2], "left view stayed on line 1");
}

#[gpui::test]
fn the_new_view_starts_where_the_view_it_was_split_from_stands(cx: &mut TestAppContext) {
    let h = setup(cx);
    open(&h, cx, "a.txt", "one\ntwo\nthree\n");
    cx.simulate_keystrokes(h.any, "down down cmd-\\");
    cx.run_until_parked();
    let lines: Vec<u32> = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_document()
                .unwrap()
                .views()
                .map(|(_, v)| v.read(cx).editor().cursor_position().0)
                .collect()
        })
        .unwrap();
    assert_eq!(lines, vec![3, 3]);
}

#[gpui::test]
fn diagnostics_published_for_a_document_show_in_every_view(cx: &mut TestAppContext) {
    let h = support::fake::setup(cx, &[]);
    let p = h.file("a.rs", "let a = b;\n");
    h.open(cx, &p);
    support::fake::ready(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.run_until_parked();
    // Typed in the right view, so the server's answer is for text the left view never typed.
    cx.simulate_input(h.any, "error ");
    support::fake::until(cx, "diagnostics", |cx| {
        support::fake::counts(&h, cx).errors == 1
    });
    let per_view: Vec<usize> = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_document()
                .unwrap()
                .views()
                .map(|(_, v)| v.read(cx).editor().diagnostics().len())
                .collect()
        })
        .unwrap();
    assert_eq!(per_view, vec![1, 1]);
}

#[gpui::test]
fn a_view_made_after_the_diagnostics_arrived_shows_them_too(cx: &mut TestAppContext) {
    let h = support::fake::setup(cx, &[]);
    let p = h.file("a.rs", "let error = warning;\n");
    h.open(cx, &p);
    support::fake::until(cx, "diagnostics", |cx| {
        support::fake::counts(&h, cx).total() == 2
    });
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.run_until_parked();
    let per_view: Vec<usize> = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_document()
                .unwrap()
                .views()
                .map(|(_, v)| v.read(cx).editor().diagnostics().len())
                .collect()
        })
        .unwrap();
    assert_eq!(per_view, vec![2, 2]);
}

#[gpui::test]
fn closing_the_group_that_holds_the_primary_view_promotes_another_view(cx: &mut TestAppContext) {
    let h = setup(cx);
    open(&h, cx, "a.txt", "hello\n");
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.run_until_parked();
    // Close the left group (it holds the primary view).
    cx.simulate_keystrokes(h.any, "cmd-1");
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.closeGroup", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(shape(&h, cx), (1, vec![1]));
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(h.dir.join("a.txt")).unwrap(),
        "xhello\n",
        "the promoted view saves"
    );
}

#[gpui::test]
fn closing_the_last_tab_of_a_document_in_one_group_keeps_the_other_groups_view(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    open(&h, cx, "a.txt", "hello\n");
    // Close the tab in the right group.
    cx.simulate_keystrokes(h.any, "cmd-\\ cmd-w");
    cx.run_until_parked();
    assert_eq!(
        h.tabs(cx),
        1,
        "the document is still open in the left group"
    );
    assert_eq!(shape(&h, cx).1, vec![1]);
}

#[gpui::test]
fn closing_a_dirty_file_in_one_group_does_not_ask_while_another_group_shows_it(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    open(&h, cx, "a.txt", "hello\n");
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "cmd-w");
    cx.run_until_parked();
    assert!(
        !cx.has_pending_prompt(),
        "no save prompt: the left group still shows it"
    );
    assert_eq!(h.tabs(cx), 1);
    assert!(h.edited(cx), "the edit is still there");
}

#[gpui::test]
fn a_reload_from_disk_reaches_both_views(cx: &mut TestAppContext) {
    let h = setup(cx);
    open(&h, cx, "a.txt", "old\n");
    cx.simulate_keystrokes(h.any, "cmd-\\");
    let path = h.dir.join("a.txt");
    std::fs::write(&path, "new\n").unwrap();
    let id = h
        .window
        .update(cx, |wb, _, _| wb.active_document().unwrap().id)
        .unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.revert_document_for_test(id, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        texts(&h, cx),
        vec!["new\n".to_string(), "new\n".to_string()]
    );
}

#[gpui::test]
fn moving_a_tab_into_the_group_that_already_shows_it_leaves_one_view(cx: &mut TestAppContext) {
    let h = setup(cx);
    open(&h, cx, "a.txt", "hello\n");
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.run_until_parked();
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.moveEditorToPreviousGroup", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(shape(&h, cx), (1, vec![1]));
}

/// Every group's tab names.
fn groups(h: &support::Harness, cx: &mut TestAppContext) -> Vec<Vec<String>> {
    h.window
        .update(cx, |wb, _, _| {
            (0..wb.groups.len())
                .map(|g| {
                    wb.group_docs(g)
                        .into_iter()
                        .filter_map(|d| wb.doc(d).map(|d| d.file_name()))
                        .collect()
                })
                .collect()
        })
        .unwrap()
}

#[gpui::test]
fn a_tab_dragged_out_of_the_second_group_moves_that_groups_copy(cx: &mut TestAppContext) {
    let h = setup(cx);
    open(&h, cx, "a.txt", "a\n");
    open(&h, cx, "b.txt", "b\n");
    cx.simulate_keystrokes(h.any, "cmd-\\");
    open(&h, cx, "c.txt", "c\n");
    assert_eq!(
        groups(&h, cx),
        [vec!["a.txt", "b.txt"], vec!["b.txt", "c.txt"]]
    );
    let b = h.window.update(cx, |wb, _, _| wb.group_docs(1)[0]).unwrap();
    // b.txt is a tab of both groups; the drag started in the second.
    h.window
        .update(cx, |wb, window, cx| {
            wb.drop_tab_from(1, b, 0, None, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(groups(&h, cx), [vec!["a.txt", "b.txt"], vec!["c.txt"]]);
    assert_eq!(shape(&h, cx).1, vec![1, 1, 1]);
}

#[gpui::test]
fn a_stale_drag_source_moves_nothing(cx: &mut TestAppContext) {
    let h = setup(cx);
    open(&h, cx, "a.txt", "a\n");
    let a = h.window.update(cx, |wb, _, _| wb.group_docs(0)[0]).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.drop_tab_from(7, a, 0, None, window, cx)
        })
        .unwrap();
    assert_eq!(groups(&h, cx), [vec!["a.txt"]]);
}
