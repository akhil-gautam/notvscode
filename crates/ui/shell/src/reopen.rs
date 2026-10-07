//! Reopen Closed Editor (`workbench.action.reopenClosedEditor`, Cmd+Shift+T): every closed
//! editor with a file is remembered (up to 20, one batch per command that closed several),
//! and the newest batch comes back in the active group, each tab at its old index and
//! pinned, the file where its cursor and scroll were left.
use crate::{documents::DocId, workbench::Workbench};
use gpui::{Context, Window};
use nv_workspace::{GroupId, OpenMode, recently_closed::Closed};
use std::path::Path;

impl Workbench {
    /// An editor of `id` is about to close in group `gid` for good (not a move to another
    /// group, not a preview replaced): remember it, and what its view showed.
    pub(crate) fn record_closed(&mut self, gid: GroupId, id: DocId, cx: &mut Context<Self>) {
        let Some(doc) = self.doc(id) else { return };
        let Some(path) = doc.path.clone() else { return };
        if doc.loading || doc.diff.is_some() || doc.pane.is_some() {
            return;
        }
        let Some(group) = self.groups.groups().iter().find(|g| g.id == gid) else {
            return;
        };
        let Some(index) = group.index_of(id) else {
            return;
        };
        let sticky = group.is_sticky(index);
        let state = doc
            .view_in(gid)
            .map(|view| crate::session::view_state(view, cx));
        if !self.recently_closed.batch_open() {
            // The batch ends with this turn of the event loop, VS Code's microtask.
            let this = cx.weak_entity();
            cx.defer(move |cx| {
                this.update(cx, |wb, _| wb.recently_closed.end_batch()).ok();
            });
        }
        self.recently_closed.record(path.clone(), index, sticky);
        if let Some(state) = state {
            self.view_memento.save(path, gid, state);
        }
    }

    /// `workbench.action.reopenClosedEditor`: the newest batch of closed editors opens again
    /// in the active group; when none of it could (the files are gone, or already shown
    /// there) the batch before is tried.
    pub fn reopen_closed_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        loop {
            let batch = self.recently_closed.take_last_batch();
            if batch.is_empty() {
                break;
            }
            let mut opened = false;
            for entry in &batch {
                opened |= self.reopen_entry(entry, window, cx);
            }
            if opened {
                break;
            }
        }
        cx.notify();
    }

    /// `doReopenLastClosedEditor`: whether the editor opened.
    fn reopen_entry(
        &mut self,
        entry: &Closed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if std::fs::metadata(&entry.path).is_err() {
            return false;
        }
        let group = self.groups.active_index();
        let gid = self.groups.active_group().id;
        // The index only counts while it is on the same side of the pinned tabs.
        let index = (self.groups.active_group().is_sticky(entry.index) == entry.sticky)
            .then_some(entry.index);
        match self.doc_for_any_path(&entry.path) {
            Some(id) => {
                if self.groups.active_group().contains(id) {
                    return false;
                }
                self.groups
                    .open_at(id, OpenMode::Pinned, Some(group), index, entry.sticky);
                self.focus_active_editor(window, cx);
                if let Some(state) = self.view_memento.get(&entry.path, gid).cloned()
                    && let Some(view) = self.doc(id).and_then(|d| d.view_in(gid)).cloned()
                {
                    crate::session::apply_view_state(&view, &state, cx);
                }
            }
            None => {
                let path = crate::documents::absolute_clean(entry.path.clone());
                self.start_open_at(
                    path,
                    OpenMode::Pinned,
                    false,
                    (index, entry.sticky),
                    window,
                    cx,
                );
                self.focus_active_editor(window, cx);
            }
        }
        true
    }

    /// `path` was deleted: nothing under it can be reopened or put back where it was.
    pub(crate) fn closed_path_gone(&mut self, path: &Path) {
        self.recently_closed.forget_path(path);
        self.view_memento.forget_path(path);
    }

    /// `from` was renamed to `to`: the closed files under it cannot be reopened by their old
    /// names, but what their views showed follows them.
    pub(crate) fn closed_path_renamed(&mut self, from: &Path, to: &Path) {
        self.recently_closed.forget_path(from);
        self.view_memento.rename(from, to);
    }
}

pub(crate) fn register_reopen_commands(reg: &mut nv_command::Registry<crate::globals::AppHandler>) {
    crate::commands::register_on_workbench(
        reg,
        "workbench.action.reopenClosedEditor",
        "Reopen Closed Editor",
        Some("View"),
        |wb, window, cx| wb.reopen_closed_editor(window, cx),
    );
}
