//! `git.stageSelectedRanges`, `git.revertSelectedRanges` and `git.unstageSelectedRanges` (git
//! ext 1.141.0 `stageSelectedChanges` 634024, `revertSelectedRanges` 636601,
//! `unstageSelectedRanges` 637982): the lines a selection touches go to the index, back to the
//! index's text, or from the index to HEAD. The arithmetic is [`nv_scm::hunk_stage`]'s; this
//! reads the selections and the texts, and runs the diff and the git calls off the UI thread.
//!
//! Deviations: the previous visible range is not revealed after a revert; the staged diff is
//! read from the diff tab's modified pane, so a tab showing it inline unstages from the same
//! pane.
use crate::{diff_editor::Side, documents::DocId, workbench::Workbench};
use gpui::{Context, Window};
use nv_scm::{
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
    doc: DocId,
    path: PathBuf,
    text: String,
    version: u64,
    sels: Vec<Sel>,
    /// The quick diff's changes against the index when they are for this very text: the
    /// commands reuse them instead of diffing the file again.
    cached: Option<Vec<hunk_stage::LineChange>>,
    view: gpui::Entity<nv_editor_view::EditorView>,
}

impl Workbench {
    fn hunk_subject(&self, cx: &Context<Self>) -> Option<Subject> {
        let doc = self.active_document()?;
        if doc.diff.is_some() || doc.pane.is_some() || doc.virtual_name.is_some() {
            return None;
        }
        let path = doc.path.clone()?;
        let view = doc.cursor_view().clone();
        let v = view.read(cx);
        let cached = self
            .quick_diffs
            .changes_for(doc.id, v.editor().version())
            .and_then(|c| Some(hunk_stage::from_diff(c.index.as_ref()?.changes())));
        Some(Subject {
            cached,
            doc: doc.id,
            path,
            text: v.editor().text(),
            version: v.editor().version(),
            sels: sels(v),
            view,
        })
    }

    /// `git.stageSelectedRanges`.
    pub(crate) fn git_stage_selected_ranges(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = self.hunk_subject(cx) else {
            return;
        };
        let index = self.quick_diffs.index_text(s.doc).unwrap_or_default();
        let path = s.path.clone();
        self.run_git_result(
            None,
            move |repo| {
                let all = s
                    .cached
                    .clone()
                    .unwrap_or_else(|| changes_of(&index, &s.text));
                let picked = hunk_stage::selected_changes(&s.text, &all, &s.sels);
                if picked.is_empty() {
                    return Ok(false);
                }
                let content = hunk_stage::apply_line_changes(&index, &s.text, &picked);
                repo.stage_content(&path, content.as_bytes())?;
                Ok(true)
            },
            |wb, result, _window, cx| match result {
                Ok(true) => {}
                Ok(false) => {
                    wb.notify_info(NO_CHANGES, cx);
                }
                Err(err) => wb.show_error(err.to_string()),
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
        let Some(s) = self.hunk_subject(cx) else {
            return;
        };
        let index = self.quick_diffs.index_text(s.doc).unwrap_or_default();
        let Subject {
            doc,
            text,
            version,
            sels,
            view,
            cached,
            ..
        } = s;
        let task = cx.background_executor().spawn({
            let text = text.clone();
            async move {
                let all = cached.unwrap_or_else(|| changes_of(&index, &text));
                let keep = hunk_stage::unselected_changes(&text, &all, &sels)?;
                let new = hunk_stage::apply_line_changes(&index, &text, &keep);
                let edits: Vec<TextEdit> = diff::line_edits(&text, &new)
                    .into_iter()
                    .map(|(old, now)| TextEdit {
                        range: old,
                        new_text: new[now].to_string(),
                    })
                    .collect();
                Some(edits)
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let edits = task.await;
            let _ = this.update_in(cx, |wb, window, cx| {
                let Some(edits) = edits else {
                    wb.notify_info(NO_CHANGES, cx);
                    return;
                };
                // The text moved on while the diff ran: the edits no longer fit.
                if view.read(cx).editor().version() != version {
                    return;
                }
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
            });
        })
        .detach();
    }

    /// `git.unstageSelectedRanges`: from the staged diff's modified pane (the index text), the
    /// touched lines go back to HEAD's in the index.
    pub(crate) fn git_unstage_selected_ranges(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.active_document() else {
            return;
        };
        let Some(d) = doc.diff.as_ref() else {
            return;
        };
        if d.change.modified != Side::Index || d.change.original != Some(Side::Head) {
            return;
        }
        let path = d.change.file.clone();
        let de = d.editor.read(cx);
        let Some(head) = de.laid.base.clone() else {
            return;
        };
        let view = de.modified.read(cx);
        let (index, sels) = (view.editor().text(), sels(view));
        self.run_git_result(
            None,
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
            |wb, result, _window, cx| match result {
                Ok(true) => {}
                Ok(false) => {
                    wb.notify_info(NO_CHANGES, cx);
                }
                Err(err) => wb.show_error(err.to_string()),
            },
            window,
            cx,
        );
    }
}
