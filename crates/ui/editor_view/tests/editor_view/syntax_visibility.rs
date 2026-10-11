//! Painting stamps a document's syntax as visible: a view on screen (a split, a diff pane, a
//! peek preview: any `EditorView`) keeps its tree under the memory budget, does not loop
//! through evict and re-parse, and every view of a document gets the finished parse.
use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};
use nv_editor::testing::editor_with;
use nv_editor::{Editor, EditorOptions};
use nv_editor_view::frame_clock::{advance_frame, frame_slot};
use nv_editor_view::{EditorStyle, EditorView, SYNTAX_POLL_INTERVAL};
use nv_syntax::set_tree_budget;
use nv_theme::Theme;
use std::time::{Duration, Instant};

fn big_source() -> String {
    "fn f(a: u32) -> u32 { let x = [1, 2, 3]; if a > 2 { return a; } x[0] }\n".repeat(17_500)
}

fn open(cx: &mut TestAppContext, editor: Editor) -> (Entity<EditorView>, &mut VisualTestContext) {
    let (view, cx) = cx.add_window_view(move |window, cx| {
        EditorView::new(
            editor,
            EditorStyle::from_theme(&Theme::dark_2026()),
            window,
            cx,
        )
    });
    let handle = view.read_with(cx, |v, cx| v.focus_handle(cx));
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&handle, cx);
    });
    cx.run_until_parked();
    (view, cx)
}

fn tick_until_idle(view: &Entity<EditorView>, cx: &mut VisualTestContext) {
    let end = Instant::now() + Duration::from_secs(60);
    while view.read_with(cx, |v, _| v.syntax_poll_active()) {
        assert!(Instant::now() < end, "the parse did not finish");
        std::thread::sleep(Duration::from_millis(5));
        cx.executor().advance_clock(SYNTAX_POLL_INTERVAL);
        cx.run_until_parked();
    }
}

/// One frame, as the workbench renders it: its window's clock advances, then the views paint.
fn frame(cx: &mut VisualTestContext) {
    cx.update(|window, app| {
        advance_frame(window, app);
        window.refresh();
    });
    cx.run_until_parked();
}

fn coloured(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> bool {
    view.read_with(cx, |v, _| {
        v.last_plan()
            .map(|p| {
                p.rows
                    .iter()
                    .any(|r| r.runs.iter().any(|run| run.highlight.is_some()))
            })
            .unwrap_or(false)
    })
}

struct Budget(usize);
impl Drop for Budget {
    fn drop(&mut self) {
        set_tree_budget(self.0);
    }
}

fn big_editor() -> Editor {
    editor_with(
        &format!("|{}", big_source()),
        Some("rust"),
        EditorOptions::default(),
    )
}

#[gpui::test]
fn a_view_on_screen_keeps_its_tree_under_budget_pressure_without_a_reparse_loop(
    cx: &mut TestAppContext,
) {
    let _restore = Budget(set_tree_budget(1));
    // Any editor view: a diff's original pane, a peek preview, a split.
    let (pane, cx) = open(cx, big_editor());
    tick_until_idle(&pane, cx);
    // Documents nobody shows install their trees after the pane did, with the budget spent:
    // pressure again and again, between frames.
    let mut hidden: Vec<Editor> = Vec::new();
    for _ in 0..4 {
        let mut ed = big_editor();
        assert!(ed.syntax().unwrap().wait_idle(Duration::from_secs(60)));
        assert!(!pane.read_with(cx, |v, _| v.editor().syntax_evicted()));
        frame(cx);
        tick_until_idle(&pane, cx);
        hidden.push(ed);
    }
    for _ in 0..12 {
        frame(cx);
        tick_until_idle(&pane, cx);
    }
    // All but the last installer lost theirs to the pressure.
    assert!(hidden[..3].iter().all(Editor::syntax_evicted));
    assert!(!pane.read_with(cx, |v, _| v.editor().syntax_evicted()));
    assert!(coloured(&pane, cx));
    let parses = pane.update(cx, |v, cx| {
        v.update_editor(cx, |ed| ed.syntax().unwrap().parses_started())
    });
    assert_eq!(parses, 1, "one parse over all the frames");
}

#[gpui::test]
fn a_hidden_document_loses_its_tree_to_one_the_pane_installs(cx: &mut TestAppContext) {
    let _restore = Budget(set_tree_budget(1));
    let mut hidden = big_editor();
    assert!(hidden.syntax().unwrap().wait_idle(Duration::from_secs(60)));
    let (pane, cx) = open(cx, big_editor());
    tick_until_idle(&pane, cx);
    assert!(hidden.syntax_evicted(), "no view paints it");
    assert!(!pane.read_with(cx, |v, _| v.editor().syntax_evicted()));
}

#[gpui::test]
fn the_only_visible_split_of_an_evicted_document_is_polled_and_recoloured(cx: &mut TestAppContext) {
    let primary = big_editor();
    // The document's primary view is not on screen: only this split is.
    let split = primary.sibling();
    let (view, cx) = open(cx, split);
    tick_until_idle(&view, cx);
    frame(cx);
    assert!(coloured(&view, cx));
    // The budget dropped the tree while no view showed the document.
    cx.update(|window, app| {
        advance_frame(window, app);
        advance_frame(window, app);
    });
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| assert!(ed.syntax().unwrap().evict_now()))
    });
    frame(cx);
    // The split paints: it asks for the tree again and polls for it.
    assert!(view.read_with(cx, |v, _| v.syntax_poll_active()));
    tick_until_idle(&view, cx);
    frame(cx);
    assert!(
        coloured(&view, cx),
        "the split carries the new tree's colours"
    );
    drop(primary);
}

#[gpui::test]
fn the_frame_counter_is_all_a_frame_costs_the_syntax_budget(cx: &mut TestAppContext) {
    let (view, cx) = open(
        cx,
        editor_with("|fn a() {}\n", Some("rust"), EditorOptions::default()),
    );
    let slot = cx.update(|window, app| frame_slot(window, app));
    let before = nv_syntax::visibility_epoch(slot);
    for _ in 0..5 {
        frame(cx);
    }
    assert_eq!(nv_syntax::visibility_epoch(slot) - before, 5);
    assert!(!view.read_with(cx, |v, _| v.syntax_poll_active()));
}

#[gpui::test]
fn closing_a_window_gives_its_frame_clock_back(cx: &mut TestAppContext) {
    let (_view, cx) = open(
        cx,
        editor_with("|fn a() {}\n", Some("rust"), EditorOptions::default()),
    );
    let slot = cx.update(|window, app| frame_slot(window, app));
    assert!(slot != 0 && nv_syntax::frame_clock_taken(slot));
    cx.update(|window, _| window.remove_window());
    cx.run_until_parked();
    assert!(
        !nv_syntax::frame_clock_taken(slot),
        "the window is gone, its clock is free for the next one"
    );
}

fn pane_window(cx: &mut TestAppContext) -> (Entity<EditorView>, VisualTestContext) {
    let handle = cx.add_window(|window, cx| {
        EditorView::new(
            big_editor(),
            EditorStyle::from_theme(&Theme::dark_2026()),
            window,
            cx,
        )
    });
    let view = handle.root(cx).unwrap();
    (view, VisualTestContext::from_window(handle.into(), cx))
}

#[gpui::test]
fn one_windows_frames_do_not_evict_the_documents_on_another_windows_screen(
    cx: &mut TestAppContext,
) {
    let _restore = Budget(set_tree_budget(1));
    let (b, mut cx_b) = pane_window(cx);
    tick_until_idle(&b, &mut cx_b);
    frame(&mut cx_b);
    let (a, mut cx_a) = pane_window(cx);
    tick_until_idle(&a, &mut cx_a);
    let slot_a = cx_a.update(|window, app| frame_slot(window, app));
    let slot_b = cx_b.update(|window, app| frame_slot(window, app));
    assert_ne!(slot_a, slot_b, "a clock for each window");
    // Window A draws many frames, with trees installing over budget in between; B is idle.
    for _ in 0..12 {
        let mut ed = big_editor();
        assert!(ed.syntax().unwrap().wait_idle(Duration::from_secs(60)));
        frame(&mut cx_a);
        tick_until_idle(&a, &mut cx_a);
    }
    assert!(!b.read_with(&cx_b, |v, _| v.editor().syntax_evicted()));
    assert!(!a.read_with(&cx_a, |v, _| v.editor().syntax_evicted()));
    // No evict and re-parse loop: one parse each.
    for view in [&a, &b] {
        let parses = view.update(&mut cx_a, |v, cx| {
            v.update_editor(cx, |ed| ed.syntax().unwrap().parses_started())
        });
        assert_eq!(parses, 1);
    }
}
