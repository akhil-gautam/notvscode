use nv_settings::InactiveCursorStyle;
use nv_terminal::{
    Terminal, TerminalOptions, TerminalSize,
    alacritty_terminal::{
        index::{Column, Line, Point, Side},
        selection::{Selection, SelectionType},
    },
    colors::{Rgb8, TerminalLocation, TerminalPalette, contrast_ratio},
    frame::{FrameCursorShape, FrameOptions, Underline},
};
use nv_theme::Theme;

fn term(cols: u16, rows: u16) -> Terminal {
    let size = TerminalSize {
        cols,
        rows,
        cell_width: 7.0,
        cell_height: 14.0,
    };
    let mut t = Terminal::new_test(size, TerminalOptions::default());
    t.set_palette(TerminalPalette::from_theme(
        &Theme::dark_2026(),
        TerminalLocation::Panel,
    ));
    t
}

fn exact() -> FrameOptions {
    FrameOptions {
        minimum_contrast_ratio: 1.0,
        ..FrameOptions::default()
    }
}

const BG: Rgb8 = Rgb8(0x19, 0x1a, 0x1b);
const FG: Rgb8 = Rgb8(0xcc, 0xcc, 0xcc);

#[test]
fn plain_text_uses_the_default_colours() {
    let mut t = term(10, 3);
    t.feed(b"hi");
    let f = t.frame(exact());
    assert_eq!((f.cols, f.rows), (10, 3));
    assert_eq!(f.background, BG);
    assert_eq!(f.row_text(0), "hi        ");
    let c = f.cell(0, 0).unwrap();
    assert_eq!((c.ch, c.fg, c.bg, c.fg_alpha), ('h', FG, None, 1.0));
    assert!(f.cell(3, 0).is_none() && f.cell(0, 10).is_none());
}

#[test]
fn sgr_colours() {
    let mut t = term(20, 2);
    t.feed(b"\x1b[31mr\x1b[1mR\x1b[0m\x1b[38;5;196mx\x1b[38;2;1;2;3my\x1b[44mb\x1b[0m");
    let f = t.frame(exact());
    let fg = |col| f.cell(0, col).unwrap().fg;
    assert_eq!(fg(0), Rgb8(0xcd, 0x31, 0x31), "ansi red");
    assert_eq!(fg(1), Rgb8(0xf1, 0x4c, 0x4c), "bold red is bright red");
    assert_eq!(fg(2), Rgb8(0xff, 0, 0));
    assert_eq!(fg(3), Rgb8(1, 2, 3));
    assert_eq!(f.cell(0, 4).unwrap().bg, Some(Rgb8(0x24, 0x72, 0xc8)));

    let no_bright = FrameOptions {
        bold_is_bright: false,
        ..exact()
    };
    assert_eq!(
        t.frame(no_bright).cell(0, 1).unwrap().fg,
        Rgb8(0xcd, 0x31, 0x31)
    );
}

#[test]
fn inverse_dim_hidden_and_decorations() {
    let mut t = term(20, 2);
    t.feed(
        b"\x1b[7mi\x1b[0m\x1b[2md\x1b[0m\x1b[8mh\x1b[0m\x1b[4mu\x1b[4:3mc\x1b[0m\x1b[9ms\x1b[3mt",
    );
    let f = t.frame(exact());
    let c = |col| f.cell(0, col).unwrap().clone();
    assert_eq!(
        (c(0).fg, c(0).bg),
        (BG, Some(FG)),
        "inverse swaps the defaults"
    );
    assert_eq!(c(1).fg_alpha, 0.5);
    assert!(c(2).hidden);
    assert_eq!(c(3).underline, Underline::Single);
    assert_eq!(c(4).underline, Underline::Curly);
    assert!(c(5).strikeout && !c(5).italic);
    assert!(c(6).italic);
}

#[test]
fn minimum_contrast_ratio_lightens_dark_text() {
    let mut t = term(10, 2);
    t.feed(b"\x1b[34mb\x1b[0m\x1b[2;34md\x1b[0m\x1b[34m\xe2\x94\x80");
    let f = t.frame(FrameOptions::default());
    let blue = f.cell(0, 0).unwrap().fg;
    assert_eq!(blue, Rgb8(0x4e, 0x8e, 0xd3));
    assert!(contrast_ratio(BG, blue) >= 4.5);
    // Dim text only needs half the ratio; box drawing keeps its colour.
    let dim = f.cell(0, 1).unwrap();
    assert!(contrast_ratio(BG, dim.fg) >= 2.25);
    assert_eq!(f.cell(0, 2).unwrap().fg, Rgb8(0x24, 0x72, 0xc8));
}

#[test]
fn wide_characters() {
    let mut t = term(10, 2);
    t.feed("中a".as_bytes());
    let f = t.frame(exact());
    assert!(f.cell(0, 0).unwrap().wide);
    assert!(f.cell(0, 1).unwrap().spacer);
    assert_eq!(f.cell(0, 2).unwrap().ch, 'a');
    assert_eq!(f.row_text(0).trim_end(), "中a");
}

#[test]
fn selection_background() {
    let mut t = term(10, 2);
    t.feed(b"ab\x1b[41mc");
    t.with_term_mut(|term| {
        let mut s = Selection::new(
            SelectionType::Simple,
            Point::new(Line(0), Column(0)),
            Side::Left,
        );
        s.update(Point::new(Line(0), Column(2)), Side::Right);
        term.selection = Some(s);
    });
    let palette = t.palette().clone();
    let f = t.frame(exact());
    assert_eq!(f.cell(0, 0).unwrap().bg, Some(palette.selection));
    assert_ne!(
        f.cell(0, 2).unwrap().bg,
        Some(palette.selection),
        "blended over red"
    );
    assert_eq!(f.cell(0, 3).unwrap().bg, None);
    let unfocused = t.frame(FrameOptions {
        focused: false,
        ..exact()
    });
    assert_eq!(
        unfocused.cell(0, 0).unwrap().bg,
        Some(palette.selection_inactive)
    );
}

#[test]
fn cursor_shapes() {
    let mut t = term(10, 3);
    t.feed(b"ab");
    let f = t.frame(exact());
    let c = f.cursor.unwrap();
    assert_eq!((c.row, c.col, c.shape), (0, 2, FrameCursorShape::Block));
    assert_eq!(
        (c.color, c.text_color, c.blinking),
        (Rgb8(0xbf, 0xbf, 0xbf), BG, false)
    );

    let unfocused = FrameOptions {
        focused: false,
        ..exact()
    };
    assert_eq!(
        t.frame(unfocused).cursor.unwrap().shape,
        FrameCursorShape::Outline
    );
    let none = FrameOptions {
        cursor_inactive: InactiveCursorStyle::None,
        ..unfocused
    };
    assert_eq!(t.frame(none).cursor, None);

    t.feed(b"\x1b[5 q");
    let c = t.frame(exact()).cursor.unwrap();
    assert_eq!((c.shape, c.blinking), (FrameCursorShape::Line, true));
    t.feed(b"\x1b[4 q");
    let c = t.frame(exact()).cursor.unwrap();
    assert_eq!((c.shape, c.blinking), (FrameCursorShape::Underline, false));
    t.feed(b"\x1b[?25l");
    assert_eq!(t.frame(exact()).cursor, None);
}

#[test]
fn cursor_style_setting_is_the_default() {
    let size = TerminalSize {
        cols: 10,
        rows: 2,
        cell_width: 7.0,
        cell_height: 14.0,
    };
    let options = TerminalOptions {
        cursor_style: nv_settings::TerminalCursorStyle::Line,
        cursor_blinking: true,
        ..TerminalOptions::default()
    };
    let mut t = Terminal::new_test(size, options);
    let c = t.frame(exact()).cursor.unwrap();
    assert_eq!((c.shape, c.blinking), (FrameCursorShape::Line, true));
    t.set_options(&TerminalOptions::default());
    let c = t.frame(exact()).cursor.unwrap();
    assert_eq!((c.shape, c.blinking), (FrameCursorShape::Block, false));
}

#[test]
fn scrolled_up_view_hides_the_cursor() {
    let mut t = term(10, 2);
    t.feed(b"1\r\n2\r\n3\r\n4");
    t.with_term_mut(|term| {
        term.scroll_display(nv_terminal::alacritty_terminal::grid::Scroll::Delta(2))
    });
    let f = t.frame(exact());
    assert_eq!(f.display_offset, 2);
    assert_eq!(f.history_size, 2);
    assert_eq!(f.row_text(0).trim_end(), "1");
    assert_eq!(f.cursor, None);
}

#[test]
fn colour_queries_and_overrides() {
    let mut t = term(10, 2);
    t.feed(b"\x1b]11;?\x07");
    t.poll_events();
    let reply = String::from_utf8(t.take_written()).unwrap();
    assert!(reply.contains("rgb:1919/1a1a/1b1b"), "{reply:?}");
    t.feed(b"\x1b]4;1;rgb:12/34/56\x07\x1b[31mx");
    t.poll_events();
    assert_eq!(
        t.frame(exact()).cell(0, 0).unwrap().fg,
        Rgb8(0x12, 0x34, 0x56)
    );
}
