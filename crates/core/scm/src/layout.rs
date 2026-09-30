//! What the diff editor shows: the original and the modified file side by side with blank
//! rows where the other side has more lines (VS Code's alignment view zones, drawn with
//! `diffEditor.diagonalFill`), or one inline column with the removed lines above the lines
//! that replaced them.
use crate::diff::LineChange;
use std::ops::Range;

/// What a pane row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Unchanged,
    /// `diffEditor.removedLineBackground`.
    Removed,
    /// `diffEditor.insertedLineBackground`.
    Inserted,
    /// Filler that keeps the two sides aligned.
    Padding,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub kind: RowKind,
    /// The 1-based line number shown in the gutter (none for padding).
    pub number: Option<u32>,
    /// The modified file's line this row is (0-based), or where it sits: the row's place for
    /// "open the file here".
    pub modified_line: u32,
}

/// One pane's text (its rows joined with `\n`, padding rows empty), its rows, the changed
/// characters (`diffEditor.insertedTextBackground` / `removedTextBackground`, byte ranges
/// into `text`), and the rows each change covers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiffPane {
    pub text: String,
    pub rows: Vec<Row>,
    pub highlights: Vec<Range<usize>>,
    pub changes: Vec<Range<u32>>,
}

impl DiffPane {
    fn push(&mut self, text: &str, kind: RowKind, number: Option<u32>, modified_line: u32) {
        if !self.rows.is_empty() {
            self.text.push('\n');
        }
        self.text.push_str(text);
        self.rows.push(Row {
            kind,
            number,
            modified_line,
        });
    }

    /// Where the next row's text starts.
    fn next_offset(&self) -> usize {
        if self.rows.is_empty() {
            0
        } else {
            self.text.len() + 1
        }
    }

    /// Drop highlights that do not fall on the text (a diff of other texts).
    fn finish(mut self) -> DiffPane {
        let text = &self.text;
        self.highlights.retain(|r| {
            r.start <= r.end
                && r.end <= text.len()
                && text.is_char_boundary(r.start)
                && text.is_char_boundary(r.end)
        });
        self
    }

    fn row_count(&self) -> u32 {
        self.rows.len() as u32
    }

    /// The row showing modified line `line`, or the nearest before it.
    pub fn row_for_modified_line(&self, line: u32) -> u32 {
        self.rows
            .iter()
            .rposition(|r| r.modified_line <= line && r.kind != RowKind::Removed)
            .unwrap_or(0) as u32
    }
}

fn line_at<'a>(lines: &[&'a str], i: u32) -> &'a str {
    lines.get(i as usize).copied().unwrap_or("")
}

/// The side-by-side panes: (original, modified), row for row.
pub fn side_by_side(
    original: &str,
    modified: &str,
    changes: &[LineChange],
) -> (DiffPane, DiffPane) {
    let (a, b) = (crate::diff::lines(original), crate::diff::lines(modified));
    let (mut left, mut right) = (DiffPane::default(), DiffPane::default());
    let (mut i, mut j) = (0u32, 0u32);
    let equal =
        |left: &mut DiffPane, right: &mut DiffPane, i: &mut u32, j: &mut u32, until: u32| {
            while *i < until {
                left.push(line_at(&a, *i), RowKind::Unchanged, Some(*i + 1), *j);
                right.push(line_at(&b, *j), RowKind::Unchanged, Some(*j + 1), *j);
                *i += 1;
                *j += 1;
            }
        };
    for c in changes {
        equal(&mut left, &mut right, &mut i, &mut j, c.original.start);
        let (lstart, rstart) = (left.row_count(), right.row_count());
        let (lbase, rbase) = (left.next_offset(), right.next_offset());
        for line in c.original.clone() {
            left.push(
                line_at(&a, line),
                RowKind::Removed,
                Some(line + 1),
                c.modified.start,
            );
        }
        for line in c.modified.clone() {
            right.push(line_at(&b, line), RowKind::Inserted, Some(line + 1), line);
        }
        let (n, m) = (c.original.len() as u32, c.modified.len() as u32);
        for _ in n..m {
            left.push("", RowKind::Padding, None, c.modified.end.saturating_sub(1));
        }
        for _ in m..n {
            right.push("", RowKind::Padding, None, c.modified.end.saturating_sub(1));
        }
        for inner in &c.inner {
            if !inner.original.is_empty() {
                left.highlights
                    .push(lbase + inner.original.start..lbase + inner.original.end);
            }
            if !inner.modified.is_empty() {
                right
                    .highlights
                    .push(rbase + inner.modified.start..rbase + inner.modified.end);
            }
        }
        left.changes.push(lstart..left.row_count());
        right.changes.push(rstart..right.row_count());
        i = c.original.end;
        j = c.modified.end;
    }
    equal(&mut left, &mut right, &mut i, &mut j, a.len() as u32);
    (left.finish(), right.finish())
}

/// The inline pane: unchanged and inserted lines numbered as in the modified file, each
/// change's removed lines (numbered as in the original) above its inserted ones.
pub fn inline(original: &str, modified: &str, changes: &[LineChange]) -> DiffPane {
    let (a, b) = (crate::diff::lines(original), crate::diff::lines(modified));
    let mut pane = DiffPane::default();
    let mut j = 0u32;
    for c in changes {
        while j < c.modified.start {
            pane.push(line_at(&b, j), RowKind::Unchanged, Some(j + 1), j);
            j += 1;
        }
        let start = pane.row_count();
        let obase = pane.next_offset();
        for line in c.original.clone() {
            pane.push(
                line_at(&a, line),
                RowKind::Removed,
                Some(line + 1),
                c.modified.start,
            );
        }
        let mbase = pane.next_offset();
        for line in c.modified.clone() {
            pane.push(line_at(&b, line), RowKind::Inserted, Some(line + 1), line);
        }
        for inner in &c.inner {
            if !inner.original.is_empty() && !c.original.is_empty() {
                pane.highlights
                    .push(obase + inner.original.start..obase + inner.original.end);
            }
            if !inner.modified.is_empty() && !c.modified.is_empty() {
                pane.highlights
                    .push(mbase + inner.modified.start..mbase + inner.modified.end);
            }
        }
        pane.changes.push(start..pane.row_count());
        j = c.modified.end;
    }
    while (j as usize) < b.len() {
        pane.push(line_at(&b, j), RowKind::Unchanged, Some(j + 1), j);
        j += 1;
    }
    pane.finish()
}
