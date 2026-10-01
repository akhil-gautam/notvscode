//! Language servers for a window's documents: the window's [`LspHub`] learns about every
//! file document (open, edits, save, close), the servers' diagnostics go to the editors'
//! squiggles and the status bar's counts, their questions (`workspace/configuration`,
//! `workspace/applyEdit`) are answered from the settings and the open documents, and a
//! language whose server is not installed says so once in the status bar.
use crate::documents::{DocId, update_workbench};
use crate::workbench::Workbench;
use gpui::{App, Context, Global, Task, Window};
use nv_keymap::ContextKeys;
use nv_lsp::lsp::{self, ApplyWorkspaceEditResponse, ServerCapabilities};
use nv_lsp::{
    Counts, DiagnosticStore, HubConfig, HubEvent, LspHub, ProcessLauncher, Registry, SearchPath,
    ServerEvent, ServerId, ServerRequest,
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

/// How windows find and start language servers. Without it (after [`crate::init`] alone)
/// windows start none; the app sets the built-in table with [`enable_language_servers`],
/// tests a fake server.
pub struct LspConfig(pub HubConfig);
impl Global for LspConfig {}

/// Start the servers of [`Registry::builtin`] found on the search path, as child processes.
pub fn enable_language_servers(cx: &mut App) {
    cx.set_global(LspConfig(HubConfig {
        registry: Registry::builtin(),
        search: SearchPath::from_env(),
        launcher: Arc::new(ProcessLauncher),
    }));
}

/// The `editorHas*Provider` keys the default keymap reads, from the focused editor's server.
pub const PROVIDER_KEYS: [&str; 9] = [
    "editorHasCodeActionsProvider",
    "editorHasCompletionItemProvider",
    "editorHasDefinitionProvider",
    "editorHasDocumentFormattingProvider",
    "editorHasDocumentSelectionFormattingProvider",
    "editorHasImplementationProvider",
    "editorHasReferenceProvider",
    "editorHasRenameProvider",
    "editorHasSignatureHelpProvider",
];

/// A window's language servers and the problems they reported.
pub struct LspState {
    pub hub: LspHub,
    pub diagnostics: DiagnosticStore,
    /// The documents the hub has, and the path it has each under.
    open: HashMap<DocId, PathBuf>,
    /// Languages whose server is not installed, and that server's name.
    missing: HashMap<String, String>,
    _pump: Task<()>,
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
        let hub = LspHub::new(config);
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
        Some(Self {
            hub,
            diagnostics: DiagnosticStore::default(),
            open: HashMap::new(),
            missing: HashMap::new(),
            _pump: pump,
        })
    }
}

/// The owner id of a server instance's diagnostics.
fn owner(id: ServerId) -> String {
    format!("lsp{}", id.0)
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

fn one_of<T>(c: &Option<lsp::OneOf<bool, T>>) -> bool {
    match c {
        Some(lsp::OneOf::Left(b)) => *b,
        Some(lsp::OneOf::Right(_)) => true,
        None => false,
    }
}

/// VS Code's providers for a server's capabilities, by `editorHas*Provider` key.
pub fn provider_keys(caps: Option<&ServerCapabilities>) -> [(&'static str, bool); 9] {
    use lsp::{
        CodeActionProviderCapability as CodeAction,
        ImplementationProviderCapability as Implementation,
    };
    let Some(c) = caps else {
        return PROVIDER_KEYS.map(|k| (k, false));
    };
    let range_formatting = one_of(&c.document_range_formatting_provider);
    [
        (
            PROVIDER_KEYS[0],
            match &c.code_action_provider {
                Some(CodeAction::Simple(b)) => *b,
                Some(CodeAction::Options(_)) => true,
                None => false,
            },
        ),
        (PROVIDER_KEYS[1], c.completion_provider.is_some()),
        (PROVIDER_KEYS[2], one_of(&c.definition_provider)),
        // VS Code: a document or a range formatter formats the document.
        (
            PROVIDER_KEYS[3],
            one_of(&c.document_formatting_provider) || range_formatting,
        ),
        (PROVIDER_KEYS[4], range_formatting),
        (
            PROVIDER_KEYS[5],
            match &c.implementation_provider {
                Some(Implementation::Simple(b)) => *b,
                Some(_) => true,
                None => false,
            },
        ),
        (PROVIDER_KEYS[6], one_of(&c.references_provider)),
        (PROVIDER_KEYS[7], one_of(&c.rename_provider)),
        (PROVIDER_KEYS[8], c.signature_help_provider.is_some()),
    ]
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
        let (language, rope) = doc.view.update(cx, |v, cx| {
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
        self.lsp_drain(cx);
        self.show_diagnostics(&path, cx);
        self.semantic_tokens_request(id, cx);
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
        let (changes, rope) = doc.view.update(cx, |v, cx| {
            let changes = v.update_editor(cx, |ed| ed.take_changes());
            (changes, v.editor().rope().clone())
        });
        let edited = !changes.is_empty();
        lsp.hub.change(&path, &changes, &rope);
        if edited {
            self.semantic_tokens_changed(id, cx);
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
    }

    /// The folder opened or closed: servers restart for the new roots.
    pub(crate) fn lsp_folder_changed(&mut self) {
        if let Some(lsp) = &mut self.lsp {
            lsp.hub.set_workspace(self.folder.clone());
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
        self.semantic_tokens_closed(id);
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
        if self.diagnostics().is_some_and(|d| d.version() != before) {
            self.code_action_markers_changed(window, cx);
        }
    }

    fn lsp_drain(&mut self, cx: &mut Context<Self>) {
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
                        lsp.missing.insert(language, server);
                    }
                }
                HubEvent::Failed { server, message } => {
                    tracing::warn!(%server, %message, "language server failed");
                    self.show_error(message);
                }
                HubEvent::ShowMessage { server, params } => {
                    tracing::info!(%server, kind = ?params.typ, "{}", params.message);
                    if params.typ == lsp::MessageType::ERROR {
                        self.show_error(format!("{server}: {}", params.message));
                    }
                }
                HubEvent::Request { server, request } => self.answer(&server, request, cx),
                // A new or restarted server knows no earlier result.
                HubEvent::CapabilitiesChanged => refresh = Some(false),
                HubEvent::Refresh { method, .. } => {
                    if method == "workspace/semanticTokens/refresh" {
                        refresh = Some(refresh.unwrap_or(true));
                    }
                }
            }
        }
        if let Some(keep) = refresh {
            self.semantic_tokens_refresh(keep, cx);
        }
        cx.notify();
    }

    fn answer(&mut self, server: &str, request: ServerRequest, cx: &mut Context<Self>) {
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
                let result = self.apply_workspace_edit(&params.edit, cx);
                reply.send(ApplyWorkspaceEditResponse {
                    applied: result.is_ok(),
                    failure_reason: result.err(),
                    failed_change: None,
                });
            }
            // No notifications yet: the request gets its default answer (no action).
            ServerRequest::ShowMessage(params, _) => {
                tracing::info!(%server, "{}", params.message);
            }
        }
    }

    /// Apply a server's workspace edit: open documents change in their editors (one undo
    /// step each); other files are changed on disk, as VS Code does for a refactoring with
    /// `files.refactoring.autoSave` on (its default).
    pub fn apply_workspace_edit(
        &mut self,
        edit: &lsp::WorkspaceEdit,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let files = nv_lsp::workspace_edit_documents(edit).map_err(|e| e.to_string())?;
        // Check every open document first, so a refusal changes nothing.
        let mut targets = Vec::new();
        for file in &files {
            let doc = self
                .documents
                .iter()
                .find(|d| {
                    d.path.as_deref() == Some(&file.path) || d.key.as_deref() == Some(&file.path)
                })
                .filter(|d| !d.loading)
                .map(|d| (d.id, d.view.clone()));
            if let Some((id, view)) = &doc {
                if view.read(cx).editor().options.read_only {
                    return Err(format!(
                        "{}: cannot edit in read-only editor",
                        file.path.display()
                    ));
                }
                if let Some(expected) = file.version {
                    // What the server heard last must include the user's latest typing.
                    self.lsp_changed(*id, cx);
                    if self
                        .document_version(*id)
                        .is_some_and(|current| current != expected)
                    {
                        return Err(format!(
                            "{} has changed in the meantime",
                            nv_lsp::path_to_uri(&file.path).as_str()
                        ));
                    }
                }
            }
            targets.push(doc);
        }
        for (file, doc) in files.into_iter().zip(targets) {
            match doc {
                Some((id, view)) => {
                    let result = view.update(cx, |v, cx| {
                        v.update_editor(cx, |ed| {
                            let byte_edits = nv_lsp::text_edits(ed.rope(), &file.edits);
                            ed.apply_edits(&byte_edits)
                        })
                    });
                    result.map_err(|e| format!("{}: {e}", file.path.display()))?;
                    // The server hears of the edit before it hears the edit was applied.
                    self.lsp_changed(id, cx);
                }
                None => write_edits(&file.path, &file.edits)?,
            }
        }
        Ok(())
    }

    /// Show the diagnostics of `path` in its editors.
    fn show_diagnostics(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(lsp) = &self.lsp else { return };
        for doc in &self.documents {
            if doc.path.as_deref() != Some(path) && doc.key.as_deref() != Some(path) {
                continue;
            }
            let markers = lsp.diagnostics.markers(path);
            doc.view.update(cx, |v, cx| {
                let rope = v.editor().rope().clone();
                let diagnostics: Vec<nv_editor::Diagnostic> = markers
                    .iter()
                    .map(|m| nv_editor::Diagnostic {
                        range: nv_lsp::to_byte_range(&rope, &m.range),
                        severity: severity(m.severity),
                        unnecessary: m.unnecessary,
                        deprecated: m.deprecated,
                    })
                    .collect();
                v.set_diagnostics(&diagnostics, cx);
            });
        }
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

    /// The initialized server of a document, with its capabilities.
    pub fn server_for(&self, id: DocId) -> Option<nv_lsp::ServerRef<'_>> {
        let lsp = self.lsp.as_ref()?;
        lsp.hub.server_for(lsp.open.get(&id)?)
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
            .and_then(|d| Some((d.path.clone()?, d.view.clone())))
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
        view.update(cx, |v, cx| {
            v.update_editor(cx, |e| {
                let bytes = nv_lsp::to_byte_range(e.rope(), &range);
                e.select_and_reveal(bytes);
            })
        });
    }

    /// The status bar's notice while the active editor's language has no installed server.
    pub fn lsp_notice(&self, cx: &App) -> Option<String> {
        let lsp = self.lsp.as_ref()?;
        let doc = self.active_document()?;
        let path = doc.path.as_deref()?;
        let language = language_id(path, doc.view.read(cx).editor());
        let server = lsp.missing.get(&language)?;
        Some(format!(
            "{server} is not installed: {} has syntax highlighting only",
            doc.view.read(cx).editor().language().name
        ))
    }

    /// The focused editor's `editorHas*Provider` keys.
    pub(crate) fn write_lsp_context(&self, id: DocId, keys: &mut ContextKeys) {
        let caps = self.server_for(id).map(|s| s.capabilities);
        for (key, value) in provider_keys(caps) {
            keys.set_bool(key, value);
        }
        keys.set_bool(
            "markersNavigationVisible",
            self.markers_navigation_visible(id),
        );
    }
}

/// Apply `edits` to a file on disk (not open in an editor).
fn write_edits(path: &Path, edits: &[lsp::TextEdit]) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("{}: {e}", path.display());
    let text = std::fs::read_to_string(path).map_err(fail)?;
    let rope = nv_text::Rope::from_str(&text);
    let result =
        nv_lsp::apply_text_edits(&rope, edits).map_err(|e| format!("{}: {e}", path.display()))?;
    std::fs::write(path, result).map_err(fail)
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
