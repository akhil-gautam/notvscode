//! One document shown in several groups: one buffer, one editor view per group.
use crate::support;

use gpui::{Modifiers, MouseMoveEvent, TestAppContext, VisualTestContext, point, px};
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

fn close_left_group(h: &support::Harness, cx: &mut TestAppContext) {
    cx.simulate_keystrokes(h.any, "cmd-1");
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.closeGroup", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
}

fn version(h: &support::Harness, cx: &mut TestAppContext) -> Option<i32> {
    let id = support::fake::active_id(h, cx);
    h.window
        .update(cx, |wb, _, _| wb.document_version(id))
        .unwrap()
}

#[gpui::test]
fn edits_still_reach_the_server_after_the_primary_view_is_promoted(cx: &mut TestAppContext) {
    let h = support::fake::setup(cx, &[]);
    let p = h.file("a.rs", "fn a() {}\n");
    h.open(cx, &p);
    support::fake::ready(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.run_until_parked();
    close_left_group(&h, cx);
    assert_eq!(shape(&h, cx), (1, vec![1]));
    let before = version(&h, cx).unwrap();
    cx.simulate_input(h.any, "// x\n");
    // VS Code 1.143.0's Rust onEnterRule continues `// ` when text follows the cursor.
    support::fake::until(cx, "the server to hear the edit", |cx| {
        support::fake::server_text(&h, cx, &p).as_deref() == Some("// x\n// fn a() {}\n")
    });
    assert!(version(&h, cx).unwrap() > before, "a didChange went out");
    cx.simulate_input(h.any, "// y\n");
    support::fake::until(cx, "the server to hear the second edit", |cx| {
        support::fake::server_text(&h, cx, &p).as_deref() == Some("// x\n// // y\n// fn a() {}\n")
    });
}

#[gpui::test]
fn two_views_send_one_change_per_edit(cx: &mut TestAppContext) {
    let h = support::fake::setup(cx, &[]);
    let p = h.file("a.rs", "fn a() {}\n");
    h.open(cx, &p);
    support::fake::ready(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.run_until_parked();
    let v0 = version(&h, cx).unwrap();
    cx.simulate_input(h.any, "1");
    cx.run_until_parked();
    // Back in the left group's view: its edit is one change too.
    cx.simulate_keystrokes(h.any, "cmd-1");
    cx.simulate_input(h.any, "2");
    cx.run_until_parked();
    assert_eq!(version(&h, cx).unwrap(), v0 + 2);
    support::fake::until(cx, "the server to hear both", |cx| {
        support::fake::server_text(&h, cx, &p).is_some_and(|t| t.contains('1') && t.contains('2'))
    });
}

#[gpui::test]
fn a_promotion_with_a_format_on_save_pending_keeps_the_server_in_step(cx: &mut TestAppContext) {
    let h = support::fake::setup(cx, &["--format-delay", "300"]);
    let p = h.file("a.rs", "fn a() {}\n");
    h.open(cx, &p);
    support::fake::ready(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.run_until_parked();
    cx.simulate_input(h.any, "// z\n");
    cx.simulate_keystrokes(h.any, "cmd-s");
    close_left_group(&h, cx);
    cx.simulate_input(h.any, "// w\n");
    support::fake::until(cx, "the server to hear every edit", |cx| {
        let live = h
            .window
            .update(cx, |wb, _, cx| {
                wb.active_view().unwrap().read(cx).editor().text()
            })
            .unwrap();
        support::fake::server_text(&h, cx, &p).as_deref() == Some(live.as_str())
    });
}

#[gpui::test]
fn a_view_split_off_after_the_tokens_arrived_paints_them(cx: &mut TestAppContext) {
    let h = support::fake::setup(cx, &[]);
    let p = h.file("a.rs", "fn main() {}\nlet x = 1;\n");
    h.open(cx, &p);
    support::fake::ready(&h, cx);
    support::fake::until(cx, "the tokens", |cx| {
        h.window
            .update(cx, |wb, _, cx| {
                !wb.active_view()
                    .unwrap()
                    .read(cx)
                    .editor()
                    .semantic_tokens()
                    .is_empty()
            })
            .unwrap()
    });
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.run_until_parked();
    // Every token's style number indexes the palette its own view paints with.
    let per_view: Vec<(usize, usize)> = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_document()
                .unwrap()
                .views()
                .map(|(_, v)| {
                    let v = v.read(cx);
                    let max = v
                        .editor()
                        .semantic_tokens()
                        .iter()
                        .map(|t| t.style as usize)
                        .max();
                    (
                        v.editor().semantic_tokens().len(),
                        max.map_or(0, |m| m + 1)
                            .saturating_sub(v.semantic_palette().len()),
                    )
                })
                .collect()
        })
        .unwrap();
    assert_eq!(per_view[0].0, per_view[1].0);
    assert_eq!(per_view, [(per_view[0].0, 0), (per_view[0].0, 0)]);
}

/// Where `offset` is on screen in the view of the group at `index`.
fn point_in_group(
    h: &support::Harness,
    cx: &mut TestAppContext,
    index: usize,
    offset: usize,
) -> gpui::Point<gpui::Pixels> {
    let _ = h.bounds(cx, "hover-widget");
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb
                .active_document()
                .unwrap()
                .views()
                .nth(index)
                .unwrap()
                .1
                .clone();
            let v = view.read(cx);
            let origin = v.last_bounds().unwrap().origin;
            let l = v.line_box(offset).unwrap();
            origin + point(px(l.x + 2.0), px((l.top + l.bottom) / 2.0))
        })
        .unwrap()
}

/// Per view of the active document, in `views()` order: whether it holds the hover widget.
fn hover_in_views(h: &support::Harness, cx: &mut TestAppContext) -> Vec<bool> {
    let _ = h.bounds(cx, "hover-widget");
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_document()
                .unwrap()
                .views()
                .map(|(_, v)| {
                    v.read(cx)
                        .content_widget_placement("editor.contrib.resizableContentHoverWidget")
                        .is_some()
                })
                .collect()
        })
        .unwrap()
}

#[gpui::test]
fn a_hover_over_the_unfocused_half_of_a_split_shows_in_that_half(cx: &mut TestAppContext) {
    let h = support::fake::setup(cx, &[]);
    let p = h.file("a.rs", "fn apple() {}\napple();\n");
    h.open(cx, &p);
    support::fake::ready(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.run_until_parked();
    // The new right group has the focus; the pointer rests on a word in the left view.
    let at = point_in_group(&h, cx, 0, 16);
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_move(at, None, Modifiers::none());
    vcx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(300));
    support::fake::until(cx, "the hover", |cx| {
        h.window
            .update(cx, |wb, _, _| wb.hover_widget().is_some())
            .unwrap()
    });
    assert_eq!(hover_in_views(&h, cx), [true, false]);
}

#[gpui::test]
fn a_link_over_the_unfocused_half_of_a_split_is_underlined_there(cx: &mut TestAppContext) {
    let h = support::fake::setup(cx, &[]);
    let p = h.file("a.rs", "let value = 1\nvalue plain\n");
    h.open(cx, &p);
    support::fake::ready(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.run_until_parked();
    let at = point_in_group(&h, cx, 0, 16);
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_event(MouseMoveEvent {
        position: at,
        pressed_button: None,
        modifiers: Modifiers::command(),
    });
    let links = |cx: &mut TestAppContext| -> Vec<bool> {
        h.window
            .update(cx, |wb, _, cx| {
                wb.active_document()
                    .unwrap()
                    .views()
                    .map(|(_, v)| v.read(cx).link().is_some())
                    .collect()
            })
            .unwrap()
    };
    support::fake::until(cx, "the link", |cx| links(cx).contains(&true));
    assert_eq!(links(cx), [true, false]);
}

#[gpui::test]
fn a_right_click_in_a_split_view_focuses_the_group_it_is_in(cx: &mut TestAppContext) {
    let h = support::fake::setup(cx, &[]);
    let p = h.file("a.rs", "fn apple() {}\napple();\n");
    h.open(cx, &p);
    support::fake::ready(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.run_until_parked();
    let active = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.groups.active_index())
            .unwrap()
    };
    assert_eq!(active(cx), 1, "the split group has the focus");
    for index in [0, 1, 0] {
        let at = point_in_group(&h, cx, index, 16);
        let mut vcx = VisualTestContext::from_window(h.any, cx);
        vcx.simulate_mouse_down(at, gpui::MouseButton::Right, Modifiers::none());
        vcx.simulate_mouse_up(at, gpui::MouseButton::Right, Modifiers::none());
        vcx.run_until_parked();
        assert_eq!(active(cx), index, "right click in group {index}");
    }
}

/// How many groups show each document that has one view only (a diff or pane tab).
fn groups_showing_single_view_docs(h: &support::Harness, cx: &mut TestAppContext) -> Vec<usize> {
    h.window
        .update(cx, |wb, _, _| {
            wb.documents
                .iter()
                .filter(|d| d.pane.is_some() || d.diff.is_some())
                .map(|d| {
                    wb.groups
                        .groups()
                        .iter()
                        .filter(|g| g.contains(d.id))
                        .count()
                })
                .collect()
        })
        .unwrap()
}

#[gpui::test]
fn a_pane_tab_is_never_shown_in_two_groups(cx: &mut TestAppContext) {
    let h = setup(cx);
    open(&h, cx, "a.txt", "hello\n");
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.trust.manage", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    for id in [
        "workbench.action.splitEditor",
        "workbench.action.splitEditorLeft",
        "workbench.action.splitEditorRight",
    ] {
        h.window
            .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(
            groups_showing_single_view_docs(&h, cx),
            [1],
            "after {id}: one view entity, one group"
        );
    }
}

#[gpui::test]
fn crossing_to_the_other_half_of_a_split_on_the_same_word_hovers_there(cx: &mut TestAppContext) {
    let h = support::fake::setup(cx, &[]);
    let p = h.file("a.rs", "fn apple() {}\napple();\n");
    h.open(cx, &p);
    support::fake::ready(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.run_until_parked();
    // The pointer events of the two halves, in the order a quick crossing delivers them
    // (the left half's "left the text" event comes after the right half's "over a word").
    let rest_on = |cx: &mut TestAppContext, index: usize, offset: Option<usize>| {
        h.window
            .update(cx, |wb, _, cx| {
                let view = wb
                    .active_document()
                    .unwrap()
                    .views()
                    .nth(index)
                    .unwrap()
                    .1
                    .clone();
                view.update(cx, |_, cx| {
                    cx.emit(nv_editor_view::EditorEvent::MouseHover(offset))
                });
            })
            .unwrap();
        cx.run_until_parked();
    };
    rest_on(cx, 0, Some(16));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(100));
    rest_on(cx, 1, Some(16));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(300));
    support::fake::until(cx, "the hover", |cx| {
        h.window
            .update(cx, |wb, _, _| wb.hover_widget().is_some())
            .unwrap()
    });
    assert_eq!(hover_in_views(&h, cx), [false, true]);
}
