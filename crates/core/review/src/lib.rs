//! Reviewing what an agent changed, the way VS Code's chat editing session does: each file the
//! agent touched keeps a baseline (its text before the agent's first edit) next to its current
//! text, the difference is split into hunks, and each hunk is kept (the baseline catches up)
//! or undone (the current text goes back). Pure text in, [`ReviewAction`]s out: the host
//! applies them to open documents (one undo step each) or to disk.
use nv_text::TextEdit;
use similar::{Algorithm, DiffOp, TextDiff};
use std::{ops::Range, path::PathBuf, time::Duration};

pub mod inline;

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
    /// A change that is not text was undone: the file gets back its exact bytes.
    RestoreBytes { path: PathBuf, bytes: Vec<u8> },
}

impl ReviewAction {
    pub fn path(&self) -> &std::path::Path {
        match self {
            Self::Edit { path, .. }
            | Self::Delete { path }
            | Self::Restore { path, .. }
            | Self::RestoreBytes { path, .. } => path,
        }
    }
}

/// A change where either side is not UTF-8 text: shown without hunks and kept or undone
/// whole, so undoing it puts back the file's exact bytes. `None`: no file on that side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opaque {
    pub before: Option<Vec<u8>>,
    pub after: Option<Vec<u8>>,
}

/// One file in the review. `None` text means the file does not exist on that side.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileReview {
    pub path: PathBuf,
    pub baseline: Option<String>,
    pub current: Option<String>,
    /// Set when the change is not text; `baseline` and `current` are then unused.
    pub opaque: Option<Opaque>,
}

impl FileReview {
    fn old_text(&self) -> &str {
        self.baseline.as_deref().unwrap_or("")
    }
    fn new_text(&self) -> &str {
        self.current.as_deref().unwrap_or("")
    }

    pub fn hunks(&self) -> Vec<Hunk> {
        if self.opaque.is_some() {
            return Vec::new();
        }
        hunks(self.old_text(), self.new_text())
    }

    /// Nothing left to decide.
    pub fn is_settled(&self) -> bool {
        match &self.opaque {
            Some(o) => o.before == o.after,
            None => self.baseline == self.current,
        }
    }

    pub fn created(&self) -> bool {
        match &self.opaque {
            Some(o) => o.before.is_none() && o.after.is_some(),
            None => self.baseline.is_none() && self.current.is_some(),
        }
    }

    pub fn deleted(&self) -> bool {
        match &self.opaque {
            Some(o) => o.before.is_some() && o.after.is_none(),
            None => self.baseline.is_some() && self.current.is_none(),
        }
    }

    /// The change is not text (no hunks; kept or undone whole).
    pub fn is_opaque(&self) -> bool {
        self.opaque.is_some()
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
        if self.opaque.is_some() || self.deleted() || self.hunks().len() == 1 {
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
        self.opaque = None;
        self.baseline = self.current.clone();
    }

    /// Undo every hunk: back to the baseline, deleting a file the agent created and
    /// restoring one it deleted.
    pub fn undo_all(&mut self) -> Option<ReviewAction> {
        if self.is_settled() {
            return None;
        }
        if let Some(o) = self.opaque.take() {
            self.current = self.baseline.clone();
            return Some(match o.before {
                Some(bytes) => ReviewAction::RestoreBytes {
                    path: self.path.clone(),
                    bytes,
                },
                None => ReviewAction::Delete {
                    path: self.path.clone(),
                },
            });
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
#[derive(Clone, Debug, Default, Eq)]
pub struct ReviewSet {
    pub files: Vec<FileReview>,
    generation: u64,
}

impl PartialEq for ReviewSet {
    fn eq(&self, other: &Self) -> bool {
        self.files == other.files
    }
}

impl ReviewSet {
    /// Monotonic counter bumped whenever the review set changes (for cheap cache signatures).
    pub fn generation(&self) -> u64 {
        self.generation
    }

    fn bump(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn file(&self, path: &std::path::Path) -> Option<&FileReview> {
        self.files.iter().find(|f| f.path == path)
    }

    pub fn file_mut(&mut self, path: &std::path::Path) -> Option<&mut FileReview> {
        self.files.iter_mut().find(|f| f.path == path)
    }

    /// Put `entry` back into the review set (e.g. when applying an undo fails).
    pub fn restore_entry(&mut self, entry: FileReview) {
        match self.files.iter_mut().find(|f| f.path == entry.path) {
            Some(f) => *f = entry,
            None => self.files.push(entry),
        }
        self.bump();
    }

    /// Record that the agent changed `path` from `before` to `after`. The baseline is the text
    /// before the agent's first change the user has not yet decided on.
    pub fn record(&mut self, path: PathBuf, before: Option<String>, after: Option<String>) {
        match self.file_mut(&path) {
            Some(f) => match &mut f.opaque {
                Some(o) => o.after = after.map(String::into_bytes),
                None => f.current = after,
            },
            None => self.files.push(FileReview {
                path,
                baseline: before,
                current: after,
                opaque: None,
            }),
        }
        self.files.retain(|f| !f.is_settled());
        self.bump();
    }

    /// [`record`](Self::record) for exact file contents: a side that is not UTF-8 makes the
    /// change opaque, keeping the bytes the file had before the agent's first change.
    pub fn record_bytes(&mut self, path: PathBuf, before: Option<Vec<u8>>, after: Option<Vec<u8>>) {
        let text = |b: &Option<Vec<u8>>| match b {
            Some(b) => std::str::from_utf8(b).ok().map(|s| Some(s.to_string())),
            None => Some(None),
        };
        let existing = self.file(&path).map(|f| f.opaque.is_some());
        if existing != Some(true)
            && let (Some(old), Some(new)) = (text(&before), text(&after))
        {
            return self.record(path, old, new);
        }
        match self.file_mut(&path) {
            Some(f) => {
                let before = match f.opaque.take() {
                    Some(o) => o.before,
                    None => f.baseline.take().map(String::into_bytes),
                };
                f.baseline = None;
                f.current = None;
                f.opaque = Some(Opaque { before, after });
            }
            None => self.files.push(FileReview {
                path,
                opaque: Some(Opaque { before, after }),
                ..FileReview::default()
            }),
        }
        self.files.retain(|f| !f.is_settled());
        self.bump();
    }

    /// The file's text changed outside the agent (the user typed, or the file was reloaded).
    /// An opaque change has no text to follow and is left as it is.
    pub fn sync_current(&mut self, path: &std::path::Path, text: Option<String>) {
        let mut changed = false;
        if let Some(f) = self.file_mut(path)
            && f.opaque.is_none()
            && f.current != text
        {
            f.current = text;
            changed = true;
        }
        let before_len = self.files.len();
        self.files.retain(|f| !f.is_settled());
        if changed || self.files.len() != before_len {
            self.bump();
        }
    }

    /// `from` (a file, or a folder with files under it) was moved to `to` by the user: the
    /// entries follow it, so a decision applies to the file where it now is.
    pub fn path_moved(&mut self, from: &std::path::Path, to: &std::path::Path) {
        let mut moved = false;
        for f in &mut self.files {
            if let Ok(rest) = f.path.strip_prefix(from) {
                f.path = if rest.as_os_str().is_empty() {
                    to.to_path_buf()
                } else {
                    to.join(rest)
                };
                moved = true;
            }
        }
        if moved {
            self.bump();
        }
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
        if kept {
            self.bump();
        }
        kept
    }

    pub fn undo_hunk(&mut self, path: &std::path::Path, index: usize) -> Option<ReviewAction> {
        let action = self.file_mut(path).and_then(|f| f.undo(index));
        self.files.retain(|f| !f.is_settled());
        if action.is_some() {
            self.bump();
        }
        action
    }

    pub fn keep_file(&mut self, path: &std::path::Path) {
        let before_len = self.files.len();
        self.files.retain(|f| f.path != path);
        if self.files.len() != before_len {
            self.bump();
        }
    }

    pub fn undo_file(&mut self, path: &std::path::Path) -> Option<ReviewAction> {
        let action = self.file_mut(path).and_then(FileReview::undo_all);
        self.files.retain(|f| !f.is_settled());
        if action.is_some() {
            self.bump();
        }
        action
    }

    /// `chatEditing.acceptAllFiles`.
    pub fn keep_all(&mut self) {
        if !self.files.is_empty() {
            self.files.clear();
            self.bump();
        }
    }

    /// `chatEditing.discardAllFiles`.
    pub fn undo_all(&mut self) -> Vec<ReviewAction> {
        let actions = self
            .files
            .iter_mut()
            .filter_map(FileReview::undo_all)
            .collect();
        if !self.files.is_empty() {
            self.files.clear();
            self.bump();
        }
        actions
    }
}
