//! Inline review model: maps a [`FileReview`]'s hunks onto the live document rows, finds the
//! cursor/nearest hunk, and navigates across hunks and pending files.
use crate::{DIFF_TIMEOUT, FileReview, ReviewSet};
use similar::{Algorithm, DiffOp, TextDiff};
use std::{
    ops::Range,
    path::{Path, PathBuf},
};

/// One reviewable change as the editor draws it. Rows are 0-based rows of the LIVE document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineHunk {
    /// The hunk's index in `FileReview::hunks()` (what Keep / Undo take).
    pub index: usize,
    /// Live rows holding the agent's lines (empty for a pure deletion).
    pub added: Range<usize>,
    /// The baseline's lines, without line endings (empty for a pure insertion).
    pub removed: Vec<String>,
    /// The live row the removed block is drawn below: `added.start - 1`, or `0` when the hunk
    /// starts at row 0.
    pub anchor: usize,
}

impl InlineHunk {
    /// First live row belonging to this hunk (`added.start`, or `anchor` for a pure deletion).
    pub fn start_row(&self) -> usize {
        if self.added.is_empty() {
            self.anchor
        } else {
            self.added.start
        }
    }

    /// Last live row belonging to this hunk (`added.end - 1`, or `anchor` for a pure deletion).
    pub fn end_row(&self) -> usize {
        if self.added.is_empty() {
            self.anchor
        } else {
            self.added.end - 1
        }
    }

    /// Cursor row after navigating to this hunk: start row when moving forward, end row when
    /// moving backward (VS Code `_reveal`: `forward ? start : end`, T19-05).
    pub fn cursor_row(&self, forward: bool) -> usize {
        if forward {
            self.start_row()
        } else {
            self.end_row()
        }
    }
}

/// Where each row of `current` (the text the review compares: the agent's version) lands in
/// `live` (what the editor holds now). `None`: that row was changed by the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowMap {
    rows: Vec<Option<usize>>,
    current_lines: usize,
    live_lines: usize,
    identity: bool,
}

impl RowMap {
    pub fn new(current: &str, live: &str) -> RowMap {
        if current == live {
            let n = line_count(current);
            return RowMap {
                rows: Vec::new(),
                current_lines: n,
                live_lines: n,
                identity: true,
            };
        }
        let diff = TextDiff::configure()
            .algorithm(Algorithm::Myers)
            .timeout(DIFF_TIMEOUT)
            .diff_lines(current, live);
        let current_lines = diff.ops().last().map_or(0, |op| op.old_range().end);
        let live_lines = diff.ops().last().map_or(0, |op| op.new_range().end);
        let mut rows = vec![None; current_lines];
        for op in diff.ops() {
            if let DiffOp::Equal {
                old_index,
                new_index,
                len,
            } = *op
            {
                for i in 0..len {
                    rows[old_index + i] = Some(new_index + i);
                }
            }
        }
        let identity =
            current_lines == live_lines && rows.iter().enumerate().all(|(i, r)| *r == Some(i));
        RowMap {
            rows: if identity { Vec::new() } else { rows },
            current_lines,
            live_lines,
            identity,
        }
    }

    pub fn map(&self, row: usize) -> Option<usize> {
        if self.identity {
            (row < self.current_lines).then_some(row)
        } else {
            self.rows.get(row).copied().flatten()
        }
    }

    pub fn is_identity(&self) -> bool {
        self.identity
    }
}

fn line_count(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    text.lines().count()
}

fn split_lines_stripped(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    text.lines()
        .map(|l| l.trim_end_matches('\r').to_string())
        .collect()
}

/// Maximum byte size of any side (baseline, current, or live editor buffer) for inline
/// review diffing on the UI thread (pre-audit T20-07: keep diffing bounded).
pub const MAX_INLINE_BYTES: usize = 2 * 1024 * 1024;

/// True when any side of `file` (or `live_bytes`) exceeds [`MAX_INLINE_BYTES`].
pub fn exceeds_inline_limit(file: &FileReview, live_bytes: Option<usize>) -> bool {
    file.baseline
        .as_ref()
        .is_some_and(|s| s.len() > MAX_INLINE_BYTES)
        || file
            .current
            .as_ref()
            .is_some_and(|s| s.len() > MAX_INLINE_BYTES)
        || live_bytes.is_some_and(|n| n > MAX_INLINE_BYTES)
}

/// The file's hunks as the editor draws them. A hunk whose added rows the user edited, or whose
/// neighbouring context the user rewrote, is left out (it stays in the working set and its Undo
/// stays safe). `live: None` means the editor holds exactly `current`.
pub fn layout(file: &FileReview, live: Option<&str>) -> Vec<InlineHunk> {
    if file.is_opaque()
        || file.deleted()
        || file.is_settled()
        || exceeds_inline_limit(file, live.map(str::len))
    {
        return Vec::new();
    }
    let old = file.baseline.as_deref().unwrap_or("");
    let current = file.current.as_deref().unwrap_or("");
    let hunks = file.hunks();
    if hunks.is_empty() {
        return Vec::new();
    }
    let map = match live {
        Some(live_text) => RowMap::new(current, live_text),
        None => RowMap::new(current, current),
    };
    let current_lines = map.current_lines;
    let live_lines = map.live_lines;
    let mut out = Vec::with_capacity(hunks.len());

    for (index, h) in hunks.iter().enumerate() {
        let s = h.new_lines.start;
        let e = h.new_lines.end;
        let added = if s < e {
            let Some(live_start) = map.map(s) else {
                continue;
            };
            let len = e - s;
            if !(0..len).all(|i| map.map(s + i) == Some(live_start + i)) {
                continue;
            }
            let live_end = live_start + len;
            // Neighbouring context lines must stay adjacent and unedited.
            if s > 0 && (live_start == 0 || map.map(s - 1) != Some(live_start - 1)) {
                continue;
            }
            if e < current_lines && map.map(e) != Some(live_end) {
                continue;
            }
            live_start..live_end
        } else {
            // Pure deletion at row `s` in `current`.
            if current_lines == 0 {
                if live_lines != 0 {
                    continue;
                }
                0..0
            } else if s == 0 {
                let Some(live_after) = map.map(0) else {
                    continue;
                };
                live_after..live_after
            } else if s == current_lines {
                let Some(live_before) = map.map(s - 1) else {
                    continue;
                };
                if live_before + 1 != live_lines {
                    continue;
                }
                (live_before + 1)..(live_before + 1)
            } else {
                let Some(live_before) = map.map(s - 1) else {
                    continue;
                };
                let Some(live_after) = map.map(s) else {
                    continue;
                };
                if live_after != live_before + 1 {
                    continue;
                }
                live_after..live_after
            }
        };

        let anchor = added.start.saturating_sub(1);
        let removed = split_lines_stripped(h.removed(old));
        out.push(InlineHunk {
            index,
            added,
            removed,
            anchor,
        });
    }
    out
}

/// Next hunk after `row`, returning its `InlineHunk::index`; `None` at the end.
pub fn next_in_file(hunks: &[InlineHunk], row: usize) -> Option<usize> {
    hunks.iter().find(|h| h.start_row() > row).map(|h| h.index)
}

/// Previous hunk before `row`, returning its `InlineHunk::index`; `None` at the start.
pub fn previous_in_file(hunks: &[InlineHunk], row: usize) -> Option<usize> {
    hunks
        .iter()
        .rev()
        .find(|h| h.end_row() < row)
        .map(|h| h.index)
}

/// The hunk the cursor is in: `row` inside `added`, or on the `anchor` row of a pure deletion.
pub fn hunk_at(hunks: &[InlineHunk], row: usize) -> Option<usize> {
    hunks
        .iter()
        .find(|h| {
            if h.added.is_empty() {
                row == h.anchor
            } else {
                h.added.contains(&row)
            }
        })
        .map(|h| h.index)
}

/// The hunk at `row`, or the hunk with the smallest vertical row distance above or below `row`
/// (VS Code `_findClosestWidget`, T19-03).
pub fn nearest(hunks: &[InlineHunk], row: usize) -> Option<usize> {
    if let Some(hit) = hunk_at(hunks, row) {
        return Some(hit);
    }
    hunks
        .iter()
        .min_by_key(|h| {
            let start = h.start_row();
            let end = h.end_row();
            if row < start {
                start - row
            } else {
                row.saturating_sub(end)
            }
        })
        .map(|h| h.index)
}

/// Cross-file change navigation, matching VS Code's `navigateNext` / `navigatePrevious` (T19-05):
/// - Forward: next hunk in `from` after `row`, else the first hunk of the next pending file
///   (cyclic over `set.pending()` order, skipping files without text hunks), else wrap to the
///   first hunk of `from`.
/// - Backward: previous hunk in `from` before `row`, else the **last** hunk of the previous
///   pending file (cyclic backwards), else wrap to the **last** hunk of `from`.
///
/// Returns `(path, hunk_index)` where `hunk_index` is the target `InlineHunk::index`.
pub fn navigate(
    set: &ReviewSet,
    from: &Path,
    row: usize,
    lives: &dyn Fn(&Path) -> Option<String>,
    forward: bool,
) -> Option<(PathBuf, usize)> {
    let pending: Vec<&FileReview> = set.pending().collect();
    if pending.is_empty() {
        return None;
    }
    let file_hunks = |f: &FileReview| {
        let live = lives(&f.path);
        layout(f, live.as_deref())
    };
    let pick_edge = |hunks: &[InlineHunk]| {
        if forward {
            hunks.first().map(|h| h.index)
        } else {
            hunks.last().map(|h| h.index)
        }
    };

    let from_idx = pending.iter().position(|f| f.path == from);
    let from_hunks = from_idx.map(|idx| file_hunks(pending[idx]));

    // 1. Next/previous hunk in this file without wrapping.
    if let Some(ref hunks) = from_hunks {
        let in_file = if forward {
            next_in_file(hunks, row)
        } else {
            previous_in_file(hunks, row)
        };
        if let Some(index) = in_file {
            return Some((from.to_path_buf(), index));
        }
    }

    // 2. Other pending files in cyclic order (skipping files without inline hunks).
    let n = pending.len();
    if let Some(idx) = from_idx {
        for step in 1..n {
            let other = if forward {
                (idx + step) % n
            } else {
                (idx + n - step) % n
            };
            let f = pending[other];
            let hunks = file_hunks(f);
            if let Some(index) = pick_edge(&hunks) {
                return Some((f.path.clone(), index));
            }
        }
    } else {
        let order: Vec<usize> = if forward {
            (0..n).collect()
        } else {
            (0..n).rev().collect()
        };
        for other in order {
            let f = pending[other];
            let hunks = file_hunks(f);
            if let Some(index) = pick_edge(&hunks) {
                return Some((f.path.clone(), index));
            }
        }
    }

    // 3. Wrap within `from`.
    if let Some(ref hunks) = from_hunks
        && let Some(index) = pick_edge(hunks)
    {
        return Some((from.to_path_buf(), index));
    }

    None
}
