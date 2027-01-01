//! The view polls for a background parse of a big text while one runs, repaints when its
//! tree arrives, and has no timer when nothing parses.
use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};
use nv_editor::testing::{editor_with, type_into};
use nv_editor::{Editor, EditorOptions};
use nv_editor_view::{EditorStyle, EditorView, SYNTAX_POLL_INTERVAL};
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

/// Tick the poll timer until the view stops polling; the parse thread runs in real time.
fn tick_until_idle(view: &Entity<EditorView>, cx: &mut VisualTestContext) {
    let end = Instant::now() + Duration::from_secs(60);
    while view.read_with(cx, |v, _| v.syntax_poll_active()) {
        assert!(Instant::now() < end, "the parse did not finish");
        std::thread::sleep(Duration::from_millis(5));
        cx.executor().advance_clock(SYNTAX_POLL_INTERVAL);
        cx.run_until_parked();
    }
}

fn frame(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

#[gpui::test]
fn the_view_repaints_when_the_background_parse_finishes(cx: &mut TestAppContext) {
    let src = big_source();
    let editor = editor_with(&format!("|{src}"), Some("rust"), EditorOptions::default());
    let (view, cx) = open(cx, editor);
    // The first parse of the big text is a job the view polls for.
    assert!(view.read_with(cx, |v, _| v.syntax_poll_active()));
    tick_until_idle(&view, cx);
    assert!(!view.read_with(cx, |v, _| v.editor().syntax_parsing()));
    frame(cx);
    // An edit: the stale tree still highlights, the view schedules the poll.
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| type_into(ed, "x"));
    });
    assert!(view.read_with(cx, |v, _| v.syntax_poll_active()));
    frame(cx);
    let spans = view.update(cx, |v, cx| v.update_editor(cx, |ed| ed.highlights(0..200)));
    assert!(!spans.is_empty());
    let builds = view.read_with(cx, |v, _| v.row_builds());
    tick_until_idle(&view, cx);
    frame(cx);
    assert!(
        view.read_with(cx, |v, _| v.row_builds()) > builds,
        "repainted"
    );
    assert!(!view.read_with(cx, |v, _| v.syntax_poll_active()));
    assert!(!view.read_with(cx, |v, _| v.editor().syntax_parsing()));
}

#[gpui::test]
fn no_poll_task_runs_for_an_idle_editor(cx: &mut TestAppContext) {
    let editor = editor_with("|fn a() {}\n", Some("rust"), EditorOptions::default());
    let (view, cx) = open(cx, editor);
    assert!(!view.read_with(cx, |v, _| v.syntax_poll_active()));
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| type_into(ed, "x"));
    });
    assert!(!view.read_with(cx, |v, _| v.syntax_poll_active()));
    frame(cx);
    let builds = view.read_with(cx, |v, _| v.row_builds());
    cx.executor().advance_clock(SYNTAX_POLL_INTERVAL * 4);
    cx.run_until_parked();
    frame(cx);
    assert_eq!(view.read_with(cx, |v, _| v.row_builds()), builds);
    assert!(!view.read_with(cx, |v, _| v.syntax_poll_active()));
}

#[gpui::test]
fn a_tree_a_row_build_took_in_still_recolours_the_rows(cx: &mut TestAppContext) {
    let src = big_source();
    let editor = editor_with(&format!("|{src}"), Some("rust"), EditorOptions::default());
    let (view, cx) = open(cx, editor);
    frame(cx);
    let coloured = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| {
            v.last_plan()
                .map(|p| {
                    p.rows
                        .iter()
                        .any(|r| r.runs.iter().any(|run| run.highlight.is_some()))
                })
                .unwrap_or(false)
        })
    };
    assert!(!coloured(cx), "no tree yet");
    // The parse finishes and a frame's highlight query (here: the same call) takes the tree in
    // before the view's timer looks.
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            assert!(ed.syntax().unwrap().wait_idle(Duration::from_secs(60)));
        })
    });
    let builds = view.read_with(cx, |v, _| v.row_builds());
    cx.executor().advance_clock(SYNTAX_POLL_INTERVAL);
    cx.run_until_parked();
    frame(cx);
    assert!(
        view.read_with(cx, |v, _| v.row_builds()) > builds,
        "rebuilt"
    );
    assert!(coloured(cx), "the rows carry the tree's colours");
}

#[gpui::test]
fn replacing_the_editor_with_a_big_text_polls_for_its_tree(cx: &mut TestAppContext) {
    // A diff pane's editor is replaced when the text changes.
    let editor = editor_with("|fn a() {}\n", Some("rust"), EditorOptions::default());
    let (view, cx) = open(cx, editor);
    assert!(!view.read_with(cx, |v, _| v.syntax_poll_active()));
    let big = editor_with(
        &format!("|{}", big_source()),
        Some("rust"),
        EditorOptions::default(),
    );
    view.update(cx, |v, cx| v.replace_editor_keeping_view(big, |o| o, cx));
    assert!(view.read_with(cx, |v, _| v.syntax_poll_active()));
    tick_until_idle(&view, cx);
    frame(cx);
    assert!(
        view.read_with(cx, |v, _| v.last_plan().is_some_and(|p| p
            .rows
            .iter()
            .any(|r| r.runs.iter().any(|run| run.highlight.is_some())))),
        "the replaced editor's rows are coloured"
    );
}

#[gpui::test]
fn a_finished_parse_rebuilds_the_sticky_scopes_after_the_pause_not_at_once(
    cx: &mut TestAppContext,
) {
    let src = big_source();
    let editor = editor_with(&format!("|{src}"), Some("rust"), EditorOptions::default());
    let (view, cx) = open(cx, editor);
    tick_until_idle(&view, cx);
    cx.executor().advance_clock(Duration::from_millis(60));
    frame(cx);
    let builds =
        |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.editor().sticky_model_builds());
    let before = builds(cx);
    assert!(before > 0);
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| type_into(ed, "x"));
    });
    // The tree arrives with the clock 16 ms on: the frame that shows it builds no scopes.
    let end = Instant::now() + Duration::from_secs(60);
    while view.read_with(cx, |v, _| v.editor().syntax_parsing()) {
        assert!(Instant::now() < end, "the parse did not finish");
        std::thread::sleep(Duration::from_millis(5));
        view.update(cx, |v, cx| v.poll_syntax_now(cx));
    }
    frame(cx);
    assert_eq!(builds(cx), before, "rebuilt in the frame of the new tree");
    cx.executor().advance_clock(Duration::from_millis(60));
    cx.run_until_parked();
    frame(cx);
    // Once the text rests the outline is asked for, and walked on another thread: the frame
    // that asks builds nothing either.
    assert_eq!(
        builds(cx),
        before,
        "rebuilt without waiting for the outline"
    );
    assert!(view.read_with(cx, |v, _| v.syntax_poll_active()));
    tick_until_idle(&view, cx);
    frame(cx);
    assert_eq!(builds(cx), before + 1, "rebuilt once the outline is there");
}
