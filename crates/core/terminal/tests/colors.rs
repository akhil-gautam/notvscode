use nv_terminal::colors::{
    Rgb8, TerminalLocation, TerminalPalette, blend, contrast_ratio, ensure_contrast_ratio,
    excluded_from_contrast,
};
use nv_theme::Theme;

#[test]
fn dark_2026_palette() {
    let p = TerminalPalette::from_theme(&Theme::dark_2026(), TerminalLocation::Panel);
    assert_eq!(p.background, Rgb8(0x19, 0x1a, 0x1b));
    assert_eq!(p.foreground, Rgb8(0xcc, 0xcc, 0xcc));
    assert_eq!(p.cursor, Rgb8(0xbf, 0xbf, 0xbf));
    assert_eq!(p.cursor_accent, Rgb8(0x19, 0x1a, 0x1b));
    // #3994BC33 over #191A1B.
    assert_eq!(
        p.selection,
        blend(p.background, Rgb8(0x39, 0x94, 0xbc), 0.2)
    );
    assert_eq!(p.selection_foreground, None);
    assert_eq!(p.ansi[0], Rgb8(0, 0, 0));
    assert_eq!(p.ansi[1], Rgb8(0xcd, 0x31, 0x31));
    assert_eq!(p.ansi[9], Rgb8(0xf1, 0x4c, 0x4c));
    assert_eq!(p.ansi[15], Rgb8(0xe5, 0xe5, 0xe5));
}

#[test]
fn background_falls_back_to_the_location() {
    let t = Theme::dark_modern();
    let panel = TerminalPalette::from_theme(&t, TerminalLocation::Panel);
    let editor = TerminalPalette::from_theme(&t, TerminalLocation::Editor);
    assert!(
        t.color("terminal.background").is_none(),
        "Dark Modern has no terminal.background, so the location's colour is used"
    );
    let expect = |k: &str| Rgb8::from_rgba(t.color(k).unwrap());
    assert_eq!(panel.background, expect("panel.background"));
    assert_eq!(editor.background, expect("editor.background"));
}

#[test]
fn indexed_palette() {
    let p = TerminalPalette::from_theme(&Theme::dark_2026(), TerminalLocation::Panel);
    assert_eq!(p.indexed(3), p.ansi[3]);
    assert_eq!(p.indexed(16), Rgb8(0, 0, 0));
    assert_eq!(p.indexed(196), Rgb8(0xff, 0, 0));
    assert_eq!(p.indexed(231), Rgb8(0xff, 0xff, 0xff));
    assert_eq!(p.indexed(110), Rgb8(0x87, 0xaf, 0xd7));
    assert_eq!(p.indexed(232), Rgb8(8, 8, 8));
    assert_eq!(p.indexed(255), Rgb8(0xee, 0xee, 0xee));
}

#[test]
fn contrast_matches_xterm() {
    let bg = Rgb8(0x19, 0x1a, 0x1b);
    assert!((contrast_ratio(Rgb8(0, 0, 0), Rgb8(255, 255, 255)) - 21.0).abs() < 1e-9);
    // Enough contrast already: unchanged.
    assert_eq!(ensure_contrast_ratio(bg, Rgb8(0xcc, 0xcc, 0xcc), 4.5), None);
    // Expected values computed by xterm.js 6's own `color.ensureContrastRatio`.
    // ANSI blue on the dark background is lightened in 10% steps to reach 4.5.
    let blue = ensure_contrast_ratio(bg, Rgb8(0x24, 0x72, 0xc8), 4.5);
    assert_eq!(blue, Some(Rgb8(0x4e, 0x8e, 0xd3)));
    // Black on black cannot be darkened, so it is lightened instead.
    let black = ensure_contrast_ratio(Rgb8(0, 0, 0), Rgb8(0, 0, 0), 4.5);
    assert_eq!(black, Some(Rgb8(0x79, 0x79, 0x79)));
    // Grey on white is darkened.
    let grey = ensure_contrast_ratio(Rgb8(255, 255, 255), Rgb8(0xaa, 0xaa, 0xaa), 4.5);
    assert_eq!(grey, Some(Rgb8(0x6e, 0x6e, 0x6e)));
    // A ratio no colour reaches ends at the better extreme instead of looping forever.
    assert_eq!(
        ensure_contrast_ratio(Rgb8(0x80, 0x80, 0x80), Rgb8(0x80, 0x80, 0x80), 30.0),
        Some(Rgb8(0, 0, 0))
    );
}

#[test]
fn box_drawing_keeps_its_colour() {
    assert!(excluded_from_contrast('─'));
    assert!(excluded_from_contrast('█'));
    assert!(excluded_from_contrast('\u{e0b0}'));
    assert!(!excluded_from_contrast('a'));
}
