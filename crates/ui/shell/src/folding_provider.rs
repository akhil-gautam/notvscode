//! Folding ranges from the language server (VS Code `SyntaxRangeProvider`). A document whose
//! server has a folding range provider (static or registered), with `editor.folding` on and
//! the `auto` strategy, asks for its ranges once on open and after a pause when it is edited
//! (the adaptive wait of `nv_lsp::debounce`, 300 ms the first time), and again when the
//! server or a setting changes, or on `workspace/foldingRange/refresh`. A reply for text that
//! has changed since is dropped; one that is current is sanitised once and handed to every
//! view's editor, which merges it with the indentation ranges and applies the limit. Without
//! a provider the editor falls back to indentation.
use crate::{documents::DocId, workbench::Workbench};
use gpui::Context;
use nv_editor::folding::{FoldKind, FoldRange, FoldingStrategy};
use nv_lsp::{
    debounce::Adaptive,
    folding::{self, Kind},
    lsp::{self, TextDocumentIdentifier},
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

/// `textDocument/foldingRange`, its reply left as JSON so that one malformed range does not
/// lose the others.
enum FoldingRangeRaw {}

impl lsp::request::Request for FoldingRangeRaw {
    type Params = lsp::FoldingRangeParams;
    type Result = serde_json::Value;
    const METHOD: &'static str = "textDocument/foldingRange";
}

#[derive(Default)]
pub(crate) struct FoldingProviderState {
    docs: HashMap<DocId, DocFolding>,
}

struct DocFolding {
    /// Numbers the waits: an older one does nothing.
    epoch: u64,
    /// The pending debounce task: replacing it cancels the superseded timer.
    task: Option<gpui::Task<()>>,
    /// Numbers the requests: a reply of an older one is dropped.
    generation: u64,
    debounce: Adaptive,
}

pub(crate) fn provider_in(caps: &lsp::ServerCapabilities) -> bool {
    !matches!(
        caps.folding_range_provider,
        None | Some(lsp::FoldingRangeProviderCapability::Simple(false))
    )
}

fn editor_kind(k: Option<Kind>) -> Option<FoldKind> {
    k.map(|k| match k {
        Kind::Comment => FoldKind::Comment,
        Kind::Imports => FoldKind::Imports,
        Kind::Region => FoldKind::Region,
    })
}

impl Workbench {
    fn folding_provider_enabled(&self, id: DocId, cx: &Context<Self>) -> bool {
        self.doc(id).is_some_and(|d| {
            let options = d.primary_view().read(cx).editor().folding_options();
            options.enabled && options.strategy == FoldingStrategy::Auto
        })
    }

    fn folding_provider_supported(&self, id: DocId) -> bool {
        self.server_for(id)
            .is_some_and(|s| provider_in(s.capabilities))
            || self.server_registered(id, "textDocument/foldingRange")
    }

    /// Back to indentation ranges on every view of document `id`.
    fn folding_provider_clear(&mut self, id: DocId, cx: &mut Context<Self>) {
        if let Some(doc) = self.doc(id) {
            doc.for_each_editor(cx, |ed| {
                ed.clear_provider_fold_ranges();
                ed.refresh_folding();
            });
        }
    }

    /// Start over for document `id` (it opened, its server or a setting changed).
    pub(crate) fn folding_provider_restart(&mut self, id: DocId, cx: &mut Context<Self>) {
        if !self.folding_provider_enabled(id, cx)
            || !self.folding_provider_supported(id)
            || self.doc(id).is_none_or(|d| d.loading)
        {
            if self.folding_provider.docs.remove(&id).is_some() {
                self.folding_provider_clear(id, cx);
            }
            return;
        }
        let state = self.folding_provider.docs.entry(id).or_insert(DocFolding {
            epoch: 0,
            task: None,
            generation: 0,
            debounce: Adaptive::folding(),
        });
        state.generation += 1;
        self.folding_provider_schedule(id, Duration::ZERO, cx);
    }

    pub(crate) fn folding_provider_restart_all(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<DocId> = self.documents.iter().map(|d| d.id).collect();
        for id in ids {
            self.folding_provider_restart(id, cx);
        }
    }

    /// The settings were applied: a document whose folding switch changed starts over.
    pub(crate) fn folding_provider_settings_changed(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<DocId> = self.documents.iter().map(|d| d.id).collect();
        for id in ids {
            let wanted = self.folding_provider_enabled(id, cx);
            if wanted != self.folding_provider.docs.contains_key(&id) {
                self.folding_provider_restart(id, cx);
            }
        }
    }

    /// `workspace/foldingRange/refresh`: every document asks again after its wait.
    pub(crate) fn folding_provider_refresh(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<DocId> = self.folding_provider.docs.keys().copied().collect();
        for id in ids {
            self.folding_provider_changed(id, cx);
        }
    }

    /// The text of document `id` changed: the next request is after the wait.
    pub(crate) fn folding_provider_changed(&mut self, id: DocId, cx: &mut Context<Self>) {
        let Some(state) = self.folding_provider.docs.get_mut(&id) else {
            return;
        };
        state.generation += 1;
        let delay = state.debounce.delay();
        self.folding_provider_schedule(id, delay, cx);
    }

    pub(crate) fn folding_provider_closed(&mut self, id: DocId) {
        self.folding_provider.docs.remove(&id);
    }

    fn folding_provider_schedule(&mut self, id: DocId, delay: Duration, cx: &mut Context<Self>) {
        let epoch = {
            let Some(state) = self.folding_provider.docs.get_mut(&id) else {
                return;
            };
            state.epoch += 1;
            state.task = None;
            state.epoch
        };
        if delay.is_zero() {
            self.folding_provider_request(id, cx);
            return;
        }
        let window = self.window;
        let task = cx.spawn(async move |this: gpui::WeakEntity<Workbench>, cx| {
            cx.background_executor().timer(delay).await;
            crate::documents::update_workbench_app(&this, window, cx, move |wb, cx| {
                if wb
                    .folding_provider
                    .docs
                    .get(&id)
                    .is_some_and(|s| s.epoch == epoch)
                {
                    wb.folding_provider_request(id, cx);
                }
            })
            .await;
        });
        if let Some(state) = self.folding_provider.docs.get_mut(&id) {
            state.task = Some(task);
        }
    }

    fn folding_provider_request(&mut self, id: DocId, cx: &mut Context<Self>) {
        if !self.folding_provider.docs.contains_key(&id) || !self.folding_provider_supported(id) {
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
            .request::<FoldingRangeRaw>(lsp::FoldingRangeParams {
                text_document: TextDocumentIdentifier {
                    uri: nv_lsp::path_to_uri(&path),
                },
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            });
        let Some(state) = self.folding_provider.docs.get_mut(&id) else {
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
                wb.folding_provider_reply(id, generation, version, reply, took, cx)
            })
            .await;
        })
        .detach();
    }

    fn folding_provider_reply(
        &mut self,
        id: DocId,
        generation: u64,
        version: u64,
        reply: Result<serde_json::Value, nv_lsp::RequestError>,
        took: Duration,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.folding_provider.docs.get_mut(&id) else {
            return;
        };
        state.debounce.record(took);
        if state.generation != generation {
            return;
        }
        let Some(doc) = self.doc(id) else { return };
        let primary = doc.primary_view().clone();
        // A reply for older text is dropped before any work.
        if primary.read(cx).editor().version() != version {
            return;
        }
        let value = match reply {
            Ok(v) => v,
            Err(err) => {
                if !err.is_cancelled() {
                    tracing::warn!(%err, "folding ranges failed");
                }
                return;
            }
        };
        let (line_count, len) = {
            let ed = primary.read(cx).editor();
            (ed.rope().len_lines(), ed.rope().len_bytes())
        };
        // Sanitised once; each editor gets its own copy of the sorted list, once per reply.
        let ranges: Vec<FoldRange> = folding::ranges_from_response(&value, line_count)
            .into_iter()
            .map(|r| FoldRange {
                start: r.start_line,
                end: r.end_line,
                kind: editor_kind(r.kind),
            })
            .collect();
        let primary_id = primary.entity_id();
        let views: Vec<_> = doc.views().map(|(_, v)| v.clone()).collect();
        for view in views {
            let ranges = ranges.clone();
            let is_primary = view.entity_id() == primary_id;
            view.update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    // The other views' editors count versions of their own.
                    if is_primary || ed.rope().len_bytes() == len {
                        let version = if is_primary { version } else { ed.version() };
                        ed.set_provider_fold_ranges(version, ranges);
                    }
                })
            });
        }
    }
}
