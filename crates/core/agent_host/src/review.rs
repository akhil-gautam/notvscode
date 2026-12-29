//! The user's decisions on the working set: keeping a change settles it; undoing one puts the
//! file back, in its open editor (one undo step, saved) or on disk.
use crate::{AgentSession, HostDelegate};
use nv_review::ReviewAction;
use nv_text::TextEdit;
use std::{
    ops::Range,
    path::{Path, PathBuf},
};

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
    // A clean editor of a file gone from disk holds a copy of what is gone, not the file's
    // current text (dirty editors were skipped by the caller).
    if !path.exists() {
        return None;
    }
    docs.open_text(path)
        .or_else(|| std::fs::read_to_string(path).ok())
}

/// Where the byte range `r` of the agent's text lies in the user's text `live`, which differs
/// from it by `user` (the user's edits, as ranges into the agent's text). An edit of the
/// user's that cuts into the range is part of it: undoing the hunk takes it back too.
fn through_user_edits(r: &Range<usize>, user: &[TextEdit]) -> Range<usize> {
    let grown = |e: &TextEdit| e.new_text.len() as isize - (e.range.end - e.range.start) as isize;
    let at = |p: isize| p.max(0) as usize;
    let mut shift = 0isize;
    let mut start = None;
    for u in user {
        if u.range.end <= r.start {
            shift += grown(u);
        } else {
            if u.range.start < r.start {
                start = Some(at(u.range.start as isize + shift));
            }
            break;
        }
    }
    let start = start.unwrap_or_else(|| at(r.start as isize + shift));
    let mut shift = 0isize;
    let mut end = None;
    for u in user {
        if u.range.start >= r.end {
            break;
        }
        if u.range.end <= r.end {
            shift += grown(u);
        } else {
            end = Some(at(u.range.start as isize + shift) + u.new_text.len());
            break;
        }
    }
    let end = end.unwrap_or_else(|| at(r.end as isize + shift));
    start..end.max(start)
}

/// The edits of an undo, which are ranges into the agent's text, as ranges into the text of
/// an editor that holds the user's typing besides (VS Code reverts the hunks of the live
/// diff, and the user's own edits outside them stay).
fn into_live_text(
    edits: Vec<TextEdit>,
    agent: &str,
    live: &str,
    path: &Path,
) -> Result<Vec<TextEdit>, String> {
    let user = nv_review::edits_between(agent, live);
    let mut placed: Vec<TextEdit> = edits
        .into_iter()
        .map(|e| TextEdit {
            range: through_user_edits(&e.range, &user),
            new_text: e.new_text,
        })
        .collect();
    placed.sort_by_key(|e| (e.range.start, e.range.end));
    if placed.windows(2).any(|w| w[1].range.start < w[0].range.end) {
        return Err(format!(
            "{}: it was edited since, between the agent's changes; undo them one at a time",
            path.display()
        ));
    }
    Ok(placed)
}

/// Carry out `action`. Returns the path when the file changed on disk (not through an editor).
fn apply(action: ReviewAction, docs: &mut dyn HostDelegate) -> Result<Option<PathBuf>, String> {
    let fail = |path: &Path, e: String| format!("{}: {e}", path.display());
    match action {
        ReviewAction::Edit { path, edits } => {
            if docs.open_text(&path).is_some() {
                docs.edit_open_for_review(&path, &edits)
                    .map_err(|e| fail(&path, e))?;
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
                self.placed_in_editor(action, &undecided, docs)
                    .and_then(|a| apply(a, docs))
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

    /// `action` for an editor with unsaved changes, which hold the user's typing besides the
    /// agent's text: the undo is placed in that text, and the document takes it without being
    /// saved (VS Code saves after a reject only when `allEditsAreFromUs`).
    fn placed_in_editor(
        &self,
        action: ReviewAction,
        undecided: &[nv_review::FileReview],
        docs: &mut dyn HostDelegate,
    ) -> Result<ReviewAction, String> {
        let ReviewAction::Edit { path, edits } = action else {
            return Ok(action);
        };
        let agent = undecided
            .iter()
            .find(|f| f.path == path)
            .and_then(|f| f.current.as_deref());
        let live = docs
            .is_dirty(&path)
            .then(|| docs.open_text(&path))
            .flatten();
        let (Some(agent), Some(live)) = (agent, live) else {
            return Ok(ReviewAction::Edit { path, edits });
        };
        let edits = into_live_text(edits, agent, &live, &path)?;
        Ok(ReviewAction::Edit { path, edits })
    }

    /// The user moved `from` (a file or a folder) to `to`: its entries in the working set
    /// follow it.
    pub fn path_moved(&mut self, from: &Path, to: &Path) {
        // The entries are keyed by canonical paths ([`crate::session::canonical`]); the Explorer's are
        // as the user sees them (a workspace opened through a symlink, `/tmp`).
        self.review_mut().path_moved(
            &crate::session::canonical(from),
            &crate::session::canonical(to),
        );
    }

    /// An undo that could not be written leaves `path`'s entry as it was before it.
    fn keep_undecided(&mut self, path: &Path, undecided: &[nv_review::FileReview]) {
        let Some(entry) = undecided.iter().find(|f| f.path == path) else {
            return;
        };
        self.review_mut().restore_entry(entry.clone());
    }
}
