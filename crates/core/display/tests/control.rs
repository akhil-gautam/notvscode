//! Control characters in a display row: pictures, `[U+XXXX]` forms, the characters that are
//! always replaced, and the `mtkcontrol` spans.
use nv_display::{DisplayLine, DisplayMap};
use nv_text::{Bias, Rope};

fn line(text: &str, on: bool) -> DisplayLine {
    let rope = Rope::from_str(text);
    let mut map = DisplayMap::new(4);
    map.set_render_control_characters(on);
    map.lines(&rope, 0..1, &[]).remove(0)
}

#[test]
fn control_characters_are_pictures_by_default() {
    let rope = Rope::from_str("a\u{1}b\u{7f}\u{0}");
    let map = DisplayMap::new(4);
    assert!(map.render_control_characters());
    assert_eq!(
        map.lines(&rope, 0..1, &[])[0].text,
        "a\u{2401}b\u{2421}\u{2400}"
    );
}

#[test]
fn bidi_controls_render_as_u_plus_hex() {
    let l = line("x\u{202a}y", true);
    assert_eq!(l.text, "x[U+202A]y");
    assert_eq!(l.text_index(4), 9);
    assert_eq!(l.buffer_col(9, Bias::Left), 4);
    // Inside the bracketed form the cursor is on one side or the other of the char.
    assert_eq!(l.buffer_col(3, Bias::Left), 1);
    assert_eq!(l.buffer_col(3, Bias::Right), 4);
    assert_eq!(line("\u{61c}", true).text, "[U+061C]");
    assert_eq!(line("\u{200e}", true).text, "[U+200E]");
    assert_eq!(line("\u{2069}", true).text, "[U+2069]");
}

#[test]
fn off_keeps_the_raw_char_except_nul() {
    assert_eq!(line("a\u{1}\u{202a}", false).text, "a\u{1}\u{202a}");
    assert_eq!(line("\u{0}", false).text, "\u{fffd}");
}

#[test]
fn the_always_replaced_chars_stay_replacement_chars() {
    for c in ['\u{feff}', '\u{2028}', '\u{2029}', '\u{85}'] {
        let text = c.to_string();
        assert_eq!(line(&text, true).text, "\u{fffd}", "{c:?} on");
        assert_eq!(line(&text, false).text, "\u{fffd}", "{c:?} off");
    }
}

#[test]
fn control_spans_cover_pictures_and_bracket_forms_but_not_replacement_chars() {
    let text = "a\u{1}\u{202a}\u{feff}";
    let on = line(text, true);
    assert_eq!(on.control_spans().collect::<Vec<_>>(), [1..4, 4..12]);
    assert_eq!(line(text, false).control_spans().count(), 0);
}

#[test]
fn the_setter_bumps_the_generation_only_on_a_change() {
    let mut map = DisplayMap::new(4);
    let start = map.generation();
    map.set_render_control_characters(true);
    assert_eq!(map.generation(), start);
    map.set_render_control_characters(false);
    assert_eq!(map.generation(), start + 1);
    map.set_render_control_characters(false);
    assert_eq!(map.generation(), start + 1);
}

#[test]
fn a_tab_is_not_a_control_character() {
    let l = line("\ta", true);
    assert_eq!(l.text, "    a");
    assert_eq!(l.control_spans().count(), 0);
}

#[test]
fn a_bracket_form_is_eight_columns_for_the_chars_after_it() {
    // The tab after `[U+202A]` (8 columns) stops at column 12 (tab size 4), not 8.
    let rope = Rope::from_str("\u{202a}\tb");
    let mut map = DisplayMap::new(4);
    let after = |map: &DisplayMap| map.to_display(&rope, 4).column;
    assert_eq!(after(&map), 12);
    map.set_render_control_characters(false);
    assert_eq!(
        after(&map),
        4,
        "raw: one column, then the tab to the next stop"
    );
}

/// The bundle keeps two counts: the wrap model (`r0e`) takes a control char below 32 for as many
/// columns as a full-width char (2), the line renderer (`ZK`) paints its one-cell picture and
/// moves its tab stops by 1. `Editor` and the display follow both, as the bundle does.
#[test]
fn the_wrap_model_counts_a_control_char_as_two_columns_and_the_row_as_one() {
    use nv_display::{WordBreak, WrapIndent, WrapSpec};
    let rope = Rope::from_str("aa\u{1}bb");
    let mut map = DisplayMap::new(4);
    map.set_wrap(
        &rope,
        Some(WrapSpec {
            column: 4,
            indent: WrapIndent::None,
            word_break: WordBreak::Normal,
            tab_size: 4,
        }),
    );
    // Two plus two columns fill the first row: `bb` starts the second.
    let lines = map.lines(&rope, 0..2, &[]);
    assert_eq!(lines[0].text, "aa\u{2401}");
    assert_eq!(lines[1].text, "bb");
}

#[test]
fn visible_controls_exposes_bidi_newlines_and_controls() {
    let s = "echo hi\u{202e}x\u{0007}\r\nsecond\u{2028}end";
    let single = nv_display::visible_controls(s, false);
    assert!(!single.contains('\u{202e}') && !single.contains('\u{7}') && !single.contains('\r'));
    assert!(!single.contains('\n'));
    assert!(
        single.contains("[U+202E]") && single.contains('\u{2407}'),
        "{single:?}"
    );
    assert!(
        single.contains('\u{240d}') && single.contains('\u{240a}'),
        "{single:?}"
    );
    assert!(
        single.contains("[U+2028]") && single.ends_with("end"),
        "{single:?}"
    );

    let multi = nv_display::visible_controls("a\r\nb\u{202e}", true);
    assert!(multi.contains('\n') && !multi.contains('\r'), "{multi:?}");
    assert!(
        multi.contains('\u{240d}') && multi.contains("[U+202E]"),
        "{multi:?}"
    );
}

#[test]
fn visible_controls_escapes_invisible_format_selectors_and_tags() {
    let mut chars: Vec<char> = vec![
        '\u{00ad}', // soft hyphen
        '\u{180e}', // Mongolian vowel separator
        '\u{200b}', // zero-width space
        '\u{200c}', // zero-width non-joiner
        '\u{200d}', // zero-width joiner
        '\u{2060}', // word joiner
        '\u{115f}', // Hangul choseong filler
        '\u{1160}', // Hangul jungseong filler
        '\u{3164}', // Hangul filler
        '\u{ffa0}', // halfwidth Hangul filler
        '\u{fff9}', // interlinear annotation anchor
        '\u{fffa}', // interlinear annotation separator
        '\u{fffb}', // interlinear annotation terminator
    ];
    for u in (0x2061..=0x2064)
        .chain(0x206a..=0x206f)
        .chain(0xfe00..=0xfe0f)
        .chain(0xe0000..=0xe007f)
        .chain([0xe0100, 0xe01ef])
    {
        chars.push(char::from_u32(u).unwrap());
    }
    let raw: String = chars.iter().collect();
    let escaped = nv_display::visible_controls(&raw, false);
    for &c in &chars {
        assert!(
            !escaped.contains(c),
            "{c:?} (U+{:04X}) survived raw in {escaped:?}",
            c as u32
        );
        assert!(
            escaped.contains(&format!("[U+{:04X}]", c as u32)),
            "missing [U+{:04X}] form in {escaped}",
            c as u32
        );
    }
    assert_eq!(
        nv_display::visible_controls("a\u{200b}b\u{200c}\u{200d}\u{2060}", false),
        "a[U+200B]b[U+200C][U+200D][U+2060]"
    );
}

#[test]
fn visible_controls_keeps_ordinary_text_and_editor_rendering_unchanged() {
    assert_eq!(
        nv_display::visible_controls("ls src/main.rs 😀🦀", false),
        "ls src/main.rs 😀🦀"
    );
    assert_eq!(
        nv_display::visible_controls("a        b", false),
        "a        b",
        "an ordinary 8-space indent is not a suspicious run"
    );
    assert_eq!(nv_display::visible_controls("a\n\nb", true), "a\n\nb");

    // The editor's own buffer rendering (`DisplayMap`) keeps its exact behaviour: these
    // characters are not replaced with `[U+XXXX]` in editor rows.
    let raw = "a\u{200b}b\u{200c}c\u{200d}d\u{2060}e\u{00ad}f\u{fe0f}g\u{3164}h\u{e0061}";
    let l = line(raw, true);
    assert_eq!(l.text, raw, "editor line text must not change");
    assert_eq!(l.text, line(raw, false).text, "editor on/off unchanged");
}

#[test]
fn visible_controls_exposes_long_space_runs_and_blank_lines() {
    let spaces = format!("echo a{}TAIL_SPACE_END", " ".repeat(200));
    for multiline in [false, true] {
        let out = nv_display::visible_controls(&spaces, multiline);
        assert!(out.starts_with("echo a"), "{out:?}");
        assert!(out.ends_with("TAIL_SPACE_END"), "{out:?}");
        assert!(out.contains("[200 spaces]"), "{out:?}");
        assert!(
            out.len() < 60,
            "space run still pushes text away: {}",
            out.len()
        );
        assert!(!out.contains("         "), "9+ raw spaces left in {out:?}");
    }

    let blank = format!("FIRST_LINE\n{}LAST_LINE", "\n".repeat(60));
    let out = nv_display::visible_controls(&blank, true);
    assert!(out.starts_with("FIRST_LINE\n"), "{out:?}");
    assert!(out.ends_with("\nLAST_LINE"), "{out:?}");
    assert!(
        out.contains("61 blank lines") || out.contains("60 blank lines"),
        "{out:?}"
    );
    assert!(out.len() < 80, "blank lines still push text down: {out:?}");
}
