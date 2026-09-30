//! Byte offsets ↔ LSP positions. LSP lines break at `\n`, `\r\n` and `\r` (the rope's line
//! metric) and columns count UTF-16 code units, the only position encoding notvscode offers
//! (VS Code's too).
use lsp_types::{Position, Range};
use nv_text::Rope;

/// The LSP position of `byte` (clamped to the text, clipped left to a char boundary).
pub fn to_position(rope: &Rope, byte: usize) -> Position {
    let byte = byte.min(rope.len_bytes());
    let row = rope.byte_to_line(byte);
    let start = rope.line_to_byte(row);
    let character = rope.byte_to_utf16(byte) - rope.byte_to_utf16(start);
    Position::new(clamp_u32(row), clamp_u32(character))
}

/// The byte offset of `pos`. Like VS Code's `validatePosition`: a line past the end is the
/// end of the text, a character past the line's end is the line's end (before its line
/// break), and a character inside a surrogate pair is the start of that char.
pub fn to_offset(rope: &Rope, pos: Position) -> usize {
    let row = pos.line as usize;
    if row >= rope.len_lines() {
        return rope.len_bytes();
    }
    let line = rope.line_range(row);
    let start16 = rope.byte_to_utf16(line.start);
    let end16 = rope.byte_to_utf16(line.end);
    let at = start16.saturating_add(pos.character as usize).min(end16);
    rope.utf16_to_byte(at).clamp(line.start, line.end)
}

pub fn to_range(rope: &Rope, range: std::ops::Range<usize>) -> Range {
    Range::new(to_position(rope, range.start), to_position(rope, range.end))
}

/// The byte range of an LSP range; a reversed range is put in order.
pub fn to_byte_range(rope: &Rope, range: &Range) -> std::ops::Range<usize> {
    let a = to_offset(rope, range.start);
    let b = to_offset(rope, range.end);
    a.min(b)..a.max(b)
}

fn clamp_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}
