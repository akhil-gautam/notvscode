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
    let (a, b) = (lines(original), lines(modified));
    let key = |l: &&str| {
        if options.ignore_trim_whitespace {
            l.trim().to_string()
        } else {
            l.to_string()
        }
    };
    let (ka, kb): (Vec<String>, Vec<String>) =
        (a.iter().map(key).collect(), b.iter().map(key).collect());
    let deadline = Instant::now() + MAX_COMPUTATION;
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
            c.inner = inner_changes(&a, &b, c);
        }
    }
    changes
}

fn inner_changes(a: &[&str], b: &[&str], c: &LineChange) -> Vec<InnerChange> {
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
    let byte =
        |chars: &[(usize, char)], text: &str, i: usize| chars.get(i).map_or(text.len(), |x| x.0);
    let deadline = Instant::now() + MAX_COMPUTATION;
    let mut out: Vec<InnerChange> = Vec::new();
    for op in capture_diff_slices_deadline(Algorithm::Myers, &ok, &mk, Some(deadline)) {
        if let DiffOp::Equal { .. } = op {
            continue;
        }
        let (or, mr) = (op.old_range(), op.new_range());
        let change = InnerChange {
            original: byte(&oc, &o, or.start)..byte(&oc, &o, or.end),
            modified: byte(&mc, &m, mr.start)..byte(&mc, &m, mr.end),
        };
        match out.last_mut() {
            Some(last)
                if last.original.end == change.original.start
                    && last.modified.end == change.modified.start =>
            {
                last.original.end = change.original.end;
                last.modified.end = change.modified.end;
            }
            _ => out.push(change),
        }
    }
    out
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
