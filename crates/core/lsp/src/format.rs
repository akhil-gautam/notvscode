//! Formatting (VS Code `format.ts`): the ranges Format Selection asks for, edits made
//! minimal before they are applied, and the check that drops a range formatter's replies
//! when they overlap.
use crate::position::{to_offset, to_position};
use lsp_types::Range;
use nv_text::{Rope, TextEdit};

/// Format Selection's ranges: an empty selection is its whole line; the ranges sorted, and
/// those touching or overlapping joined (`formatDocumentRangesWithProvider`).
pub fn selection_ranges(rope: &Rope, selections: &[std::ops::Range<usize>]) -> Vec<Range> {
    let mut ranges: Vec<Range> = selections
        .iter()
        .map(|s| {
            if s.is_empty() {
                let line = rope.line_range(rope.byte_to_line(s.start));
                Range::new(to_position(rope, line.start), to_position(rope, line.end))
            } else {
                Range::new(to_position(rope, s.start), to_position(rope, s.end))
            }
        })
        .collect();
    let key = |p: lsp_types::Position| (p.line, p.character);
    ranges.sort_by(|a, b| {
        key(a.start)
            .cmp(&key(b.start))
            .then_with(|| key(a.end).cmp(&key(b.end)))
    });
    let mut out: Vec<Range> = Vec::new();
    for r in ranges {
        match out.last_mut() {
            // `Range.areIntersectingOrTouching`; the joined range ends where the later one
            // does (`fromPositions(last.start, range.end)`).
            Some(last) if key(r.start) <= key(last.end) => last.end = r.end,
            _ => out.push(r),
        }
    }
    out
}

/// How far apart (in changed lines) an edit's old and new text may be for
/// [`minimal_edits`] to diff them; past it the edit is only trimmed at both ends.
const MAX_DIFF_LINES: usize = 1000;

/// `computeMoreMinimalEdits`: each edit becomes the changes between the text it replaces
/// and its new text, by line and then within a changed block the part that differs, so
/// the text an edit keeps (and a cursor in it) is left alone; edits that change nothing
/// are dropped. `edits` are byte ranges of `rope`.
pub fn minimal_edits(rope: &Rope, edits: Vec<TextEdit>) -> Vec<TextEdit> {
    let len = rope.len_bytes();
    let mut out = Vec::new();
    for e in edits {
        let (start, end) = (e.range.start.min(len), e.range.end.min(len));
        let old = rope.slice(start..end.max(start)).into_owned();
        let a: Vec<&str> = old.split_inclusive('\n').collect();
        let b: Vec<&str> = e.new_text.split_inclusive('\n').collect();
        let hunks = match line_matches(&a, &b, MAX_DIFF_LINES) {
            Some(matches) => hunks(&a, &b, &matches),
            None => vec![(0..old.len(), e.new_text.clone())],
        };
        for (range, text) in hunks {
            if let Some(edit) = trimmed(&old[range.clone()], &text) {
                out.push(TextEdit {
                    range: start + range.start + edit.range.start
                        ..start + range.start + edit.range.end,
                    new_text: edit.new_text,
                });
            }
        }
    }
    out
}

/// `old` → `new` without the text both start and end with; none when they are equal.
fn trimmed(old: &str, new: &str) -> Option<TextEdit> {
    let prefix = common_prefix(old, new);
    let suffix = common_suffix(&old[prefix..], &new[prefix..]);
    let (old_mid, new_mid) = (prefix..old.len() - suffix, &new[prefix..new.len() - suffix]);
    if old_mid.is_empty() && new_mid.is_empty() {
        return None;
    }
    Some(TextEdit {
        range: old_mid,
        new_text: new_mid.to_string(),
    })
}

/// The changed blocks between line lists `a` and `b` given their matching lines: each
/// block's byte range in `a`'s text and its replacement.
fn hunks(
    a: &[&str],
    b: &[&str],
    matches: &[(usize, usize)],
) -> Vec<(std::ops::Range<usize>, String)> {
    let mut offsets = Vec::with_capacity(a.len() + 1);
    let mut at = 0;
    offsets.push(0);
    for line in a {
        at += line.len();
        offsets.push(at);
    }
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    for &(mi, mj) in matches.iter().chain(std::iter::once(&(a.len(), b.len()))) {
        if mi > i || mj > j {
            out.push((offsets[i]..offsets[mi], b[j..mj].concat()));
        }
        (i, j) = (mi + 1, mj + 1);
    }
    out
}

/// Myers' diff of two line lists: the pairs of equal lines it keeps, in order; none when
/// more than `max_d` lines differ.
fn line_matches(a: &[&str], b: &[&str], max_d: usize) -> Option<Vec<(usize, usize)>> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    // `trace[d]` holds the furthest x on each diagonal k (at index k + d) after d changes.
    let mut trace: Vec<Vec<isize>> = Vec::new();
    for d in 0..=(max_d as isize).min(n + m) {
        let mut v = vec![0isize; (2 * d + 1) as usize];
        for k in (-d..=d).step_by(2) {
            let x = if d == 0 {
                0
            } else {
                let prev = &trace[(d - 1) as usize];
                let at = |k: isize| prev[(k + d - 1) as usize];
                if k == -d || (k != d && at(k - 1) < at(k + 1)) {
                    at(k + 1)
                } else {
                    at(k - 1) + 1
                }
            };
            let (mut x, mut y) = (x, x - k);
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[(k + d) as usize] = x;
            if x >= n && y >= m {
                trace.push(v);
                return Some(backtrack(&trace, n, m));
            }
        }
        trace.push(v);
    }
    None
}

fn backtrack(trace: &[Vec<isize>], n: isize, m: isize) -> Vec<(usize, usize)> {
    let (mut x, mut y) = (n, m);
    let mut pairs = Vec::new();
    for d in (0..trace.len() as isize).rev() {
        let k = x - y;
        let (px, py) = if d == 0 {
            (0, 0)
        } else {
            let prev = &trace[(d - 1) as usize];
            let at = |k: isize| prev[(k + d - 1) as usize];
            let pk = if k == -d || (k != d && at(k - 1) < at(k + 1)) {
                k + 1
            } else {
                k - 1
            };
            (at(pk), at(pk) - pk)
        };
        while x > px && y > py {
            x -= 1;
            y -= 1;
            pairs.push((x as usize, y as usize));
        }
        (x, y) = (px, py);
    }
    pairs.reverse();
    pairs
}

/// Bytes `a` and `b` share at the start, on a char boundary of both.
fn common_prefix(a: &str, b: &str) -> usize {
    a.char_indices()
        .zip(b.chars())
        .find(|((_, x), y)| x != y)
        .map_or(a.len().min(b.len()), |((i, _), _)| i)
        .min(b.len())
}

/// Bytes `a` and `b` share at the end, on a char boundary of both.
fn common_suffix(a: &str, b: &str) -> usize {
    let mut n = 0;
    for (x, y) in a.chars().rev().zip(b.chars().rev()) {
        if x != y {
            break;
        }
        n += x.len_utf8();
    }
    n
}

/// `hasIntersectingEdit`: do the edits a range formatter returned for one range touch or
/// overlap those it returned for another? VS Code then applies none of them.
pub fn edits_intersect(rope: &Rope, per_range: &[Vec<lsp_types::TextEdit>]) -> bool {
    let spans: Vec<Vec<(usize, usize)>> = per_range
        .iter()
        .map(|edits| {
            edits
                .iter()
                .map(|e| {
                    let a = to_offset(rope, e.range.start);
                    (a, to_offset(rope, e.range.end).max(a))
                })
                .collect()
        })
        .collect();
    for (i, a) in spans.iter().enumerate() {
        for b in &spans[i + 1..] {
            if a.iter().any(|x| b.iter().any(|y| x.0 <= y.1 && y.0 <= x.1)) {
                return true;
            }
        }
    }
    false
}
