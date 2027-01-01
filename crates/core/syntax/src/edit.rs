use nv_text::{ChangeSet, Op, Rope};
use tree_sitter::{InputEdit, Point};

fn ts_point(p: nv_text::Point) -> Point {
    Point {
        row: p.row,
        column: p.col,
    }
}

/// The tree-sitter edits, in application order, equivalent to applying `changes` to `old`
/// (producing `new`). Tree-sitter applies edits one after another, so every position is in the
/// text as it is after the previous edits: the prefix before an edit equals the final text's
/// prefix, and positions after it are the old text's shifted by the row delta so far.
///
/// Rows use the rope's line metric (LF, CRLF, lone CR); byte offsets are authoritative.
pub fn input_edits(old: &Rope, changes: &ChangeSet, new: &Rope) -> Vec<InputEdit> {
    let mut edits = Vec::new();
    let ops = changes.ops();
    let (mut old_pos, mut new_pos) = (0usize, 0usize);
    let mut i = 0;
    while i < ops.len() {
        if let Op::Retain(n) = &ops[i] {
            old_pos += n;
            new_pos += n;
            i += 1;
            continue;
        }
        // A replace is stored `[Insert, Delete]`; fold any run of non-retain ops into one edit.
        let (mut deleted, mut inserted) = (0usize, 0usize);
        while let Some(op) = ops.get(i) {
            match op {
                Op::Insert(_) | Op::Grow(_) => inserted += op.inserted(),
                Op::Delete(n) => deleted += n,
                Op::Retain(_) => break,
            }
            i += 1;
        }
        let start = new.offset_to_point(new_pos);
        let old_start = old.offset_to_point(old_pos);
        let old_end = old.offset_to_point(old_pos + deleted);
        let old_end_in_current = if old_end.row == old_start.row {
            nv_text::Point::new(start.row, start.col + (old_end.col - old_start.col))
        } else {
            nv_text::Point::new(start.row + (old_end.row - old_start.row), old_end.col)
        };
        edits.push(InputEdit {
            start_byte: new_pos,
            old_end_byte: new_pos + deleted,
            new_end_byte: new_pos + inserted,
            start_position: ts_point(start),
            old_end_position: ts_point(old_end_in_current),
            new_end_position: ts_point(new.offset_to_point(new_pos + inserted)),
        });
        old_pos += deleted;
        new_pos += inserted;
    }
    edits
}
