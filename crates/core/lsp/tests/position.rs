use nv_lsp::lsp::{Position, Range};
use nv_lsp::{to_byte_range, to_offset, to_position, to_range};
use nv_text::Rope;

fn pos(line: u32, character: u32) -> Position {
    Position::new(line, character)
}

#[test]
fn columns_count_utf16_units() {
    // "é" is 2 bytes and 1 unit; "😀" is 4 bytes and 2 units.
    let rope = Rope::from_str("aé😀b\nx");
    assert_eq!(to_position(&rope, 0), pos(0, 0));
    assert_eq!(to_position(&rope, 1), pos(0, 1));
    assert_eq!(to_position(&rope, 3), pos(0, 2));
    assert_eq!(to_position(&rope, 7), pos(0, 4));
    assert_eq!(to_position(&rope, 8), pos(0, 5));
    assert_eq!(to_position(&rope, 9), pos(1, 0));
    assert_eq!(to_offset(&rope, pos(0, 4)), 7);
    assert_eq!(to_offset(&rope, pos(1, 1)), 10);
}

#[test]
fn every_line_break_starts_a_line() {
    let rope = Rope::from_str("a\r\nb\rc\nd");
    assert_eq!(to_position(&rope, 3), pos(1, 0));
    assert_eq!(to_position(&rope, 5), pos(2, 0));
    assert_eq!(to_position(&rope, 7), pos(3, 0));
    assert_eq!(to_offset(&rope, pos(2, 0)), 5);
    // The end of a CRLF line is before the `\r`.
    assert_eq!(to_offset(&rope, pos(0, 1)), 1);
}

#[test]
fn positions_past_the_text_are_clamped() {
    let rope = Rope::from_str("ab\r\ncd");
    // Past the line's end: the line's end, never inside its line break.
    assert_eq!(to_offset(&rope, pos(0, 99)), 2);
    // Past the last line: the end of the text.
    assert_eq!(to_offset(&rope, pos(7, 0)), 6);
    assert_eq!(to_offset(&rope, pos(u32::MAX, u32::MAX)), 6);
    // A byte inside a char is clipped to its start.
    let emoji = Rope::from_str("😀");
    assert_eq!(to_position(&emoji, 2), pos(0, 0));
    // A unit inside a surrogate pair is the start of the char.
    assert_eq!(to_offset(&emoji, pos(0, 1)), 0);
    assert_eq!(to_offset(&Rope::from_str(""), pos(3, 3)), 0);
}

#[test]
fn ranges_convert_both_ways() {
    let rope = Rope::from_str("fn main() {\n    é\n}");
    let r = to_range(&rope, 3..7);
    assert_eq!(r, Range::new(pos(0, 3), pos(0, 7)));
    assert_eq!(to_byte_range(&rope, &r), 3..7);
    // A reversed range is put in order.
    let reversed = Range::new(pos(1, 5), pos(0, 3));
    assert_eq!(to_byte_range(&rope, &reversed), 3..18);
}
