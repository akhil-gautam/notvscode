//! Document links (VS Code `LinkDetector`). A document whose server has a document link
//! provider (static or registered) and `editor.links` on asks for its links once on open and
//! after a pause when it is edited (the adaptive wait of `nv_lsp::debounce`, 1.5 s the first
//! time), and again when the server or a setting changes. A reply for text that has changed
//! since is dropped. Links move with the edits made after they were asked for (one an edit
//! touches is dropped), so they work until the next reply replaces them; a lookup finds the
//! first link holding a position.
//!
//! With cmd held, the link under the pointer is the editor's link (underlined in
//! `editorLink.activeForeground`), and resting on it shows `Follow link (cmd + click)`; a
//! cmd+click opens it: `file:` targets in the editor at their line and column, web and mail
//! targets outside, `command:` targets as a command. A link the server gave no target for is
//! resolved by `documentLink/resolve` on the click.
use crate::{
    documents::{DocId, update_workbench},
    workbench::Workbench,
};
use gpui::{Context, Window};
use nv_command::Args;
use nv_lsp::{
    debounce::Adaptive,
    document_link::{self, Link, LinkAction},
    lsp::{self, TextDocumentIdentifier},
};
use nv_text::ChangeSet;
use std::{
    collections::HashMap,
    ops::Range,
    time::{Duration, Instant},
};

/// `textDocument/documentLink`, its reply left as JSON so that one malformed link does not
/// lose the others (a target that is no URI is a link all the same).
enum DocumentLinkRaw {}

impl lsp::request::Request for DocumentLinkRaw {
    type Params = lsp::DocumentLinkParams;
    type Result = serde_json::Value;
    const METHOD: &'static str = "textDocument/documentLink";
}

enum DocumentLinkResolveRaw {}

impl lsp::request::Request for DocumentLinkResolveRaw {
    type Params = serde_json::Value;
    type Result = serde_json::Value;
    const METHOD: &'static str = "documentLink/resolve";
}

#[derive(Default)]
pub(crate) struct DocumentLinksState {
    docs: HashMap<DocId, DocLinks>,
}

struct DocLinks {
    /// Numbers the waits: an older one does nothing.
    epoch: u64,
    /// Numbers the requests: a reply of an older one is dropped.
    generation: u64,
    debounce: Adaptive,
    /// Sorted by start; overlapping ones are all kept.
    links: Vec<Link>,
    /// The text version `links` stand for: asked for, or carried through the edits since.
    version: u64,
}

pub(crate) fn provider_in(caps: &lsp::ServerCapabilities) -> bool {
    caps.document_link_provider.is_some()
}

impl Workbench {
    fn document_links_enabled(&self, id: DocId, cx: &Context<Self>) -> bool {
        self.doc(id).is_some_and(|d| {
            let language = d.primary_view().read(cx).editor().language().id;
            self.settings.for_language(language).editor.links
        })
    }

    fn document_links_supported(&self, id: DocId) -> bool {
        self.server_for(id)
            .is_some_and(|s| provider_in(s.capabilities))
            || self.server_registered(id, "textDocument/documentLink")
    }

    fn document_links_resolve_supported(&self, id: DocId) -> bool {
        let (Some(server), Some((uri, language))) = (self.server_for(id), self.lsp_identity(id))
        else {
            return false;
        };
        server
            .capabilities
            .document_link_provider
            .as_ref()
            .is_some_and(|o| o.resolve_provider == Some(true))
            || server.server.with_registrations(|r| {
                r.options("textDocument/documentLink", &uri, &language)
                    .is_some_and(|o| o["resolveProvider"] == true)
            })
    }

    /// Start over for document `id` (it opened, its server or `editor.links` changed): the
    /// links are computed at once.
    pub(crate) fn document_links_restart(&mut self, id: DocId, cx: &mut Context<Self>) {
        if !self.document_links_enabled(id, cx)
            || !self.document_links_supported(id)
            || self.doc(id).is_none_or(|d| d.loading)
        {
            self.document_links.docs.remove(&id);
            return;
        }
        let state = self.document_links.docs.entry(id).or_insert(DocLinks {
            epoch: 0,
            generation: 0,
            debounce: Adaptive::links(),
            links: Vec::new(),
            version: 0,
        });
        state.links.clear();
        state.generation += 1;
        self.document_links_schedule(id, Duration::ZERO, cx);
    }

    pub(crate) fn document_links_restart_all(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<DocId> = self.documents.iter().map(|d| d.id).collect();
        for id in ids {
            self.document_links_restart(id, cx);
        }
    }

    /// The settings were applied: a document whose `editor.links` changed starts over.
    pub(crate) fn document_links_settings_changed(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<DocId> = self.documents.iter().map(|d| d.id).collect();
        for id in ids {
            let enabled = self.document_links_enabled(id, cx);
            if enabled != self.document_links.docs.contains_key(&id) {
                self.document_links_restart(id, cx);
            }
        }
    }

    /// The text of document `id` changed by `changes`: its links move with the text (one an
    /// edit touches is gone) until the next request, which is after the wait.
    pub(crate) fn document_links_changed(
        &mut self,
        id: DocId,
        changes: &[ChangeSet],
        cx: &mut Context<Self>,
    ) {
        let version = self
            .doc(id)
            .map(|d| d.primary_view().read(cx).editor().version());
        let Some(state) = self.document_links.docs.get_mut(&id) else {
            return;
        };
        if let Some(version) = version
            && state.version != version
        {
            for cs in changes {
                document_link::map_links(&mut state.links, cs);
            }
            state.version = version;
        }
        state.generation += 1;
        let delay = state.debounce.delay();
        self.document_links_schedule(id, delay, cx);
    }

    pub(crate) fn document_links_closed(&mut self, id: DocId) {
        self.document_links.docs.remove(&id);
    }

    fn document_links_schedule(&mut self, id: DocId, delay: Duration, cx: &mut Context<Self>) {
        let Some(state) = self.document_links.docs.get_mut(&id) else {
            return;
        };
        state.epoch += 1;
        let epoch = state.epoch;
        if delay.is_zero() {
            self.document_links_request(id, cx);
            return;
        }
        let window = self.window;
        cx.spawn(async move |this: gpui::WeakEntity<Workbench>, cx| {
            cx.background_executor().timer(delay).await;
            crate::documents::update_workbench_app(&this, window, cx, move |wb, cx| {
                if wb
                    .document_links
                    .docs
                    .get(&id)
                    .is_some_and(|s| s.epoch == epoch)
                {
                    wb.document_links_request(id, cx);
                }
            })
            .await;
        })
        .detach();
    }

    fn document_links_request(&mut self, id: DocId, cx: &mut Context<Self>) {
        if !self.document_links.docs.contains_key(&id) || !self.document_links_supported(id) {
            return;
        }
        let Some(doc) = self.doc(id).filter(|d| !d.loading) else {
            return;
        };
        let Some(path) = doc.path.clone() else { return };
        let version = doc.primary_view().read(cx).editor().version();
        let Some(server) = self.server_for(id) else {
            return;
        };
        let request = server
            .server
            .request::<DocumentLinkRaw>(lsp::DocumentLinkParams {
                text_document: TextDocumentIdentifier {
                    uri: nv_lsp::path_to_uri(&path),
                },
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            });
        let Some(state) = self.document_links.docs.get_mut(&id) else {
            return;
        };
        state.generation += 1;
        let generation = state.generation;
        let started = Instant::now();
        let window = self.window;
        cx.spawn(async move |this: gpui::WeakEntity<Workbench>, cx| {
            let reply = request.await;
            let took = started.elapsed();
            crate::documents::update_workbench_app(&this, window, cx, move |wb, cx| {
                wb.document_links_reply(id, generation, version, reply, took, cx)
            })
            .await;
        })
        .detach();
    }

    fn document_links_reply(
        &mut self,
        id: DocId,
        generation: u64,
        version: u64,
        reply: Result<serde_json::Value, nv_lsp::RequestError>,
        took: Duration,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.document_links.docs.get_mut(&id) else {
            return;
        };
        state.debounce.record(took);
        if state.generation != generation {
            return;
        }
        let Some(view) = self.doc(id).map(|d| d.primary_view().clone()) else {
            return;
        };
        // A reply for older text is dropped before any work.
        if view.read(cx).editor().version() != version {
            return;
        }
        let value = match reply {
            Ok(v) => v,
            Err(err) => {
                if !err.is_cancelled() {
                    tracing::warn!(%err, "document links failed");
                }
                return;
            }
        };
        let links = document_link::links_from_value(&value, &view.read(cx).editor().rope());
        if let Some(state) = self.document_links.docs.get_mut(&id) {
            state.links = links;
            state.version = version;
        }
    }

    /// The link holding `offset` of document `id`, while its text is the one the links were
    /// asked for.
    fn document_link_at(&self, id: DocId, offset: usize, cx: &Context<Self>) -> Option<&Link> {
        let state = self.document_links.docs.get(&id)?;
        if self.doc(id)?.primary_view().read(cx).editor().version() != state.version {
            return None;
        }
        document_link::link_at(&state.links, offset)
    }

    /// With cmd held the pointer is over `offset`: a document link there is the editor's
    /// link, which Go to Definition does not look for. Whether there was one.
    pub(crate) fn document_link_hover(
        &mut self,
        id: DocId,
        from: gpui::EntityId,
        offset: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(range) = self
            .document_link_at(id, offset, cx)
            .map(|l| l.range.clone())
        else {
            return false;
        };
        let Some(view) = self
            .doc(id)
            .and_then(|d| d.view_by_id(from).or(Some(d.cursor_view())))
            .cloned()
        else {
            return false;
        };
        view.update(cx, |v, cx| v.set_link(Some(range), cx));
        true
    }

    /// The hover rows for a link at `offset`: the server's tooltip, else `Follow link` (or
    /// `Execute command`), and the gesture.
    pub(crate) fn document_link_hover_text(
        &self,
        id: DocId,
        offset: usize,
        cx: &Context<Self>,
    ) -> Option<(String, Range<usize>)> {
        let link = self.document_link_at(id, offset, cx)?;
        let what = match (&link.tooltip, &link.target) {
            (Some(t), _) if !t.is_empty() => t.clone(),
            (_, Some(t)) if t.starts_with("command:") => "Execute command".to_string(),
            _ => "Follow link".to_string(),
        };
        // `editor.multiCursorModifier` is `alt` by default, so the link modifier is cmd.
        Some((format!("{what} (cmd + click)"), link.range.clone()))
    }

    /// A cmd+click at `offset`: open the document link there. Whether there was one.
    pub(crate) fn document_link_click(
        &mut self,
        id: DocId,
        from: gpui::EntityId,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(link) = self.document_link_at(id, offset, cx).cloned() else {
            return false;
        };
        if let Some(view) = self.doc(id).and_then(|d| d.view_by_id(from)).cloned() {
            view.update(cx, |v, cx| v.set_link(None, cx));
        }
        match link.target.clone() {
            Some(target) => self.document_link_open(id, &target, window, cx),
            None => self.document_link_resolve(id, link, window, cx),
        }
        true
    }

    /// Ask `documentLink/resolve` for a link without a target, then open it.
    fn document_link_resolve(
        &mut self,
        id: DocId,
        link: Link,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.document_links_resolve_supported(id) {
            self.notify_warning(document_link::MISSING, cx);
            return;
        }
        let Some(server) = self.server_for(id) else {
            return;
        };
        let request = server
            .server
            .request::<DocumentLinkResolveRaw>(link.raw.clone());
        cx.spawn_in(window, async move |this, cx| {
            let reply = request.await;
            update_workbench(&this, cx, move |wb, window, cx| {
                let target = reply
                    .ok()
                    .and_then(|v| v.get("target")?.as_str().map(str::to_string));
                match target {
                    Some(target) => wb.document_link_open(id, &target, window, cx),
                    None => {
                        wb.notify_warning(document_link::MISSING, cx);
                    }
                }
            })
            .await;
        })
        .detach();
    }

    /// [`run_command_link`](Self::run_command_link), as a hover's link runs it once the text
    /// let it through (the markdown layer decides which links are live), for tests.
    #[doc(hidden)]
    pub fn run_command_link_for_test(
        &mut self,
        target: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_command_link(target, window, cx);
    }

    /// A `command:` link of a hover or tooltip: opened for the active document.
    pub(crate) fn run_command_link(
        &mut self,
        target: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.active_document().map(|d| d.id) {
            self.document_link_open(id, target, window, cx);
        }
    }

    /// Do what opening `target` does.
    fn document_link_open(
        &mut self,
        id: DocId,
        target: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let doc_dir = self
            .doc(id)
            .and_then(|d| d.path.as_ref()?.parent().map(|p| p.to_path_buf()));
        match document_link::action_for(target, doc_dir.as_deref()) {
            LinkAction::OpenFile { path, line, column } => {
                // The fragment's line and column count from 1.
                let at = lsp::Position::new(
                    line.unwrap_or(1).saturating_sub(1),
                    column.unwrap_or(1).saturating_sub(1),
                );
                self.open_reference(&path, lsp::Range::new(at, at), window, cx);
            }
            LinkAction::OpenExternal(url) => cx.open_url(&url),
            LinkAction::Command { id: command, args } => {
                if cx
                    .global::<crate::globals::Commands>()
                    .0
                    .get(&command)
                    .is_some()
                {
                    let args = args.into_iter().next().map_or_else(Args::none, Args);
                    window.defer(cx, move |window, cx| {
                        crate::globals::dispatch_command(&command, &args, window, cx);
                    });
                } else if self.server_executes(id, &command) {
                    // The server's own command, with every argument the link has.
                    let Some(server) = self.server_for(id) else {
                        return;
                    };
                    let request = server.server.request::<lsp::request::ExecuteCommand>(
                        lsp::ExecuteCommandParams {
                            command,
                            arguments: args,
                            work_done_progress_params: Default::default(),
                        },
                    );
                    let window = self.window;
                    cx.spawn(async move |this: gpui::WeakEntity<Workbench>, cx| {
                        if let Err(err) = request.await
                            && !err.is_cancelled()
                        {
                            crate::documents::update_workbench_app(
                                &this,
                                window,
                                cx,
                                move |wb, cx| wb.notify_error(err.to_string(), cx),
                            )
                            .await;
                        }
                    })
                    .detach();
                } else {
                    self.show_error(format!("command '{command}' not found"));
                }
            }
            LinkAction::Invalid(target) => {
                self.notify_warning(document_link::not_well_formed(&target), cx);
            }
        }
    }
}
