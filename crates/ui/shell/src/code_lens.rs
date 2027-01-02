//! CodeLens (VS Code `CodeLensContribution`). A document whose server has a code lens
//! provider (static or registered) and `editor.codeLens` on asks for its lenses once on open,
//! after a pause when it is edited (the adaptive wait of `nv_lsp::debounce`), when its editor
//! gains focus (a blur cancels a wait that is pending), and on
//! `workspace/codeLens/refresh`. A reply for text that has changed since is dropped. The
//! lenses of the lines on screen that have no command are resolved with `codeLens/resolve`
//! after their own adaptive wait, when they come on screen and after each reply.
//!
//! A line that has lenses gets a zone above it (`EditorView::set_lens_lines`) showing the
//! titles of its commands, a button for a command with an id. The zones of the lines the last
//! reply had are kept while the next request is pending, and so is their text: a line whose
//! lenses are not resolved yet shows the titles it showed before as plain text. The last 20
//! documents' lines are remembered for when one is opened again with the same line count.
use crate::{
    documents::DocId,
    exthost::Offer,
    exthost_languages::{Lenses, is_extensions},
    globals::ThemeExt,
    pickers::{ItemsPick, PickAction, PickItem},
    quick_input::QuickKind,
    theme_ext::color,
    workbench::Workbench,
};
use futures::future::BoxFuture;
use gpui::{Context, Window};
use nv_editor_view::{LensCell, LensLine, LensPiece, LensStyle, OnLensClick};
use nv_lsp::{
    code_lens::{self, Lens, LensPart, TitlePiece},
    debounce::Adaptive,
    lsp::{self, TextDocumentIdentifier},
};
use nv_settings::CodeLensSettings;
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

/// `textDocument/codeLens`, its reply left as JSON so that one malformed lens does not lose
/// the others.
enum CodeLensRaw {}

impl lsp::request::Request for CodeLensRaw {
    type Params = lsp::CodeLensParams;
    type Result = serde_json::Value;
    const METHOD: &'static str = "textDocument/codeLens";
}

/// `codeLens/resolve`, tolerant in the same way.
enum CodeLensResolveRaw {}

impl lsp::request::Request for CodeLensResolveRaw {
    type Params = lsp::CodeLens;
    type Result = serde_json::Value;
    const METHOD: &'static str = "codeLens/resolve";
}

/// The picker's placeholder (`codelens.showLensesInCurrentLine`).
const PLACEHOLDER: &str = "Select a command";

/// A scroll is heard again once its reports stop for this long.
const SCROLL_COALESCE: Duration = Duration::from_millis(50);

/// A document inside a coalescing window: the lines each of its views showed when it was
/// last heard, and whether a report came since the window's timer last looked. Every view
/// counts: a scroll in a split's other view leaves the primary's lines as they were.
pub(crate) struct ScrollWindow {
    lines: Vec<std::ops::Range<u32>>,
    moved: bool,
}

/// The documents inside a coalescing window, and the counts of reports and of hearings.
#[derive(Default)]
pub(crate) struct ScrollCoalesce {
    pending: HashMap<DocId, ScrollWindow>,
    events: u64,
    handled: u64,
}

#[derive(Default)]
pub(crate) struct CodeLensState {
    docs: HashMap<DocId, DocLenses>,
    /// The last 20 documents' lens lines, newest first (`Mut`).
    cache: Vec<CacheEntry>,
}

struct CacheEntry {
    path: PathBuf,
    line_count: u32,
    lines: BTreeMap<u32, Vec<String>>,
}

struct DocLenses {
    /// Numbers the reload waits: an older one does nothing.
    epoch: u64,
    /// The pending reload timer task: replacing it cancels the superseded wait.
    task: Option<gpui::Task<()>>,
    /// Numbers the resolve waits.
    resolve_epoch: u64,
    /// Numbers the requests: a reply of an older one is dropped.
    generation: u64,
    /// Numbers the lens lists: a click or a resolve reply of an older list does nothing.
    list: u64,
    reload: Adaptive,
    resolve: Adaptive,
    /// The lenses of the last reply, by line.
    lenses: Vec<Lens>,
    /// Whether each lens has its command (or was asked and has none).
    resolved: Vec<bool>,
    /// Whether `codeLens/resolve` was asked for each.
    asked: Vec<bool>,
    /// The titles each line shows now: what a line shows until its lenses are resolved.
    rendered: BTreeMap<u32, Vec<String>>,
    /// The settings the lenses were asked and drawn under.
    settings: Option<CodeLensSettings>,
    /// The editor version the lens lines are for. The zones follow edits on their own; the
    /// lines here do not, so nothing is drawn from them (and no resolve asked) once the
    /// text has moved on, until the next reply.
    version: u64,
    /// How many lenses `codeLens/resolve` was not asked for yet: a scroll that finds none
    /// does not look.
    unasked: usize,
}

impl DocLenses {
    fn new() -> DocLenses {
        DocLenses {
            epoch: 0,
            task: None,
            resolve_epoch: 0,
            generation: 0,
            list: 0,
            reload: Adaptive::code_lens(),
            resolve: Adaptive::code_lens(),
            lenses: Vec::new(),
            resolved: Vec::new(),
            asked: Vec::new(),
            rendered: BTreeMap::new(),
            settings: None,
            version: 0,
            unasked: 0,
        }
    }
}

type Reply = Result<serde_json::Value, nv_lsp::RequestError>;

/// A server's reply, if one was asked, with the lenses of extensions after it. A server that
/// fails does not take theirs away.
fn with_extensions(server: Option<Reply>, mut more: Lenses) -> (Reply, Vec<(i64, i64)>) {
    let reply = match server {
        Some(Err(err)) if more.all.is_empty() => Err(err),
        Some(Err(err)) => {
            if !err.is_cancelled() {
                tracing::warn!(%err, "code lenses failed");
            }
            Ok(more.all.into())
        }
        Some(Ok(serde_json::Value::Array(mut all))) => {
            all.append(&mut more.all);
            Ok(all.into())
        }
        Some(Ok(_)) | None => Ok(more.all.into()),
    };
    (reply, more.lists)
}

/// Whether the capabilities offer code lenses.
pub(crate) fn provider_in(caps: &lsp::ServerCapabilities) -> bool {
    caps.code_lens_provider.is_some()
}

impl Workbench {
    fn code_lens_settings(&self, id: DocId, cx: &Context<Self>) -> Option<CodeLensSettings> {
        let doc = self.doc(id)?;
        let language = doc.primary_view().read(cx).editor().language().id;
        Some(
            self.settings
                .for_language(language)
                .editor
                .code_lens
                .clone(),
        )
    }

    /// Whether document `id`'s server answers `textDocument/codeLens`.
    pub(crate) fn code_lens_supported(&self, id: DocId) -> bool {
        self.server_for(id)
            .is_some_and(|s| provider_in(s.capabilities))
            || self.server_registered(id, "textDocument/codeLens")
    }

    /// Whether a server or an extension has code lenses for document `id`.
    fn code_lens_offered(&self, id: DocId) -> bool {
        let extension = self.exthost_for(id, Offer::CodeLens);
        self.code_lens_supported(id) || extension.is_some()
    }

    fn code_lens_resolve_supported(&self, id: DocId) -> bool {
        let (Some(server), Some((uri, language))) = (self.server_for(id), self.lsp_identity(id))
        else {
            return false;
        };
        server
            .capabilities
            .code_lens_provider
            .as_ref()
            .is_some_and(|o| o.resolve_provider == Some(true))
            || server.server.with_registrations(|r| {
                r.options("textDocument/codeLens", &uri, &language)
                    .is_some_and(|o| o["resolveProvider"] == true)
            })
    }

    /// Start over for document `id` (it opened, its server or a setting changed).
    pub(crate) fn code_lens_restart(&mut self, id: DocId, cx: &mut Context<Self>) {
        let enabled = self.code_lens_settings(id, cx).is_some_and(|s| s.enabled);
        if !enabled || !self.code_lens_offered(id) || self.doc(id).is_none_or(|d| d.loading) {
            self.code_lens_clear(id, cx);
            return;
        }
        let settings = self.code_lens_settings(id, cx);
        // The lines the last visit to this file had, when the line count is the same.
        let cached = self.doc(id).and_then(|d| {
            let path = d.path.clone()?;
            let lines = d.primary_view().read(cx).editor().rope().len_lines() as u32;
            let pos = self
                .code_lens
                .cache
                .iter()
                .position(|c| c.path == path && c.line_count == lines)?;
            Some(self.code_lens.cache[pos].lines.clone())
        });
        let version = self
            .doc(id)
            .map_or(0, |d| d.primary_view().read(cx).editor().version());
        let state = self.code_lens.docs.entry(id).or_insert_with(DocLenses::new);
        state.settings = settings;
        state.version = version;
        state.unasked = 0;
        state.lenses.clear();
        state.resolved.clear();
        state.asked.clear();
        state.list += 1;
        state.generation += 1;
        if let Some(lines) = cached {
            state.rendered = lines;
        }
        self.code_lens_render(id, cx);
        self.code_lens_schedule(id, Duration::ZERO, cx);
    }

    /// The settings were applied: a document whose `editor.codeLens` changed starts over;
    /// the others are drawn again (the font settings and the editor's size set the zones).
    pub(crate) fn code_lens_settings_changed(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<DocId> = self.documents.iter().map(|d| d.id).collect();
        for id in ids {
            let now = self.code_lens_settings(id, cx);
            let before = self.code_lens.docs.get(&id).map(|s| s.settings.clone());
            let was = before
                .as_ref()
                .is_some_and(|s| s.as_ref().is_some_and(|s| s.enabled));
            let is = now.as_ref().is_some_and(|s| s.enabled);
            if was != is {
                self.code_lens_restart(id, cx);
            } else if let Some(state) = self.code_lens.docs.get_mut(&id) {
                state.settings = now;
                self.code_lens_render(id, cx);
            }
        }
    }

    /// Every document starts over: the servers changed.
    pub(crate) fn code_lens_restart_all(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<DocId> = self.documents.iter().map(|d| d.id).collect();
        for id in ids {
            self.code_lens_restart(id, cx);
        }
    }

    /// `workspace/codeLens/refresh`: every document asks again after its wait.
    pub(crate) fn code_lens_refresh(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<DocId> = self.code_lens.docs.keys().copied().collect();
        for id in ids {
            let delay = self.code_lens.docs[&id].reload.delay();
            self.code_lens_schedule(id, delay, cx);
        }
    }

    /// Ask for document `id`'s lenses after `delay`; a later call replaces this one.
    fn code_lens_schedule(&mut self, id: DocId, delay: Duration, cx: &mut Context<Self>) {
        let epoch = {
            let Some(state) = self.code_lens.docs.get_mut(&id) else {
                return;
            };
            state.epoch += 1;
            state.task = None;
            state.epoch
        };
        if delay.is_zero() {
            self.code_lens_request(id, cx);
            return;
        }
        let window = self.window;
        let task = cx.spawn(async move |this: gpui::WeakEntity<Workbench>, cx| {
            cx.background_executor().timer(delay).await;
            crate::documents::update_workbench_app(&this, window, cx, move |wb, cx| {
                if wb.code_lens.docs.get(&id).is_some_and(|s| s.epoch == epoch) {
                    wb.code_lens_request(id, cx);
                }
            })
            .await;
        });
        if let Some(state) = self.code_lens.docs.get_mut(&id) {
            state.task = Some(task);
        }
    }

    /// The text of document `id` changed: the request in flight is for text that is gone,
    /// and the next is after the wait.
    pub(crate) fn code_lens_changed(
        &mut self,
        id: DocId,
        changes: &[nv_text::ChangeSet],
        cx: &mut Context<Self>,
    ) {
        // Lines the edit joined left two zones above one line, and a line whose text it
        // deleted left a collapsed lens. Both take a deletion: text typed or pasted alone
        // never walks the zones.
        let deleted = changes.iter().any(|cs| {
            cs.ops()
                .iter()
                .any(|op| matches!(op, nv_text::Op::Delete(_)))
        });
        if deleted
            && self.code_lens.docs.contains_key(&id)
            && let Some(doc) = self.doc(id)
        {
            doc.for_each_view(cx, |v, cx| v.dispose_collapsed_lens_zones(cx));
        }
        let Some(state) = self.code_lens.docs.get_mut(&id) else {
            return;
        };
        state.generation += 1;
        // A resolve that is waiting is for lines that moved (WB 2499306 cancels it too);
        // one in flight is dropped when it lands, by its version.
        state.resolve_epoch += 1;
        let delay = state.reload.delay();
        self.code_lens_schedule(id, delay, cx);
    }

    /// The editor of document `id` gained focus: ask again after the wait.
    pub(crate) fn code_lens_focused(&mut self, id: DocId, cx: &mut Context<Self>) {
        let Some(state) = self.code_lens.docs.get(&id) else {
            return;
        };
        let delay = state.reload.delay();
        self.code_lens_schedule(id, delay, cx);
    }

    /// The editor lost focus: a reload that is waiting is cancelled.
    pub(crate) fn code_lens_blurred(&mut self, id: DocId) {
        if let Some(state) = self.code_lens.docs.get_mut(&id) {
            state.epoch += 1;
            state.task = None;
        }
    }

    /// The editor of document `id` scrolled or was resized. A smooth scroll reports it every
    /// frame, and each feature re-arms a timer when it hears: the first report is heard at
    /// once, and the rest are heard once, after [`SCROLL_COALESCE`] without a report, and only
    /// when the lines on screen (in any view) are not the ones last heard. One task serves the
    /// whole window.
    pub(crate) fn scrolled(&mut self, id: DocId, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll_coalesce.events += 1;
        if let Some(window) = self.scroll_coalesce.pending.get_mut(&id) {
            window.moved = true;
            return;
        }
        let lines = self.scroll_lines(id, cx);
        self.scroll_coalesce.pending.insert(
            id,
            ScrollWindow {
                lines,
                moved: false,
            },
        );
        self.scroll_heard(id, cx);
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(SCROLL_COALESCE).await;
                // The app may be busy when the timer is due: the update waits for it.
                let Some(done) = crate::documents::update_workbench(&this, cx, move |wb, _, cx| {
                    let Some(window) = wb.scroll_coalesce.pending.get_mut(&id) else {
                        return true;
                    };
                    // A report since the last look: the scroll goes on, look again later.
                    if std::mem::take(&mut window.moved) {
                        return false;
                    }
                    let heard = wb.scroll_coalesce.pending.remove(&id).map(|w| w.lines);
                    if heard.is_some_and(|lines| lines != wb.scroll_lines(id, cx)) {
                        wb.scroll_heard(id, cx);
                    }
                    true
                })
                .await
                else {
                    return;
                };
                if done {
                    return;
                }
            }
        })
        .detach();
    }

    /// The lines each view of document `id` shows.
    fn scroll_lines(&self, id: DocId, cx: &Context<Self>) -> Vec<std::ops::Range<u32>> {
        self.doc(id)
            .map(|d| d.views().map(|(_, v)| v.read(cx).visible_lines()).collect())
            .unwrap_or_default()
    }

    fn scroll_heard(&mut self, id: DocId, cx: &mut Context<Self>) {
        self.scroll_coalesce.handled += 1;
        self.code_lens_scrolled(id, cx);
        self.inlay_hints_scrolled(id, cx);
    }

    /// How many scroll reports the editors made, and how many times they were heard.
    pub fn scroll_reports(&self) -> (u64, u64) {
        (self.scroll_coalesce.events, self.scroll_coalesce.handled)
    }

    /// The editor scrolled or was resized: resolve what came on screen after the wait.
    pub(crate) fn code_lens_scrolled(&mut self, id: DocId, cx: &mut Context<Self>) {
        let Some(state) = self.code_lens.docs.get(&id) else {
            return;
        };
        if state.unasked == 0 {
            return;
        }
        let delay = state.resolve.delay();
        self.code_lens_schedule_resolve(id, delay, cx);
    }

    fn code_lens_request(&mut self, id: DocId, cx: &mut Context<Self>) {
        if !self.code_lens.docs.contains_key(&id) || !self.code_lens_offered(id) {
            return;
        }
        let Some(doc) = self.doc(id).filter(|d| !d.loading) else {
            return;
        };
        let (line_count, version) = {
            let e = doc.primary_view().read(cx).editor();
            (e.rope().len_lines() as u32, e.version())
        };
        let server = self.server_for(id).zip(doc.path.as_deref());
        let server = server.filter(|_| self.code_lens_supported(id));
        let request = server.map(|(server, path)| {
            server.server.request::<CodeLensRaw>(lsp::CodeLensParams {
                text_document: TextDocumentIdentifier {
                    uri: nv_lsp::path_to_uri(path),
                },
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            })
        });
        let extensions = self.exthost_lenses(id, cx);
        let Some(state) = self.code_lens.docs.get_mut(&id) else {
            return;
        };
        state.generation += 1;
        let generation = state.generation;
        let started = Instant::now();
        let (window, run) = (self.window, self.exthost.run());
        cx.spawn(async move |this: gpui::WeakEntity<Workbench>, cx| {
            let extensions = futures::future::OptionFuture::from(extensions);
            let request = futures::future::OptionFuture::from(request);
            let (reply, extensions) = futures::future::join(request, extensions).await;
            let (reply, lists) = with_extensions(reply, extensions.unwrap_or_default());
            let took = started.elapsed();
            crate::documents::update_workbench_app(&this, window, cx, move |wb, cx| {
                if wb.exthost.run() == run {
                    wb.exthost_keep_lenses(id, lists);
                }
                wb.code_lens_reply(id, generation, version, line_count, reply, took, cx)
            })
            .await;
        })
        .detach();
    }

    #[allow(clippy::too_many_arguments)]
    fn code_lens_reply(
        &mut self,
        id: DocId,
        generation: u64,
        version: u64,
        line_count: u32,
        reply: Result<serde_json::Value, nv_lsp::RequestError>,
        took: Duration,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.code_lens.docs.get_mut(&id) else {
            return;
        };
        // The wait follows how long the server takes, even for a reply that is dropped.
        state.reload.record(took);
        if state.generation != generation {
            return;
        }
        let Some(view) = self.doc(id).map(|d| d.primary_view().clone()) else {
            return;
        };
        // A reply for older text is dropped before any work: the edit asked again.
        if view.read(cx).editor().version() != version {
            return;
        }
        let value = match reply {
            Ok(v) => v,
            Err(err) => {
                if !err.is_cancelled() {
                    tracing::warn!(%err, "code lenses failed");
                }
                return;
            }
        };
        let can_resolve = self.code_lens_resolve_supported(id);
        let lenses = code_lens::lenses_from_response(code_lens::parse_reply(value), line_count);
        let Some(state) = self.code_lens.docs.get_mut(&id) else {
            return;
        };
        // A lens that came with its command needs no resolve; without a resolve provider a
        // lens without one never gets it.
        state.resolved = lenses
            .iter()
            .map(|l| l.command.is_some() || !(can_resolve || is_extensions(l.data.as_ref())))
            .collect();
        state.asked = state.resolved.clone();
        state.unasked = state.asked.iter().filter(|a| !**a).count();
        state.version = version;
        state.lenses = lenses;
        state.list += 1;
        let delay = state.resolve.delay();
        self.code_lens_render(id, cx);
        self.code_lens_schedule_resolve(id, delay, cx);
    }

    fn code_lens_schedule_resolve(&mut self, id: DocId, delay: Duration, cx: &mut Context<Self>) {
        let Some(state) = self.code_lens.docs.get_mut(&id) else {
            return;
        };
        state.resolve_epoch += 1;
        let epoch = state.resolve_epoch;
        let window = self.window;
        cx.spawn(async move |this: gpui::WeakEntity<Workbench>, cx| {
            cx.background_executor().timer(delay).await;
            crate::documents::update_workbench_app(&this, window, cx, move |wb, cx| {
                if wb
                    .code_lens
                    .docs
                    .get(&id)
                    .is_some_and(|s| s.resolve_epoch == epoch)
                {
                    wb.code_lens_resolve_visible(id, cx);
                }
            })
            .await;
        })
        .detach();
    }

    /// The buffer lines document `id`'s views show (the first screen before a layout), without
    /// collapsed regions: a lens is resolved only while its zone is visible
    /// (`computeIfNecessary`, WB 2499845).
    fn code_lens_visible(&self, id: DocId, cx: &Context<Self>) -> Vec<std::ops::Range<u32>> {
        let Some(doc) = self.doc(id) else {
            return Vec::new();
        };
        doc.views()
            .flat_map(|(_, v)| {
                let v = v.read(cx);
                let mut ranges = v.visible_ranges();
                if ranges.is_empty() {
                    ranges.push(0..v.editor().viewport_rows().max(40));
                }
                ranges
            })
            .collect()
    }

    /// Ask `codeLens/resolve` for the lenses on screen that are not resolved.
    fn code_lens_resolve_visible(&mut self, id: DocId, cx: &mut Context<Self>) {
        let visible = self.code_lens_visible(id, cx);
        let current = self
            .doc(id)
            .map_or(0, |d| d.primary_view().read(cx).editor().version());
        let Some(state) = self.code_lens.docs.get_mut(&id) else {
            return;
        };
        // The lines are for older text: the reply that follows the edit asks again.
        if state.version != current {
            return;
        }
        let mut todo = Vec::new();
        for (ix, lens) in state.lenses.iter().enumerate() {
            if !state.asked[ix] && visible.iter().any(|r| r.contains(&lens.line)) {
                todo.push((ix, lens.raw.clone()));
            }
        }
        for (ix, _) in &todo {
            state.asked[*ix] = true;
        }
        state.unasked -= todo.len();
        let list = state.list;
        let version = state.version;
        if todo.is_empty() {
            return;
        }
        let server = self.server_for(id);
        let requests: Vec<_> = todo
            .into_iter()
            .filter_map(|(ix, raw)| {
                if is_extensions(raw.data.as_ref()) {
                    return Some((ix, self.exthost_resolve_lens(&raw, cx)?));
                }
                let request = server.as_ref()?.server.request::<CodeLensResolveRaw>(raw);
                Some((ix, Box::pin(request) as BoxFuture<'static, _>))
            })
            .collect();
        let started = Instant::now();
        let window = self.window;
        cx.spawn(async move |this: gpui::WeakEntity<Workbench>, cx| {
            let (ixs, replies): (Vec<_>, Vec<_>) = requests.into_iter().unzip();
            let replies = futures::future::join_all(replies).await;
            let took = started.elapsed();
            crate::documents::update_workbench_app(&this, window, cx, move |wb, cx| {
                wb.code_lens_resolved(id, list, version, ixs, replies, took, cx)
            })
            .await;
        })
        .detach();
    }

    #[allow(clippy::too_many_arguments)]
    fn code_lens_resolved(
        &mut self,
        id: DocId,
        list: u64,
        version: u64,
        ixs: Vec<usize>,
        replies: Vec<Result<serde_json::Value, nv_lsp::RequestError>>,
        took: Duration,
        cx: &mut Context<Self>,
    ) {
        let current = self
            .doc(id)
            .map_or(0, |d| d.primary_view().read(cx).editor().version());
        let Some(state) = self.code_lens.docs.get_mut(&id) else {
            return;
        };
        state.resolve.record(took);
        // A reply for a list that was replaced, or for text that has changed since: dropped,
        // so no zone is drawn at a line that moved.
        if state.list != list || state.version != version || current != version {
            return;
        }
        for (ix, reply) in ixs.into_iter().zip(replies) {
            match reply {
                Ok(value) => {
                    // A resolved lens with no command is resolved all the same.
                    let command = value
                        .get("command")
                        .and_then(|c| serde_json::from_value::<lsp::Command>(c.clone()).ok());
                    if let Some(lens) = state.lenses.get_mut(ix) {
                        lens.command = command;
                    }
                }
                Err(err) => {
                    if !err.is_cancelled() {
                        tracing::warn!(%err, "code lens resolve failed");
                    }
                }
            }
            if let Some(r) = state.resolved.get_mut(ix) {
                *r = true;
            }
        }
        self.code_lens_render(id, cx);
    }

    /// Draw document `id`'s lens zones on every view of it.
    fn code_lens_render(&mut self, id: DocId, cx: &mut Context<Self>) {
        let enabled = self.code_lens_settings(id, cx);
        let current = self
            .doc(id)
            .map_or(0, |d| d.primary_view().read(cx).editor().version());
        let Some(state) = self.code_lens.docs.get_mut(&id) else {
            return;
        };
        // The lines are for older text and the zones have moved with the edit: drawing from
        // them would put the zones back where the lines were. The next reply draws.
        if state.version != current {
            return;
        }
        if !enabled.is_some_and(|s| s.enabled) {
            self.code_lens_clear(id, cx);
            return;
        }
        // What each line shows: its commands, else what it showed before.
        let mut cells: BTreeMap<u32, Vec<LensCell>> = BTreeMap::new();
        let mut rendered: BTreeMap<u32, Vec<String>> = BTreeMap::new();
        for (line, ixs) in code_lens::group_by_line(&state.lenses) {
            let cmds: Vec<_> = ixs
                .iter()
                .map(|&i| state.lenses[i].command.as_ref())
                .collect();
            let resolved = ixs.iter().all(|&i| state.resolved[i]);
            let parts = code_lens::line_text(&cmds, resolved);
            let titles: Vec<String> = parts
                .iter()
                .filter_map(|p| match p {
                    LensPart::Link { title, .. } | LensPart::Text { title } => Some(title.clone()),
                    LensPart::Separator => None,
                })
                .collect();
            let line_cells = if parts.is_empty() {
                // Plain text: what the line showed before its lenses were resolved.
                let old = state.rendered.get(&line).cloned().unwrap_or_default();
                rendered.insert(line, old.clone());
                plain_cells(&old)
            } else {
                rendered.insert(line, titles);
                parts
                    .iter()
                    .map(|p| match p {
                        LensPart::Link { title, lens } => LensCell {
                            pieces: pieces(title),
                            action: Some(ixs[*lens]),
                        },
                        LensPart::Text { title } => LensCell {
                            pieces: pieces(title),
                            action: None,
                        },
                        LensPart::Separator => LensCell {
                            pieces: vec![LensPiece::Text(code_lens::SEPARATOR.into())],
                            action: None,
                        },
                    })
                    .collect()
            };
            cells.insert(line, line_cells);
        }
        // Lines that had text and no lenses now: kept as they were until the next reply.
        for (line, old) in &state.rendered {
            if !cells.contains_key(line) && state.lenses.is_empty() {
                cells.insert(*line, plain_cells(old));
                rendered.insert(*line, old.clone());
            }
        }
        state.rendered = rendered.clone();
        let tag = state.list;
        let path = self.doc(id).and_then(|d| d.path.clone());
        if let (Some(path), Some(view)) = (path, self.doc(id).map(|d| d.primary_view().clone())) {
            let line_count = view.read(cx).editor().rope().len_lines() as u32;
            if !self.code_lens.docs[&id].lenses.is_empty() {
                self.code_lens_cache(path, line_count, rendered);
            }
        }
        self.code_lens_draw(id, cells, tag, cx);
    }

    /// The lenses of the server, if it has any now, with the authors.
    pub(crate) fn code_lens_redraw(&mut self, id: DocId, cx: &mut Context<Self>) {
        let version = self
            .doc(id)
            .map_or(0, |d| d.primary_view().read(cx).editor().version());
        match self.code_lens.docs.get(&id) {
            Some(state) if state.version == version => self.code_lens_render(id, cx),
            // The server's reply for this text draws both.
            Some(state) if !state.lenses.is_empty() => {}
            _ => self.code_lens_draw(id, BTreeMap::new(), 0, cx),
        }
    }

    fn code_lens_draw(
        &mut self,
        id: DocId,
        mut cells: BTreeMap<u32, Vec<LensCell>>,
        tag: u64,
        cx: &mut Context<Self>,
    ) {
        for (line, text) in self.git_authors.get(&id).into_iter().flat_map(|a| &a.lines) {
            let row = cells.entry(*line).or_default();
            if !row.is_empty() {
                row.push(LensCell {
                    pieces: vec![LensPiece::Text(code_lens::SEPARATOR.into())],
                    action: None,
                });
            }
            row.push(LensCell {
                pieces: vec![LensPiece::Text(text.clone().into())],
                action: Some(crate::git_annotate::AUTHORS_ACTION + *line as usize),
            });
        }
        let settings = {
            let Some(view) = self.doc(id).map(|d| d.primary_view().clone()) else {
                return;
            };
            let language = view.read(cx).editor().language().id;
            self.settings
                .for_language(language)
                .editor
                .code_lens
                .clone()
        };
        let weak = cx.entity().downgrade();
        let foreground = color(cx.theme(), "editorCodeLens.foreground");
        let Some(doc) = self.doc(id) else { return };
        let views: Vec<_> = doc.views().map(|(_, v)| v.clone()).collect();
        for view in views {
            let (editor_size, line_height) = {
                let (fs, lh) = view.read(cx).effective_font(cx);
                (fs.as_f32(), lh.as_f32())
            };
            let font_size = code_lens::font_size(settings.font_size, editor_size);
            let style = LensStyle {
                font_size,
                font_family: (!settings.font_family.is_empty())
                    .then(|| settings.font_family.clone().into()),
                height: code_lens::zone_height(font_size, line_height, editor_size),
                color: foreground,
            };
            let lines: Vec<LensLine> = cells
                .iter()
                .map(|(line, c)| LensLine {
                    line: *line,
                    tag,
                    cells: c.clone(),
                })
                .collect();
            let weak = weak.clone();
            let on_click: OnLensClick = Rc::new(move |tag, action, window, cx| {
                let _ = weak.update(cx, |wb, cx| wb.code_lens_click(id, tag, action, window, cx));
            });
            view.update(cx, |v, cx| {
                v.set_lens_lines(lines, style, Some(on_click), cx)
            });
        }
    }

    /// Remember `lines` for `path` (the newest of 20).
    fn code_lens_cache(
        &mut self,
        path: PathBuf,
        line_count: u32,
        lines: BTreeMap<u32, Vec<String>>,
    ) {
        let cache = &mut self.code_lens.cache;
        cache.retain(|c| c.path != path);
        cache.insert(
            0,
            CacheEntry {
                path,
                line_count,
                lines,
            },
        );
        cache.truncate(code_lens::CACHE_DOCUMENTS);
    }

    /// Document `id` has no lenses and asks for none.
    pub(crate) fn code_lens_clear(&mut self, id: DocId, cx: &mut Context<Self>) {
        let had = self.code_lens.docs.remove(&id).is_some();
        if !had {
            return;
        }
        if self.git_authors.contains_key(&id) {
            return self.code_lens_draw(id, BTreeMap::new(), 0, cx);
        }
        if let Some(doc) = self.doc(id) {
            doc.for_each_view(cx, |v, cx| v.clear_lens_lines(cx));
        }
    }

    /// A document closed.
    pub(crate) fn code_lens_closed(&mut self, id: DocId) {
        self.code_lens.docs.remove(&id);
    }

    /// A click on a title: run its command.
    fn code_lens_click(
        &mut self,
        id: DocId,
        tag: u64,
        action: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(line) = action.checked_sub(crate::git_annotate::AUTHORS_ACTION) {
            return self.git_authors_click(id, line as u32, window, cx);
        }
        let Some(command) = self
            .code_lens
            .docs
            .get(&id)
            .filter(|s| s.list == tag)
            .and_then(|s| s.lenses.get(action))
            .and_then(|l| l.command.clone())
            .filter(|c| !c.command.is_empty())
        else {
            return;
        };
        self.lsp_run_command(id, &command, window, cx);
    }

    /// `codelens.showLensesInCurrentLine`: a picker of the titles of the commands of the
    /// lenses on the cursor's line; picking one runs it. Nothing opens without any.
    pub fn code_lens_show_current_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.active_document() else {
            return;
        };
        let id = doc.id;
        let view = doc.cursor_view().clone();
        let line = {
            let e = view.read(cx).editor();
            e.rope().byte_to_line(e.selections().primary().head) as u32
        };
        let Some(state) = self.code_lens.docs.get(&id) else {
            return;
        };
        let items: Vec<PickItem> = state
            .lenses
            .iter()
            .enumerate()
            .filter(|(_, l)| l.line == line)
            .filter_map(|(i, l)| {
                let c = l.command.as_ref().filter(|c| !c.command.is_empty())?;
                Some(PickItem::new(
                    c.title.trim().to_string(),
                    PickAction::Lens {
                        doc: id,
                        tag: state.list,
                        lens: i,
                        line,
                        title: c.title.trim().to_string(),
                    },
                ))
            })
            .collect();
        if items.is_empty() {
            return;
        }
        let pick = ItemsPick::new(items, Some(id), Some(0));
        self.show_quick(PLACEHOLDER, QuickKind::Items(pick), window, cx);
    }

    /// A picked row of the lens picker. When the lenses were loaded again while it was open,
    /// the lens is found again by its line and title, as the bundle runs the command it
    /// captured.
    pub(crate) fn code_lens_picked(
        &mut self,
        id: DocId,
        tag: u64,
        lens: usize,
        (line, title): (u32, &str),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.code_lens.docs.get(&id) else {
            return;
        };
        let lens = if state.list == tag {
            lens
        } else {
            let Some(found) = state.lenses.iter().position(|l| {
                l.line == line
                    && l.command
                        .as_ref()
                        .is_some_and(|c| !c.command.is_empty() && c.title.trim() == title)
            }) else {
                return;
            };
            found
        };
        let list = state.list;
        self.code_lens_click(id, list, lens, window, cx);
    }
}

/// The pieces of a title: text and `$(icon)` codicons (an unknown icon name stays text).
fn pieces(title: &str) -> Vec<LensPiece> {
    code_lens::title_pieces(title)
        .into_iter()
        .map(|p| match p {
            TitlePiece::Text(t) => LensPiece::Text(t.into()),
            TitlePiece::Icon { name, spin } => match nv_icons::Icon::by_name(&name) {
                Some(icon) => LensPiece::Icon(icon),
                None => {
                    LensPiece::Text(format!("$({name}{})", if spin { "~spin" } else { "" }).into())
                }
            },
        })
        .collect()
}

/// Titles as plain text cells, separated.
fn plain_cells(titles: &[String]) -> Vec<LensCell> {
    let mut out = Vec::new();
    for (i, t) in titles.iter().enumerate() {
        if i > 0 {
            out.push(LensCell {
                pieces: vec![LensPiece::Text(code_lens::SEPARATOR.into())],
                action: None,
            });
        }
        out.push(LensCell {
            pieces: pieces(t),
            action: None,
        });
    }
    out
}

pub(crate) fn register_code_lens_commands(
    reg: &mut nv_command::Registry<crate::globals::AppHandler>,
) {
    reg.register(
        nv_command::CommandMeta {
            id: nv_command::CommandId("codelens.showLensesInCurrentLine"),
            title: "Show CodeLens Commands for Current Line",
            category: None,
        },
        std::rc::Rc::new(|_, _window, cx| {
            Workbench::update_active(cx, |wb, window, cx| {
                wb.code_lens_show_current_line(window, cx)
            })
        }),
    )
    .expect("unique");
}
