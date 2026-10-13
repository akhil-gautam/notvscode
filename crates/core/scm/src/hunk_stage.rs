//! Staging, reverting and unstaging the changes under a selection (the Git extension's
//! `stageSelectedChanges`, `revertSelectedRanges` and `unstageSelectedRanges`). A change is
//! VS Code's `ILineChange`: 1-based inclusive line numbers, an end of 0 where that side is
//! empty (the start is then the line it follows). Selections are `(line, column)` pairs, 0-based
//! lines and byte columns.
use crate::{Repository, ScmError, diff};
use std::{ops::Range, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineChange {
    pub original_start: u32,
    pub original_end: u32,
    pub modified_start: u32,
    pub modified_end: u32,
}

/// A `(line, column)` position and a selection between two of them.
pub type Pos = (u32, u32);
pub type Sel = (Pos, Pos);

/// `Tl`: the quick diff's changes (0-based, end exclusive) as `ILineChange`s.
pub fn from_diff(changes: &[diff::LineChange]) -> Vec<LineChange> {
    let side = |r: &Range<u32>| {
        if r.is_empty() {
            (r.start, 0)
        } else {
            (r.start + 1, r.end)
        }
    };
    changes
        .iter()
        .map(|c| {
            let (original_start, original_end) = side(&c.original);
            let (modified_start, modified_end) = side(&c.modified);
            LineChange {
                original_start,
                original_end,
                modified_start,
                modified_end,
            }
        })
        .collect()
}

/// The changes between two texts. The commands take the quick diff's changes instead; this
/// is for tests and for callers with no quick diff.
pub fn line_changes(original: &str, modified: &str) -> Vec<LineChange> {
    from_diff(&diff::diff(
        original,
        modified,
        diff::DiffOptions::default(),
    ))
}

/// `lp`: the same change seen from the other side.
pub fn invert(c: LineChange) -> LineChange {
    LineChange {
        original_start: c.modified_start,
        original_end: c.modified_end,
        modified_start: c.original_start,
        modified_end: c.original_end,
    }
}

/// A text's lines as VS Code's `TextDocument` has them: split at `\n`, a final line break
/// giving an empty last line; a line's end is before its `\r\n` or `\n`.
struct Lines<'a> {
    text: &'a str,
    starts: Vec<usize>,
}

impl<'a> Lines<'a> {
    fn new(text: &'a str) -> Lines<'a> {
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        Lines { text, starts }
    }

    fn count(&self) -> usize {
        self.starts.len()
    }

    /// The length of line `i` without its line break.
    fn len(&self, i: usize) -> usize {
        let i = i.min(self.count() - 1);
        let end = match self.starts.get(i + 1) {
            Some(next) => next - 1,
            None => self.text.len(),
        };
        let line = &self.text[self.starts[i]..end];
        line.strip_suffix('\r').unwrap_or(line).len()
    }

    /// The offset of `(line, column)`, clamped into the text (a line past the end is the end).
    fn offset(&self, line: usize, column: usize) -> usize {
        if line >= self.count() {
            return self.text.len();
        }
        self.starts[line] + column.min(self.len(line))
    }

    fn get(&self, from: (usize, usize), to: (usize, usize)) -> &'a str {
        let (a, b) = (self.offset(from.0, from.1), self.offset(to.0, to.1));
        &self.text[a.min(b)..a.max(b)]
    }
}

/// `bd`: `original` with `changes` (numbered against it) replaced by the lines they have in
/// `modified`. Every change gives `modified`; none gives `original`.
pub fn apply_line_changes(original: &str, modified: &str, changes: &[LineChange]) -> String {
    let (i, e) = (Lines::new(original), Lines::new(modified));
    let mut out = String::with_capacity(original.len());
    let mut n = 0usize;
    for c in changes {
        let original_empty = c.original_end == 0;
        let modified_empty = c.modified_end == 0;
        let mut upto = if original_empty {
            c.original_start as isize
        } else {
            c.original_start as isize - 1
        };
        let mut column = 0;
        if modified_empty && c.original_end as usize == i.count() {
            upto -= 1;
            column = i.len(upto.max(0) as usize);
        }
        out.push_str(i.get((n, 0), (upto.max(0) as usize, column)));
        if !modified_empty {
            let mut from = c.modified_start as isize - 1;
            let mut column = 0;
            if original_empty && c.original_start as usize == i.count() {
                from -= 1;
                column = e.len(from.max(0) as usize);
            }
            out.push_str(e.get((from.max(0) as usize, column), (c.modified_end as usize, 0)));
        }
        n = if original_empty {
            c.original_start as usize
        } else {
            c.original_end as usize
        };
    }
    out.push_str(i.get((n, 0), (i.count(), 0)));
    out
}

fn max(a: Pos, b: Pos) -> Pos {
    a.max(b)
}

fn min(a: Pos, b: Pos) -> Pos {
    a.min(b)
}

/// `Range.intersection`: the overlap, an empty one where two ranges touch.
fn intersection(a: Sel, b: Sel) -> Option<Sel> {
    let (start, end) = (max(a.0, b.0), min(a.1, b.1));
    (start <= end).then_some((start, end))
}

fn normal(a: Pos, b: Pos) -> Sel {
    (min(a, b), max(a, b))
}

/// `e_`: each selection widened to whole lines, sorted, and those that meet merged the way
/// the bundle does: overlapping ones become their overlap, adjacent lines become one range.
pub fn widen(text: &str, selections: &[Sel]) -> Vec<Sel> {
    let lines = Lines::new(text);
    let mut wide: Vec<Sel> = selections
        .iter()
        .map(|s| {
            let (start, end) = normal(s.0, s.1);
            ((start.0, 0), (end.0, lines.len(end.0 as usize) as u32))
        })
        .collect();
    wide.sort_by_key(|r| r.0.0);
    // Newest first, as the bundle's accumulator is built.
    let mut acc: Vec<Sel> = Vec::new();
    for r in wide {
        let Some(&last) = acc.first() else {
            acc.push(r);
            continue;
        };
        if let Some(both) = intersection(r, last) {
            acc[0] = both;
        } else if r.0.0 == last.1.0 + 1 {
            acc[0] = (last.0, r.1);
        } else {
            acc.insert(0, r);
        }
    }
    acc.reverse();
    acc
}

/// `cp`: where a change sits in the modified text: its lines, or for a deletion the line
/// break (or the line) it is at.
pub fn change_range(text: &str, c: &LineChange) -> Sel {
    let lines = Lines::new(text);
    let end_of = |line: u32| (line, lines.len(line as usize) as u32);
    if c.modified_end == 0 {
        if c.modified_start == 0 {
            let line = end_of(0);
            normal(line, (0, 0))
        } else if lines.count() == c.modified_start as usize {
            let line = end_of(c.modified_start - 1);
            (line, line)
        } else {
            (end_of(c.modified_start - 1), (c.modified_start, 0))
        }
    } else {
        ((c.modified_start - 1, 0), end_of(c.modified_end - 1))
    }
}

/// `t_`: the part of change `c` that selection `sel` covers; a deletion is taken whole.
pub fn selected_part(text: &str, c: &LineChange, sel: Sel) -> Option<LineChange> {
    let overlap = intersection(sel, change_range(text, c))?;
    if c.modified_end == 0 {
        return Some(*c);
    }
    let (start, end) = (overlap.0.0 + 1, overlap.1.0 + 1);
    // Signed, as the bundle's numbers are: an empty original side is `end` 0 after a start, a
    // negative length.
    let size = |end: u32, start: u32| i64::from(end) - i64::from(start);
    if size(c.original_end, c.original_start) == size(c.modified_end, c.modified_start) {
        let skip = start - c.modified_start;
        let len = end - start;
        Some(LineChange {
            original_start: c.original_start + skip,
            original_end: c.original_start + skip + len,
            modified_start: start,
            modified_end: end,
        })
    } else {
        Some(LineChange {
            original_start: c.original_start,
            original_end: c.original_end,
            modified_start: start,
            modified_end: end,
        })
    }
}

/// The changes to stage (or unstage): each change cut down to the selected lines, those that
/// no selection touches left out. `text` is the modified text the line numbers are in.
pub fn selected_changes(text: &str, changes: &[LineChange], selections: &[Sel]) -> Vec<LineChange> {
    let wide = widen(text, selections);
    changes
        .iter()
        .filter_map(|c| wide.iter().find_map(|s| selected_part(text, c, *s)))
        .collect()
}

/// The changes to keep when reverting the ones a selection touches (whole changes, the
/// selections as they are); `None` when no change is touched.
pub fn unselected_changes(
    text: &str,
    changes: &[LineChange],
    selections: &[Sel],
) -> Option<Vec<LineChange>> {
    let keep: Vec<LineChange> = changes
        .iter()
        .filter(|c| {
            let range = change_range(text, c);
            selections
                .iter()
                .all(|s| intersection(normal(s.0, s.1), range).is_none())
        })
        .copied()
        .collect();
    (keep.len() != changes.len()).then_some(keep)
}

/// `git ls-tree -l HEAD -- path`'s mode, or `ls-files --stage`'s before the first commit.
fn tracked_mode(repo: &Repository, rel: &Path, has_head: bool) -> Result<Option<String>, ScmError> {
    let out = if has_head {
        repo.git(&[
            std::ffi::OsStr::new("ls-tree"),
            std::ffi::OsStr::new("-l"),
            std::ffi::OsStr::new("HEAD"),
            std::ffi::OsStr::new("--"),
            rel.as_os_str(),
        ])?
    } else {
        repo.git(&[
            std::ffi::OsStr::new("ls-files"),
            std::ffi::OsStr::new("--stage"),
            std::ffi::OsStr::new("--"),
            rel.as_os_str(),
        ])?
    };
    Ok(String::from_utf8_lossy(&out)
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().next())
        .map(str::to_string))
}

impl Repository {
    /// The Git extension's `Repository.stage(path, data)`: `content` becomes the file's
    /// text in the index, the working tree untouched. `hash-object -w --stdin --path`, then
    /// `update-index [--add] --cacheinfo <mode> <hash> <path>`; the mode is the one of the
    /// file in HEAD (before the first commit, in the index), and a file HEAD does not have is
    /// `100644` and added.
    pub fn stage_content(&self, path: &Path, content: &[u8]) -> Result<(), ScmError> {
        let Some(rel) = self.relative(path) else {
            return Err(ScmError::OutsideRepository {
                path: path.to_path_buf(),
                root: self.root().to_path_buf(),
            });
        };
        let hash = self.run(
            &[
                std::ffi::OsStr::new("hash-object"),
                std::ffi::OsStr::new("--stdin"),
                std::ffi::OsStr::new("-w"),
                std::ffi::OsStr::new("--path"),
                rel.as_os_str(),
            ],
            Some(content),
            crate::git::GIT_TIMEOUT,
        )?;
        let hash = String::from_utf8_lossy(&hash).trim().to_string();
        let has_head = self.head()?.commit.is_some();
        let (mode, add) = match tracked_mode(self, &rel, has_head)? {
            Some(mode) => (mode, false),
            None => ("100644".to_string(), true),
        };
        let mut args: Vec<std::ffi::OsString> = vec!["update-index".into()];
        if add {
            args.push("--add".into());
        }
        args.extend([
            "--cacheinfo".into(),
            mode.into(),
            hash.into(),
            rel.into_os_string(),
        ]);
        self.git(&args)?;
        Ok(())
    }
}
