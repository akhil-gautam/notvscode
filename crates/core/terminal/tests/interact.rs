use nv_terminal::{
    Terminal, TerminalOptions, TerminalSize,
    alacritty_terminal::term::TermMode,
    interact::{
        CellPoint, MouseAction, MouseButton, MouseModifiers, MouseReport, SelectionKind,
        WheelAccumulator, encode_mouse,
    },
};

fn term(cols: u16, rows: u16) -> Terminal {
    let size = TerminalSize {
        cols,
        rows,
        cell_width: 7.0,
        cell_height: 14.0,
    };
    Terminal::new_test(size, TerminalOptions::default())
}

fn at(row: usize, col: usize) -> CellPoint {
    CellPoint {
        row,
        col,
        right_half: false,
    }
}

fn right(row: usize, col: usize) -> CellPoint {
    CellPoint {
        right_half: true,
        ..at(row, col)
    }
}

#[test]
fn drag_selects_text() {
    let mut t = term(20, 3);
    t.feed(b"hello world\r\nsecond line");
    t.start_selection(SelectionKind::Simple, at(0, 6));
    assert!(!t.has_selection(), "a click alone selects nothing");
    assert_eq!(t.selection_text(), None);
    t.update_selection(right(0, 10));
    assert_eq!(t.selection_text().as_deref(), Some("world"));
    t.update_selection(right(1, 5));
    assert_eq!(t.selection_text().as_deref(), Some("world\nsecond"));
    t.clear_selection();
    assert_eq!(t.selection_text(), None);
}

#[test]
fn double_click_selects_a_word_triple_click_a_line() {
    let mut t = term(30, 3);
    t.feed(b"echo \"some-path/file.rs\" (x)");
    t.start_selection(SelectionKind::Word, at(0, 8));
    assert_eq!(t.selection_text().as_deref(), Some("some-path/file.rs"));
    t.start_selection(SelectionKind::Line, at(0, 2));
    assert_eq!(
        t.selection_text().as_deref(),
        Some("echo \"some-path/file.rs\" (x)")
    );
}

#[test]
fn column_selection_and_select_all() {
    let mut t = term(10, 3);
    t.feed(b"abcd\r\nefgh\r\nijkl");
    t.start_selection(SelectionKind::Column, at(0, 1));
    t.update_selection(right(2, 2));
    assert_eq!(t.selection_text().as_deref(), Some("bc\nfg\njk"));
    t.select_all();
    assert_eq!(t.selection_text().as_deref(), Some("abcd\nefgh\nijkl"));
}

#[test]
fn points_outside_the_grid_are_clamped() {
    let mut t = term(5, 2);
    t.feed(b"abc");
    t.start_selection(SelectionKind::Simple, at(0, 0));
    t.update_selection(right(99, 99));
    assert_eq!(
        t.selection_text().as_deref(),
        Some("abc\n"),
        "the empty row too"
    );
}

#[test]
fn a_one_row_terminal_pages_nothing() {
    // xterm.js `scrollPages`: rows less one.
    let mut t = term(10, 1);
    t.feed(b"1\r\n2\r\n3");
    t.scroll_page(true);
    assert_eq!(t.display_offset(), 0);
}

#[test]
fn select_all_includes_scrollback() {
    let mut t = term(10, 2);
    t.feed(b"1\r\n2\r\n3\r\n4");
    t.select_all();
    assert_eq!(t.selection_text().as_deref(), Some("1\n2\n3\n4"));
}

#[test]
fn scrolling_and_user_input() {
    let mut t = term(10, 2);
    t.feed(b"1\r\n2\r\n3\r\n4\r\n5");
    t.scroll_lines(2);
    assert_eq!(t.display_offset(), 2);
    t.scroll_to_top();
    assert_eq!(t.display_offset(), 3);
    // xterm.js `scrollPages`: a page is the rows less one, so one line stays in view.
    t.scroll_page(false);
    assert_eq!(t.display_offset(), 2);
    t.scroll_page(true);
    assert_eq!(t.display_offset(), 3);
    t.select_all();
    t.user_input(b"x".to_vec());
    assert_eq!(t.display_offset(), 0, "typing scrolls to the bottom");
    assert!(!t.has_selection(), "and clears the selection");
    assert_eq!(t.take_written(), b"x");
}

#[test]
fn wheel_scrolls_or_sends_arrows_or_reports() {
    let mut t = term(10, 2);
    t.feed(b"1\r\n2\r\n3\r\n4\r\n5");
    t.wheel(2, at(0, 0), MouseModifiers::default());
    assert_eq!(t.display_offset(), 2);
    t.wheel(-5, at(0, 0), MouseModifiers::default());
    assert_eq!(t.display_offset(), 0);

    // Alternate screen (less, vim) without mouse tracking: arrow keys.
    // One arrow or one report per wheel event, however far it moved (xterm.js
    // `_handlePassiveWheel`, `_triggerMouseEvent`); shift sends nothing.
    t.feed(b"\x1b[?1049h");
    assert!(t.wheel_reports());
    t.feed(b"text");
    t.select_all();
    t.wheel(2, at(0, 0), MouseModifiers::default());
    assert_eq!(t.take_written(), b"\x1b[A");
    assert!(!t.has_selection(), "arrows are user input");
    t.feed(b"\x1b[?1h");
    t.wheel(-7, at(0, 0), MouseModifiers::default());
    assert_eq!(t.take_written(), b"\x1bOB");
    let shift = MouseModifiers {
        shift: true,
        ..MouseModifiers::default()
    };
    t.wheel(1, at(0, 0), shift);
    assert_eq!(t.take_written(), b"");

    // Mouse tracking: wheel buttons.
    t.feed(b"\x1b[?1000h\x1b[?1006h");
    t.wheel(3, at(1, 4), MouseModifiers::default());
    assert_eq!(t.take_written(), b"\x1b[<64;5;2M");
    t.wheel(1, at(1, 4), shift);
    assert_eq!(t.take_written(), b"");
}

#[test]
fn mouse_encodings() {
    let click = TermMode::MOUSE_REPORT_CLICK;
    let sgr = click | TermMode::SGR_MOUSE;
    let press = MouseReport {
        button: Some(MouseButton::Left),
        action: MouseAction::Press,
        row: 0,
        col: 0,
        mods: MouseModifiers::default(),
    };
    assert_eq!(encode_mouse(TermMode::empty(), press), None);
    assert_eq!(encode_mouse(click, press).unwrap(), b"\x1b[M !!");
    let release = MouseReport {
        action: MouseAction::Release,
        ..press
    };
    assert_eq!(encode_mouse(click, release).unwrap(), b"\x1b[M#!!");
    assert_eq!(encode_mouse(sgr, release).unwrap(), b"\x1b[<0;1;1m");
    let right_ctrl = MouseReport {
        button: Some(MouseButton::Right),
        row: 4,
        col: 9,
        mods: MouseModifiers {
            ctrl: true,
            shift: true,
            alt: false,
        },
        ..press
    };
    assert_eq!(encode_mouse(sgr, right_ctrl).unwrap(), b"\x1b[<22;10;5M");
    // Motion only when asked for: drags with 1002, any motion with 1003.
    let drag = MouseReport {
        action: MouseAction::Move,
        ..press
    };
    let hover = MouseReport {
        button: None,
        ..drag
    };
    assert_eq!(encode_mouse(sgr, drag), None);
    let drag_mode = sgr | TermMode::MOUSE_DRAG;
    assert_eq!(encode_mouse(drag_mode, drag).unwrap(), b"\x1b[<32;1;1M");
    assert_eq!(encode_mouse(drag_mode, hover), None);
    let motion = sgr | TermMode::MOUSE_MOTION;
    assert_eq!(encode_mouse(motion, hover).unwrap(), b"\x1b[<35;1;1M");
    // X10 cannot address far cells; SGR can.
    let far = MouseReport { col: 300, ..press };
    assert_eq!(encode_mouse(click, far), None);
    assert_eq!(encode_mouse(sgr, far).unwrap(), b"\x1b[<0;301;1M");
}

#[test]
fn reports_outside_the_grid_are_dropped() {
    // xterm.js `_triggerMouseEvent` returns early when `col >= cols || row >= rows`.
    let mut t = term(10, 2);
    t.feed(b"\x1b[?1000h\x1b[?1006h");
    for (row, col) in [(0, 10), (2, 0), (0, 300)] {
        let report = MouseReport {
            button: Some(MouseButton::Left),
            action: MouseAction::Press,
            row,
            col,
            mods: MouseModifiers::default(),
        };
        assert!(t.report_mouse(report), "still the program's event");
    }
    assert_eq!(t.take_written(), b"");
}

#[test]
fn report_mouse_only_when_tracking() {
    let mut t = term(10, 2);
    let press = MouseReport {
        button: Some(MouseButton::Left),
        action: MouseAction::Press,
        row: 1,
        col: 2,
        mods: MouseModifiers::default(),
    };
    assert!(!t.report_mouse(press));
    t.feed(b"\x1b[?1000h\x1b[?1006h");
    assert!(t.report_mouse(press));
    assert_eq!(t.take_written(), b"\x1b[<0;3;2M");
}

#[test]
fn focus_reports() {
    let mut t = term(10, 2);
    t.set_focused(true);
    assert_eq!(t.take_written(), b"");
    t.feed(b"\x1b[?1004h");
    t.set_focused(false);
    t.set_focused(false);
    t.set_focused(true);
    assert_eq!(t.take_written(), b"\x1b[O\x1b[I");
}

#[test]
fn wheel_accumulator_keeps_fractions() {
    let mut w = WheelAccumulator::default();
    assert_eq!(w.lines(7.0, 14.0, 1.0, None), 0);
    assert_eq!(w.lines(7.0, 14.0, 1.0, None), 1);
    assert_eq!(w.lines(-28.0, 14.0, 1.0, None), -2);
    assert_eq!(w.lines(14.0, 14.0, 1.0, Some(5.0)), 5);
    assert_eq!(w.lines(14.0, 14.0, 2.0, None), 2);
    assert_eq!(w.lines(f32::NAN, 14.0, 1.0, None), 0);
    assert_eq!(w.lines(14.0, 0.0, 1.0, None), 0);
    // A non-finite setting does not poison later events.
    assert_eq!(w.lines(14.0, 14.0, f32::INFINITY, None), 0);
    assert_eq!(w.lines(14.0, 14.0, f32::NAN, Some(2.0)), 0);
    assert_eq!(w.lines(14.0, f32::NAN, 1.0, None), 0);
    assert_eq!(w.lines(14.0, 14.0, 1.0, None), 1);
}

#[test]
fn reported_wheel_deltas_under_50px_are_damped() {
    // xterm.js `_consumeWheelEvent`: a pixel delta under 50 counts ×0.3 (a trackpad).
    let mut w = WheelAccumulator::default();
    assert_eq!(w.report_lines(14.0, 14.0, 1.0, None), 0);
    assert_eq!(w.report_lines(14.0, 14.0, 1.0, None), 0);
    assert_eq!(w.report_lines(14.0, 14.0, 1.0, None), 0);
    assert_eq!(w.report_lines(14.0, 14.0, 1.0, None), 1);
    w.reset();
    assert_eq!(w.report_lines(-70.0, 14.0, 1.0, None), -5);
}

#[test]
fn select_all_stops_at_the_last_line_with_text() {
    let mut t = term(10, 6);
    t.feed(b"one\r\ntwo");
    t.select_all();
    assert_eq!(t.selection_text().as_deref(), Some("one\ntwo"));
    // The cursor's line counts even when empty (a fresh prompt line).
    t.feed(b"\r\n\r\n");
    t.select_all();
    assert_eq!(t.selection_text().as_deref(), Some("one\ntwo\n\n"));
}

#[test]
fn clear_keeps_the_prompt_line_on_top() {
    let mut t = term(10, 3);
    t.feed(b"1\r\n2\r\n3\r\n4\r\n$ ls");
    assert_eq!(t.history_size(), 2);
    t.scroll_lines(1);
    t.select_all();
    t.clear();
    assert_eq!(t.history_size(), 0);
    assert_eq!(t.display_offset(), 0);
    assert!(!t.has_selection());
    assert_eq!(t.screen_text(), "$ ls");
    // The cursor stays at the end of the prompt.
    t.feed(b"x");
    assert_eq!(t.screen_text(), "$ lsx");
    // On the first line with no scrollback there is nothing to clear.
    let mut t = term(10, 3);
    t.feed(b"$ \x1b[3;1Hz\x1b[1;3H");
    t.clear();
    assert_eq!(t.screen_text(), "$\n\nz", "the screen stays");
    t.feed(b"\x1b[2J\x1b[H$ ");
    t.clear();
    assert_eq!(t.screen_text(), "$");
    // Cleared rows are blank with the default colours, not the cursor's (xterm.js
    // `getBlankLine(DEFAULT_ATTR_DATA)`).
    let mut t = term(10, 3);
    t.feed(b"1\r\n2\r\n3\r\n\x1b[41m$ ");
    t.clear();
    let bg = t.with_term(|term| {
        use nv_terminal::alacritty_terminal::index::{Column, Line};
        term.grid()[Line(1)][Column(0)].bg
    });
    assert_eq!(
        bg,
        nv_terminal::alacritty_terminal::vte::ansi::Color::Named(
            nv_terminal::alacritty_terminal::vte::ansi::NamedColor::Background
        )
    );
}
