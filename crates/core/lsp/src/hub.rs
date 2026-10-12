//! Every language server of a window and the documents they see. The owner reports what
//! happens to documents (open, edits, save, close) and passes on the servers' events; the
//! hub starts a server the first time a document of its language opens, keeps each server's
//! copy of every document in step, restarts a crashed server the way vscode-languageclient
//! does, and turns the rest into [`HubEvent`]s for the owner.
use crate::client::{LanguageServer, ServerEvent, ServerId, ServerRequest, StartOptions};
use crate::launch::Launcher;
use crate::registry::{Registry, SearchPath};
use crate::sync::content_changes;
use crate::uri::{path_to_uri, uri_to_path};
use crate::watch::{FileChangeKind, Watchers, did_change_watched_files};
use lsp_types::{
    Diagnostic, DidChangeTextDocumentParams, DidCloseTextDocumentParams, DidOpenTextDocumentParams,
    DidSaveTextDocumentParams, MessageType, ServerCapabilities, ShowMessageParams,
    TextDocumentContentChangeEvent, TextDocumentIdentifier, TextDocumentItem,
    TextDocumentSyncCapability, TextDocumentSyncKind, TextDocumentSyncSaveOptions, Uri,
    VersionedTextDocumentIdentifier,
    notification::{
        DidChangeTextDocument, DidChangeWatchedFiles, DidCloseTextDocument, DidOpenTextDocument,
        DidSaveTextDocument,
    },
};
use nv_text::{ChangeSet, Rope};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

/// How long a server with no open document keeps running. Neither VS Code nor the
/// specification has a value (a language client runs until its extension stops it), so
/// this is the app's own: five minutes.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// The largest document a server is told about: VS Code's `_MODEL_SYNC_LIMIT` (50 MiB),
/// past which `isTooLargeForSyncing` keeps the model from the extension host. It is decided
/// when the document opens, so such a document is never copied for a server either.
pub const MAX_SYNC_BYTES: usize = 50 * 1024 * 1024;

/// vscode-languageclient's default error handler restarts a crashed server this many times
/// ...
pub const MAX_RESTARTS: usize = 4;
/// ... within this window; one more crash in it and the server stays down.
pub const RESTART_WINDOW: Duration = Duration::from_secs(3 * 60);

/// How the hub finds and starts servers.
#[derive(Clone)]
pub struct HubConfig {
    pub registry: Registry,
    pub search: SearchPath,
    pub launcher: Arc<dyn Launcher>,
}

impl std::fmt::Debug for HubConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HubConfig")
            .field("registry", &self.registry)
            .field("search", &self.search)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub enum HubEvent {
    /// A server's diagnostics for one file (they replace that server's earlier ones).
    Diagnostics {
        path: PathBuf,
        server: String,
        server_id: ServerId,
        version: Option<i32>,
        diagnostics: Vec<Diagnostic>,
    },
    /// A server asks the owner something; dropping the reply answers with the default.
    Request {
        server: String,
        request: ServerRequest,
    },
    /// A server became ready or went away: what the documents' servers can do changed.
    CapabilitiesChanged,
    /// A server stopped or crashed: its diagnostics go.
    Stopped { server_id: ServerId },
    /// A document's language has a server, but its program is not installed. Sent once per
    /// server.
    Missing { language: String, server: String },
    /// A server that was reported missing has started (it was installed since).
    Started { server: String },
    /// A server failed to start or crashed too often and will not be started again until
    /// it is restarted by hand.
    Failed { server: String, message: String },
    ShowMessage {
        server: String,
        params: ShowMessageParams,
    },
    /// `workspace/semanticTokens/refresh` and its siblings.
    Refresh { server: String, method: String },
}

/// The hub's copy of an open document.
#[derive(Clone, Debug)]
pub struct Document {
    pub uri: Uri,
    pub language: String,
    /// The LSP version: 1 when opened, one more per [`LspHub::change`].
    pub version: i32,
    pub text: Rope,
    server: Option<ServerId>,
    /// `didOpen` was sent to `server`.
    opened: bool,
}

#[derive(Debug)]
enum State {
    Starting,
    Running(Box<ServerCapabilities>),
}

#[derive(Debug)]
struct Instance {
    spec: usize,
    root: PathBuf,
    server: LanguageServer,
    state: State,
    /// Times of recent crashes (vscode-languageclient's `restarts`).
    crashes: Vec<Instant>,
    /// Since when no document uses the server (see [`LspHub::stop_idle`]).
    idle_since: Option<Instant>,
    /// How much of the server's log the owner has taken (see [`LspHub::take_logs`]).
    log_cursor: u64,
    /// The compiled watchers, for the generation of the registrations they came from.
    watch: Option<(u64, Watchers)>,
}

/// A line a server logged: its stderr (no level) or a `window/logMessage`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerLog {
    pub server: String,
    pub level: Option<MessageType>,
    pub text: String,
}

/// What `textDocumentSync` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sync {
    open_close: bool,
    change: TextDocumentSyncKind,
    /// `Some(include_text)` when the server wants `didSave`.
    save: Option<bool>,
}

fn sync_of(caps: &ServerCapabilities) -> Sync {
    match &caps.text_document_sync {
        None => Sync {
            open_close: false,
            change: TextDocumentSyncKind::NONE,
            save: None,
        },
        Some(TextDocumentSyncCapability::Kind(kind)) => Sync {
            open_close: *kind != TextDocumentSyncKind::NONE,
            change: *kind,
            save: (*kind != TextDocumentSyncKind::NONE).then_some(false),
        },
        Some(TextDocumentSyncCapability::Options(o)) => Sync {
            open_close: o.open_close.unwrap_or(false),
            change: o.change.unwrap_or(TextDocumentSyncKind::NONE),
            save: match &o.save {
                None => None,
                Some(TextDocumentSyncSaveOptions::Supported(b)) => b.then_some(false),
                Some(TextDocumentSyncSaveOptions::SaveOptions(s)) => {
                    Some(s.include_text.unwrap_or(false))
                }
            },
        },
    }
}

/// A running server and what it can do.
#[derive(Clone, Copy, Debug)]
pub struct ServerRef<'a> {
    pub server: &'a LanguageServer,
    pub capabilities: &'a ServerCapabilities,
}

/// Whether a directory outside the workspace folder is trusted (Workspace Trust): the shell
/// answers from the trust store.
pub type RootTrust = Arc<dyn Fn(&Path) -> bool + Send + std::marker::Sync>;

type EventSender = async_channel::Sender<(ServerId, ServerEvent)>;
type EventReceiver = async_channel::Receiver<(ServerId, ServerEvent)>;

pub struct LspHub {
    config: HubConfig,
    workspace: Option<PathBuf>,
    tx: EventSender,
    rx: EventReceiver,
    next_id: u64,
    servers: Vec<Instance>,
    documents: HashMap<PathBuf, Document>,
    /// Servers (spec, root) that failed and are not started again until a restart.
    failed: HashSet<(usize, PathBuf)>,
    /// Specs whose missing program was reported.
    missing: HashSet<usize>,
    /// A thread waits for the login environment, to tell the hub when it is there.
    awaiting_env: bool,
    /// Workspace Trust: while `false` no server starts (a server runs code the workspace
    /// names). A bare hub trusts; the shell distrusts it until the window is decided.
    trusted: bool,
    /// Whether a directory outside the workspace folder is trusted. A bare hub follows
    /// `trusted`; the shell asks the trust store.
    root_trust: Option<RootTrust>,
    /// Documents `set_workspace` dropped, for the owner to forget.
    dropped: Vec<PathBuf>,
    events: Vec<HubEvent>,
    /// The last log lines of servers that went away, until the owner takes them.
    left_logs: Vec<ServerLog>,
}

impl std::fmt::Debug for LspHub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LspHub")
            .field("workspace", &self.workspace)
            .field("servers", &self.servers)
            .field("documents", &self.documents.len())
            .finish_non_exhaustive()
    }
}

impl LspHub {
    pub fn new(config: HubConfig) -> Self {
        let (tx, rx) = async_channel::unbounded();
        Self {
            config,
            workspace: None,
            tx,
            rx,
            next_id: 1,
            servers: Vec::new(),
            documents: HashMap::new(),
            failed: HashSet::new(),
            missing: HashSet::new(),
            awaiting_env: false,
            trusted: true,
            root_trust: None,
            dropped: Vec::new(),
            events: Vec::new(),
            left_logs: Vec::new(),
        }
    }

    /// The servers' events; pass each to [`LspHub::handle`].
    pub fn server_events(&self) -> EventReceiver {
        self.rx.clone()
    }

    /// The workspace folder: files inside it share one server per language, rooted there.
    /// Files outside it share another, rooted at the folder of the first. When it changes, every
    /// server stops and the documents open again in servers for the new roots (VS Code
    /// starts a new extension host for another folder).
    ///
    /// The documents outside the new folder are dropped (see [`LspHub::take_dropped_documents`]):
    /// their folders' trust was decided for another window, and VS Code reloads the window
    /// here, so no tab of the old folder survives.
    pub fn set_workspace(&mut self, folder: Option<PathBuf>) {
        // Named like the documents are, so `/a/../b` is the folder `/b`.
        let folder = folder.map(|f| clean(&f));
        if self.workspace == folder {
            return;
        }
        self.workspace = folder;
        if self.servers.is_empty() && self.documents.is_empty() {
            return;
        }
        self.shutdown();
        self.failed.clear();
        let workspace = self.workspace.clone();
        let mut outside: Vec<PathBuf> = self
            .documents
            .keys()
            .filter(|p| !workspace.as_ref().is_some_and(|ws| p.starts_with(ws)))
            .cloned()
            .collect();
        for path in &outside {
            self.documents.remove(path);
        }
        self.dropped.append(&mut outside);
        let docs: Vec<(PathBuf, String)> = self
            .documents
            .iter()
            .map(|(p, d)| (p.clone(), d.language.clone()))
            .collect();
        for (path, language) in docs {
            let server = self.server_of(&path, &language);
            if let Some(doc) = self.documents.get_mut(&path) {
                doc.server = server;
            }
        }
        self.events.push(HubEvent::CapabilitiesChanged);
    }

    /// The paths of the documents [`LspHub::set_workspace`] dropped since the last call.
    pub fn take_dropped_documents(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.dropped)
    }

    /// How the hub learns which directories outside the workspace folder are trusted. Call
    /// [`LspHub::recheck_roots`] when the answer may have changed.
    pub fn set_root_trust(&mut self, trust: RootTrust) {
        self.root_trust = Some(trust);
        self.recheck_roots();
    }

    /// Whether a server may be rooted at `root`: the workspace folder follows the window's
    /// trust; any other directory is asked of the root trust (a bare hub: the window's).
    fn root_allowed(&self, root: &Path) -> bool {
        if self.workspace.as_deref() == Some(root) {
            return self.trusted;
        }
        self.dir_trusted(root)
    }

    /// Whether `dir` outside the workspace folder is trusted. A restricted window starts no
    /// language server at all, not even for a trusted folder (as VS Code's Restricted Mode
    /// runs no extension that has not declared untrusted support).
    fn dir_trusted(&self, dir: &Path) -> bool {
        self.trusted && self.root_trust.as_ref().is_none_or(|trust| trust(dir))
    }

    /// Whether a server may hold the document at `path`: its root is allowed, and a file
    /// outside the workspace folder sits in a trusted directory too (the default client
    /// would otherwise serve it under another folder's trust).
    fn document_allowed(&self, path: &Path, root: &Path) -> bool {
        let path = clean(path);
        if !self.root_allowed(root) {
            return false;
        }
        if self.workspace.as_deref() == Some(root) {
            return true;
        }
        path.parent().is_none_or(|dir| self.dir_trusted(dir))
    }

    /// The trust of some folder changed: stop the servers whose root, or whose documents'
    /// folders, are no longer trusted, and start the ones now allowed for documents that
    /// wait without a server.
    pub fn recheck_roots(&mut self) {
        let mut changed = false;
        // Detach the documents that may no longer be served.
        let detach: Vec<PathBuf> = self
            .documents
            .iter()
            .filter(|(path, doc)| {
                doc.server
                    .and_then(|id| self.servers.iter().find(|i| i.server.id() == id))
                    .is_some_and(|i| !self.document_allowed(path, &i.root))
            })
            .map(|(p, _)| p.clone())
            .collect();
        for path in detach {
            if let Some(doc) = self.documents.get(&path)
                && let Some((server, caps)) = self.opened_server(doc)
                && sync_of(caps).open_close
            {
                server.notify::<DidCloseTextDocument>(DidCloseTextDocumentParams {
                    text_document: TextDocumentIdentifier::new(doc.uri.clone()),
                });
            }
            if let Some(doc) = self.documents.get_mut(&path) {
                doc.server = None;
                doc.opened = false;
            }
            changed = true;
        }
        // Stop servers whose root is not allowed.
        let denied: Vec<ServerId> = self
            .servers
            .iter()
            .filter(|i| !self.root_allowed(&i.root))
            .map(|i| i.server.id())
            .collect();
        for id in denied {
            if let Some(ix) = self.servers.iter().position(|i| i.server.id() == id) {
                let mut old = self.servers.remove(ix);
                retire(&mut old, &mut self.left_logs);
                old.server.stop();
                self.events.push(HubEvent::Stopped {
                    server_id: old.server.id(),
                });
            }
            for doc in self.documents.values_mut().filter(|d| d.server == Some(id)) {
                doc.server = None;
                doc.opened = false;
            }
            changed = true;
        }
        // Start what is now allowed.
        let waiting: Vec<(PathBuf, String)> = self
            .documents
            .iter()
            .filter(|(_, d)| d.server.is_none())
            .map(|(p, d)| (p.clone(), d.language.clone()))
            .collect();
        for (path, language) in waiting {
            let server = self.server_of(&path, &language);
            if server.is_some() {
                changed = true;
                if let Some(doc) = self.documents.get_mut(&path) {
                    doc.server = server;
                    doc.opened = false;
                }
            }
        }
        if changed {
            self.events.push(HubEvent::CapabilitiesChanged);
        }
    }

    /// Whether servers may start (Workspace Trust).
    pub fn is_trusted(&self) -> bool {
        self.trusted
    }

    /// While `false`, no server starts: `open` records the document and nothing more.
    /// Switching to `false` stops every server (as `shutdown` does); switching to `true`
    /// starts the servers for the documents already open.
    pub fn set_trusted(&mut self, trusted: bool) {
        if self.trusted == trusted {
            return;
        }
        self.trusted = trusted;
        if !trusted {
            self.failed.clear();
            self.missing.clear();
        }
        // The workspace folder's servers go or come; those of other directories stay as
        // far as their own trust allows.
        self.recheck_roots();
        self.events.push(HubEvent::CapabilitiesChanged);
    }

    pub fn document(&self, path: &Path) -> Option<&Document> {
        self.documents.get(&clean(path))
    }

    /// The initialized server of `path`'s document.
    pub fn server_for(&self, path: &Path) -> Option<ServerRef<'_>> {
        let id = self.documents.get(&clean(path))?.server?;
        let instance = self.servers.iter().find(|i| i.server.id() == id)?;
        match &instance.state {
            State::Running(caps) => Some(ServerRef {
                server: &instance.server,
                capabilities: caps,
            }),
            State::Starting => None,
        }
    }

    /// Whether `path`'s document has a server that has not finished `initialize`.
    pub fn is_starting(&self, path: &Path) -> bool {
        let Some(id) = self.documents.get(&clean(path)).and_then(|d| d.server) else {
            return false;
        };
        self.servers
            .iter()
            .any(|i| i.server.id() == id && matches!(i.state, State::Starting))
    }

    /// Every initialized server, with its capabilities (workspace-wide requests go to all).
    pub fn servers(&self) -> Vec<ServerRef<'_>> {
        self.servers
            .iter()
            .filter_map(|i| match &i.state {
                State::Running(caps) => Some(ServerRef {
                    server: &i.server,
                    capabilities: caps,
                }),
                State::Starting => None,
            })
            .collect()
    }

    /// The name of the server that serves `language`, installed or not.
    pub fn server_name(&self, language: &str) -> Option<&str> {
        let spec = self.config.registry.spec_for(language)?;
        Some(&self.config.registry.specs[spec].name)
    }

    /// The names of the servers that run (starting or initialized).
    pub fn running(&self) -> Vec<&str> {
        self.servers.iter().map(|i| i.server.name()).collect()
    }

    /// What happened since the last call.
    pub fn take_events(&mut self) -> Vec<HubEvent> {
        std::mem::take(&mut self.events)
    }

    /// A document opened in `language` (a VS Code language id). Returns whether the servers
    /// will hear of it: one over [`MAX_SYNC_BYTES`] never is.
    pub fn open(&mut self, path: &Path, language: &str, text: &Rope) -> bool {
        // Documents are keyed by the cleaned path (see `clean`), so `set_workspace` and every
        // lookup compare like with like.
        let path = &clean(path);
        if text.len_bytes() > MAX_SYNC_BYTES {
            self.close(path);
            return false;
        }
        // Opened again (the text was replaced): the version goes on, so an answer computed for
        // the text before cannot pass for one about this text.
        let mut version = 1;
        if let Some(old) = self.documents.get(path) {
            version = old.version.saturating_add(1);
            self.close(path);
        }
        let server = self.server_of(path, language);
        let doc = Document {
            uri: path_to_uri(path),
            language: language.to_string(),
            version,
            text: text.clone(),
            server,
            opened: false,
        };
        self.documents.insert(path.to_path_buf(), doc);
        self.send_open(path);
        true
    }

    /// The document was edited: `changes` in order, ending at `text_after`.
    pub fn change(&mut self, path: &Path, changes: &[ChangeSet], text_after: &Rope) {
        let path = &clean(path);
        if changes.is_empty() {
            return;
        }
        let Some(doc) = self.documents.get_mut(path) else {
            return;
        };
        let before = std::mem::replace(&mut doc.text, text_after.clone());
        doc.version += 1;
        let (Some(id), true) = (doc.server, doc.opened) else {
            return;
        };
        let Some(instance) = self.servers.iter().find(|i| i.server.id() == id) else {
            return;
        };
        let State::Running(caps) = &instance.state else {
            return;
        };
        let full = || {
            vec![TextDocumentContentChangeEvent {
                range: None,
                range_length: None,
                text: text_after.to_string(),
            }]
        };
        let content_changes = match sync_of(caps).change {
            TextDocumentSyncKind::INCREMENTAL => {
                incremental(&before, changes, text_after).unwrap_or_else(full)
            }
            TextDocumentSyncKind::FULL => full(),
            _ => return,
        };
        instance
            .server
            .notify::<DidChangeTextDocument>(DidChangeTextDocumentParams {
                text_document: VersionedTextDocumentIdentifier::new(doc.uri.clone(), doc.version),
                content_changes,
            });
    }

    /// The document was saved.
    pub fn save(&mut self, path: &Path) {
        let path = &clean(path);
        let Some(doc) = self.documents.get(path) else {
            return;
        };
        let Some((server, caps)) = self.opened_server(doc) else {
            return;
        };
        let Some(include_text) = sync_of(caps).save else {
            return;
        };
        server.notify::<DidSaveTextDocument>(DidSaveTextDocumentParams {
            text_document: TextDocumentIdentifier::new(doc.uri.clone()),
            text: include_text.then(|| doc.text.to_string()),
        });
    }

    /// The document closed (its editor went away).
    pub fn close(&mut self, path: &Path) {
        let path = &clean(path);
        let Some(doc) = self.documents.remove(path) else {
            return;
        };
        if let Some((server, caps)) = self.opened_server(&doc)
            && sync_of(caps).open_close
        {
            server.notify::<DidCloseTextDocument>(DidCloseTextDocumentParams {
                text_document: TextDocumentIdentifier::new(doc.uri.clone()),
            });
        }
    }

    /// Restart the server of `path`'s document, or every server: a failed server is tried
    /// again, and the documents open in it again.
    pub fn restart(&mut self, path: Option<&Path>) {
        let keys: Vec<(usize, PathBuf)> = match path {
            Some(path) => {
                let path = &clean(path);
                let Some(doc) = self.documents.get(path) else {
                    return;
                };
                let Some(spec) = self.config.registry.spec_for(&doc.language) else {
                    return;
                };
                vec![(spec, self.root_for(path, spec))]
            }
            None => {
                let mut keys: Vec<_> = self
                    .servers
                    .iter()
                    .map(|i| (i.spec, i.root.clone()))
                    .collect();
                keys.extend(self.failed.iter().cloned());
                keys
            }
        };
        for key in keys {
            self.failed.remove(&key);
            // Found while the old server still runs: files outside the workspace are
            // rooted by it.
            let paths: Vec<PathBuf> = self
                .documents
                .iter()
                .filter(|(p, d)| {
                    self.config.registry.spec_for(&d.language) == Some(key.0)
                        && self.root_for(p, key.0) == key.1
                })
                .map(|(p, _)| p.clone())
                .collect();
            if let Some(ix) = self
                .servers
                .iter()
                .position(|i| (i.spec, &i.root) == (key.0, &key.1))
            {
                let mut old = self.servers.remove(ix);
                retire(&mut old, &mut self.left_logs);
                old.server.stop();
                self.events.push(HubEvent::Stopped {
                    server_id: old.server.id(),
                });
            }
            let id = paths.first().and_then(|p| {
                let language = self.documents[p].language.clone();
                self.server_of(p, &language)
            });
            for p in paths {
                if let Some(doc) = self.documents.get_mut(&p) {
                    doc.server = id;
                    doc.opened = false;
                }
            }
        }
        if path.is_none() {
            self.retry_missing();
        }
        self.events.push(HubEvent::CapabilitiesChanged);
    }

    /// Look for the programs of the servers that were missing: the documents that waited
    /// for one get it if it has been installed since, and a server still missing is
    /// reported again.
    fn retry_missing(&mut self) {
        let specs: Vec<usize> = self.missing.drain().collect();
        for spec in specs {
            let waiting: Vec<(PathBuf, String)> = self
                .documents
                .iter()
                .filter(|(_, d)| {
                    d.server.is_none() && self.config.registry.spec_for(&d.language) == Some(spec)
                })
                .map(|(p, d)| (p.clone(), d.language.clone()))
                .collect();
            let mut started = false;
            for (path, language) in waiting {
                let id = self.server_of(&path, &language);
                started |= id.is_some();
                if let Some(doc) = self.documents.get_mut(&path) {
                    doc.server = id;
                    doc.opened = false;
                }
            }
            if started {
                self.events.push(HubEvent::Started {
                    server: self.config.registry.specs[spec].name.clone(),
                });
            }
        }
    }

    /// Stop the servers no document has used for [`IDLE_TIMEOUT`]. Call it now and then
    /// (the app does every half minute); a server is idle from the first call that finds
    /// no document open in it. The server of the workspace folder stays, as workspace
    /// symbol search needs it with no document open; the ones that serve files outside it
    /// (a definition in the standard library) are the ones that pile up.
    pub fn stop_idle(&mut self, now: Instant) {
        let mut stopped = false;
        let (documents, workspace) = (&self.documents, &self.workspace);
        self.servers.retain_mut(|i| {
            let id = i.server.id();
            if Some(&i.root) == workspace.as_ref()
                || documents.values().any(|d| d.server == Some(id))
            {
                i.idle_since = None;
                return true;
            }
            let since = *i.idle_since.get_or_insert(now);
            if now.saturating_duration_since(since) < IDLE_TIMEOUT {
                return true;
            }
            tracing::info!(server = i.server.name(), "stopping an idle language server");
            retire(i, &mut self.left_logs);
            i.server.stop();
            self.events.push(HubEvent::Stopped { server_id: id });
            stopped = true;
            false
        });
        if stopped {
            self.events.push(HubEvent::CapabilitiesChanged);
        }
    }

    /// Stop every server (the window closes).
    pub fn shutdown(&mut self) {
        for mut instance in self.servers.drain(..) {
            retire(&mut instance, &mut self.left_logs);
            instance.server.stop();
            self.events.push(HubEvent::Stopped {
                server_id: instance.server.id(),
            });
        }
        for doc in self.documents.values_mut() {
            doc.server = None;
            doc.opened = false;
        }
    }

    /// The lines the servers logged since the last call (and the last words of the ones
    /// that went away), oldest first per server.
    pub fn take_logs(&mut self) -> Vec<ServerLog> {
        let mut out = std::mem::take(&mut self.left_logs);
        for i in &mut self.servers {
            let (cursor, lines) = i.server.log_since(i.log_cursor);
            i.log_cursor = cursor;
            out.extend(lines.into_iter().map(|l| ServerLog {
                server: i.server.name().to_string(),
                level: l.level,
                text: l.text,
            }));
        }
        out
    }

    /// Whether any running server asked to watch files (the owner need not queue disk
    /// changes when none did).
    pub fn watches_files(&self) -> bool {
        self.servers.iter().any(|i| {
            matches!(i.state, State::Running(_))
                && i.server.with_registrations(|r| r.watcher_count() > 0)
        })
    }

    /// Files changed on disk: tell each running server whose registered watchers match,
    /// with one `workspace/didChangeWatchedFiles` per server. A server that registered no
    /// watcher hears nothing.
    pub fn files_changed(&mut self, events: &[(PathBuf, FileChangeKind)]) {
        let events: Vec<(PathBuf, FileChangeKind)> = events
            .iter()
            .filter(|(p, _)| !crate::watch::in_dot_git(p))
            .cloned()
            .collect();
        if events.is_empty() {
            return;
        }
        let events = &events[..];
        for i in &mut self.servers {
            if !matches!(i.state, State::Running(_)) {
                continue;
            }
            let generation = i.server.with_registrations(|r| r.generation());
            if i.watch.as_ref().is_none_or(|(g, _)| *g != generation) {
                let watchers = i
                    .server
                    .with_registrations(|r| Watchers::new(&r.watchers(), Some(i.root.as_path())));
                i.watch = Some((generation, watchers));
            }
            let Some((_, watchers)) = &i.watch else {
                continue;
            };
            if watchers.is_empty() {
                continue;
            }
            if let Some(params) = did_change_watched_files(events, watchers) {
                i.server.notify::<DidChangeWatchedFiles>(params);
            }
        }
    }

    /// Handle one of the servers' events; `now` is the time it arrived.
    pub fn handle(&mut self, id: ServerId, event: ServerEvent, now: Instant) {
        if matches!(event, ServerEvent::EnvironmentReady) {
            self.awaiting_env = false;
            self.retry_missing();
            self.events.push(HubEvent::CapabilitiesChanged);
            return;
        }
        let Some(ix) = self.servers.iter().position(|i| i.server.id() == id) else {
            // A stopped server's last words.
            if let ServerEvent::Request(_) = event {
                tracing::debug!("request from a stopped language server");
            }
            return;
        };
        let name = self.servers[ix].server.name().to_string();
        match event {
            ServerEvent::Initialized(result) => {
                self.servers[ix].state = State::Running(Box::new(result.capabilities));
                let paths: Vec<PathBuf> = self
                    .documents
                    .iter()
                    .filter(|(_, d)| d.server == Some(id))
                    .map(|(p, _)| p.clone())
                    .collect();
                for p in paths {
                    self.send_open(&p);
                }
                self.events.push(HubEvent::CapabilitiesChanged);
            }
            ServerEvent::InitializeFailed(message) => {
                let mut instance = self.servers.remove(ix);
                retire(&mut instance, &mut self.left_logs);
                instance.server.kill();
                self.events.push(HubEvent::Stopped { server_id: id });
                self.give_up(&instance, format!("{name} failed to start: {message}"));
            }
            ServerEvent::Diagnostics(params) => {
                let Some(path) = uri_to_path(&params.uri).map(|p| clean(&p)) else {
                    return;
                };
                // Computed for text the document no longer has (`versionSupport`): the
                // editor keeps what it has, moved by the edits, until the server catches up.
                if let (Some(version), Some(doc)) = (params.version, self.documents.get(&path))
                    && doc.version != version
                {
                    return;
                }
                self.events.push(HubEvent::Diagnostics {
                    path,
                    server: name,
                    server_id: id,
                    version: params.version,
                    diagnostics: params.diagnostics,
                });
            }
            ServerEvent::Log(params) => {
                tracing::info!(server = %name, kind = ?params.typ, "{}", params.message);
            }
            ServerEvent::ShowMessage(params) => {
                self.events.push(HubEvent::ShowMessage {
                    server: name,
                    params,
                });
            }
            ServerEvent::Progress(_) | ServerEvent::EnvironmentReady => {}
            // What the documents' servers can do changed (a provider key may turn on).
            ServerEvent::RegistrationsChanged => self.events.push(HubEvent::CapabilitiesChanged),
            ServerEvent::Refresh(method) => {
                self.events.push(HubEvent::Refresh {
                    server: name,
                    method,
                });
            }
            ServerEvent::Request(request) => {
                self.events.push(HubEvent::Request {
                    server: name,
                    request,
                });
            }
            ServerEvent::Exited(info) => {
                let mut instance = self.servers.remove(ix);
                retire(&mut instance, &mut self.left_logs);
                for doc in self.documents.values_mut() {
                    if doc.server == Some(id) {
                        doc.opened = false;
                    }
                }
                self.events.push(HubEvent::Stopped { server_id: id });
                self.events.push(HubEvent::CapabilitiesChanged);
                if info.requested {
                    return;
                }
                tracing::warn!(server = %name, code = ?info.code, stderr = %info.stderr_tail, "language server exited");
                if matches!(instance.state, State::Starting) {
                    let last = info.stderr_tail.lines().last().unwrap_or("").trim();
                    let message = if last.is_empty() {
                        format!("{name} failed to start.")
                    } else {
                        format!("{name} failed to start: {last}")
                    };
                    self.give_up(&instance, message);
                    return;
                }
                // vscode-languageclient's `DefaultErrorHandler.closed`.
                instance.crashes.push(now);
                if instance.crashes.len() > MAX_RESTARTS {
                    let first = instance.crashes[0];
                    if now.saturating_duration_since(first) <= RESTART_WINDOW {
                        let message = format!(
                            "The {name} server crashed {} times in the last 3 minutes. The server will not be restarted. See the output for more information.",
                            MAX_RESTARTS + 1
                        );
                        self.give_up(&instance, message);
                        return;
                    }
                    instance.crashes.remove(0);
                }
                let crashes = instance.crashes;
                let new_id = self.start(instance.spec, &instance.root);
                if let Some(new_id) = new_id
                    && let Some(new) = self.servers.iter_mut().find(|i| i.server.id() == new_id)
                {
                    new.crashes = crashes;
                }
                let mut language = None;
                for doc in self.documents.values_mut() {
                    if doc.server == Some(id) {
                        doc.server = new_id;
                        language.get_or_insert_with(|| doc.language.clone());
                    }
                }
                // The program is gone since it started: as good as missing.
                if new_id.is_none()
                    && let Some(language) = language
                    && !self
                        .failed
                        .contains(&(instance.spec, instance.root.clone()))
                    && self.missing.insert(instance.spec)
                {
                    self.events.push(HubEvent::Missing {
                        language,
                        server: name,
                    });
                }
            }
        }
    }

    fn give_up(&mut self, instance: &Instance, message: String) {
        self.failed.insert((instance.spec, instance.root.clone()));
        let id = instance.server.id();
        for doc in self.documents.values_mut() {
            if doc.server == Some(id) {
                doc.server = None;
                doc.opened = false;
            }
        }
        self.events.push(HubEvent::Failed {
            server: instance.server.name().to_string(),
            message,
        });
        self.events.push(HubEvent::CapabilitiesChanged);
    }

    fn opened_server<'a>(
        &'a self,
        doc: &Document,
    ) -> Option<(&'a LanguageServer, &'a ServerCapabilities)> {
        if !doc.opened {
            return None;
        }
        let instance = self
            .servers
            .iter()
            .find(|i| Some(i.server.id()) == doc.server)?;
        match &instance.state {
            State::Running(caps) => Some((&instance.server, caps)),
            State::Starting => None,
        }
    }

    fn send_open(&mut self, path: &Path) {
        let Some(doc) = self.documents.get(path) else {
            return;
        };
        let Some(instance) = self
            .servers
            .iter()
            .find(|i| Some(i.server.id()) == doc.server)
        else {
            return;
        };
        let State::Running(caps) = &instance.state else {
            return;
        };
        if doc.opened || !sync_of(caps).open_close {
            return;
        }
        instance
            .server
            .notify::<DidOpenTextDocument>(DidOpenTextDocumentParams {
                text_document: TextDocumentItem::new(
                    doc.uri.clone(),
                    doc.language.clone(),
                    doc.version,
                    doc.text.to_string(),
                ),
            });
        if let Some(doc) = self.documents.get_mut(path) {
            doc.opened = true;
        }
    }

    /// The root of the server for `path` of server `spec`: the workspace folder for files
    /// in it. Files outside it share the one such server that runs (as a language client's
    /// default client serves every file outside the workspace folders); the first of them
    /// roots it at its own folder.
    fn root_for(&self, path: &Path, spec: usize) -> PathBuf {
        // `/ws/../u/x` is a file of `/u`, not of `/ws`.
        let path = &clean(path);
        if let Some(ws) = &self.workspace
            && path.starts_with(ws)
        {
            return ws.clone();
        }
        if let Some(running) = self
            .servers
            .iter()
            .find(|i| i.spec == spec && Some(&i.root) != self.workspace.as_ref())
        {
            return running.root.clone();
        }
        path.parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("/"))
    }

    /// The server for a document of `language` at `path`, started if needed.
    fn server_of(&mut self, path: &Path, language: &str) -> Option<ServerId> {
        let spec = self.config.registry.spec_for(language)?;
        let root = self.root_for(path, spec);
        if !self.document_allowed(path, &root) {
            return None;
        }
        if self.failed.contains(&(spec, root.clone())) {
            return None;
        }
        if let Some(i) = self
            .servers
            .iter()
            .find(|i| i.spec == spec && i.root == root)
        {
            return Some(i.server.id());
        }
        // The login shell is still being read: wait for it on a thread, not here, and start
        // the server when it is done. Not a missing program (yet).
        if self.config.search.pending() {
            self.await_environment();
            self.missing.insert(spec);
            return None;
        }
        let started = self.start(spec, &root);
        if started.is_none() && !self.failed.contains(&(spec, root)) && self.missing.insert(spec) {
            self.events.push(HubEvent::Missing {
                language: language.to_string(),
                server: self.config.registry.specs[spec].name.clone(),
            });
        }
        started
    }

    /// Have the hub told, through its event channel, when the login environment is read.
    fn await_environment(&mut self) {
        let SearchPath::Login(env) = &self.config.search else {
            return;
        };
        if std::mem::replace(&mut self.awaiting_env, true) {
            return;
        }
        let (env, tx) = (env.clone(), self.tx.clone());
        std::thread::spawn(move || {
            env.wait();
            let _ = tx.send_blocking((ServerId(0), ServerEvent::EnvironmentReady));
        });
    }

    /// Start the spec's server at `root`. `None` when its program is missing, or it could
    /// not be launched (then the server is marked failed).
    fn start(&mut self, spec: usize, root: &Path) -> Option<ServerId> {
        // Every path that starts a server ends here: the gate holds even for a caller that
        // forgot it.
        if !self.root_allowed(root) {
            return None;
        }
        let s = &self.config.registry.specs[spec];
        let command = self.config.search.resolve(s)?;
        let id = ServerId(self.next_id);
        self.next_id += 1;
        let options = StartOptions {
            name: s.name.clone(),
            root: root.to_path_buf(),
            initialization_options: s.initialization_options.clone(),
        };
        let name = s.name.clone();
        match LanguageServer::start(
            id,
            &command,
            options,
            self.config.launcher.as_ref(),
            self.tx.clone(),
        ) {
            Ok(server) => {
                if let Some(limit) = self.config.registry.specs[spec].request_timeout {
                    server.set_request_timeout(limit);
                }
                tracing::info!(server = %name, root = %root.display(), "language server started");
                if self.missing.remove(&spec) {
                    self.events.push(HubEvent::Started {
                        server: name.clone(),
                    });
                }
                self.servers.push(Instance {
                    spec,
                    root: root.to_path_buf(),
                    server,
                    state: State::Starting,
                    crashes: Vec::new(),
                    idle_since: None,
                    log_cursor: 0,
                    watch: None,
                });
                Some(id)
            }
            // Deleted since the search found it: as good as missing.
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => {
                tracing::warn!(server = %name, %err, "cannot start the language server");
                self.failed.insert((spec, root.to_path_buf()));
                self.events.push(HubEvent::Failed {
                    server: name.clone(),
                    message: format!("{name} failed to start: {err}"),
                });
                None
            }
        }
    }
}

/// The lexically cleaned path ([`nv_fs::clean_path`]): the workspace test and the trust lookups
/// are made on this.
fn clean(path: &Path) -> PathBuf {
    nv_fs::clean_path(path)
}

/// The incremental content changes for `changes` applied to `before`; `None` when they do
/// not fit it (the owner missed an edit), and the whole text is sent instead.
fn incremental(
    before: &Rope,
    changes: &[ChangeSet],
    after: &Rope,
) -> Option<Vec<TextDocumentContentChangeEvent>> {
    let mut text = before.clone();
    let mut events = Vec::new();
    for cs in changes {
        if cs.len_before() != text.len_bytes() {
            return None;
        }
        events.extend(content_changes(&text, cs));
        cs.apply(&mut text).ok()?;
    }
    (text.len_bytes() == after.len_bytes()).then_some(events)
}

/// A server is going away: keep what it logged that the owner has not taken, and drop what
/// it registered.
fn retire(instance: &mut Instance, out: &mut Vec<ServerLog>) {
    let (cursor, lines) = instance.server.log_since(instance.log_cursor);
    instance.log_cursor = cursor;
    out.extend(lines.into_iter().map(|l| ServerLog {
        server: instance.server.name().to_string(),
        level: l.level,
        text: l.text,
    }));
    instance.watch = None;
}
