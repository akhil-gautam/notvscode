//! A document's top line survives what replaces its editor: an external reload, a revert and a
//! session restore keep the same buffer line at the top of a wrapped (Markdown) view, and a
//! reload keeps the folds.
mod support;

use gpui::TestAppContext;
use nv_display::{DisplayPoint, WordBreak, WrapIndent, WrapSpec};
use nv_editor::Editor;
use nv_text::Bias;
use nv_workspace::session::{TabSession, WindowSession};
use support::{Harness, setup};

const SPEC: WrapSpec = WrapSpec {
    column: 40,
    indent: WrapIndent::None,
    word_break: WordBreak::Normal,
    tab_size: 4,
};

/// Sixty paragraphs of about 150 characters: four display rows each at 40 columns.
fn prose(tail: &str) -> String {
    let mut text: String = (0..60)
        .map(|i| format!("{i:02} {}\n", "word ".repeat(29)))
        .collect();
    text.push_str(tail);
    text
}

fn top_line(ed: &Editor) -> usize {
    let row = ed.scroll_row().floor() as u32;
    let at = ed.offset_at(DisplayPoint::new(row, 0), Bias::Left);
    ed.rope().byte_to_line(at)
}

/// What the view's first paint does: wrap at 40 columns, then scroll to buffer line `line`.
fn wrap_and_scroll(h: &Harness, cx: &mut TestAppContext, line: usize) {
    wrap_and_scroll_rows(h, cx, line, 0.0);
}

/// [`wrap_and_scroll`], then `extra` display rows further down the line.
fn wrap_and_scroll_rows(h: &Harness, cx: &mut TestAppContext, line: usize, extra: f32) {
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    ed.set_viewport_rows(20);
                    ed.set_wrap(Some(SPEC));
                    let row = ed.display_point(ed.rope().line_to_byte(line)).row;
                    ed.set_scroll_row(ed.layout_row(row) + extra);
                });
            });
        })
        .unwrap();
}

/// (top buffer line, whether the editor wraps, folded rows) of the active view.
fn shown(h: &Harness, cx: &mut TestAppContext) -> (usize, bool, Vec<(u32, u32)>) {
    h.window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap();
            let ed = v.read(cx).editor();
            (top_line(ed), ed.wrap_spec().is_some(), ed.folded_ranges())
        })
        .unwrap()
}

#[gpui::test]
fn an_external_reload_keeps_the_top_line_of_a_wrapped_document(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.md", &prose("end\n"));
    h.open(cx, &a);
    wrap_and_scroll(&h, cx, 30);
    assert_eq!(shown(&h, cx), (30, true, vec![]));
    std::fs::write(&a, prose("changed end\n")).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.on_disk_changes(std::slice::from_ref(&a), false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(h.text(cx).ends_with("changed end\n"));
    assert_eq!(shown(&h, cx), (30, true, vec![]));
}

#[gpui::test]
fn a_revert_keeps_the_top_line_of_a_wrapped_document(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.md", &prose("end\n"));
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    wrap_and_scroll(&h, cx, 30);
    std::fs::write(&a, prose("theirs\n")).unwrap();
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    cx.simulate_prompt_answer("Revert");
    cx.run_until_parked();
    assert!(h.text(cx).ends_with("theirs\n"));
    assert_eq!(shown(&h, cx), (30, true, vec![]));
}

#[gpui::test]
fn a_reload_keeps_the_folds(cx: &mut TestAppContext) {
    let h = setup(cx);
    let text = "a\n    b\n    c\nd\ne\n    f\n    g\nh\n";
    let a = h.file("a.txt", text);
    h.open(cx, &a);
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    ed.refresh_folding();
                    ed.apply_folded_ranges(&[(0, 2), (4, 6)]);
                })
            })
        })
        .unwrap();
    assert_eq!(shown(&h, cx).2, vec![(0, 2), (4, 6)]);
    std::fs::write(&a, format!("{text}i\n")).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.on_disk_changes(std::slice::from_ref(&a), false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(h.text(cx).ends_with("i\n"));
    assert_eq!(shown(&h, cx).2, vec![(0, 2), (4, 6)]);
}

#[gpui::test]
fn a_session_restore_puts_the_buffer_line_at_the_top_whatever_the_wrap(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.md", &prose("end\n"));
    h.open(cx, &a);
    wrap_and_scroll(&h, cx, 30);
    let session: WindowSession = h
        .window
        .update(cx, |wb, window, cx| {
            nv_shell::session::capture_window(wb, window, cx)
        })
        .unwrap();
    let state = session
        .groups
        .iter()
        .flat_map(|g| &g.tabs)
        .find_map(|t| match t {
            TabSession::File { view, .. } => view.clone(),
            _ => None,
        })
        .expect("the file's view state");
    assert_eq!(state.scroll_top, 30.0, "a buffer line, not a display row");

    let w2 = cx.add_window(nv_shell::Workbench::new);
    w2.update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    w2.update(cx, |wb, window, cx| {
        wb.restore_session(session, true, window, cx)
    })
    .unwrap();
    cx.run_until_parked();
    // The new window's view has not painted: it wraps now, as its first paint does.
    w2.update(cx, |wb, _, cx| {
        wb.active_view().unwrap().update(cx, |v, cx| {
            v.update_editor(cx, |ed| {
                ed.set_viewport_rows(20);
                ed.set_wrap(Some(SPEC));
            })
        })
    })
    .unwrap();
    let top = w2
        .update(cx, |wb, _, cx| {
            top_line(wb.active_view().unwrap().read(cx).editor())
        })
        .unwrap();
    assert_eq!(top, 30);
}

#[gpui::test]
fn a_session_restore_keeps_a_top_on_a_wrapped_rows_continuation(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.md", &prose("end\n"));
    h.open(cx, &a);
    wrap_and_scroll_rows(&h, cx, 30, 2.25);
    let tops = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                let ed = wb.active_view().unwrap().read(cx).editor().view_top();
                ed
            })
            .unwrap()
    };
    let before = tops(&h, cx);
    let session = h
        .window
        .update(cx, |wb, window, cx| {
            nv_shell::session::capture_window(wb, window, cx)
        })
        .unwrap();
    let w2 = cx.add_window(nv_shell::Workbench::new);
    w2.update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    w2.update(cx, |wb, window, cx| {
        wb.restore_session(session, true, window, cx)
    })
    .unwrap();
    cx.run_until_parked();
    w2.update(cx, |wb, _, cx| {
        wb.active_view().unwrap().update(cx, |v, cx| {
            v.update_editor(cx, |ed| {
                ed.set_viewport_rows(20);
                ed.set_wrap(Some(SPEC));
            })
        })
    })
    .unwrap();
    let after = w2
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().read(cx).editor().view_top()
        })
        .unwrap();
    assert_eq!(after, before);
}

#[gpui::test]
fn a_view_knows_it_will_wrap_before_its_first_paint_so_a_search_reveal_can_wait_for_it(
    cx: &mut TestAppContext,
) {
    // `Editor::wrap_pending` (a reveal or a top set before the first layout is redone when
    // the wrap arrives) needs the view to have set the word wrap state at creation.
    let h = setup(cx);
    let a = h.file("a.md", &prose("end\n"));
    h.open(cx, &a);
    let wraps = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_view()
                .unwrap()
                .read(cx)
                .editor()
                .word_wrap_enabled()
        })
        .unwrap();
    assert!(wraps, "Markdown wraps by default");
}

#[gpui::test]
fn a_reload_that_inserts_lines_above_a_fold_keeps_that_fold_on_its_text(cx: &mut TestAppContext) {
    let h = setup(cx);
    let text = "a\n    b\n    c\nd\ne\n    f\n    g\nh\n";
    let a = h.file("a.txt", text);
    h.open(cx, &a);
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    ed.refresh_folding();
                    ed.apply_folded_ranges(&[(4, 6)]);
                })
            })
        })
        .unwrap();
    std::fs::write(&a, format!("p\n{text}")).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.on_disk_changes(std::slice::from_ref(&a), false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    // The block that was folded is `e` .. `g`, now at lines 5 to 7; the one at the old
    // numbers (`a` .. `c`, now 1 to 3) is not folded.
    assert_eq!(shown(&h, cx).2, vec![(5, 7)]);
}
