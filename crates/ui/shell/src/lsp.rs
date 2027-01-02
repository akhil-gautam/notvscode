//! Language servers for a window's documents: the window's [`LspHub`] learns about every
//! file document (open, edits, save, close), the servers' diagnostics go to the editors'
//! squiggles and the status bar's counts, their questions (`workspace/configuration`,
//! `workspace/applyEdit`) are answered from the settings and the open documents, and a
//! language whose server is not installed says so once in the status bar.
use crate::documents::{DocId, update_workbench};
use crate::navigation::SelectionSource;
use crate::workbench::Workbench;
use gpui::{App, Context, Global, Task, Window};
use nv_keymap::ContextKeys;
use nv_lsp::lsp::{self, ApplyWorkspaceEditResponse, ServerCapabilities};
use nv_lsp::{
    Counts, DiagnosticStore, HubConfig, HubEvent, LspHub, ProcessLauncher, Registry, SearchPath,
    ServerEvent, ServerId, ServerRequest,
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

/// How often servers without documents are looked for.
const IDLE_CHECK: std::time::Duration = std::time::Duration::from_secs(30);

/// How windows find and start language servers. Without it (after [`crate::init`] alone)
/// windows start none; the app sets the built-in table with [`enable_language_servers`],
/// tests a fake server.
pub struct LspConfig(pub HubConfig);
impl Global for LspConfig {}

/// Start the servers of [`Registry::builtin`] found on the search path, as child processes.
pub fn enable_language_servers(cx: &mut App) {
    cx.set_global(LspConfig(HubConfig {
        registry: Registry::builtin(),
        search: SearchPath::from_login_env(),
        launcher: Arc::new(ProcessLauncher),
    }));
}

/// The `editorHas*Provider` keys the default keymap reads, from the focused editor's server:
/// the keys of [`crate::lsp_providers::PROVIDERS`], in its order.
pub const PROVIDER_KEYS: [&str; 13] = {
    let mut keys = [""; 13];
    let mut i = 0;
    while i < keys.len() {
        keys[i] = crate::lsp_providers::PROVIDERS[i].key;
        i += 1;
    }
    keys
};

/// A window's language servers and the problems they reported.
pub struct LspState {
    pub hub: LspHub,
    /// What the hub asks about directories outside the workspace folder (Workspace Trust).
    pub(crate) root_trust: crate::trust::RootTrustState,
    pub diagnostics: DiagnosticStore,
    /// The documents the hub has, and the path it has each under.
    pub(crate) open: HashMap<DocId, PathBuf>,
    /// The servers whose program is not installed (each covers several languages).
    missing: HashSet<String>,
    /// The document whose Format Document waits for its server to finish starting.
    pub(crate) format_when_ready: Option<DocId>,
    /// Workspace edits from the servers and the editor features, one at a time.
    pub(crate) edits: crate::workspace_edit::EditQueue,
    /// Disk changes on their way to the servers.
    pub(crate) watch: crate::lsp_files::WatchState,
    _pump: Task<()>,
    _idle: Task<()>,
    /// The log poll, which runs only while a server does (see
    /// [`Workbench::lsp_pull_logs`]): no timer wakes a window that has no server.
    pub(crate) logs: Option<Task<()>>,
    /// Whether `logs` still polls (it ends itself when the last server has gone).
    pub(crate) log_polling: bool,
    /// How many times the log poll has looked at the servers' logs.
    pub(crate) log_polls: usize,
}

impl Drop for LspState {
    fn drop(&mut self) {
        self.hub.shutdown();
    }
}

impl LspState {
    /// The window's servers, when the app has a [`LspConfig`]; server events are handled
    /// by [`Workbench::on_server_event`].
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Workbench>) -> Option<Self> {
        let config = cx.try_global::<LspConfig>()?.0.clone();
        let mut hub = LspHub::new(config);
        // Blocked until the window's trust is known: a server runs what the workspace names.
        hub.set_trusted(false);
        // A server is rooted at a directory, and that directory's trust decides, not the
        // window's: closed until the shell has read the trust store.
        let root_trust = crate::trust::RootTrustState::default();
        let asked = root_trust.clone();
        hub.set_root_trust(Arc::new(move |dir: &Path| asked.allows(dir)));
        let rx = hub.server_events();
        let pump = cx.spawn_in(window, async move |this, cx| {
            while let Ok((id, event)) = rx.recv().await {
                let done = update_workbench(&this, cx, |wb, window, cx| {
                    wb.on_server_event(id, event, window, cx)
                })
                .await;
                if done.is_none() {
                    break;
                }
            }
        });
        // Servers nobody uses any more stop (see `LspHub::stop_idle`).
        let idle = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(IDLE_CHECK).await;
                let live = update_workbench(&this, cx, |wb, _, cx| {
                    if let Some(lsp) = &mut wb.lsp {
                        lsp.hub.stop_idle(Instant::now());
                    }
                    wb.lsp_drain(cx);
                })
                .await;
                if live.is_none() {
                    break;
                }
            }
        });
        Some(Self {
            hub,
            root_trust,
            diagnostics: DiagnosticStore::default(),
            open: HashMap::new(),
            missing: HashSet::new(),
            format_when_ready: None,
            edits: Default::default(),
            watch: Default::default(),
            _pump: pump,
            _idle: idle,
            logs: None,
            log_polling: false,
            log_polls: 0,
        })
    }
}

/// The owner id of a server instance's diagnostics.
fn owner(id: ServerId) -> String {
    format!("lsp{}", id.0)
}

/// The owner id of an extension's collection of problems.
fn ext_owner(collection: &str) -> String {
    format!("ext:{collection}")
}

/// The VS Code language id of a file: its language contribution, else the editor's.
pub(crate) fn language_id(path: &Path, editor: &nv_editor::Editor) -> String {
    nv_icon_theme::languages()
        .language_for_path(path)
        .unwrap_or(editor.language().id)
        .to_string()
}

fn severity(s: nv_lsp::Severity) -> nv_editor::Severity {
    match s {
        nv_lsp::Severity::Hint => nv_editor::Severity::Hint,
        nv_lsp::Severity::Info => nv_editor::Severity::Info,
        nv_lsp::Severity::Warning => nv_editor::Severity::Warning,
        nv_lsp::Severity::Error => nv_editor::Severity::Error,
    }
}

pub(crate) fn one_of<T>(c: &Option<lsp::OneOf<bool, T>>) -> bool {
    match c {
        Some(lsp::OneOf::Left(b)) => *b,
        Some(lsp::OneOf::Right(_)) => true,
        None => false,
    }
}

/// VS Code's providers for a server's capabilities, by `editorHas*Provider` key.
pub fn provider_keys(caps: Option<&ServerCapabilities>) -> [(&'static str, bool); 13] {
    crate::lsp_providers::PROVIDERS
        .each_ref()
        .map(|p| (p.key, caps.is_some_and(|c| (p.has)(c))))
}

impl Workbench {
    /// Tell the servers a file document is ready (loaded, or saved under a new path).
    pub(crate) fn lsp_open(&mut self, id: DocId, cx: &mut Context<Self>) {
        let Some(lsp) = &mut self.lsp else { return };
        let Some(doc) = self.documents.iter().find(|d| d.id == id) else {
            return;
        };
        let (Some(path), false) = (doc.path.clone(), doc.loading) else {
            return;
        };
        // Too large to sync: no server hears of it, and its edits are not tracked or copied.
        if doc.primary_view().read(cx).editor().rope().len_bytes() > nv_lsp::MAX_SYNC_BYTES {
            if let Some(old) = lsp.open.remove(&id) {
                lsp.hub.close(&old);
            }
            doc.for_each_editor(cx, |ed| ed.untrack_changes());
            return;
        }
        let (language, rope) = doc.primary_view().update(cx, |v, cx| {
            let language = language_id(&path, v.editor());
            v.update_editor(cx, |ed| {
                ed.track_changes();
                ed.take_changes();
            });
            (language, v.editor().rope().clone())
        });
        if let Some(old) = lsp.open.insert(id, path.clone())
            && old != path
        {
            lsp.hub.close(&old);
        }
        lsp.hub.open(&path, &language, &rope);
        self.exthost_opened(id, cx);
        self.lsp_drain(cx);
        self.show_diagnostics(&path, cx);
        self.semantic_tokens_request(id, cx);
        self.inlay_hints_restart(id, cx);
        self.code_lens_restart(id, cx);
        self.document_links_restart(id, cx);
        self.folding_provider_restart(id, cx);
    }

    /// Send a document's edits since the last call.
    pub(crate) fn lsp_changed(&mut self, id: DocId, cx: &mut Context<Self>) {
        let Some(lsp) = &mut self.lsp else { return };
        let Some(path) = lsp.open.get(&id).cloned() else {
            return;
        };
        let Some(doc) = self.documents.iter().find(|d| d.id == id) else {
            return;
        };
        let (changes, rope) = doc.primary_view().update(cx, |v, cx| {
            // The primary tracks the edits the other views made too, once it has caught up.
            v.catch_up(cx);
            let changes = v.update_editor(cx, |ed| ed.take_changes());
            (changes, v.editor().rope().clone())
        });
        let edited = !changes.is_empty();
        lsp.hub.change(&path, &changes, &rope);
        if edited {
            self.exthost_edited(id, &changes, &rope, cx);
            self.format_on_type_edited(id, &changes);
            self.semantic_tokens_changed(id, cx);
            self.inlay_hints_changed(id, &changes, cx);
            self.code_lens_changed(id, &changes, cx);
            self.document_links_changed(id, &changes, cx);
            self.folding_provider_changed(id, cx);
        }
    }

    /// The primary view changed hands: the new one tracks the edits from here on, and every
    /// other view stops (only the primary's log is sent). The hub holds the text as of the
    /// last `lsp_changed`, which is what the new primary has seen.
    pub(crate) fn lsp_retrack(&mut self, id: DocId, cx: &mut Context<Self>) {
        let followed = self.lsp.as_ref().is_some_and(|l| l.open.contains_key(&id));
        let Some(doc) = self.documents.iter().find(|d| d.id == id) else {
            return;
        };
        let primary = doc.primary_view().entity_id();
        for (_, view) in doc.views() {
            let primary_view = followed && view.entity_id() == primary;
            view.update(cx, |v, cx| {
                if primary_view {
                    v.catch_up(cx);
                }
                v.update_editor(cx, |ed| {
                    if primary_view {
                        ed.track_changes();
                        ed.take_changes();
                    } else {
                        ed.untrack_changes();
                    }
                });
            });
        }
    }

    /// A document was written; saved under a new path it opens again there.
    pub(crate) fn lsp_saved(&mut self, id: DocId, cx: &mut Context<Self>) {
        let Some(lsp) = &mut self.lsp else { return };
        let path = self
            .documents
            .iter()
            .find(|d| d.id == id)
            .and_then(|d| d.path.clone());
        if path.is_some() && lsp.open.get(&id) != path.as_ref() {
            self.lsp_open(id, cx);
        }
        let Some(lsp) = &mut self.lsp else { return };
        if let Some(path) = lsp.open.get(&id) {
            lsp.hub.save(path);
        }
        self.exthost_saved(id, cx);
    }

    /// Whether the window's language servers may start (`None`: it has none). For tests.
    #[doc(hidden)]
    pub fn language_servers_trusted(&self) -> Option<bool> {
        self.lsp.as_ref().map(|l| l.hub.is_trusted())
    }

    /// The folder opened or closed: servers restart for the new roots.
    pub(crate) fn lsp_folder_changed(&mut self, cx: &mut Context<Self>) {
        let mut removed = Vec::new();
        if let Some(lsp) = &mut self.lsp {
            lsp.hub.set_workspace(self.folder.clone());
            // The hub dropped the documents outside the new folder: their tabs stay as plain
            // text, and a later open of one asks the trust rules again.
            let dropped: std::collections::HashSet<_> = lsp
                .hub
                .take_dropped_documents()
                .into_iter()
                .map(|p| nv_fs::clean_path(&p))
                .collect();
            lsp.open.retain(|id, path| {
                let keep = !dropped.contains(&nv_fs::clean_path(path));
                if !keep {
                    removed.push(*id);
                }
                keep
            });
        }
        // No server hears their edits, so their editors stop recording them.
        for id in removed {
            self.exthost_closed(id);
            if let Some(doc) = self.documents.iter().find(|d| d.id == id) {
                doc.for_each_editor(cx, |ed| ed.untrack_changes());
            }
        }
        // The old servers' problems go now, not with the next server event.
        self.lsp_drain(cx);
        self.exthost.changed();
    }

    /// `workspace/didChangeConfiguration` to every running server (as vscode-languageclient
    /// does when a setting changes): those that pull ask `workspace/configuration` again.
    pub(crate) fn lsp_settings_changed(&self) {
        self.exthost_settings_changed();
        let Some(lsp) = &self.lsp else { return };
        for server in lsp.hub.servers() {
            server
                .server
                .notify::<lsp::notification::DidChangeConfiguration>(
                    lsp::DidChangeConfigurationParams {
                        settings: Default::default(),
                    },
                );
        }
    }

    /// A document closed.
    pub(crate) fn lsp_closed(&mut self, id: DocId) {
        if self.marker_nav.as_ref().is_some_and(|s| s.doc == id) {
            self.marker_nav = None;
        }
        if self.peek.as_ref().is_some_and(|s| s.doc == id) {
            self.peek = None;
        }
        self.hover.document_closed(id);
        self.semantic_tokens_closed(id);
        self.inlay_hints_closed(id);
        self.code_lens_closed(id);
        self.document_links_closed(id);
        self.folding_provider_closed(id);
        self.smart_select_closed(id);
        self.outline_document_closed(id);
        self.suggest_document_closed(id);
        self.rename_document_closed(id);
        self.parameter_hints_document_closed(id);
        self.code_action_document_closed(id);
        self.exthost_closed(id);
        let Some(lsp) = &mut self.lsp else { return };
        if let Some(path) = lsp.open.remove(&id) {
            lsp.hub.close(&path);
        }
    }

    /// `workbench.action.restartExtensionHost`: VS Code restarts every extension, so every
    /// language server; here every server restarts, a failed one included.
    pub fn restart_language_servers(&mut self, cx: &mut Context<Self>) {
        let Some(lsp) = &mut self.lsp else { return };
        lsp.hub.restart(None);
        self.lsp_drain(cx);
        self.exthost.restart();
    }

    pub(crate) fn on_server_event(
        &mut self,
        id: ServerId,
        event: ServerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(lsp) = &mut self.lsp else { return };
        let before = lsp.diagnostics.version();
        lsp.hub.handle(id, event, Instant::now());
        self.lsp_drain(cx);
        // Workspace edits the servers asked for start now that there is a window.
        self.pump_edits(window, cx);
        self.resume_format(window, cx);
        if self.diagnostics().is_some_and(|d| d.version() != before) {
            self.code_action_markers_changed(window, cx);
        }
    }

    pub(crate) fn lsp_drain(&mut self, cx: &mut Context<Self>) {
        self.lsp_pull_logs(cx);
        let Some(lsp) = &mut self.lsp else { return };
        let events = lsp.hub.take_events();
        if events.is_empty() {
            return;
        }
        // `None`: no refresh; `Some(keep)`: every document asks for its tokens again.
        let mut refresh: Option<bool> = None;
        for event in events {
            match event {
                HubEvent::Diagnostics {
                    path,
                    server_id,
                    diagnostics,
                    ..
                } => {
                    // No reveal here: `onDidChangeModel`'s `autoReveal` (1.143.0 WB 17318256)
                    // needs `isCurrentResourceGotAddedToMarkersData` (WB 17319308), which reads
                    // the model after the change and so is false when the active file gains
                    // problems (true only when they all went, and that reveal does nothing).
                    if let Some(lsp) = &mut self.lsp {
                        lsp.diagnostics.set(&path, &owner(server_id), &diagnostics);
                    }
                    self.show_diagnostics(&path, cx);
                    self.markers_changed(cx);
                }
                HubEvent::Stopped { server_id } => {
                    let changed = match &mut self.lsp {
                        Some(lsp) => lsp.diagnostics.remove_owner(&owner(server_id)),
                        None => Vec::new(),
                    };
                    for path in changed {
                        self.show_diagnostics(&path, cx);
                    }
                    self.markers_changed(cx);
                }
                HubEvent::Missing { language, server } => {
                    tracing::info!(%language, %server, "language server not installed");
                    if let Some(lsp) = &mut self.lsp {
                        lsp.missing.insert(server);
                    }
                }
                HubEvent::Started { server } => {
                    if let Some(lsp) = &mut self.lsp {
                        lsp.missing.remove(&server);
                    }
                }
                HubEvent::Failed { server, message } => {
                    tracing::warn!(%server, %message, "language server failed");
                    self.show_error(message);
                }
                HubEvent::ShowMessage { server, params } => {
                    tracing::info!(%server, kind = ?params.typ, "{}", params.message);
                    self.lsp_show_message(&server, params.typ, &params.message, cx);
                }
                HubEvent::Request { server, request } => self.answer(&server, request),
                // A new or restarted server knows no earlier result.
                HubEvent::CapabilitiesChanged => {
                    refresh = Some(false);
                    self.outline_servers_changed(cx);
                    self.inlay_hints_restart_all(cx);
                    self.code_lens_restart_all(cx);
                    self.document_links_restart_all(cx);
                    self.folding_provider_restart_all(cx);
                }
                HubEvent::Refresh { method, .. } => {
                    if method == "workspace/semanticTokens/refresh" {
                        refresh = Some(refresh.unwrap_or(true));
                    }
                    if method == "workspace/inlayHint/refresh" {
                        self.inlay_hints_refresh(cx);
                    }
                    if method == "workspace/foldingRange/refresh" {
                        self.folding_provider_refresh(cx);
                    }
                    if method == "workspace/codeLens/refresh" {
                        self.code_lens_refresh(cx);
                    }
                }
            }
        }
        if let Some(keep) = refresh {
            self.semantic_tokens_refresh(keep, cx);
        }
        cx.notify();
    }

    fn answer(&mut self, server: &str, request: ServerRequest) {
        match request {
            ServerRequest::Configuration(params, reply) => {
                let values = params
                    .items
                    .iter()
                    .map(|item| {
                        item.section
                            .as_deref()
                            .and_then(|s| self.settings.value(s))
                            .unwrap_or_default()
                    })
                    .collect();
                reply.send(values);
            }
            ServerRequest::ApplyEdit(params, reply) => {
                let label = params.label.as_deref().unwrap_or("");
                tracing::debug!(%server, label, "workspace edit");
                let respond = move |result: Result<(), String>| {
                    reply.send(ApplyWorkspaceEditResponse {
                        applied: result.is_ok(),
                        failure_reason: result.err(),
                        failed_change: None,
                    })
                };
                match (nv_lsp::workspace_edit_changes(&params.edit), &mut self.lsp) {
                    (Ok(changes), Some(lsp)) => lsp
                        .edits
                        .push(changes, Box::new(move |_, result, _, _| respond(result))),
                    (Err(err), _) => respond(Err(err.to_string())),
                    (_, None) => respond(Err("no language server is running".into())),
                }
            }
            // No notifications yet: the request gets its default answer (no action).
            ServerRequest::ShowMessage(params, _) => {
                tracing::info!(%server, "{}", params.message);
            }
        }
    }

    /// Show the diagnostics of `path` in its editors.
    fn show_diagnostics(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(lsp) = &self.lsp else { return };
        for doc in &self.documents {
            if doc.path.as_deref() != Some(path) && doc.key.as_deref() != Some(path) {
                continue;
            }
            let markers = lsp.diagnostics.markers(path);
            // Decorations are one shared array per document: convert and decorate once,
            // then only ask the other views to repaint from the shared store.
            let rope = doc.primary_view().read(cx).editor().rope().clone();
            let diagnostics: Vec<nv_editor::Diagnostic> = markers
                .iter()
                .map(|m| nv_editor::Diagnostic {
                    range: nv_lsp::to_byte_range(&rope, &m.range),
                    severity: severity(m.severity),
                    unnecessary: m.unnecessary,
                    deprecated: m.deprecated,
                })
                .collect();
            let mut set = false;
            doc.for_each_view(cx, |v, cx| {
                if !set {
                    set = true;
                    v.set_diagnostics(&diagnostics, cx);
                } else {
                    cx.notify();
                }
            });
        }
    }

    /// The problems an extension's collection `owner` now has in `path`.
    pub(crate) fn exthost_problems(
        &mut self,
        path: &Path,
        owner: &str,
        problems: &[lsp::Diagnostic],
        cx: &mut Context<Self>,
    ) {
        if let Some(lsp) = &mut self.lsp {
            lsp.diagnostics.set(path, &ext_owner(owner), problems);
        }
        self.show_diagnostics(path, cx);
    }

    /// An extension's collection of problems is gone.
    pub(crate) fn exthost_problems_gone(&mut self, owner: &str, cx: &mut Context<Self>) {
        let Some(lsp) = &mut self.lsp else { return };
        for path in lsp.diagnostics.remove_owner(&ext_owner(owner)) {
            self.show_diagnostics(&path, cx);
        }
        self.markers_changed(cx);
        cx.notify();
    }

    /// After a round of changes to extensions' problems.
    pub(crate) fn exthost_problems_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.markers_changed(cx);
        self.code_action_markers_changed(window, cx);
        cx.notify();
    }

    /// The problems of every file (the status bar's counts).
    pub fn problem_counts(&self) -> Counts {
        self.lsp
            .as_ref()
            .map(|l| l.diagnostics.counts())
            .unwrap_or_default()
    }

    /// The diagnostics store (Problems, F8), if language servers run in this window.
    pub fn diagnostics(&self) -> Option<&DiagnosticStore> {
        self.lsp.as_ref().map(|l| &l.diagnostics)
    }

    /// Whether the document's server is still starting.
    pub fn server_starting(&self, id: DocId) -> bool {
        self.lsp
            .as_ref()
            .and_then(|l| Some(l.hub.is_starting(l.open.get(&id)?)))
            .unwrap_or(false)
    }

    /// Format Document waited for a starting server: now it runs, or says there is no
    /// formatter if the server did not come up.
    fn resume_format(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.lsp.as_ref().and_then(|l| l.format_when_ready) else {
            return;
        };
        if self.server_starting(id) {
            return;
        }
        if let Some(lsp) = &mut self.lsp {
            lsp.format_when_ready = None;
        }
        if self.active_document().is_some_and(|d| d.id == id) {
            self.format_document(window, cx);
        }
    }

    /// The initialized server of a document, with its capabilities.
    pub fn server_for(&self, id: DocId) -> Option<nv_lsp::ServerRef<'_>> {
        let lsp = self.lsp.as_ref()?;
        lsp.hub.server_for(lsp.open.get(&id)?)
    }

    /// Whether document `id`'s server runs `command` for `workspace/executeCommand`, from its
    /// static capabilities or a registration.
    pub(crate) fn server_executes(&self, id: DocId, command: &str) -> bool {
        let (Some(server), Some((uri, language))) = (self.server_for(id), self.lsp_identity(id))
        else {
            return false;
        };
        server
            .capabilities
            .execute_command_provider
            .as_ref()
            .is_some_and(|p| p.commands.iter().any(|c| c == command))
            || server.server.with_registrations(|r| {
                r.options("workspace/executeCommand", &uri, &language)
                    .and_then(|o| o["commands"].as_array())
                    .is_some_and(|c| c.iter().any(|c| c == command))
            })
    }

    /// The LSP version the hub has for a document (what the server last heard).
    pub fn document_version(&self, id: DocId) -> Option<i32> {
        let lsp = self.lsp.as_ref()?;
        Some(lsp.hub.document(lsp.open.get(&id)?)?.version)
    }

    /// Open `path` (a preview unless `pin`) and select `range` once its text is there, in
    /// the middle of the editor if it is out of view.
    pub(crate) fn reveal_lsp_range(
        &mut self,
        path: PathBuf,
        range: lsp::Range,
        pin: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reveal_lsp_range_as(path, range, pin, SelectionSource::Navigation, window, cx)
    }

    /// [`Workbench::reveal_lsp_range`] with the history's reason for the selection: a jump
    /// (definitions, references, symbols) also keeps where it came from.
    pub(crate) fn reveal_lsp_range_as(
        &mut self,
        path: PathBuf,
        range: lsp::Range,
        pin: bool,
        source: SelectionSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_lsp_source = source;
        self.pending_lsp_selection = Some((path.clone(), range));
        self.preserve_focus = !pin;
        let mode = if pin {
            nv_workspace::OpenMode::Pinned
        } else {
            nv_workspace::OpenMode::Preview
        };
        self.open_path_with(path, mode, window, cx);
        self.apply_pending_lsp_selection(cx);
    }

    /// Select the range [`Workbench::reveal_lsp_range`] asked for, once its file is the
    /// active editor and loaded.
    pub(crate) fn apply_pending_lsp_selection(&mut self, cx: &mut Context<Self>) {
        let Some((path, view)) = self
            .active_document()
            .filter(|d| !d.loading)
            .and_then(|d| Some((d.path.clone()?, d.cursor_view().clone())))
        else {
            return;
        };
        if self
            .pending_lsp_selection
            .as_ref()
            .is_none_or(|(p, _)| *p != path)
        {
            return;
        }
        let Some((_, range)) = self.pending_lsp_selection.take() else {
            return;
        };
        self.with_selection_source(self.pending_lsp_source, cx);
        view.update(cx, |v, cx| {
            v.update_editor(cx, |e| {
                let bytes = nv_lsp::to_byte_range(&e.rope(), &range);
                e.select_and_reveal(bytes);
            })
        });
    }

    /// The status bar's notice while the active editor's language has no installed server.
    pub fn lsp_notice(&self, cx: &App) -> Option<String> {
        let lsp = self.lsp.as_ref()?;
        let doc = self.active_document()?;
        let path = doc.path.as_deref()?;
        let language = language_id(path, doc.primary_view().read(cx).editor());
        let server = lsp.hub.server_name(&language)?;
        if !lsp.missing.contains(server) {
            return None;
        }
        Some(format!(
            "{server} is not installed: {} has syntax highlighting only",
            doc.primary_view().read(cx).editor().language().name
        ))
    }

    /// The focused editor's `editorHas*Provider` keys.
    pub(crate) fn write_lsp_context(&self, id: DocId, keys: &mut ContextKeys, cx: &App) {
        // The server and the document's identity once, the registrations under one lock.
        let server = self.server_for(id);
        let caps = server.as_ref().map(|s| s.capabilities);
        let keys_now = match (server, self.lsp_identity(id)) {
            (Some(s), Some((uri, language))) => s.server.with_registrations(|r| {
                crate::lsp_providers::provider_keys_with(caps, |m| r.has(m, &uri, &language))
            }),
            _ => crate::lsp_providers::provider_keys_with(caps, |_| false),
        };
        let offered = self.exthost_offers(id, cx);
        for (key, value) in keys_now {
            keys.set_bool(key, value || offered.contains(&key));
        }
        // Snippets act as a completion provider whenever snippets exist for the active language
        // and are not disabled by settings, so Ctrl+Space triggers suggest even without an LSP.
        if keys.get(PROVIDER_KEYS[1]) != Some(&nv_keymap::Value::Bool(true))
            && let Some(doc) = self.doc(id)
        {
            let lang = doc.cursor_view().read(cx).editor().language().id;
            let suggest = self.settings.for_language(lang).editor.suggest.clone();
            if suggest.snippet_suggestions != nv_settings::SnippetSuggestions::None
                && suggest.show_snippets
                && !crate::snippets::snippets_for_language_and_path(
                    cx,
                    lang,
                    self.folder.as_deref(),
                    doc.path.as_deref(),
                    false,
                )
                .is_empty()
            {
                keys.set_bool(PROVIDER_KEYS[1], true);
            }
        }
    }
}

pub(crate) fn register_lsp_commands(reg: &mut nv_command::Registry<crate::globals::AppHandler>) {
    reg.register(
        crate::commands::meta(
            "workbench.action.restartExtensionHost",
            "Restart Extension Host",
            "Developer",
        ),
        std::rc::Rc::new(|_, _window, cx| {
            Workbench::update_active(cx, |wb, _, cx| wb.restart_language_servers(cx))
        }),
    )
    .expect("unique");
}
