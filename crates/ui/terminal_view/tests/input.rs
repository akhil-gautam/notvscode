//! Keys, text, the clipboard and the mouse on a TerminalView over a test terminal.
use gpui::{
    ClipboardItem, Entity, EntityInputHandler, Focusable, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollDelta, ScrollWheelEvent, TestAppContext,
    VisualTestContext, point, px,
};
use nv_terminal::{Terminal, TerminalOptions, TerminalSize, links::LinkTarget};
use nv_terminal_view::{SLIDER_HIDE, TerminalStyle, TerminalView, TerminalViewEvent};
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

fn written(view: &Entity<TerminalView>, cx: &mut VisualTestContext) -> Vec<u8> {
    view.update(cx, |v, cx| v.update_terminal(cx, |t| t.take_written()))
}

/// Window position inside cell (`row`, `col`), in its left half.
fn cell(
    view: &Entity<TerminalView>,
    cx: &mut VisualTestContext,
    row: usize,
    col: usize,
) -> Point<Pixels> {
    view.read_with(cx, |v, _| {
        let b = v.last_bounds().unwrap();
        let g = v.geometry().unwrap();
        point(
            b.origin.x + px(20.0 + col as f32 * g.cell_width_pt() + 1.0),
            b.origin.y + px(8.0 + row as f32 * g.cell_height_pt() + 2.0),
        )
    })
}

fn down(cx: &mut VisualTestContext, position: Point<Pixels>, count: usize, modifiers: Modifiers) {
    cx.simulate_event(MouseDownEvent {
        position,
        modifiers,
        button: MouseButton::Left,
        click_count: count,
        first_mouse: false,
    });
}

fn up(cx: &mut VisualTestContext, position: Point<Pixels>, modifiers: Modifiers) {
    cx.simulate_event(MouseUpEvent {
        position,
        modifiers,
        button: MouseButton::Left,
        click_count: 1,
    });
}

#[gpui::test]
fn typing_and_keys(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    cx.simulate_input("ls");
    assert_eq!(written(&view, cx), b"ls");
    cx.simulate_keystrokes("enter ctrl-c up tab backspace");
    assert_eq!(written(&view, cx), b"\r\x03\x1b[A\t\x7f");
    feed(&view, cx, b"\x1b[?1h");
    cx.simulate_keystrokes("up");
    assert_eq!(written(&view, cx), b"\x1bOA", "application cursor keys");
}

#[gpui::test]
fn typing_scrolls_to_the_bottom(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    let lines: String = (0..100).map(|i| format!("{i}\r\n")).collect();
    feed(&view, cx, lines.as_bytes());
    view.update(cx, |v, cx| v.update_terminal(cx, |t| t.scroll_lines(5)));
    assert_eq!(view.read_with(cx, |v, _| v.terminal().display_offset()), 5);
    cx.simulate_input("x");
    assert_eq!(view.read_with(cx, |v, _| v.terminal().display_offset()), 0);
}

#[gpui::test]
fn cmd_a_selects_all_and_copy_copies(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    feed(&view, cx, b"one\r\ntwo");
    cx.simulate_keystrokes("cmd-a");
    assert_eq!(written(&view, cx), b"", "cmd+a is not sent");
    assert!(view.read_with(cx, |v, _| v.has_selection()));
    assert!(view.update(cx, |v, cx| v.copy_selection(cx)));
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
        Some("one\ntwo")
    );
    view.update(cx, |v, cx| v.clear_selection(cx));
    assert!(!view.update(cx, |v, cx| v.copy_selection(cx)));
}

#[gpui::test]
fn paste_is_bracketed_when_asked(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    cx.write_to_clipboard(ClipboardItem::new_string("a\nb".into()));
    view.update(cx, |v, cx| v.paste(cx));
    assert_eq!(written(&view, cx), b"a\rb");
    feed(&view, cx, b"\x1b[?2004h");
    view.update(cx, |v, cx| v.paste(cx));
    assert_eq!(written(&view, cx), b"\x1b[200~a\rb\x1b[201~");
    view.update(cx, |v, cx| v.send_text("echo hi\n", cx));
    assert_eq!(written(&view, cx), b"echo hi\r");
}

#[gpui::test]
fn ime_composition(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.replace_and_mark_text_in_range(None, "ㅎ", None, window, cx);
            assert_eq!(v.marked_text(), Some("ㅎ"));
            assert_eq!(v.marked_text_range(window, cx), Some(0..1));
            assert!(
                v.bounds_for_range(0..1, Default::default(), window, cx)
                    .is_some()
            );
            v.replace_text_in_range(None, "한", window, cx);
            assert_eq!(v.marked_text(), None);
        })
    });
    assert_eq!(written(&view, cx), "한".as_bytes());
}

#[gpui::test]
fn drag_selects_and_double_click_selects_a_word(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    feed(&view, cx, b"hello brave world");
    let (a, b) = (cell(&view, cx, 0, 0), cell(&view, cx, 0, 4));
    down(cx, a, 1, Modifiers::default());
    cx.simulate_event(MouseMoveEvent {
        position: point(b.x + px(4.0), b.y),
        pressed_button: Some(MouseButton::Left),
        modifiers: Modifiers::default(),
    });
    up(cx, b, Modifiers::default());
    let sel = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.terminal().selection_text());
    assert_eq!(sel(cx).as_deref(), Some("hello"));
    let w = cell(&view, cx, 0, 8);
    down(cx, w, 2, Modifiers::default());
    up(cx, w, Modifiers::default());
    assert_eq!(sel(cx).as_deref(), Some("brave"));
    // A plain click clears it.
    down(cx, w, 1, Modifiers::default());
    up(cx, w, Modifiers::default());
    assert_eq!(sel(cx), None);
}

#[gpui::test]
fn the_wheel_scrolls_back(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    let lines: String = (0..100).map(|i| format!("{i}\r\n")).collect();
    feed(&view, cx, lines.as_bytes());
    let at = cell(&view, cx, 1, 1);
    cx.simulate_event(ScrollWheelEvent {
        position: at,
        delta: ScrollDelta::Lines(point(0., 3.)),
        ..Default::default()
    });
    assert_eq!(view.read_with(cx, |v, _| v.terminal().display_offset()), 3);
    cx.simulate_event(ScrollWheelEvent {
        position: at,
        delta: ScrollDelta::Lines(point(0., -1.)),
        ..Default::default()
    });
    assert_eq!(view.read_with(cx, |v, _| v.terminal().display_offset()), 2);
}

#[gpui::test]
fn alt_makes_a_wheel_sent_to_the_program_fast(cx: &mut TestAppContext) {
    // xterm.js `_applyScrollModifier`: on the alternate screen a one-line notch is damped
    // to nothing, and `fastScrollModifier` (VS Code leaves xterm's "alt") multiplies it by
    // the fast sensitivity. Ctrl does nothing.
    let (view, cx) = open(cx);
    feed(&view, cx, b"\x1b[?1049h");
    let at = cell(&view, cx, 1, 1);
    let notch = |modifiers: Modifiers, cx: &mut VisualTestContext| {
        cx.simulate_event(ScrollWheelEvent {
            position: at,
            delta: ScrollDelta::Lines(point(0., 1.)),
            modifiers,
            ..Default::default()
        });
        written(&view, cx)
    };
    assert_eq!(notch(Modifiers::default(), cx), b"");
    assert_eq!(notch(Modifiers::control(), cx), b"");
    assert_eq!(notch(Modifiers::alt(), cx), b"\x1b[A");
}

#[gpui::test]
fn the_slider_hides_after_the_wheel_stops(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    let lines: String = (0..100).map(|i| format!("{i}\r\n")).collect();
    feed(&view, cx, lines.as_bytes());
    let at = cell(&view, cx, 1, 1);
    let wheel = |cx: &mut VisualTestContext| {
        cx.simulate_event(ScrollWheelEvent {
            position: at,
            delta: ScrollDelta::Lines(point(0., 1.)),
            ..Default::default()
        })
    };
    wheel(cx);
    cx.executor().advance_clock(SLIDER_HIDE / 2);
    wheel(cx);
    // The pointer leaves; the slider stays until SLIDER_HIDE after the last scroll.
    let outside = view.read_with(cx, |v, _| {
        let b = v.last_bounds().unwrap();
        b.origin + point(b.size.width + px(50.), b.size.height + px(50.))
    });
    cx.simulate_event(MouseMoveEvent {
        position: outside,
        pressed_button: None,
        modifiers: Modifiers::default(),
    });
    cx.run_until_parked();
    assert!(view.read_with(cx, |v, _| v.slider_shown()));
    cx.executor().advance_clock(SLIDER_HIDE / 2);
    cx.run_until_parked();
    assert!(
        view.read_with(cx, |v, _| v.slider_shown()),
        "timed from the last scroll"
    );
    cx.executor().advance_clock(SLIDER_HIDE);
    cx.run_until_parked();
    assert!(!view.read_with(cx, |v, _| v.slider_shown()));
}

#[gpui::test]
fn clicks_are_reported_to_programs_that_track_the_mouse(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    feed(&view, cx, b"\x1b[?1000h\x1b[?1006h");
    let at = cell(&view, cx, 1, 2);
    down(cx, at, 1, Modifiers::default());
    up(cx, at, Modifiers::default());
    assert_eq!(written(&view, cx), b"\x1b[<0;3;2M\x1b[<0;3;2m");
    assert!(!view.read_with(cx, |v, _| v.has_selection()));
}

#[gpui::test]
fn links_are_looked_up_once_per_cell_and_output(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    feed(&view, cx, b"see https://example.com/x now");
    let hover = |cx: &mut VisualTestContext, position| {
        cx.simulate_event(MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers: Modifiers::default(),
        })
    };
    let lookups = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.link_lookups());
    let at = cell(&view, cx, 0, 8);
    hover(cx, at);
    let first = lookups(cx);
    hover(cx, at + point(px(1.), px(1.)));
    assert_eq!(lookups(cx), first, "the same cell");
    let next = cell(&view, cx, 0, 9);
    hover(cx, next);
    assert_eq!(lookups(cx), first + 1);
    // New output under a still pointer: the underline follows it.
    assert!(view.read_with(cx, |v, _| v.hovered_link().is_some()));
    feed(&view, cx, b"\x1b[2J");
    assert!(view.read_with(cx, |v, _| v.hovered_link().is_none()));
    assert_eq!(lookups(cx), first + 2);
}

#[gpui::test]
fn cmd_click_opens_a_link(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    let opened = Rc::new(RefCell::new(Vec::new()));
    let seen = opened.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, e: &TerminalViewEvent, _| {
            if let TerminalViewEvent::OpenLink(t) = e {
                seen.borrow_mut().push(t.clone());
            }
        })
        .detach();
    });
    feed(&view, cx, b"see https://example.com/x now");
    let at = cell(&view, cx, 0, 8);
    cx.simulate_event(MouseMoveEvent {
        position: at,
        pressed_button: None,
        modifiers: Modifiers::default(),
    });
    let spans = view.read_with(cx, |v, _| v.hovered_link().map(|l| l.spans.clone()));
    assert_eq!(spans, Some(vec![(0, 4..25)]), "hovering underlines it");
    down(cx, at, 1, Modifiers::default());
    up(cx, at, Modifiers::default());
    assert!(
        opened.borrow().is_empty(),
        "a plain click does not follow it"
    );
    down(cx, at, 1, Modifiers::command());
    up(cx, at, Modifiers::command());
    assert_eq!(
        *opened.borrow(),
        vec![LinkTarget::Url("https://example.com/x".into())]
    );
}
