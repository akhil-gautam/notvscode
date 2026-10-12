//! TerminalView in a test window, over a test terminal (no process). The test platform's
//! text system advances every char by 0.6 × 12px = 7.2px.
use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};
use nv_terminal::{
    Terminal, TerminalOptions, TerminalSize,
    colors::Rgb8,
    frame::{FrameCursorShape, FrameOptions},
    metrics::{FontMetrics, content_size, grid_size},
};
use nv_terminal_view::{BLINK_INTERVAL, TerminalStyle, TerminalView, TerminalViewEvent};
use nv_theme::Theme;
use std::{cell::RefCell, rc::Rc};

fn open(cx: &mut TestAppContext) -> (Entity<TerminalView>, &mut VisualTestContext) {
    let (view, cx) = cx.add_window_view(|window, cx| {
        let size = TerminalSize {
            cols: 10,
            rows: 3,
            cell_width: 7.0,
            cell_height: 14.0,
        };
        let terminal = Terminal::new_test(size, TerminalOptions::default());
        TerminalView::new(
            terminal,
            TerminalStyle::from_theme(&Theme::dark_2026()),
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

fn feed(view: &Entity<TerminalView>, cx: &mut VisualTestContext, bytes: &[u8]) {
    view.update(cx, |v, cx| {
        v.update_terminal(cx, |t| t.feed(bytes));
        v.flush_events(cx);
    });
    cx.run_until_parked();
}

#[gpui::test]
fn the_grid_fits_the_pane(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    view.read_with(cx, |v, _| {
        let bounds = v.last_bounds().expect("painted");
        let g = v.geometry().expect("measured");
        let (w, h) = content_size(bounds.size.width.as_f32(), bounds.size.height.as_f32());
        let (cols, rows) = grid_size(
            FontMetrics {
                char_width: 7.2,
                char_height: g.char_height as f32 / g.scale,
            },
            g.scale,
            1.0,
            0.0,
            w,
            h,
        );
        let size = v.terminal().size();
        assert_eq!((size.cols, size.rows), (cols, rows));
        // In numbers: the test window is 1920 × 1080 points at 2×. Less 20 + 10 points
        // of padding and scrollbar, 1890 / 7.2 makes 262 columns; less 8 + 8 points of
        // padding, 1064 points of 16-point lines (32 device pixels) make 66 rows.
        assert_eq!(
            (
                bounds.size.width.as_f32(),
                bounds.size.height.as_f32(),
                g.scale
            ),
            (1920.0, 1080.0, 2.0)
        );
        assert_eq!(g.char_height, 32);
        assert_eq!((size.cols, size.rows), (262, 66));
        assert_eq!(size.cell_width, g.cell_width_pt());
    });
}

#[gpui::test]
fn output_repaints(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    let before = view.read_with(cx, |v, _| v.frames_painted());
    feed(&view, cx, b"hello \x1b[31mred\x1b[0m\r\n\xe4\xb8\xad");
    view.read_with(cx, |v, _| {
        assert!(v.frames_painted() > before);
        assert_eq!(v.terminal().screen_text(), "hello red\n中");
    });
}

#[gpui::test]
fn find_matches_repaint_the_view_and_are_shared_not_copied(cx: &mut TestAppContext) {
    use nv_terminal::search::{GridPoint, Match};
    let (view, cx) = open(cx);
    let matches = Rc::new(vec![Match {
        start: GridPoint { line: 0, column: 0 },
        end: GridPoint { line: 0, column: 1 },
    }]);
    let before = view.read_with(cx, |v, _| v.frames_painted());
    view.update(cx, |v, cx| v.set_find_matches(matches.clone(), Some(0), cx));
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert!(v.frames_painted() > before, "the matches are painted");
        let (shown, current) = v.find_matches();
        assert_eq!(shown, matches.as_slice());
        assert_eq!(current, Some(0));
    });
    // The same list and current match again: nothing to repaint.
    let before = view.read_with(cx, |v, _| v.frames_painted());
    view.update(cx, |v, cx| v.set_find_matches(matches.clone(), Some(0), cx));
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, _| v.frames_painted()), before);
    assert_eq!(
        Rc::strong_count(&matches),
        2,
        "the view holds the list, not a copy"
    );
}

#[gpui::test]
fn focus_changes_the_cursor(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    let shape = |view: &Entity<TerminalView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| {
            let focused = v.is_focused();
            let options = FrameOptions {
                focused,
                ..v.style().frame
            };
            v.terminal().frame(options).cursor.map(|c| c.shape)
        })
    };
    assert!(view.read_with(cx, |v, _| v.is_focused()));
    assert_eq!(shape(&view, cx), Some(FrameCursorShape::Block));
    cx.deactivate_window();
    cx.run_until_parked();
    assert!(!view.read_with(cx, |v, _| v.is_focused()));
    assert_eq!(shape(&view, cx), Some(FrameCursorShape::Outline));
}

#[gpui::test]
fn the_cursor_blinks_only_when_asked(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    cx.executor().advance_clock(BLINK_INTERVAL * 3);
    cx.run_until_parked();
    assert!(view.read_with(cx, |v, _| v.blink_on()), "steady by default");
    // DECSCUSR 5: a blinking bar.
    feed(&view, cx, b"\x1b[5 q");
    cx.executor().advance_clock(BLINK_INTERVAL);
    cx.run_until_parked();
    assert!(!view.read_with(cx, |v, _| v.blink_on()));
    cx.executor().advance_clock(BLINK_INTERVAL);
    cx.run_until_parked();
    assert!(view.read_with(cx, |v, _| v.blink_on()));
}

#[gpui::test]
fn a_cursor_style_change_restarts_the_blink(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    feed(&view, cx, b"\x1b[5 q");
    cx.executor().advance_clock(BLINK_INTERVAL);
    cx.run_until_parked();
    assert!(!view.read_with(cx, |v, _| v.blink_on()));
    // DECSCUSR 2 (a steady block): the cursor shows at once, not at the next tick (no
    // clock advances here). The events come through the view's pump, as a process's do.
    feed(&view, cx, b"\x1b[2 q");
    assert!(view.read_with(cx, |v, _| v.blink_on()));
}

#[gpui::test]
fn osc_52_copies_to_the_clipboard(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    feed(&view, cx, b"\x1b]52;c;aGVsbG8=\x07");
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(copied.as_deref(), Some("hello"));
}

#[gpui::test]
fn titles_are_reported(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, e: &TerminalViewEvent, _| {
            seen.borrow_mut().push(e.clone())
        })
        .detach();
    });
    feed(&view, cx, b"\x1b]0;vim README\x07");
    assert_eq!(*events.borrow(), vec![TerminalViewEvent::TitleChanged]);
    assert_eq!(
        view.read_with(cx, |v, _| v.title()),
        Some("vim README".into())
    );
}

#[gpui::test]
fn a_new_style_recolours_and_remeasures(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    view.update(cx, |v, cx| {
        let mut style = TerminalStyle::from_theme(&Theme::light_2026());
        style.font_size = gpui::px(24.0);
        v.set_style(style, cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_ne!(v.terminal().palette().background, Rgb8(0x19, 0x1a, 0x1b));
        let g = v.geometry().unwrap();
        assert_eq!(
            g.cell_width as f32 / g.scale,
            (24.0f32 * 0.6 * g.scale).floor() / g.scale
        );
    });
}
