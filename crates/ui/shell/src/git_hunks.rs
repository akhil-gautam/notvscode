//! `git.stageSelectedRanges`, `git.revertSelectedRanges` and `git.unstageSelectedRanges` (git
//! ext 1.141.0 `stageSelectedChanges` 634024, `revertSelectedRanges` 636601,
//! `unstageSelectedRanges` 637982): the lines a selection touches go to the index, back to the
//! index's text, or from the index to HEAD. The arithmetic is [`nv_scm::hunk_stage`]'s; this
//! reads the selections and the texts, and runs the diff and the git calls off the UI thread.
//!
//! Stage and revert work from one snapshot of the index text and the quick diff's changes
//! against it, and do nothing while there is none (untracked, conflicted, a diff pending).
//! Unstage works from the diff tab's real index text, with the pane's selections mapped to its
//! lines.
//!
//! Deviation: the previous visible range is not revealed after a revert.
use crate::{diff_editor::Side, documents::DocId, workbench::Workbench};
use gpui::{Context, Window};
use nv_scm::{
    GroupKind,
    diff::{self, DiffOptions},
    hunk_stage::{self, Sel},
};
use nv_text::TextEdit;
use std::path::PathBuf;

pub const NO_CHANGES: &str = "The selection range does not contain any changes.";

/// The selections as `(line, byte column)` pairs, anchor first.
fn sels(view: &nv_editor_view::EditorView) -> Vec<Sel> {
    let editor = view.editor();
    let rope = editor.rope();
    let pos = |at: usize| {
        let row = rope.byte_to_line(at);
        (row as u32, (at - rope.line_range(row).start) as u32)
    };
    editor
        .selections()
        .ranges()
        .iter()
        .map(|r| (pos(r.anchor), pos(r.head)))
        .collect()
}

fn changes_of(original: &str, modified: &str) -> Vec<hunk_stage::LineChange> {
    hunk_stage::from_diff(&diff::diff(original, modified, DiffOptions::default()))
}

/// What the active editor is: a file with its text, or the modified pane of a staged diff.
struct Subject {
    /// The open document the changes are for; none for a working-tree diff tab whose file is
    /// not open (revert then writes the file).
    doc: Option<DocId>,
    path: PathBuf,
    text: String,
    /// The encoding the text is staged in: the document's, so the index blob holds the bytes
    /// a save would write (`utf8` for a file that is not open: its text is its exact bytes).
    encoding: &'static str,
    version: u64,
    sels: Vec<Sel>,
    /// The index text and the quick diff's changes against it, from one diff of this very
    /// text (`GE 634024`, `636601`: the commands do nothing while there is none).
    index: std::sync::Arc<str>,
    all: Vec<hunk_stage::LineChange>,
    view: Option<gpui::Entity<nv_editor_view::EditorView>>,
}

impl Workbench {
    fn hunk_subject(&self, cx: &Context<Self>) -> Option<Subject> {
        let doc = self.active_document()?;
        if let Some(d) = doc.diff.as_ref() {
            return self.diff_subject(d, cx);
        }
        if doc.pane.is_some() || doc.virtual_name.is_some() {
            return None;
        }
        let path = doc.path.clone()?;
        let view = doc.cursor_view().clone();
        let v = view.read(cx);
        let (index, changes) = self
            .quick_diffs
            .index_snapshot(doc.id, v.editor().version())?;
        Some(Subject {
            index,
            all: hunk_stage::from_diff(&changes),
            doc: Some(doc.id),
            path,
            text: v.editor().text(),
            encoding: doc.meta.encoding,
            version: v.editor().version(),
            sels: sels(v),
            view: Some(view),
        })
    }

    /// The modified side of an Index to working tree diff tab: a `file:` editor with diff
    /// information in the bundle, so both commands work there. The selections are the pane's
    /// rows mapped to the file's lines. When the file is open its document and quick diff are
    /// used; else the diff's own texts.
    fn diff_subject(&self, d: &crate::diff_editor::DiffDoc, cx: &Context<Self>) -> Option<Subject> {
        if d.change.modified != Side::WorkingTree || d.change.original != Some(Side::Index) {
            return None;
        }
        let path = d.change.file.clone();
        let de = d.editor.read(cx);
        let pane = if de.inline {
            &de.laid.inline
        } else {
            &de.laid.modified
        };
        let sels = index_sels(pane, &sels(de.modified.read(cx)));
        if let Some(open) = self.open_doc(&path).and_then(|id| self.doc(id)) {
            let view = open.cursor_view().clone();
            let v = view.read(cx);
            let (index, changes) = self
                .quick_diffs
                .index_snapshot(open.id, v.editor().version())?;
            return Some(Subject {
                index,
                all: hunk_stage::from_diff(&changes),
                doc: Some(open.id),
                path,
                text: v.editor().text(),
                encoding: open.meta.encoding,
                version: v.editor().version(),
                sels,
                view: Some(view),
            });
        }
        // Both sides as their bytes read (valid UTF-8, no failed read): the texts are written
        // back to the index or the file, so a replaced byte would be a corrupted one.
        if !de.laid.base_exact {
            return None;
        }
        let index: std::sync::Arc<str> = de.laid.base.as_ref()?.as_str().into();
        let text = de.laid.modified_source.as_ref()?.to_string();
        Some(Subject {
            all: changes_of(&index, &text),
            index,
            doc: None,
            path,
            text,
            encoding: "utf8",
            version: 0,
            sels,
            view: None,
        })
    }

    /// `git.stageSelectedRanges`.
    pub(crate) fn git_stage_selected_ranges(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.git_operation_in_progress() {
            return;
        }
        let Some(s) = self.hunk_subject(cx) else {
            return;
        };
        let path = s.path.clone();
        self.run_git_write(
            move |repo| {
                let (index, all) = (&s.index, &s.all);
                let picked = hunk_stage::selected_changes(&s.text, all, &s.sels);
                if picked.is_empty() {
                    return Ok(false);
                }
                let content = hunk_stage::apply_line_changes(index, &s.text, &picked);
                let bytes = nv_fs::encode_for_save(&content, s.encoding)?;
                repo.stage_content(&path, &bytes)?;
                Ok(true)
            },
            |wb, result, window, cx| match result {
                Ok(true) => {}
                Ok(false) => {
                    wb.notify_info(NO_CHANGES, cx);
                }
                Err(err) => wb.present_git_error(err, window, cx),
            },
            window,
            cx,
        );
    }

    /// `git.revertSelectedRanges`: the touched changes go back to the index's lines, the
    /// rest stay, and the file is saved.
    pub(crate) fn git_revert_selected_ranges(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.git_operation_in_progress() {
            return;
        }
        let Some(s) = self.hunk_subject(cx) else {
            return;
        };
        let Subject {
            doc,
            text,
            version,
            sels,
            view,
            index,
            all,
            path,
            ..
        } = s;
        let task = cx.background_executor().spawn({
            let text = text.clone();
            async move {
                let keep = hunk_stage::unselected_changes(&text, &all, &sels)?;
                Some(hunk_stage::apply_line_changes(&index, &text, &keep))
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let new = task.await;
            let ran = crate::documents::update_workbench(&this, cx, move |wb, window, cx| {
                let Some(new) = new else {
                    wb.notify_info(NO_CHANGES, cx);
                    return;
                };
                let (Some(view), Some(doc)) = (view, doc) else {
                    // A diff tab of a file that is not open: the model is the file loaded as a
                    // document (GE 637303 edits the text model and saves it).
                    wb.revert_closed_file(path, text, new, window, cx);
                    return;
                };
                // The text moved on while the diff ran: the edits no longer fit.
                if view.read(cx).editor().version() != version {
                    return;
                }
                let edits: Vec<TextEdit> = diff::line_edits(&text, &new)
                    .into_iter()
                    .map(|(old, now)| TextEdit {
                        range: old,
                        new_text: new[now].to_string(),
                    })
                    .collect();
                view.update(cx, |v, cx| {
                    v.update_editor(cx, |e| {
                        e.push_undo_stop();
                        if let Err(err) = e.apply_edits(&edits) {
                            tracing::warn!(%err, "revert edits not applied");
                        }
                        e.push_undo_stop();
                    })
                });
                wb.save_document(doc, false, window, cx).detach();
            })
            .await;
            if ran.is_none() {
                tracing::warn!("a revert was dropped: its window is gone");
            }
        })
        .detach();
    }

    /// Revert in a diff tab of a file that is not open: load it as a document (the normal
    /// load, with its encoding and line endings), put the edits in it as one undo step and
    /// save it through the save pipeline, as the bundle does with its text model. The tab
    /// stays open, as after a workspace edit. When the file is not the text the tab showed
    /// (it changed, or it did not load) nothing is changed.
    fn revert_closed_file(
        &mut self,
        path: PathBuf,
        shown: String,
        new: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.open_background(path, window, cx);
        self.pending_reverts.push((id, shown, new));
        if self.doc(id).is_some_and(|d| !d.loading) {
            self.apply_pending_reverts(id, window, cx);
        }
    }

    /// Document `id` has its text: the reverts that waited for it go in.
    pub(crate) fn apply_pending_reverts(
        &mut self,
        id: DocId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pending_reverts)
            .into_iter()
            .partition(|(d, ..)| *d == id);
        // A document that failed to load is gone: its reverts go with it.
        self.pending_reverts = rest
            .into_iter()
            .filter(|(d, ..)| self.doc(*d).is_some())
            .collect();
        let Some(view) = self.doc(id).map(|d| d.cursor_view().clone()) else {
            return;
        };
        for (_, shown, new) in mine {
            if view.read(cx).editor().text() != shown {
                continue;
            }
            let edits: Vec<TextEdit> = diff::line_edits(&shown, &new)
                .into_iter()
                .map(|(old, now)| TextEdit {
                    range: old,
                    new_text: new[now].to_string(),
                })
                .collect();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.push_undo_stop();
                    if let Err(err) = e.apply_edits(&edits) {
                        tracing::warn!(%err, "revert edits not applied");
                    }
                    e.push_undo_stop();
                })
            });
            self.save_document(id, false, window, cx).detach();
        }
    }

    /// `git.unstageSelectedRanges`: from the staged diff's modified side (the real index
    /// text), the touched lines go back to HEAD's in the index. The selections are the
    /// pane's rows, mapped to lines of the index: padding and removed rows are not in it.
    pub(crate) fn git_unstage_selected_ranges(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.git_operation_in_progress() {
            return;
        }
        let Some(doc) = self.active_document() else {
            return;
        };
        let Some(d) = doc.diff.as_ref() else {
            return;
        };
        // The bundle returns silently when the file is not in the index group (GE 637982), as in
        // a stale Index tab after Unstage All.
        if !self.scm.state().is_some_and(|s| {
            s.group(GroupKind::Index)
                .iter()
                .any(|r| r.path == d.change.file)
        }) {
            return;
        }
        if d.change.modified != Side::Index || d.change.original != Some(Side::Head) {
            return;
        }
        let path = d.change.file.clone();
        let de = d.editor.read(cx);
        let (Some(head), Some(index)) = (
            de.laid.base.clone().filter(|_| de.laid.base_exact),
            de.laid.modified_source.clone(),
        ) else {
            return;
        };
        let pane = if de.inline {
            &de.laid.inline
        } else {
            &de.laid.modified
        };
        let sels = index_sels(pane, &sels(de.modified.read(cx)));
        self.run_git_write(
            move |repo| {
                let all = changes_of(&head, &index);
                let picked = hunk_stage::selected_changes(&index, &all, &sels);
                if picked.is_empty() {
                    return Ok(false);
                }
                let inverted: Vec<_> = picked.into_iter().map(hunk_stage::invert).collect();
                let content = hunk_stage::apply_line_changes(&index, &head, &inverted);
                repo.stage_content(&path, content.as_bytes())?;
                Ok(true)
            },
            |wb, result, window, cx| match result {
                Ok(true) => {}
                Ok(false) => {
                    wb.notify_info(NO_CHANGES, cx);
                }
                Err(err) => wb.present_git_error(err, window, cx),
            },
            window,
            cx,
        );
    }
}

/// A diff pane's selections (rows of the pane) as selections of the index text: a row that
/// is padding or a removed line is not a line of it, so a selection's start moves down to the
/// next real row and its end up to the end of the previous one; a selection of none is gone.
pub(crate) fn index_sels(pane: &nv_scm::layout::DiffPane, sels: &[Sel]) -> Vec<Sel> {
    use nv_scm::layout::RowKind;
    let line = |row: u32| {
        let r = pane.rows.get(row as usize)?;
        match (r.kind, r.number) {
            (RowKind::Unchanged | RowKind::Inserted, Some(n)) => Some(n - 1),
            _ => None,
        }
    };
    let length = |row: u32| pane.text.split('\n').nth(row as usize).map_or(0, str::len) as u32;
    sels.iter()
        .filter_map(|&(a, b)| {
            let (start, end) = if a <= b { (a, b) } else { (b, a) };
            let from = match line(start.0) {
                Some(n) => (n, start.1),
                None => {
                    let row = (start.0 + 1..=end.0).find(|&r| line(r).is_some())?;
                    (line(row)?, 0)
                }
            };
            let to = match line(end.0) {
                Some(n) => (n, end.1),
                None => {
                    let row = (start.0..end.0).rev().find(|&r| line(r).is_some())?;
                    (line(row)?, length(row))
                }
            };
            Some((from, to))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use nv_scm::layout::{DiffPane, Row, RowKind};

    fn pane(rows: &[(RowKind, Option<u32>, &str)]) -> DiffPane {
        DiffPane {
            text: rows.iter().map(|r| r.2).collect::<Vec<_>>().join("\n"),
            rows: rows
                .iter()
                .map(|(kind, number, _)| Row {
                    kind: *kind,
                    number: *number,
                    modified_line: 0,
                })
                .collect(),
            ..DiffPane::default()
        }
    }

    #[test]
    fn pane_rows_map_to_index_lines_without_padding_and_removed_rows() {
        use RowKind::*;
        let p = pane(&[
            (Unchanged, Some(1), "one"),
            (Padding, None, ""),
            (Removed, Some(2), "two"),
            (Inserted, Some(2), "NEW"),
        ]);
        // On a real row: the line and column carry over.
        assert_eq!(index_sels(&p, &[((3, 1), (3, 2))]), [((1, 1), (1, 2))]);
        // From padding to the end: the start moves to the next real row.
        assert_eq!(index_sels(&p, &[((1, 0), (3, 3))]), [((1, 0), (1, 3))]);
        // From the first line into the padding: the end goes back to the end of line 1.
        assert_eq!(index_sels(&p, &[((0, 1), (2, 0))]), [((0, 1), (0, 3))]);
        // Only padding and removed rows: no selection left; reversed selections work.
        assert!(index_sels(&p, &[((1, 0), (2, 3))]).is_empty());
        assert_eq!(index_sels(&p, &[((3, 3), (0, 0))]), [((0, 0), (1, 3))]);
    }
}
