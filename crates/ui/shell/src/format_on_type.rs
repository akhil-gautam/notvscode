//! `editor.formatOnType` and `editor.formatOnPaste` through the document's server.
//!
//! Typing a character that is one of the server's trigger characters (the first provider's
//! only) asks for `textDocument/onTypeFormatting` at the cursor, when there is one cursor and
//! nothing is selected. The reply is dropped when an edit since touched the cursor's line or
//! anything above it (VS Code cancels the request then; edits below do not matter); otherwise
//! its edits apply as one undo step, made minimal so the cursor keeps its place.
//!
//! A paste of one text at one cursor asks for `textDocument/rangeFormatting` of the pasted
//! range, when the server formats ranges; a reply for text that has changed since is dropped.
use crate::{
    documents::{DocId, update_workbench},
    format::FormatOrigin,
    workbench::Workbench,
};
use gpui::{Context, Window};
use nv_lsp::{
    lsp::{self, request::OnTypeFormatting},
    on_type::{self, Triggers},
};
use nv_text::{Assoc, ChangeSet};
use std::ops::Range;

#[derive(Default)]
pub(crate) struct FormatOnTypeState {
    /// Numbers the requests: only the latest may apply.
    epoch: u64,
    pending: Option<Pending>,
}

struct Pending {
    doc: DocId,
    epoch: u64,
    /// The end of the cursor's line, followed through the edits made since.
    line_end: usize,
}

impl Workbench {
    fn format_on_type_enabled(&self, id: DocId, cx: &Context<Self>) -> bool {
        self.doc(id).is_some_and(|d| {
            let language = d.primary_view().read(cx).editor().language().id;
            self.settings.for_language(language).editor.format_on_type
        })
    }

    /// The trigger characters of document `id`'s server, static or registered.
    fn on_type_triggers(&self, id: DocId) -> Option<Triggers> {
        let server = self.server_for(id)?;
        if let Some(cap) = &server.capabilities.document_on_type_formatting_provider {
            return Some(Triggers::from_capability(cap));
        }
        let (uri, language) = self.lsp_identity(id)?;
        server.server.with_registrations(|r| {
            r.options("textDocument/onTypeFormatting", &uri, &language)
                .and_then(Triggers::from_options)
        })
    }

    /// Text was typed into document `id` (the edit is in): a trigger character asks for
    /// formatting.
    pub(crate) fn format_on_type_typed(&mut self, id: DocId, cx: &mut Context<Self>) {
        if !self.format_on_type_enabled(id, cx) {
            return;
        }
        let Some(doc) = self.doc(id).filter(|d| !d.loading) else {
            return;
        };
        let view = doc.cursor_view().clone();
        let (position, ch, line_end, tab_size, insert_spaces) = {
            let e = view.read(cx).editor();
            let sel = e.selections();
            // No several cursors, no selection.
            if sel.len() != 1 || !sel.primary().is_empty() {
                return;
            }
            let head = sel.primary().head;
            let rope = e.rope();
            let Some(ch) = rope.slice(0..head).chars().next_back() else {
                return;
            };
            let row = rope.byte_to_line(head);
            (
                nv_lsp::to_position(&rope, head),
                ch,
                rope.line_range(row).end,
                e.options.tab_size,
                e.options.insert_spaces,
            )
        };
        if !self.on_type_triggers(id).is_some_and(|t| t.is_trigger(ch)) {
            return;
        }
        let Some(path) = self.doc(id).and_then(|d| d.path.clone()) else {
            return;
        };
        // The server must know the typed character before it is asked about it.
        self.lsp_changed(id, cx);
        let Some(server) = self.server_for(id) else {
            return;
        };
        let request = server.server.request::<OnTypeFormatting>(on_type::params(
            nv_lsp::path_to_uri(&path),
            position,
            ch,
            tab_size,
            insert_spaces,
        ));
        self.format_on_type.epoch += 1;
        let epoch = self.format_on_type.epoch;
        self.format_on_type.pending = Some(Pending {
            doc: id,
            epoch,
            line_end,
        });
        let window = self.window;
        cx.spawn(async move |this: gpui::WeakEntity<Workbench>, cx| {
            let reply = request.await.map(Option::unwrap_or_default);
            crate::documents::update_workbench_app(&this, window, cx, move |wb, cx| {
                let current = wb
                    .format_on_type
                    .pending
                    .as_ref()
                    .is_some_and(|p| p.epoch == epoch);
                if !current {
                    return;
                }
                wb.format_on_type.pending = None;
                let origin = FormatOrigin {
                    doc: id,
                    view: None,
                    version: None,
                    head: None,
                };
                wb.apply_format(origin, reply, false, cx);
            })
            .await;
        })
        .detach();
    }

    /// Document `id` was edited by `changes`: an edit at or above the line a request was
    /// made for cancels it; one below leaves it be.
    pub(crate) fn format_on_type_edited(&mut self, id: DocId, changes: &[ChangeSet]) {
        let Some(p) = self.format_on_type.pending.as_mut().filter(|p| p.doc == id) else {
            return;
        };
        for cs in changes {
            let end = cs.map(p.line_end, Assoc::After);
            if cs.changed_ranges().iter().any(|r| r.start <= end) {
                self.format_on_type.pending = None;
                return;
            }
            p.line_end = end;
        }
    }

    /// One text was pasted at one cursor of document `id`, into `range`.
    pub(crate) fn format_on_paste(
        &mut self,
        id: DocId,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let enabled = self.doc(id).is_some_and(|d| {
            let language = d.primary_view().read(cx).editor().language().id;
            self.settings.for_language(language).editor.format_on_paste
        });
        if !enabled {
            return;
        }
        let Some(doc) = self.doc(id) else { return };
        let lsp_range = {
            let rope = doc.cursor_view().read(cx).editor().rope();
            lsp::Range::new(
                nv_lsp::to_position(&rope, range.start),
                nv_lsp::to_position(&rope, range.end.min(rope.len_bytes())),
            )
        };
        // The server hears of the paste first.
        self.lsp_changed(id, cx);
        let Some((version, request)) = self.format_request(id, Some(vec![lsp_range]), cx) else {
            return;
        };
        let origin = FormatOrigin {
            doc: id,
            view: None,
            version: Some(version),
            head: None,
        };
        cx.spawn_in(window, async move |this, cx| {
            let reply = request.await;
            update_workbench(&this, cx, move |wb, _, cx| {
                wb.apply_format(origin, reply, false, cx);
            })
            .await;
        })
        .detach();
    }
}
