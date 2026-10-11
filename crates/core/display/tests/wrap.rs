//! Soft wrap: the break algorithm and the wrapped row mapping.
#![allow(clippy::single_range_in_vec_init)]
use nv_display::wrap::scans;
use nv_display::{
    BREAK_AFTER, BREAK_BEFORE, DisplayMap, DisplayPoint, InjectSide, InjectStyle, Injection,
    WordBreak, WrapIndent, WrapSpec, can_break, char_class, char_columns, compute_breaks,
    wrap_indent_columns,
};
use nv_text::{Affinity, Bias, Rope};
use proptest::prelude::*;

fn spec(column: u32) -> WrapSpec {
    WrapSpec {
        column,
        indent: WrapIndent::None,
        word_break: WordBreak::Normal,
        tab_size: 4,
    }
}

fn offsets(text: &str, spec: &WrapSpec) -> Option<Vec<u32>> {
    compute_breaks(text, spec).map(|b| b.offsets)
}

#[test]
fn a_line_that_fits_has_no_breaks() {
    assert_eq!(offsets("abcde", &spec(5)), None);
    assert_eq!(offsets("", &spec(1)), None);
    assert_eq!(offsets("a", &spec(1)), None);
    assert_eq!(
        offsets("abcdef", &spec(0)),
        None,
        "a column below 1 never wraps"
    );
}

#[test]
fn breaks_after_a_space_so_the_space_stays_on_the_upper_row() {
    assert_eq!(offsets("hello world", &spec(8)), Some(vec![6]));
}

#[test]
fn a_word_longer_than_the_column_breaks_every_column_chars() {
    assert_eq!(offsets("abcdefghijklmnop", &spec(5)), Some(vec![5, 10, 15]));
}

#[test]
fn the_last_opportunity_wins() {
    assert_eq!(offsets("aaaa bbbb cccc", &spec(10)), Some(vec![10]));
}

#[test]
fn breaks_before_an_opening_bracket() {
    assert_eq!(offsets("foo(bar)", &spec(5)), Some(vec![3]));
}

#[test]
fn breaks_after_a_comma() {
    assert_eq!(offsets("foo,bar", &spec(5)), Some(vec![4]));
}

#[test]
fn tabs_count_to_the_next_tab_stop() {
    assert_eq!(offsets("ab\tcd ef", &spec(6)), Some(vec![3]));
}

#[test]
fn fullwidth_chars_take_two_columns_and_cjk_may_break_between_chars() {
    assert_eq!(offsets("日本語日本語", &spec(5)), Some(vec![6, 12]));
}

#[test]
fn keep_all_stops_breaking_between_cjk_characters() {
    let normal = spec(7);
    let keep = WrapSpec {
        word_break: WordBreak::KeepAll,
        ..normal
    };
    assert_eq!(offsets("ab日本cdef", &normal), Some(vec![8]));
    assert_eq!(offsets("ab日本cdef", &keep), Some(vec![9]));
}

#[test]
fn a_non_bmp_char_is_two_columns_and_never_split() {
    let text = "a😀😀😀";
    let breaks = offsets(text, &spec(4)).unwrap();
    assert!(breaks.iter().all(|&o| text.is_char_boundary(o as usize)));
    let mut rows = Vec::new();
    let mut start = 0;
    for &o in breaks.iter().chain([&(text.len() as u32)]) {
        rows.push(&text[start..o as usize]);
        start = o as usize;
    }
    assert_eq!(rows, ["a😀", "😀😀"]);
}

#[test]
fn the_wrap_indent_follows_the_setting() {
    let with = |indent| WrapSpec { indent, ..spec(80) };
    let all = [
        WrapIndent::None,
        WrapIndent::Same,
        WrapIndent::Indent,
        WrapIndent::DeepIndent,
    ];
    let columns = |text: &str| all.map(|i| wrap_indent_columns(text, &with(i)));
    assert_eq!(columns("    x"), [0, 4, 8, 12]);
    assert_eq!(columns("  x"), [0, 2, 4, 8]);
    assert_eq!(wrap_indent_columns("\t\tx", &with(WrapIndent::Same)), 8);
    assert_eq!(columns("   "), [0, 0, 0, 0], "a blank line has no indent");
    assert_eq!(columns(""), [0, 0, 0, 0]);
    let narrow = WrapSpec {
        indent: WrapIndent::DeepIndent,
        ..spec(9)
    };
    assert_eq!(wrap_indent_columns("  x", &narrow), 0, "8 + 2 > 9");
}

#[test]
fn continuation_rows_have_the_narrower_width_and_the_indent() {
    let same = WrapSpec {
        indent: WrapIndent::Same,
        ..spec(10)
    };
    let b = compute_breaks("    abcdefghij kl", &same).unwrap();
    assert_eq!(b.offsets, [10, 15]);
    assert_eq!(b.indent, 4);
}

#[test]
fn an_opportunity_further_back_than_a_continuation_row_is_ignored() {
    let same = WrapSpec {
        indent: WrapIndent::Same,
        ..spec(10)
    };
    assert_eq!(offsets("    abcdefghij kl", &same), Some(vec![10, 15]));
    assert_eq!(offsets("    abcdefghij kl", &spec(10)), Some(vec![4, 14]));
}

#[test]
fn a_column_of_one_still_makes_progress() {
    assert_eq!(offsets("abc", &spec(1)), Some(vec![1, 2]));
    assert_eq!(offsets("日本", &spec(1)), Some(vec![3]));
}

#[test]
fn a_bigger_tab_size_than_the_column_still_terminates() {
    let s = WrapSpec {
        tab_size: 100,
        ..spec(3)
    };
    let breaks = offsets("\t\t\tx", &s).unwrap();
    assert!(breaks.windows(2).all(|w| w[0] < w[1]));
}

fn any_char() -> impl Strategy<Value = char> {
    prop_oneof![
        8 => proptest::char::range('a', 'z'),
        3 => Just(' '),
        2 => Just('\t'),
        2 => prop::sample::select(vec!['(', ')', ',', '/', '日', '本', 'ー', '\u{1}', '\u{301}', '😀', '𝄞', 'é']),
    ]
}

proptest! {
    #[test]
    fn any_text_wraps_without_panicking_and_every_break_is_inside_the_line(
        text in proptest::collection::vec(any_char(), 0..120).prop_map(|v| v.into_iter().collect::<String>()),
        column in 1u32..40,
        indent in 0usize..4,
        keep_all in any::<bool>(),
        tab_size in 1u32..8,
    ) {
        let s = WrapSpec {
            column,
            indent: [WrapIndent::None, WrapIndent::Same, WrapIndent::Indent, WrapIndent::DeepIndent][indent],
            word_break: if keep_all { WordBreak::KeepAll } else { WordBreak::Normal },
            tab_size,
        };
        let Some(b) = compute_breaks(&text, &s) else { return Ok(()) };
        prop_assert!(!b.offsets.is_empty());
        prop_assert!(b.offsets.windows(2).all(|w| w[0] < w[1]));
        prop_assert!(b.offsets.iter().all(|&o| o >= 1 && (o as usize) < text.len() && text.is_char_boundary(o as usize)));
        if !text.contains('\t') {
            let mut start = 0;
            for (n, &o) in b.offsets.iter().chain([&(text.len() as u32)]).enumerate() {
                let row = &text[start..o as usize];
                let width: u32 = row.chars().map(|c| char_columns(c, 0, tab_size)).sum();
                let allowed = if n == 0 { column } else { column - b.indent };
                prop_assert!(width <= allowed || row.chars().count() == 1, "row {row:?} is {width} wide, limit {allowed}");
                start = o as usize;
            }
        }
    }
}

#[test]
fn a_line_that_cannot_reach_the_column_is_not_scanned() {
    let before = scans();
    // 5 bytes * max(4, 2) = 20 <= 20.
    assert_eq!(offsets("abcde", &spec(20)), None);
    assert_eq!(scans(), before);
    // The same text at a narrower column is scanned.
    assert_eq!(offsets("abcde", &spec(4)), Some(vec![4]));
    assert_eq!(scans(), before + 1);
    let rope = Rope::from_str("abcde\nfg");
    let mut map = DisplayMap::new(4);
    let before = scans();
    map.set_wrap(&rope, Some(spec(20)));
    assert_eq!(scans(), before, "short lines skip the scan");
    assert_eq!(map.lines_wrapped(), 2, "but they are counted");
}

#[test]
fn a_10_mb_line_wraps_in_one_pass() {
    let text = "ab ".repeat(10 * 1024 * 1024 / 3);
    let before = scans();
    let b = compute_breaks(&text, &spec(80)).unwrap();
    assert!(b.offsets.len() > 100_000);
    assert!((*b.offsets.last().unwrap() as usize) < text.len());
    assert_eq!(scans(), before + 1);
}

#[test]
fn the_break_tables_match_the_bundle_defaults() {
    assert_eq!(BREAK_AFTER.chars().count(), 100);
    assert_eq!(BREAK_BEFORE.chars().count(), 22);
    assert_eq!(BREAK_AFTER.chars().next(), Some(' '));
    assert_eq!(BREAK_AFTER.chars().last(), Some('\u{ff63}'));
    assert_eq!(BREAK_BEFORE.chars().next(), Some('('));
    assert_eq!(BREAK_BEFORE.chars().last(), Some('\u{ff0b}'));
    // Bundle `dBi.get`: the CJK ranges (U+3040..U+30FF, U+3400..U+4DBF, U+4E00..U+9FFF) come
    // before the break sets, so the members inside them are class 3; the latin-1 members
    // (`¢ ° £ ¥`) are in the first 256 and keep their classes.
    let in_cjk = |c: char| matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}');
    for c in BREAK_AFTER.chars() {
        assert_eq!(char_class(c), if in_cjk(c) { 3 } else { 2 }, "{c:?}");
    }
    for c in BREAK_BEFORE.chars() {
        assert_eq!(char_class(c), 1, "{c:?}");
    }
    assert_eq!(char_class('\u{30fc}'), 3, "the prolonged sound mark");
    assert_eq!(char_class('\u{a2}'), 2);
    assert_eq!(char_class('\u{a3}'), 1);
    assert_eq!(char_class('日'), 3);
    assert_eq!(char_class('a'), 0);
    assert!(can_break(' ', 'a', false));
    assert!(!can_break('a', ' ', false));
}

#[test]
fn japanese_text_breaks_as_the_bundle_does() {
    // Vectors from the bundle's `J3n`, byte offsets: `ー` is class 3 (it starts a row).
    let at = |text: &str, column| compute_breaks(text, &spec(column)).map(|b| b.offsets);
    assert_eq!(at("あいー", 4), Some(vec![6]));
    assert_eq!(at("コンピューター用", 4), Some(vec![6, 12, 18]));
}

// Display mapping.

const W: &str = "aaaa bbbb cccc\nxy";

fn wrapped(text: &str, column: u32, indent: WrapIndent) -> (Rope, DisplayMap) {
    let rope = Rope::from_str(text);
    let mut map = DisplayMap::new(4);
    map.set_wrap(
        &rope,
        Some(WrapSpec {
            indent,
            ..spec(column)
        }),
    );
    (rope, map)
}

#[test]
fn a_wrapped_line_takes_several_display_rows() {
    let (rope, map) = wrapped(W, 10, WrapIndent::None);
    assert_eq!(map.row_count(&rope), 3);
    let lines = map.lines(&rope, 0..3, &[]);
    assert_eq!(
        lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
        ["aaaa bbbb ", "cccc", "xy"]
    );
    assert_eq!(
        lines.iter().map(|l| l.buffer_row).collect::<Vec<_>>(),
        [Some(0), Some(0), Some(1)]
    );
    assert_eq!(
        lines.iter().map(|l| l.wrap_index).collect::<Vec<_>>(),
        [0, 1, 0]
    );
    assert_eq!(
        lines.iter().map(|l| l.continues).collect::<Vec<_>>(),
        [true, false, false]
    );
    assert_eq!(
        lines.iter().map(|l| l.buffer_start).collect::<Vec<_>>(),
        [0, 10, 15]
    );
    assert_eq!(map.row_range(&rope, 1), 10..14);
}

const INDENTED: &str = "    abcdefghij kl";

#[test]
fn a_continuation_row_is_prefixed_by_the_indent() {
    let (rope, map) = wrapped(INDENTED, 10, WrapIndent::Same);
    let lines = map.lines(&rope, 0..3, &[]);
    assert_eq!(lines[0].text, &INDENTED[..10]);
    assert_eq!(lines[2].text, "    kl");
    assert_eq!(lines[1].text, "    ghij ");
    assert_eq!(lines[1].indent, 4);
    assert_eq!(lines[1].buffer_start, 10);
    assert_eq!(lines[1].text_index(0), 4);
    assert_eq!(lines[1].buffer_col(4, Bias::Left), 0);
    assert_eq!(lines[1].buffer_col(2, Bias::Left), 0, "inside the indent");
}

#[test]
fn columns_on_a_continuation_row_include_the_indent() {
    let (rope, map) = wrapped(INDENTED, 10, WrapIndent::Same);
    // 'i' is the third char of "ghij " on the second row.
    assert_eq!(map.to_display(&rope, 12), DisplayPoint::new(1, 6));
    assert_eq!(map.to_display(&rope, 10), DisplayPoint::new(1, 4));
}

#[test]
fn an_offset_on_a_break_follows_its_affinity() {
    let (rope, map) = wrapped(W, 10, WrapIndent::None);
    assert_eq!(
        map.to_display_with(&rope, 10, Affinity::After),
        DisplayPoint::new(1, 0)
    );
    assert_eq!(
        map.to_display_with(&rope, 10, Affinity::Before),
        DisplayPoint::new(0, 10)
    );
    assert_eq!(
        map.to_display_with(&rope, 9, Affinity::After),
        DisplayPoint::new(0, 9)
    );
    assert_eq!(
        map.to_display_with(&rope, 9, Affinity::Before),
        DisplayPoint::new(0, 9)
    );
    assert_eq!(map.to_display(&rope, 10), DisplayPoint::new(1, 0));
}

#[test]
fn to_buffer_clamps_a_column_past_the_row_end_to_the_break() {
    let (rope, map) = wrapped(W, 10, WrapIndent::None);
    assert_eq!(
        map.to_buffer(&rope, DisplayPoint::new(0, 99), Bias::Left),
        10
    );
    assert_eq!(
        map.to_buffer(&rope, DisplayPoint::new(1, 99), Bias::Left),
        14
    );
    assert_eq!(
        map.to_buffer(&rope, DisplayPoint::new(9, 0), Bias::Left),
        15,
        "past the last row: the last row"
    );
}

#[test]
fn to_buffer_on_a_column_inside_the_indent_answers_the_rows_first_char() {
    let (rope, map) = wrapped(INDENTED, 10, WrapIndent::Same);
    for column in 0..=4 {
        assert_eq!(
            map.to_buffer(&rope, DisplayPoint::new(1, column), Bias::Left),
            10
        );
    }
    assert_eq!(
        map.to_buffer(&rope, DisplayPoint::new(1, 5), Bias::Left),
        11
    );
}

proptest! {
    #[test]
    fn to_buffer_inverts_to_display_on_every_row(
        text in proptest::collection::vec(prop::sample::select(vec!['a', 'b', ' ', ' ', 'c', '(', ',', '日', '\n', '😀']), 0..80)
            .prop_map(|v| v.into_iter().collect::<String>()),
        column in 1u32..14,
        indent in 0usize..4,
    ) {
        let (rope, map) = wrapped(&text, column, [WrapIndent::None, WrapIndent::Same, WrapIndent::Indent, WrapIndent::DeepIndent][indent]);
        for o in 0..=rope.len_bytes() {
            if !rope.is_boundary(o) { continue; }
            let p = map.to_display_with(&rope, o, Affinity::After);
            prop_assert!(p.row < map.row_count(&rope));
            prop_assert_eq!(map.to_buffer(&rope, p, Bias::Left), o, "offset {} -> {:?}", o, p);
        }
    }
}

/// Bundle `getViewLineData` starts a continuation row's tab stops at the break's global
/// visible column (`breakOffsetsVisibleColumn[t-1]`); the wrap indent is blank prefix that
/// counts for x but not for tab stops. The breaks and columns are `J3n`'s for
/// `"  aaaa bb\tcc\tdd"` at column 8, indent `Same`: bytes `[7, 10]`, columns `[7, 12]`.
#[test]
fn tabs_on_a_continuation_row_expand_from_the_breaks_global_column() {
    let (rope, map) = wrapped("  aaaa bb\tcc\tdd", 8, WrapIndent::Same);
    let lines = map.lines(&rope, 0..map.row_count(&rope), &[]);
    assert_eq!(lines.len(), 3);
    // Row 1 starts at global column 7: `bb` ends at 9, so its tab is 3 wide (to 12), not 4.
    assert_eq!(lines[1].text, "  bb   ");
    // Row 2 starts at global column 12: `cc` ends at 14 and its tab is 2 wide.
    assert_eq!(lines[2].text, "  cc  dd");
    // The cursor before the second `d` (byte 14) is at x = 2 + 2 + 2 + 0 on row 2 ...
    assert_eq!(map.to_display(&rope, 13), DisplayPoint::new(2, 6));
    // ... and a click at that x maps back.
    assert_eq!(
        map.to_buffer(&rope, DisplayPoint::new(2, 6), Bias::Left),
        13
    );
    // The end of row 1 (the tab's end) is x = 7: wrap indent 2 + `bb` + a 3-wide tab.
    assert_eq!(
        map.to_display_with(&rope, 10, nv_text::Affinity::Before),
        DisplayPoint::new(1, 7)
    );
}

#[test]
fn a_leading_tab_on_a_row_that_starts_at_global_column_five_is_three_wide() {
    // J3n: `"aaaaa\tb"` at column 6 breaks before the tab, at global column 5.
    let (rope, map) = wrapped("aaaaa\tb", 6, WrapIndent::None);
    let lines = map.lines(&rope, 0..map.row_count(&rope), &[]);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[1].text, "   b");
    assert_eq!(map.to_display(&rope, 6), DisplayPoint::new(1, 3));
}

#[test]
fn buffer_visual_column_ignores_wrapping() {
    let (rope, map) = wrapped(W, 10, WrapIndent::None);
    assert_eq!(map.buffer_visual_column(&rope, 10), 10);
    assert_eq!(map.buffer_visual_column(&rope, 16), 1);
    let tabbed = Rope::from_str("\tab");
    assert_eq!(map.buffer_visual_column(&tabbed, 2), 5);
}

#[test]
fn offset_at_buffer_column_inverts_it() {
    let (rope, mut map) = wrapped(W, 10, WrapIndent::None);
    let at = |map: &DisplayMap, row, col| map.offset_at_buffer_column(&rope, row, col, Bias::Left);
    assert_eq!(at(&map, 0, 12), 12);
    assert_eq!(at(&map, 0, 99), 14);
    assert_eq!(at(&map, 1, 1), 16);
    map.set_hidden(&rope, vec![1..2]);
    assert_eq!(at(&map, 0, 12), 12, "buffer rows, not display rows");
    assert_eq!(at(&map, 1, 1), 16);
}

fn hundred_lines() -> String {
    (0..100).map(|i| format!("{:0>40}\n", i)).collect()
}

#[test]
fn an_edit_re_wraps_only_the_lines_it_touched() {
    let text = hundred_lines();
    let mut rope = Rope::from_str(&text);
    let mut map = DisplayMap::new(4);
    map.set_wrap(&rope, Some(spec(20)));
    let n = map.lines_wrapped();
    assert_eq!(n, 101, "every line once, plus the empty last");
    let at = rope.line_to_byte(7);
    rope.remove(at..at + 5).unwrap();
    rope.insert(at, "zz").unwrap();
    map.lines_replaced(&rope, 7, 1, 1);
    assert_eq!(map.lines_wrapped(), n + 1);
    let at = rope.line_to_byte(7);
    rope.insert(at, "a\nb\nc\n").unwrap();
    map.lines_replaced(&rope, 7, 0, 3);
    assert_eq!(map.lines_wrapped(), n + 4);
    let (a, b) = (rope.line_to_byte(7), rope.line_to_byte(10));
    rope.remove(a..b).unwrap();
    map.lines_replaced(&rope, 7, 3, 0);
    assert_eq!(map.lines_wrapped(), n + 4, "a deletion wraps nothing");
    // Still consistent with a wrap from scratch.
    let mut fresh = DisplayMap::new(4);
    fresh.set_wrap(&rope, Some(spec(20)));
    assert_eq!(map.row_count(&rope), fresh.row_count(&rope));
    let all = |m: &DisplayMap| m.lines(&rope, 0..m.row_count(&rope), &[]);
    assert_eq!(all(&map), all(&fresh));
}

#[test]
fn wrapped_rows_and_hidden_rows_compose() {
    // Row 0 can never be hidden (the display would be empty), so row 1 is.
    let rope = Rope::from_str("h\nx\nbbbb bbbb\nc");
    let mut map = DisplayMap::new(4);
    map.set_wrap(&rope, Some(spec(6)));
    assert_eq!(map.row_count(&rope), 5);
    map.set_hidden(&rope, vec![1..2]);
    assert_eq!(map.row_count(&rope), 4);
    assert_eq!(map.buffer_row_of(&rope, 1), 2);
    assert_eq!(map.buffer_row_of(&rope, 2), 2);
    assert_eq!(map.buffer_row_of(&rope, 3), 3);
    assert_eq!(map.first_row_of(&rope, 3), 3);
    assert_eq!(
        map.first_row_of(&rope, 1),
        0,
        "a hidden row answers with the row above"
    );
}

#[test]
fn a_hidden_row_after_a_wrapped_header_maps_to_the_headers_last_row() {
    let rope = Rope::from_str("bbbb bbbb\nhidden\nc");
    let mut map = DisplayMap::new(4);
    map.set_wrap(&rope, Some(spec(6)));
    map.set_hidden(&rope, vec![1..2]);
    assert_eq!(map.row_count(&rope), 3);
    assert_eq!(
        map.to_display(&rope, rope.line_to_byte(1) + 2),
        DisplayPoint::new(1, 4)
    );
    assert_eq!(map.first_row_of(&rope, 2), 2);
}

#[test]
fn set_wrap_none_restores_the_identity() {
    let (rope, mut map) = wrapped(W, 10, WrapIndent::None);
    assert!(map.set_wrap(&rope, None));
    assert_eq!(map.row_count(&rope), rope.len_lines() as u32);
    assert!(!map.set_wrap(&rope, None));
    assert!(map.wrap().is_none());
}

#[test]
fn setting_the_same_wrap_twice_changes_nothing() {
    let (rope, mut map) = wrapped(W, 10, WrapIndent::None);
    let generation = map.generation();
    let n = map.lines_wrapped();
    assert!(!map.set_wrap(&rope, Some(spec(10))));
    assert_eq!((map.generation(), map.lines_wrapped()), (generation, n));
    assert!(map.set_wrap(&rope, Some(spec(11))));
    assert!(map.generation() > generation);
}

#[test]
fn lines_that_all_fit_keep_the_identity_path() {
    let rope = Rope::from_str("ab\ncd");
    let mut map = DisplayMap::new(4);
    map.set_wrap(&rope, Some(spec(10)));
    assert_eq!(map.row_count(&rope), 2);
    assert_eq!(map.lines_wrapped(), 2);
    assert_eq!(map.to_display(&rope, 4), DisplayPoint::new(1, 1));
}

#[test]
fn a_tab_size_change_rewraps() {
    let rope = Rope::from_str("\t\t\t\tabc");
    let mut map = DisplayMap::new(4);
    map.set_wrap(&rope, Some(spec(20)));
    assert_eq!(map.row_count(&rope), 1, "16 + 3 columns fit in 20");
    assert!(map.set_tab_size(&rope, 8));
    assert_eq!(map.tab_size(), 8);
    assert_eq!(map.wrap().unwrap().tab_size, 8);
    assert_eq!(map.row_count(&rope), 2, "32 + 3 columns do not");
}

#[test]
fn a_tab_size_change_without_wrap_or_with_the_same_size_changes_nothing() {
    let rope = Rope::from_str("\t\t\t\tabc");
    let mut map = DisplayMap::new(4);
    let generation = map.generation();
    assert!(!map.set_tab_size(&rope, 4), "same size");
    assert!(map.set_tab_size(&rope, 8), "the tab stops moved");
    assert_ne!(map.generation(), generation, "caches keyed on it see it");
    map.set_wrap(&rope, Some(spec(20)));
    let lines = map.lines_wrapped();
    assert!(!map.set_tab_size(&rope, 8));
    assert_eq!(map.lines_wrapped(), lines, "nothing wrapped again");
}

#[test]
fn injected_text_does_not_take_part_in_wrapping() {
    let rope = Rope::from_str("hello");
    let mut map = DisplayMap::new(4);
    map.set_wrap(&rope, Some(spec(10)));
    let inj = Injection {
        offset: 2,
        side: InjectSide::After,
        text: "x".repeat(30).into(),
        style: InjectStyle::Plain,
        id: 1,
    };
    assert_eq!(map.row_count(&rope), 1);
    let lines = map.lines_with(&rope, 0..1, &[], &[inj]);
    assert_eq!(lines[0].text.len(), 35);
}

#[test]
fn injections_follow_the_wrapped_row_that_holds_their_offset() {
    let rope = Rope::from_str("aaaa bbbb cccc");
    let mut map = DisplayMap::new(4);
    map.set_wrap(&rope, Some(spec(10)));
    let inj = |offset, id| Injection {
        offset,
        side: InjectSide::After,
        text: "<>".into(),
        style: InjectStyle::Plain,
        id,
    };
    let lines = map.lines_with(&rope, 0..2, &[], &[inj(2, 1), inj(10, 2), inj(14, 3)]);
    assert_eq!(lines[0].text, "aa<>aa bbbb ");
    assert_eq!(
        lines[1].text, "<>cccc<>",
        "a break offset belongs to the next row"
    );
    assert_eq!(lines[1].injected.len(), 2);
}

#[test]
fn column_runs_start_after_the_wrap_indent() {
    let (rope, map) = wrapped(INDENTED, 10, WrapIndent::Same);
    let runs = map.column_runs(&rope, 1..2, &[], 100);
    assert_eq!(runs[0][0].start, 4);
    assert_eq!(map.render_range(&rope, 1..2), 10..15);
}

fn long_file(lines: usize) -> String {
    // A few lines that wrap among many that fit.
    (0..lines)
        .map(|i| {
            if i % 100 == 0 {
                "word word word word word word".to_string()
            } else {
                format!("l{i}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn an_edit_that_keeps_the_row_count_updates_the_index_in_place() {
    let mut rope = Rope::from_str(&long_file(1000));
    let mut map = DisplayMap::new(4);
    map.set_wrap(&rope, Some(spec(20)));
    let builds = map.index_builds();
    // Type on a row that fits: no structural change, no rebuild.
    let at = rope.line_to_byte(501);
    rope.insert(at, "x").unwrap();
    map.lines_replaced(&rope, 501, 1, 1);
    assert_eq!(map.index_builds(), builds);
    // Make that row wrap: the weight changes in place.
    rope.insert(at, "word word word word word word word ")
        .unwrap();
    map.lines_replaced(&rope, 501, 1, 1);
    assert_eq!(
        map.index_builds(),
        builds,
        "a re-weighted row is a point update"
    );
    let mut fresh = DisplayMap::new(4);
    fresh.set_wrap(&rope, Some(spec(20)));
    assert_eq!(map.row_count(&rope), fresh.row_count(&rope));
    let all = |m: &DisplayMap| m.lines(&rope, 0..m.row_count(&rope), &[]);
    assert_eq!(all(&map), all(&fresh));
    // A new line is structural: one rebuild.
    rope.insert(at, "a\n").unwrap();
    map.lines_replaced(&rope, 501, 1, 2);
    assert_eq!(map.index_builds(), builds + 1);
}

/// A map that went through edits must equal one built from scratch for the same text, wrap and
/// hidden rows.
fn same_as_fresh(map: &DisplayMap, rope: &Rope, column: u32) {
    let mut fresh = DisplayMap::new(4);
    fresh.set_wrap(rope, Some(spec(column)));
    fresh.set_hidden(rope, map.hidden().to_vec());
    assert_eq!(map.row_count(rope), fresh.row_count(rope));
    let all = |m: &DisplayMap| m.lines(rope, 0..m.row_count(rope), &[]);
    assert_eq!(all(map), all(&fresh));
}

#[test]
fn a_hidden_row_stays_hidden_through_a_point_update() {
    let mut rope = Rope::from_str(&long_file(300));
    let mut map = DisplayMap::new(4);
    map.set_wrap(&rope, Some(spec(20)));
    map.set_hidden(&rope, vec![200..210]);
    let builds = map.index_builds();
    let at = rope.line_to_byte(205);
    rope.insert(at, "word word word word word word word ")
        .unwrap();
    map.lines_replaced(&rope, 205, 1, 1);
    // `lines_replaced` cuts the hidden range at the edited rows (the editor hands the fold
    // back right after), so this is the rebuild path.
    assert_eq!(map.hidden(), &[200..205, 206..210]);
    assert!(map.index_builds() > builds);
    same_as_fresh(&map, &rope, 20);
    map.set_hidden(&rope, vec![200..210]);
    same_as_fresh(&map, &rope, 20);
}

#[test]
fn a_point_update_with_a_fold_elsewhere_leaves_the_fold_and_the_index_alone() {
    let mut rope = Rope::from_str(&long_file(300));
    let mut map = DisplayMap::new(4);
    map.set_wrap(&rope, Some(spec(20)));
    map.set_hidden(&rope, vec![200..210]);
    let builds = map.index_builds();
    // A row below the fold starts to wrap, then one above it; then the same rows shrink back.
    for (row, text) in [
        (250, "word word word word word word word "),
        (50, "word word word word word word "),
    ] {
        let at = rope.line_to_byte(row);
        rope.insert(at, text).unwrap();
        map.lines_replaced(&rope, row as u32, 1, 1);
        assert_eq!(map.hidden(), &[200..210]);
        same_as_fresh(&map, &rope, 20);
    }
    assert_eq!(map.index_builds(), builds, "same row counts: point updates");
    for row in [250usize, 50] {
        let at = rope.line_to_byte(row);
        rope.remove(at..at + 20).unwrap();
        map.lines_replaced(&rope, row as u32, 1, 1);
        same_as_fresh(&map, &rope, 20);
    }
    assert_eq!(map.index_builds(), builds);
}

proptest! {
    /// The in-place paths of `lines_replaced` (same row count: typing, deleting inside a line,
    /// and edits that swap two rows for two others) against a map built from scratch, with
    /// folds and wrapping in any state.
    #[test]
    fn same_count_edits_match_a_fresh_map_with_folds_and_wrap(
        lines in proptest::collection::vec(
            proptest::collection::vec(prop::sample::select(vec!['a', 'b', ' ', 'c', '日']), 0..50)
                .prop_map(|v| v.into_iter().collect::<String>()),
            6..40,
        ),
        column in 5u32..30,
        fold in (1usize..40, 1usize..6),
        edits in proptest::collection::vec(
            (0usize..1000, 0u8..3, proptest::collection::vec(prop::sample::select(vec!['a', ' ', 'b', '日']), 1..30)),
            1..12,
        ),
    ) {
        let mut rope = Rope::from_str(&lines.join("\n"));
        let mut map = DisplayMap::new(4);
        map.set_wrap(&rope, Some(spec(column)));
        let n = rope.len_lines();
        let start = 1 + fold.0 % (n - 1);
        let end = (start + fold.1).min(n);
        map.set_hidden(&rope, vec![start as u32..end as u32]);
        for (pick, kind, text) in edits {
            let text: String = text.into_iter().collect();
            let row = pick % rope.len_lines();
            let range = rope.line_range(row);
            let builds = map.index_builds();
            let hidden_before = map.hidden().to_vec();
            let (first, old_len, new_len) = match kind {
                // Type at the start of the row.
                0 => {
                    rope.insert(range.start, &text).unwrap();
                    (row, 1, 1)
                }
                // Delete up to its first characters (never the newline).
                1 => {
                    let line = rope.slice(range.clone()).into_owned();
                    let cut: usize = line.chars().take(text.len()).map(char::len_utf8).sum();
                    rope.remove(range.start..range.start + cut).unwrap();
                    (row, 1, 1)
                }
                // Swap this row and the next for two other rows: net zero.
                _ => {
                    if row + 1 >= rope.len_lines() {
                        continue;
                    }
                    let next = rope.line_range(row + 1);
                    rope.remove(range.start..next.end).unwrap();
                    rope.insert(range.start, &format!("{text}\n{text}")).unwrap();
                    (row, 2, 2)
                }
            };
            map.lines_replaced(&rope, first as u32, old_len, new_len);
            // A same-row edit outside the fold is a point update; one inside cuts the fold
            // (rebuild), and the editor hands the fold back.
            let inside = hidden_before.iter().any(|r| r.start < first as u32 + old_len && (first as u32) < r.end);
            if kind < 2 && !inside {
                prop_assert_eq!(map.index_builds(), builds, "a same-row edit is a point update");
            }
            let mut fresh = DisplayMap::new(4);
            fresh.set_wrap(&rope, Some(spec(column)));
            fresh.set_hidden(&rope, map.hidden().to_vec());
            prop_assert_eq!(map.row_count(&rope), fresh.row_count(&rope));
            let all = |m: &DisplayMap| m.lines(&rope, 0..m.row_count(&rope), &[]);
            prop_assert_eq!(all(&map), all(&fresh));
            map.set_hidden(&rope, hidden_before.clone());
            fresh.set_hidden(&rope, hidden_before);
            prop_assert_eq!(all(&map), all(&fresh));
        }
    }
}

#[test]
fn lines_that_cannot_wrap_are_skipped_without_reading_their_text() {
    let rope = Rope::from_str(&long_file(1000));
    let mut map = DisplayMap::new(4);
    // 10 lines of 29 bytes can wrap at column 20; the other 990 (at most 5 bytes * 4 <= 20)
    // cannot, so their text is never built.
    map.set_wrap(&rope, Some(spec(20)));
    assert_eq!(map.lines_wrapped(), 1000);
    assert_eq!(map.line_texts_read(), 10);
}

/// 7E's perf harness case, run by hand: `cargo test -p nv_display --release --test wrap --
/// --ignored --nocapture`. A 300k-line file: the first wrap and one keystroke.
#[test]
#[ignore = "timing; run by hand in release"]
fn perf_a_300k_line_file_wraps_and_takes_a_keystroke() {
    let mut rope = Rope::from_str(&long_file(300_000));
    let mut map = DisplayMap::new(4);
    let t = std::time::Instant::now();
    map.set_wrap(&rope, Some(spec(80)));
    let first = t.elapsed();
    let at = rope.line_to_byte(150_001);
    rope.insert(at, "x").unwrap();
    let t = std::time::Instant::now();
    map.lines_replaced(&rope, 150_001, 1, 1);
    let keystroke = t.elapsed();
    let at = rope.line_to_byte(150_001);
    rope.insert(at, "x\n").unwrap();
    let t = std::time::Instant::now();
    map.lines_replaced(&rope, 150_001, 1, 2);
    let enter = t.elapsed();
    println!("set_wrap {first:?}, same-count keystroke {keystroke:?}, Enter {enter:?}");
}

#[test]
fn row_indent_is_the_wrap_indent_of_a_continuation_row_only() {
    let (rope, map) = wrapped("    aaaa bbbb cccc", 10, WrapIndent::Same);
    assert_eq!(map.row_indent(&rope, 0), 0);
    assert_eq!(map.row_indent(&rope, 1), 4);
    let lines = map.lines(&rope, 0..map.row_count(&rope), &[]);
    for (row, line) in lines.iter().enumerate() {
        assert_eq!(map.row_indent(&rope, row as u32), line.indent);
    }
    assert_eq!(map.row_indent(&rope, 99), lines.last().unwrap().indent);
}

/// Tab stops count a fullwidth or astral char as two columns, as the wrap model's own columns
/// (`char_columns`, the bundle's `r0e`) do, so a tab after one lands on the same stop in both.
#[test]
fn tab_stops_count_fullwidth_and_astral_chars_as_two_columns() {
    let col = |text: &str, tab: u32, of: &str| {
        let rope = Rope::from_str(text);
        let map = DisplayMap::new(tab);
        map.to_display(&rope, text.find(of).unwrap()).column
    };
    // "日日" is four columns, so the tab goes to the next stop, 8; the one-column count gave 4.
    assert_eq!(col("日日\tb", 4, "b"), 8);
    assert_eq!(col("日\tb", 4, "b"), 4);
    assert_eq!(col("😀\tb", 4, "b"), 4);
    assert_eq!(col("😀a\tb", 4, "b"), 4);
    assert_eq!(col("a😀\tb", 4, "b"), 4);
    // The tab itself starts at the column after the wide chars.
    assert_eq!(col("日日\tb", 4, "\t"), 4);
    // The way back: the column of `b` resolves to `b`.
    let rope = Rope::from_str("日日\tb");
    let map = DisplayMap::new(4);
    let b = "日日\t".len();
    assert_eq!(map.to_buffer(&rope, DisplayPoint::new(0, 8), Bias::Left), b);
    assert_eq!(
        map.to_buffer(&rope, DisplayPoint::new(0, 4), Bias::Left),
        "日日".len()
    );
}

/// A continuation row starts its tab stops at its break's column in the whole line; with wide
/// chars on it the tab counts them as two columns too.
#[test]
fn a_tab_on_a_continuation_row_after_wide_chars_uses_the_wrap_models_columns() {
    // Seven columns: three fullwidth chars fill the first row (6), the second holds two more
    // (4 columns, from tab-stop column 6) and the tab to column 12.
    let text = "日日日日日\tb";
    let rope = Rope::from_str(text);
    let mut map = DisplayMap::new(4);
    map.set_wrap(&rope, Some(spec(7)));
    let breaks = compute_breaks(text, &spec(7)).unwrap();
    assert_eq!(breaks.cols[0], 6, "{breaks:?}");
    let b = text.find('b').unwrap();
    let p = map.to_display(&rope, b);
    assert_eq!((p.row, p.column), (1, 4 + 2), "{breaks:?}");
    assert_eq!(map.to_buffer(&rope, p, Bias::Left), b);
}

/// The status bar's column stays VS Code's `toStatusbarColumn`: one per code point, tabs to stops.
#[test]
fn the_buffer_visual_column_counts_code_points() {
    let text = "😀日本x";
    let rope = Rope::from_str(text);
    let map = DisplayMap::new(4);
    assert_eq!(map.buffer_visual_column(&rope, text.len()), 4);
    let rope = Rope::from_str("日\tb");
    assert_eq!(map.buffer_visual_column(&rope, "日\t".len()), 4);
}

#[test]
fn row_span_of_is_the_display_rows_of_a_buffer_row() {
    let rope = Rope::from_str("aaaa bbbb cccc\nx\ny\nz");
    let mut map = DisplayMap::new(4);
    assert_eq!(map.row_span_of(&rope, 1), 1..2);
    map.set_wrap(&rope, Some(spec(6)));
    assert_eq!(map.row_span_of(&rope, 0), 0..3);
    assert_eq!(map.row_span_of(&rope, 1), 3..4);
    map.set_hidden(&rope, vec![2..4]);
    assert_eq!(map.row_span_of(&rope, 1), 3..4);
    assert_eq!(map.row_span_of(&rope, 2), 4..4, "hidden: empty");
    assert_eq!(
        map.row_span_of(&rope, 9),
        map.row_count(&rope)..map.row_count(&rope)
    );
}

/// The cell column is what Go to Line and Tab use: fullwidth and astral chars take two.
#[test]
fn the_buffer_cell_column_counts_cells() {
    let map = DisplayMap::new(4);
    let text = "😀日本x";
    let rope = Rope::from_str(text);
    assert_eq!(map.buffer_cell_column(&rope, text.len()), 7);
    let rope = Rope::from_str("日\tb");
    assert_eq!(map.buffer_cell_column(&rope, "日\t".len()), 4);
    let rope = Rope::from_str("a\tb");
    assert_eq!(map.buffer_cell_column(&rope, 2), 4);
}
