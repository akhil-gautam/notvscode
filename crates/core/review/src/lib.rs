//! Reviewing what an agent changed, the way VS Code's chat editing session does: each file the
//! agent touched keeps a baseline (its text before the agent's first edit) next to its current
//! text, the difference is split into hunks, and each hunk is kept (the baseline catches up)
//! or undone (the current text goes back). Pure text in, [`ReviewAction`]s out: the host
//! applies them to open documents (one undo step each) or to disk.
use nv_text::TextEdit;
use similar::{Algorithm, DiffOp, TextDiff};
use std::{ops::Range, path::PathBuf, time::Duration};

/// How long a diff may search for a minimal result before settling for a coarser one.
pub const DIFF_TIMEOUT: Duration = Duration::from_millis(500);

/// One changed region. Line ranges are 0-based; byte ranges index the old and new text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub old_lines: Range<usize>,
    pub new_lines: Range<usize>,
    pub old_bytes: Range<usize>,
    pub new_bytes: Range<usize>,
}

impl Hunk {
    pub fn removed<'a>(&self, old: &'a str) -> &'a str {
        &old[self.old_bytes.clone()]
    }
    pub fn added<'a>(&self, new: &'a str) -> &'a str {
        &new[self.new_bytes.clone()]
    }
}

/// Byte offset of the start of every line, plus the end of the text.
fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    starts.extend(
        text.bytes()
            .enumerate()
            .filter(|&(_, b)| b == b'\n')
            .map(|(i, _)| i + 1),
    );
    if starts.last() != Some(&text.len()) {
        starts.push(text.len());
    }
    starts
}

/// The changed regions between `old` and `new`, by line, in order.
pub fn hunks(old: &str, new: &str) -> Vec<Hunk> {
    if old == new {
        return Vec::new();
    }
    let diff = TextDiff::configure()
        .algorithm(Algorithm::Myers)
        .timeout(DIFF_TIMEOUT)
        .diff_lines(old, new);
    let old_starts = line_starts(old);
    let new_starts = line_starts(new);
    let byte = |starts: &[usize], line: usize| starts[line.min(starts.len() - 1)];
    diff.ops()
        .iter()
        .filter(|op| !matches!(op, DiffOp::Equal { .. }))
        .map(|op| {
            let (o, n) = (op.old_range(), op.new_range());
            Hunk {
                old_bytes: byte(&old_starts, o.start)..byte(&old_starts, o.end),
                new_bytes: byte(&new_starts, n.start)..byte(&new_starts, n.end),
                old_lines: o,
                new_lines: n,
            }
        })
        .collect()
}

/// The smallest line edits that turn `old` into `new` (so an open editor keeps its cursors
/// and folds where the text did not change).
pub fn edits_between(old: &str, new: &str) -> Vec<TextEdit> {
    hunks(old, new)
        .into_iter()
        .map(|h| TextEdit {
            new_text: h.added(new).to_string(),
            range: h.old_bytes,
        })
        .collect()
}

/// What the host must do to a file after a review decision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReviewAction {
    /// Apply to the file's text (an open document: one undo step; else rewrite the file).
    Edit { path: PathBuf, edits: Vec<TextEdit> },
    /// The agent created the file and its creation was undone.
    Delete { path: PathBuf },
    /// The agent deleted the file and the deletion was undone.
    Restore { path: PathBuf, text: String },
}

/// One file in the review. `None` text means the file does not exist on that side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileReview {
    pub path: PathBuf,
    pub baseline: Option<String>,
    pub current: Option<String>,
}

impl FileReview {
    fn old_text(&self) -> &str {
        self.baseline.as_deref().unwrap_or("")
    }
    fn new_text(&self) -> &str {
        self.current.as_deref().unwrap_or("")
    }

    pub fn hunks(&self) -> Vec<Hunk> {
        hunks(self.old_text(), self.new_text())
    }

    /// Nothing left to decide.
    pub fn is_settled(&self) -> bool {
        self.baseline == self.current
    }

    pub fn created(&self) -> bool {
        self.baseline.is_none() && self.current.is_some()
    }

    pub fn deleted(&self) -> bool {
        self.baseline.is_some() && self.current.is_none()
    }

    /// Lines added and removed, for the working set's `+N -M`.
    pub fn stats(&self) -> (usize, usize) {
        self.hunks().iter().fold((0, 0), |(a, r), h| {
            (a + h.new_lines.len(), r + h.old_lines.len())
        })
    }

    /// Keep hunk `index`: the baseline takes the agent's version of it.
    pub fn keep(&mut self, index: usize) -> bool {
        let Some(h) = self.hunks().into_iter().nth(index) else {
            return false;
        };
        let mut base = self.old_text().to_string();
        base.replace_range(h.old_bytes.clone(), h.added(self.new_text()));
        self.baseline = Some(base);
        if self.hunks().is_empty() {
            self.baseline = self.current.clone();
        }
        true
    }

    /// Undo hunk `index`: the current text goes back to the baseline's version of it.
    pub fn undo(&mut self, index: usize) -> Option<ReviewAction> {
        if self.deleted() || self.hunks().len() == 1 {
            return self.undo_all();
        }
        let h = self.hunks().into_iter().nth(index)?;
        let edit = TextEdit {
            range: h.new_bytes.clone(),
            new_text: h.removed(self.old_text()).to_string(),
        };
        let mut cur = self.new_text().to_string();
        cur.replace_range(edit.range.clone(), &edit.new_text);
        self.current = Some(cur);
        Some(ReviewAction::Edit {
            path: self.path.clone(),
            edits: vec![edit],
        })
    }

    pub fn keep_all(&mut self) {
        self.baseline = self.current.clone();
    }

    /// Undo every hunk: back to the baseline, deleting a file the agent created and
    /// restoring one it deleted.
    pub fn undo_all(&mut self) -> Option<ReviewAction> {
        if self.is_settled() {
            return None;
        }
        let action = match (&self.baseline, &self.current) {
            (None, Some(_)) => ReviewAction::Delete {
                path: self.path.clone(),
            },
            (Some(base), None) => ReviewAction::Restore {
                path: self.path.clone(),
                text: base.clone(),
            },
            _ => {
                let old = self.old_text();
                let edits = self
                    .hunks()
                    .iter()
                    .map(|h| TextEdit {
                        range: h.new_bytes.clone(),
                        new_text: h.removed(old).to_string(),
                    })
                    .collect();
                ReviewAction::Edit {
                    path: self.path.clone(),
                    edits,
                }
            }
        };
        self.current = self.baseline.clone();
        Some(action)
    }
}

/// Every file an agent changed in a thread (VS Code's chat "working set").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReviewSet {
    pub files: Vec<FileReview>,
}

impl ReviewSet {
    pub fn file(&self, path: &std::path::Path) -> Option<&FileReview> {
        self.files.iter().find(|f| f.path == path)
    }

    pub fn file_mut(&mut self, path: &std::path::Path) -> Option<&mut FileReview> {
        self.files.iter_mut().find(|f| f.path == path)
    }

    /// Record that the agent changed `path` from `before` to `after`. The baseline is the text
    /// before the agent's first change the user has not yet decided on.
    pub fn record(&mut self, path: PathBuf, before: Option<String>, after: Option<String>) {
        match self.file_mut(&path) {
            Some(f) => f.current = after,
            None => self.files.push(FileReview {
                path,
                baseline: before,
                current: after,
            }),
        }
        self.files.retain(|f| !f.is_settled());
    }

    /// The file's text changed outside the agent (the user typed, or the file was reloaded).
    pub fn sync_current(&mut self, path: &std::path::Path, text: Option<String>) {
        if let Some(f) = self.file_mut(path) {
            f.current = text;
        }
        self.files.retain(|f| !f.is_settled());
    }

    /// Files with undecided changes.
    pub fn pending(&self) -> impl Iterator<Item = &FileReview> {
        self.files.iter().filter(|f| !f.is_settled())
    }

    pub fn is_empty(&self) -> bool {
        self.pending().next().is_none()
    }

    pub fn keep_hunk(&mut self, path: &std::path::Path, index: usize) -> bool {
        let kept = self.file_mut(path).is_some_and(|f| f.keep(index));
        self.files.retain(|f| !f.is_settled());
        kept
    }

    pub fn undo_hunk(&mut self, path: &std::path::Path, index: usize) -> Option<ReviewAction> {
        let action = self.file_mut(path).and_then(|f| f.undo(index));
        self.files.retain(|f| !f.is_settled());
        action
    }

    pub fn keep_file(&mut self, path: &std::path::Path) {
        self.files.retain(|f| f.path != path);
    }

    pub fn undo_file(&mut self, path: &std::path::Path) -> Option<ReviewAction> {
        let action = self.file_mut(path).and_then(FileReview::undo_all);
        self.files.retain(|f| !f.is_settled());
        action
    }

    /// `chatEditing.acceptAllFiles`.
    pub fn keep_all(&mut self) {
        self.files.clear();
    }

    /// `chatEditing.discardAllFiles`.
    pub fn undo_all(&mut self) -> Vec<ReviewAction> {
        let actions = self
            .files
            .iter_mut()
            .filter_map(FileReview::undo_all)
            .collect();
        self.files.clear();
        actions
    }
}
