//! Line diffs between two versions of a file: the changes the diff editor shows (with the
//! changed characters inside changed lines) and the quick diff marks in the editor gutter
//! (VS Code's `dirtydiffDecorator`: added, modified, deleted).
use similar::{Algorithm, DiffOp, capture_diff_slices_deadline};
use std::{
    ops::Range,
    time::{Duration, Instant},
};

/// VS Code gives a diff 5s (`diffEditor.maxComputationTime`); past that the result is
/// coarser, never wrong.
const MAX_COMPUTATION: Duration = Duration::from_secs(5);
/// Character diffs inside a change stop at this size; the lines are marked whole.
const MAX_INNER_CHARS: usize = 10_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiffOptions {
    /// Lines that differ only in leading or trailing whitespace are equal
    /// (`diffEditor.ignoreTrimWhitespace`).
    pub ignore_trim_whitespace: bool,
    /// Compute [`LineChange::inner`].
    pub inner: bool,
}

/// Changed characters inside a change: byte ranges into the change's original and modified
/// lines joined with `\n`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InnerChange {
    pub original: Range<usize>,
    pub modified: Range<usize>,
}

/// Lines `original` (0-based, end exclusive) became lines `modified`. An empty range is an
/// insertion or deletion point.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineChange {
    pub original: Range<u32>,
    pub modified: Range<u32>,
    pub inner: Vec<InnerChange>,
}

/// A text's lines, split at `\n` (a `\r` before it dropped). A final newline gives an empty
/// last line, as in VS Code's text model.
pub fn lines(text: &str) -> Vec<&str> {
    text.split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect()
}

/// The changes that turn `original` into `modified`.
pub fn diff(original: &str, modified: &str, options: DiffOptions) -> Vec<LineChange> {
    diff_until(
        original,
        modified,
        options,
        Instant::now() + MAX_COMPUTATION,
    )
}

/// The whole-line edits that turn `original` into `modified`: (byte range of `original`,
/// byte range of `modified` that replaces it), in order. A line is compared with its line
/// break, so applying them gives `modified` exactly. VS Code's `ModelService._computeEdits`
/// replaces everything between the common first and last lines with one edit; a line diff
/// also keeps the unchanged lines between two changes, and what is on them. It can take up
/// to the 5 s deadline on a large, much-changed text, so callers run it off the UI thread.
pub fn line_edits(original: &str, modified: &str) -> Vec<(Range<usize>, Range<usize>)> {
    if original == modified {
        return Vec::new();
    }
    let (a, b): (Vec<&str>, Vec<&str>) = (
        original.split_inclusive('\n').collect(),
        modified.split_inclusive('\n').collect(),
    );
    // Where each line starts, and the end of the text after the last.
    let starts = |lines: &[&str]| -> Vec<usize> {
        std::iter::once(0)
            .chain(lines.iter().scan(0, |at, l| {
                *at += l.len();
                Some(*at)
            }))
            .collect()
    };
    let (sa, sb) = (starts(&a), starts(&b));
    let deadline = Instant::now() + MAX_COMPUTATION;
    let mut edits: Vec<(Range<usize>, Range<usize>)> = Vec::new();
    for op in capture_diff_slices_deadline(Algorithm::Myers, &a, &b, Some(deadline)) {
        if let DiffOp::Equal { .. } = op {
            continue;
        }
        let (o, m) = (op.old_range(), op.new_range());
        let (o, m) = (sa[o.start]..sa[o.end], sb[m.start]..sb[m.end]);
        match edits.last_mut() {
            Some((lo, lm)) if lo.end == o.start && lm.end == m.start => {
                lo.end = o.end;
                lm.end = m.end;
            }
            _ => edits.push((o, m)),
        }
    }
    edits
}

/// Spaces and tabs only, as VS Code's `ignoreTrimWhitespace`.
fn trim(line: &str) -> &str {
    line.trim_matches([' ', '\t'])
}

/// What lines are compared by: the lines, trimmed with `ignoreTrimWhitespace`.
fn keys<'a>(lines: &[&'a str], trim_ws: bool) -> Vec<&'a str> {
    lines
        .iter()
        .map(|&l| if trim_ws { trim(l) } else { l })
        .collect()
}

fn diff_until(
    original: &str,
    modified: &str,
    options: DiffOptions,
    deadline: Instant,
) -> Vec<LineChange> {
    if original == modified {
        return Vec::new();
    }
    let (a, b) = (lines(original), lines(modified));
    let trim_ws = options.ignore_trim_whitespace;
    let (ka, kb) = (keys(&a, trim_ws), keys(&b, trim_ws));
    let ops = capture_diff_slices_deadline(Algorithm::Myers, &ka, &kb, Some(deadline));
    let mut changes: Vec<LineChange> = Vec::new();
    for op in ops {
        if let DiffOp::Equal { .. } = op {
            continue;
        }
        let (o, m) = (op.old_range(), op.new_range());
        let (o, m) = (o.start as u32..o.end as u32, m.start as u32..m.end as u32);
        // Adjacent edits (a delete then an insert) are one change.
        match changes.last_mut() {
            Some(last) if last.original.end == o.start && last.modified.end == m.start => {
                last.original.end = o.end;
                last.modified.end = m.end;
            }
            _ => changes.push(LineChange {
                original: o,
                modified: m,
                inner: Vec::new(),
            }),
        }
    }
    if options.inner {
        for c in &mut changes {
            c.inner = inner_changes(&a, &b, c, deadline);
        }
    }
    changes
}

/// A change between char ranges of the two sides (VS Code's `SequenceDiff`).
#[derive(Clone, Debug)]
struct CharDiff {
    a: Range<usize>,
    b: Range<usize>,
}

fn join(x: &Range<usize>, y: &Range<usize>) -> Range<usize> {
    x.start.min(y.start)..x.end.max(y.end)
}

fn intersect(x: &Range<usize>, y: &Range<usize>) -> Option<Range<usize>> {
    let (start, end) = (x.start.max(y.start), x.end.min(y.end));
    (start <= end).then_some(start..end)
}

fn overlaps(x: &Range<usize>, y: &Range<usize>) -> bool {
    x.start < y.end && y.start < x.end
}

/// VS Code `findWordContaining`: the run of `[a-zA-Z0-9]` around `i`.
fn word_at(chars: &[char], i: usize) -> Option<Range<usize>> {
    let word = |c: &char| c.is_ascii_alphanumeric();
    if !chars.get(i).is_some_and(word) {
        return None;
    }
    let start = i - chars[..i].iter().rev().take_while(|c| word(c)).count();
    let end = i + chars[i..].iter().take_while(|c| word(c)).count();
    Some(start..end)
}

/// Union two sorted lists, joining changes that overlap or touch (VS Code
/// `mergeSequenceDiffs`).
fn merge(mut all: Vec<CharDiff>, more: Vec<CharDiff>) -> Vec<CharDiff> {
    all.extend(more);
    all.sort_by_key(|d| d.a.start);
    let mut out: Vec<CharDiff> = Vec::with_capacity(all.len());
    for d in all {
        match out.last_mut() {
            // Touching on either side: the ranges must stay ordered on both.
            Some(last) if last.a.end >= d.a.start || last.b.end >= d.b.start => {
                *last = CharDiff {
                    a: join(&last.a, &d.a),
                    b: join(&last.b, &d.b),
                }
            }
            _ => out.push(d),
        }
    }
    out
}

/// VS Code `extendDiffsToEntireWordIfAppropriate`: a word the changes cover for more than
/// a third is changed whole.
fn extend_to_words(o: &[char], m: &[char], diffs: Vec<CharDiff>) -> Vec<CharDiff> {
    // The equal runs between the changes.
    let mut equal = std::collections::VecDeque::new();
    let mut at = (0, 0);
    for d in &diffs {
        equal.push_back(CharDiff {
            a: at.0..d.a.start,
            b: at.1..d.b.start,
        });
        at = (d.a.end, d.b.end);
    }
    equal.push_back(CharDiff {
        a: at.0..o.len(),
        b: at.1..m.len(),
    });
    let mut additional = Vec::new();
    let mut last = (0, 0);
    let mut scan = |pair: (usize, usize),
                    run: &CharDiff,
                    equal: &mut std::collections::VecDeque<CharDiff>| {
        if pair.0 < last.0 || pair.1 < last.1 {
            return;
        }
        let (Some(w1), Some(w2)) = (word_at(o, pair.0), word_at(m, pair.1)) else {
            return;
        };
        let mut w = CharDiff { a: w1, b: w2 };
        let (Some(ea), Some(eb)) = (intersect(&w.a, &run.a), intersect(&w.b, &run.b)) else {
            return;
        };
        let mut equal_chars = ea.len() + eb.len();
        // The word may run on into the next equal runs.
        while let Some(next) = equal.front() {
            if !(overlaps(&next.a, &w.a) || overlaps(&next.b, &w.b)) {
                break;
            }
            let (Some(v1), Some(v2)) = (word_at(o, next.a.start), word_at(m, next.b.start)) else {
                break;
            };
            let (Some(ea), Some(eb)) = (intersect(&v1, &next.a), intersect(&v2, &next.b)) else {
                break;
            };
            equal_chars += ea.len() + eb.len();
            w = CharDiff {
                a: join(&w.a, &v1),
                b: join(&w.b, &v2),
            };
            if w.a.end >= next.a.end {
                equal.pop_front();
            } else {
                break;
            }
        }
        if (equal_chars as f64) < (w.a.len() + w.b.len()) as f64 * 2.0 / 3.0 {
            additional.push(w.clone());
        }
        last = (w.a.end, w.b.end);
    };
    while let Some(run) = equal.pop_front() {
        if run.a.is_empty() {
            continue;
        }
        scan((run.a.start, run.b.start), &run, &mut equal);
        scan((run.a.end - 1, run.b.end - 1), &run, &mut equal);
    }
    merge(diffs, additional)
}

/// VS Code `removeShortMatches`: changes two characters apart or less are one.
fn remove_short_matches(diffs: Vec<CharDiff>) -> Vec<CharDiff> {
    let mut out: Vec<CharDiff> = Vec::with_capacity(diffs.len());
    for d in diffs {
        match out.last_mut() {
            Some(last)
                if d.a.start.saturating_sub(last.a.end) <= 2
                    || d.b.start.saturating_sub(last.b.end) <= 2 =>
            {
                *last = CharDiff {
                    a: join(&last.a, &d.a),
                    b: join(&last.b, &d.b),
                }
            }
            _ => out.push(d),
        }
    }
    out
}

fn inner_changes(a: &[&str], b: &[&str], c: &LineChange, deadline: Instant) -> Vec<InnerChange> {
    let join = |ls: &[&str], r: &Range<u32>| ls[r.start as usize..r.end as usize].join("\n");
    let (o, m) = (join(a, &c.original), join(b, &c.modified));
    if o.is_empty() || m.is_empty() || o.len() + m.len() > MAX_INNER_CHARS {
        return Vec::new();
    }
    let oc: Vec<(usize, char)> = o.char_indices().collect();
    let mc: Vec<(usize, char)> = m.char_indices().collect();
    let (ok, mk): (Vec<char>, Vec<char>) = (
        oc.iter().map(|x| x.1).collect(),
        mc.iter().map(|x| x.1).collect(),
    );
    let mut diffs: Vec<CharDiff> = Vec::new();
    for op in capture_diff_slices_deadline(Algorithm::Myers, &ok, &mk, Some(deadline)) {
        if let DiffOp::Equal { .. } = op {
            continue;
        }
        let d = CharDiff {
            a: op.old_range(),
            b: op.new_range(),
        };
        match diffs.last_mut() {
            Some(last) if last.a.end == d.a.start && last.b.end == d.b.start => {
                last.a.end = d.a.end;
                last.b.end = d.b.end;
            }
            _ => diffs.push(d),
        }
    }
    let diffs = remove_short_matches(extend_to_words(&ok, &mk, diffs));
    let byte =
        |chars: &[(usize, char)], text: &str, i: usize| chars.get(i).map_or(text.len(), |x| x.0);
    diffs
        .into_iter()
        .map(|d| InnerChange {
            original: byte(&oc, &o, d.a.start)..byte(&oc, &o, d.a.end),
            modified: byte(&mc, &m, d.b.start)..byte(&mc, &m, d.b.end),
        })
        .collect()
}

/// A quick diff mark's shape (`dirty-diff-added`, `-modified`, `-deleted`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkKind {
    Added,
    Modified,
    Deleted,
}

/// A gutter mark on modified lines `lines` (0-based). A deletion marks the line above the
/// removed ones (the first line for a deletion at the top), drawn at its bottom edge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GutterMark {
    pub kind: MarkKind,
    pub lines: Range<u32>,
    /// From the secondary quick diff (staged changes against HEAD):
    /// `editorGutter.*SecondaryBackground`.
    pub secondary: bool,
}

fn mark(c: &LineChange, secondary: bool) -> GutterMark {
    let (kind, lines) = if c.original.is_empty() {
        (MarkKind::Added, c.modified.clone())
    } else if c.modified.is_empty() {
        let line = c.modified.start.saturating_sub(1);
        (MarkKind::Deleted, line..line + 1)
    } else {
        (MarkKind::Modified, c.modified.clone())
    };
    GutterMark {
        kind,
        lines,
        secondary,
    }
}

/// VS Code's `LineRange.intersectsOrTouches` on the modified side.
fn touches(a: &Range<u32>, b: &Range<u32>) -> bool {
    a.start <= b.end && b.start <= a.end
}

/// The gutter marks for an editor: the primary quick diff (the file against the index), and
/// secondary ones (against HEAD) where no primary change touches them.
pub fn gutter_marks(primary: &[LineChange], secondary: &[LineChange]) -> Vec<GutterMark> {
    let mut marks: Vec<GutterMark> = primary.iter().map(|c| mark(c, false)).collect();
    marks.extend(
        secondary
            .iter()
            .filter(|s| !primary.iter().any(|p| touches(&p.modified, &s.modified)))
            .map(|c| mark(c, true)),
    );
    marks.sort_by_key(|m| (m.lines.start, m.secondary));
    marks
}

#[cfg(test)]
mod tests {
    #[test]
    fn line_edits_rebuild_the_new_text() {
        let texts = [
            "",
            "a",
            "a\n",
            "a\nb",
            "a\nb\n",
            "b\na\n",
            "x\na\nb\ny",
            "a\r\nb\r\n",
            "é\n中\n",
        ];
        for old in texts {
            for new in texts {
                let mut out = String::new();
                let mut at = 0;
                for (o, m) in super::line_edits(old, new) {
                    assert!(o.start >= at, "{old:?} -> {new:?}");
                    out.push_str(&old[at..o.start]);
                    out.push_str(&new[m]);
                    at = o.end;
                }
                out.push_str(&old[at..]);
                assert_eq!(out, new, "{old:?} -> {new:?}");
            }
        }
        // Lines above an edit are not touched: the edit is the new lines alone.
        assert_eq!(super::line_edits("a\nb\n", "n\na\nb\n"), [(0..0, 0..2)]);
    }

    use super::*;

    /// `changes` turn `a` into `b`: the lines between them are equal.
    fn check(a: &str, b: &str, changes: &[LineChange]) {
        let (a, b) = (lines(a), lines(b));
        let (mut i, mut j) = (0u32, 0u32);
        for c in changes.iter().map(Some).chain([None]) {
            let (oe, me) = c.map_or((a.len() as u32, b.len() as u32), |c| {
                (c.original.start, c.modified.start)
            });
            assert_eq!(oe - i, me - j, "equal runs have one length");
            while i < oe {
                assert_eq!(a[i as usize], b[j as usize]);
                (i, j) = (i + 1, j + 1);
            }
            if let Some(c) = c {
                (i, j) = (c.original.end, c.modified.end);
            }
        }
    }

    #[test]
    fn inner_changes_are_ordered_char_ranges_for_any_text() {
        // A small xorshift over word-ish, punctuation and multi-byte characters.
        let mut seed = 0x9e37_79b9_u32;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let alphabet: Vec<char> = "ab c-_.xyz19 éü字\t".chars().collect();
        let opts = DiffOptions {
            ignore_trim_whitespace: true,
            inner: true,
        };
        for _ in 0..500 {
            let mut text = |n: u32| -> String {
                (0..n)
                    .map(|_| alphabet[next() as usize % alphabet.len()])
                    .collect()
            };
            let (a, b) = (text(24), text(24));
            for c in diff(&a, &b, opts) {
                let mut last = (0, 0);
                for i in &c.inner {
                    assert!(i.original.start >= last.0 && i.modified.start >= last.1);
                    assert!(
                        a.is_char_boundary(i.original.end) && b.is_char_boundary(i.modified.end)
                    );
                    last = (i.original.end, i.modified.end);
                }
            }
        }
    }

    #[test]
    fn past_the_deadline_the_diff_is_coarser_never_wrong() {
        let a: String = (0..3_000).map(|i| format!("line {i}\n")).collect();
        let b: String = (0..3_000)
            .map(|i| match i % 7 {
                0 => format!("changed {i}\n"),
                _ => format!("line {i}\n"),
            })
            .collect();
        let opts = DiffOptions {
            ignore_trim_whitespace: false,
            inner: true,
        };
        let fine = diff(&a, &b, opts);
        check(&a, &b, &fine);
        // A deadline already past: similar gives up on the search and still covers every
        // difference.
        let coarse = diff_until(&a, &b, opts, Instant::now());
        check(&a, &b, &coarse);
        assert!(coarse.len() <= fine.len());
    }
}
