//! Painting stamps a document's syntax as visible: a view on screen (a split, a diff pane, a
//! peek preview: any `EditorView`) keeps its tree under the memory budget, does not loop
//! through evict and re-parse, and every view of a document gets the finished parse.
use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};
use nv_editor::testing::editor_with;
use nv_editor::{Editor, EditorOptions};
use nv_editor_view::{EditorStyle, EditorView, SYNTAX_POLL_INTERVAL};
use nv_syntax::{advance_visibility_epoch, set_tree_budget};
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

/// One frame, as the workbench renders it: the epoch advances, then the views paint.
fn frame(cx: &mut VisualTestContext) {
    advance_visibility_epoch();
    cx.update(|window, _| window.refresh());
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

/// The frame counter is process-wide: the tests of this file take turns.
static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn turn() -> std::sync::MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(|e| e.into_inner())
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
    let _turn = turn();
    let _restore = Budget(set_tree_budget(1));
    // Any editor view: a diff's original pane, a peek preview, a split.
    let (pane, cx) = open(cx, big_editor());
    tick_until_idle(&pane, cx);
    // A document nobody shows installs its tree after the pane did, with the budget spent.
    let mut hidden = big_editor();
    assert!(hidden.syntax().unwrap().wait_idle(Duration::from_secs(60)));
    assert!(!pane.read_with(cx, |v, _| v.editor().syntax_evicted()));
    for _ in 0..12 {
        frame(cx);
        tick_until_idle(&pane, cx);
    }
    assert!(!pane.read_with(cx, |v, _| v.editor().syntax_evicted()));
    assert!(coloured(&pane, cx));
    let parses = pane.update(cx, |v, cx| {
        v.update_editor(cx, |ed| ed.syntax().unwrap().parses_started())
    });
    assert_eq!(parses, 1, "one parse over all the frames");
}

#[gpui::test]
fn a_hidden_document_loses_its_tree_to_one_the_pane_installs(cx: &mut TestAppContext) {
    let _turn = turn();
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
    let _turn = turn();
    let primary = big_editor();
    // The document's primary view is not on screen: only this split is.
    let split = primary.sibling();
    let (view, cx) = open(cx, split);
    tick_until_idle(&view, cx);
    frame(cx);
    assert!(coloured(&view, cx));
    // The budget dropped the tree while no view showed the document.
    advance_visibility_epoch();
    advance_visibility_epoch();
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
    let _turn = turn();
    let (view, cx) = open(
        cx,
        editor_with("|fn a() {}\n", Some("rust"), EditorOptions::default()),
    );
    let before = nv_syntax::visibility_epoch();
    for _ in 0..5 {
        frame(cx);
    }
    assert_eq!(nv_syntax::visibility_epoch() - before, 5);
    assert!(!view.read_with(cx, |v, _| v.syntax_poll_active()));
}
