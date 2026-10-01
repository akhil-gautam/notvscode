//! The user's decisions on the working set: keeping a change settles it; undoing one puts the
//! file back, in its open editor (one undo step, saved) or on disk.
use crate::{AgentSession, HostDelegate};
use nv_review::ReviewAction;
use nv_text::TextEdit;
use std::path::{Path, PathBuf};

/// One Keep or Undo in the working set (VS Code's `chatEditing.*` actions).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReviewDecision {
    KeepHunk(PathBuf, usize),
    UndoHunk(PathBuf, usize),
    KeepFile(PathBuf),
    UndoFile(PathBuf),
    /// `chatEditing.acceptAllFiles`.
    KeepAll,
    /// `chatEditing.discardAllFiles`.
    UndoAll,
}

/// `text` with `edits` (non-overlapping byte ranges into it) applied.
pub fn apply_text_edits(text: &str, edits: &[TextEdit]) -> Result<String, String> {
    let mut sorted: Vec<&TextEdit> = edits.iter().collect();
    sorted.sort_by_key(|e| (e.range.start, e.range.end));
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for e in sorted {
        let r = &e.range;
        if r.start < at || r.end > text.len() || r.start > r.end {
            return Err("the change no longer matches the file".to_string());
        }
        let (Some(keep), true) = (text.get(at..r.start), text.is_char_boundary(r.end)) else {
            return Err("the change no longer matches the file".to_string());
        };
        out.push_str(keep);
        out.push_str(&e.new_text);
        at = r.end;
    }
    out.push_str(&text[at..]);
    Ok(out)
}

/// The text the user sees for `path`: its open editor (clean, so the file's), else the disk
/// (`None`: no file).
fn visible_text(path: &Path, docs: &mut dyn HostDelegate) -> Option<String> {
    docs.open_text(path)
        .or_else(|| std::fs::read_to_string(path).ok())
}

/// Carry out `action`. Returns the path when the file changed on disk (not through an editor).
fn apply(action: ReviewAction, docs: &mut dyn HostDelegate) -> Result<Option<PathBuf>, String> {
    let fail = |path: &Path, e: String| format!("{}: {e}", path.display());
    // The document holds the user's unsaved typing along with the agent's text, and the
    // hunks are ranges into the agent's: VS Code undoes in the model and saves only when
    // `allEditsAreFromUs`; here nothing is written or edited until the user has saved or
    // reverted, so their typing is never undone with the agent's change.
    if docs.is_dirty(action.path()) {
        return Err(fail(
            action.path(),
            "it has unsaved changes; save or revert it first".to_string(),
        ));
    }
    match action {
        ReviewAction::Edit { path, edits } => {
            if docs.open_text(&path).is_some() {
                docs.edit_open(&path, &edits).map_err(|e| fail(&path, e))?;
                return Ok(None);
            }
            let text = std::fs::read_to_string(&path).map_err(|e| fail(&path, e.to_string()))?;
            let text = apply_text_edits(&text, &edits).map_err(|e| fail(&path, e))?;
            nv_fs::write_atomic(&path, text.as_bytes()).map_err(|e| fail(&path, e.to_string()))?;
            Ok(Some(path))
        }
        ReviewAction::Delete { path } => match std::fs::remove_file(&path) {
            Ok(()) => Ok(Some(path)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Some(path)),
            Err(e) => Err(fail(&path, e.to_string())),
        },
        ReviewAction::Restore { path, text } => restore(path, text.as_bytes()),
        ReviewAction::RestoreBytes { path, bytes } => restore(path, &bytes),
    }
}

/// Put back a file the agent deleted or changed into something that is not text.
fn restore(path: PathBuf, bytes: &[u8]) -> Result<Option<PathBuf>, String> {
    let fail = |e: String| format!("{}: {e}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| fail(e.to_string()))?;
    }
    nv_fs::write_atomic(&path, bytes).map_err(|e| fail(e.to_string()))?;
    Ok(Some(path))
}

impl AgentSession {
    /// Carry out a Keep or Undo. The files involved are first re-read (editor or disk), so the
    /// decision applies to what the user sees. Returns the files changed on disk, for open
    /// editors to reload; an error names the file that could not be put back, and that file
    /// stays in the working set as it was.
    pub fn review_decision(
        &mut self,
        decision: ReviewDecision,
        docs: &mut dyn HostDelegate,
    ) -> Result<Vec<PathBuf>, String> {
        let paths: Vec<PathBuf> = match &decision {
            ReviewDecision::KeepHunk(p, _)
            | ReviewDecision::UndoHunk(p, _)
            | ReviewDecision::KeepFile(p)
            | ReviewDecision::UndoFile(p) => vec![p.clone()],
            ReviewDecision::KeepAll | ReviewDecision::UndoAll => {
                self.review().files.iter().map(|f| f.path.clone()).collect()
            }
        };
        let mut gone = Vec::new();
        for path in &paths {
            // The record is the agent's text; an editor with unsaved changes is the user's
            // text on top of it, and is never read as the agent's.
            if docs.is_dirty(path) {
                continue;
            }
            let text = visible_text(path, docs);
            // Gone from where the agent left it, though the agent did not delete it: the
            // user moved or deleted it since. Not taken for the agent's deletion (Undo
            // would put the old name back next to the moved file).
            let left_a_file = self.review().file(path).is_some_and(|f| match &f.opaque {
                Some(o) => o.after.is_some(),
                None => f.current.is_some(),
            });
            if left_a_file && text.is_none() && !path.exists() {
                gone.push(path.clone());
                continue;
            }
            self.review_mut().sync_current(path, text);
        }
        let review = self.review_mut();
        let undecided = review.files.clone();
        let actions: Vec<ReviewAction> = match decision {
            ReviewDecision::KeepHunk(p, i) => {
                review.keep_hunk(&p, i);
                Vec::new()
            }
            ReviewDecision::KeepFile(p) => {
                review.keep_file(&p);
                Vec::new()
            }
            ReviewDecision::KeepAll => {
                review.keep_all();
                Vec::new()
            }
            ReviewDecision::UndoHunk(p, i) => review.undo_hunk(&p, i).into_iter().collect(),
            ReviewDecision::UndoFile(p) => review.undo_file(&p).into_iter().collect(),
            ReviewDecision::UndoAll => review.undo_all(),
        };
        let mut changed = Vec::new();
        let mut errors = Vec::new();
        for action in actions {
            let path = action.path().to_path_buf();
            let applied = if gone.contains(&path) {
                Err(format!(
                    "{}: the file was moved or deleted since the agent changed it",
                    path.display()
                ))
            } else {
                apply(action, docs)
            };
            match applied {
                Ok(Some(path)) => changed.push(path),
                Ok(None) => {}
                Err(e) => {
                    errors.push(e);
                    self.keep_undecided(&path, &undecided);
                }
            }
        }
        if errors.is_empty() {
            Ok(changed)
        } else {
            Err(errors.join("\n"))
        }
    }

    /// An undo that could not be written leaves `path`'s entry as it was before it.
    fn keep_undecided(&mut self, path: &Path, undecided: &[nv_review::FileReview]) {
        let Some(entry) = undecided.iter().find(|f| f.path == path) else {
            return;
        };
        let files = &mut self.review_mut().files;
        match files.iter_mut().find(|f| f.path == path) {
            Some(f) => *f = entry.clone(),
            None => files.push(entry.clone()),
        }
    }
}
