//! Timers that fire while the app is busy. AppKit runs the main queue inside nested run
//! loops (an activation, a window animation) while gpui is updating the app; a timer's
//! update then finds the app borrowed. It must not panic, and what it had to do still happens.
//! Each test fires the timer inside an update of the app, which is exactly that.
use gpui::{
    Entity, Focusable, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px,
};
use nv_editor::testing::editor;
use nv_editor_view::{EditorStyle, EditorView};
use nv_theme::Theme;
use std::time::Duration;

fn open<'a>(
    cx: &'a mut TestAppContext,
    text: &str,
) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    let text = text.to_string();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        EditorView::new(
            editor(&text),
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

/// Lets `ms` pass inside an update of the app, running what becomes due then.
fn elapse_while_busy(cx: &mut VisualTestContext, ms: u64) {
    cx.update(|_, cx| {
        cx.background_executor()
            .advance_clock(Duration::from_millis(ms));
        cx.background_executor().run_until_parked();
    });
}

fn wait(cx: &mut VisualTestContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
}

#[gpui::test]
fn a_scrollbar_hide_that_finds_the_app_busy_hides_right_after(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &format!("|{}", "line\n".repeat(300)));
    cx.simulate_mouse_move(point(px(-20.), px(-20.)), None, Modifiers::default());
    wait(cx, 2_000);
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| ed.set_scroll_row(10.0))
    });
    cx.run_until_parked();
    let shown = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| v.scrollbars().vertical().is_visible())
    };
    assert!(shown(cx));
    elapse_while_busy(cx, 600);
    assert!(shown(cx), "the hide could not run yet");
    wait(cx, 50);
    assert!(!shown(cx), "the hide ran once the app was free");
}

#[gpui::test]
fn a_blink_that_finds_the_app_busy_is_skipped(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|");
    let visible = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.cursor_visible());
    assert!(visible(cx));
    elapse_while_busy(cx, 510);
    assert!(visible(cx), "that blink was skipped");
    // The blinking goes on.
    wait(cx, 500);
    assert!(!visible(cx));
}

#[gpui::test]
fn a_drag_autoscroll_tick_that_finds_the_app_busy_is_skipped(cx: &mut TestAppContext) {
    let body: String = (0..300).map(|i| format!("{i}\n")).collect();
    let (view, cx) = open(cx, &format!("|{body}"));
    let height = cx.update(|window, _| window.viewport_size().height.as_f32());
    cx.simulate_mouse_down(
        point(px(80.), px(5.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    let below = point(px(80.), px(height + 20.0));
    cx.simulate_mouse_move(below, MouseButton::Left, Modifiers::default());
    elapse_while_busy(cx, 200);
    let scroll = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.editor().scroll_row());
    let before = scroll(cx);
    // The autoscroll goes on once the app is free.
    wait(cx, 200);
    assert!(scroll(cx) > before, "{} after {before}", scroll(cx));
    cx.simulate_mouse_up(below, MouseButton::Left, Modifiers::default());
}

#[gpui::test]
fn a_minimap_hide_that_finds_the_app_busy_hides_right_after(cx: &mut TestAppContext) {
    use nv_editor_view::minimap::MinimapAutohide;
    let mut style = EditorStyle::from_theme(&Theme::dark_2026());
    style.minimap.as_mut().unwrap().autohide = MinimapAutohide::Scroll;
    let text = format!("|{}", "line\n".repeat(300));
    let (view, cx) =
        cx.add_window_view(move |window, cx| EditorView::new(editor(&text), style, window, cx));
    cx.simulate_mouse_move(point(px(-20.), px(-20.)), None, Modifiers::default());
    cx.run_until_parked();
    let visible = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.minimap_visible());
    view.update(cx, |v, cx| v.set_scroll_position((5.0, 0.0), cx));
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert!(visible(cx));
    elapse_while_busy(cx, 500);
    assert!(visible(cx), "the hide could not run yet");
    wait(cx, 50);
    assert!(!visible(cx), "the hide ran once the app was free");
}

#[gpui::test]
fn a_syntax_poll_that_finds_the_app_busy_goes_on_polling(cx: &mut TestAppContext) {
    use nv_editor::{EditorOptions, testing::editor_with};
    use nv_editor_view::SYNTAX_POLL_INTERVAL;
    let src =
        "fn f(a: u32) -> u32 { let x = [1, 2, 3]; if a > 2 { return a; } x[0] }\n".repeat(17_500);
    let ed = editor_with(&format!("|{src}"), Some("rust"), EditorOptions::default());
    let (view, cx) = cx.add_window_view(move |window, cx| {
        EditorView::new(ed, EditorStyle::from_theme(&Theme::dark_2026()), window, cx)
    });
    cx.run_until_parked();
    assert!(view.read_with(cx, |v, _| v.syntax_poll_active()));
    // A poll tick lands while the app is busy.
    elapse_while_busy(cx, SYNTAX_POLL_INTERVAL.as_millis() as u64);
    // The poll goes on once the app is free, and ends when the parse does (it runs on a
    // thread in real time).
    let end = std::time::Instant::now() + Duration::from_secs(60);
    while view.read_with(cx, |v, _| v.syntax_poll_active()) {
        assert!(
            std::time::Instant::now() < end,
            "the poll stopped hearing the parse"
        );
        std::thread::sleep(Duration::from_millis(5));
        wait(cx, SYNTAX_POLL_INTERVAL.as_millis() as u64);
    }
    assert!(!view.read_with(cx, |v, _| v.editor().syntax_parsing()));
}

#[gpui::test]
fn a_large_file_notice_that_finds_the_app_busy_is_still_told(cx: &mut TestAppContext) {
    use gpui::AppContext;
    use nv_editor::{Editor, EditorOptions};
    use nv_editor_view::EditorEvent;
    use std::{cell::Cell, rc::Rc};
    let (_root, cx) = open(cx, "|x\n");
    let big = Editor::new(
        nv_text::Buffer::new(&format!(
            "fn a() {{\n    x;\n}}\n{}",
            "aaaa\n".repeat(300_000)
        )),
        nv_syntax::LanguageRegistry::builtin().by_id("rust"),
        EditorOptions {
            large_file_optimizations: true,
            ..EditorOptions::default()
        },
    );
    let seen = Rc::new(Cell::new(0));
    let counter = seen.clone();
    // Created and subscribed to in one update, and the notice's task runs while the app is
    // still busy.
    let (view, sub) = cx.update(|window, cx| {
        let view = cx.new(|cx| {
            EditorView::new(
                big,
                EditorStyle::from_theme(&Theme::dark_2026()),
                window,
                cx,
            )
        });
        let sub = cx.subscribe(&view, move |_, ev: &EditorEvent, _| {
            if *ev == EditorEvent::LargeFileNotice {
                counter.set(counter.get() + 1);
            }
        });
        cx.background_executor().run_until_parked();
        (view, sub)
    });
    assert_eq!(seen.get(), 0, "the notice could not be told yet");
    wait(cx, 50);
    assert_eq!(seen.get(), 1, "told once the app was free");
    drop((view, sub));
}

#[gpui::test]
fn superseded_view_debounce_timers_do_not_reach_the_app(cx: &mut TestAppContext) {
    let body: String = (0..40)
        .map(|i| format!("fn f{i}() {{\n    let value{i} = 1;\n}}\n"))
        .collect();
    let text = format!("{body}|");
    let (view, cx) = open(cx, &text);
    let repaint = |cx: &mut VisualTestContext| {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    };
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            let at = ed.rope().line_range(5).end;
            ed.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(at)));
        })
    });
    repaint(cx);
    wait(cx, 500);
    repaint(cx);
    let builds = view.read_with(cx, |v, _| v.editor().sticky_model_builds());
    let start = nv_widgets::busy::updates_run();
    for _ in 0..20 {
        view.update(cx, |v, cx| {
            v.update_editor(cx, |ed| nv_editor::testing::type_into(ed, "z"))
        });
        repaint(cx);
        wait(cx, 25);
    }
    let during = nv_widgets::busy::updates_run() - start;
    wait(cx, 600);
    repaint(cx);
    let total = nv_widgets::busy::updates_run() - start;
    let after = view.read_with(cx, |v, _| v.editor().sticky_model_builds());
    assert!(
        after > builds,
        "the last edit's sticky refresh still rebuilds after 50 ms ({builds} -> {after})"
    );
    assert!(
        during <= 3 && total <= 10,
        "superseded debounce timers reached the app: {during} during the burst, {total} including the settle"
    );
}
