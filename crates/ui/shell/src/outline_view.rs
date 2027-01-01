//! The Outline view of the Explorer container (`outline`, VS Code's `OutlinePane`): the active
//! editor's symbols as a tree, from the language server's `textDocument/documentSymbol` when
//! it offers one and from the syntax outline otherwise (and while the first reply is on its
//! way). The tree is built from the symbol response once per document version; the rows are
//! kept until the symbols, the view state, the filter, the collapsed paths, the problems or the
//! settings change. The breadcrumbs read the same server symbols.
use crate::{
    documents::DocId,
    globals::ThemeExt,
    layout as l,
    panes::{OUTLINE, PaneBox},
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{
    AnyElement, ClickEvent, Context, FocusHandle, FontWeight, MouseButton, MouseDownEvent,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use nv_icons::{Icon, icon};
use nv_lsp::lsp::{self, request::DocumentSymbolRequest};
use nv_lsp::outline::{
    FilterMode, KindFilter, OutlineState, Problems, SortBy, problem_badge, problems_by_path,
    reveal_path, rows_with,
};
use nv_syntax::{Symbol, SymbolKind};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
    time::Duration,
};

/// The view's id (`OutlinePane.Id`).
pub const VIEW_ID: &str = OUTLINE;

/// Strings of `outlinePane`.
pub mod strings {
    pub const NO_EDITOR: &str = "The active editor cannot provide outline information.";
    pub fn loading(name: &str) -> String {
        format!("Loading document symbols for '{name}'...")
    }
    pub fn no_symbols(name: &str) -> String {
        format!("No symbols found in document '{name}'")
    }
    pub const ONE_PROBLEM: &str = "1 problem in this element";
    pub const CONTAINS_PROBLEMS: &str = "Contains elements with problems";
    pub fn problems(count: u32) -> String {
        format!("{count} problems in this element")
    }
    /// The badge's title (`decoration.title`): the count's sentence, or the bubble's.
    pub fn problem_title(count: u32) -> String {
        match count {
            0 => CONTAINS_PROBLEMS.to_string(),
            1 => ONE_PROBLEM.to_string(),
            n => problems(n),
        }
    }
}

/// How long the loading message waits (`new TimeoutTimer(..., 100)`).
const LOADING_DELAY: Duration = Duration::from_millis(100);
/// A click opens after this pause unless it is the first of a double click.
const OPEN_DELAY: Duration = Duration::from_millis(150);
/// Per-document tree states kept (`new LRUCache(10)`).
const REMEMBERED_DOCS: usize = 10;

/// Where the displayed symbols come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Server,
    Syntax,
}

/// What the view says instead of a tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    NoEditor,
    Loading(String),
    NoSymbols(String),
}

impl Message {
    pub fn text(&self) -> String {
        match self {
            Message::NoEditor => strings::NO_EDITOR.to_string(),
            Message::Loading(name) => strings::loading(name),
            Message::NoSymbols(name) => strings::no_symbols(name),
        }
    }
}

/// The server's last symbols of a document, and the buffer version they are for.
#[derive(Clone)]
pub(crate) struct ServerSymbols {
    pub version: u64,
    pub symbols: Rc<Vec<Symbol>>,
}

/// A row as the list draws it (owned: the list outlives the symbol borrow).
#[derive(Clone, Debug, PartialEq)]
pub struct OutlineRow {
    pub path: Vec<usize>,
    pub depth: usize,
    pub name: String,
    pub detail: Option<String>,
    pub kind: SymbolKind,
    pub deprecated: bool,
    pub matches: Vec<Range<usize>>,
    pub problems: Option<Problems>,
    pub has_children: bool,
    pub collapsed: bool,
}

/// The settings every row of a frame draws with.
#[derive(Clone, Copy)]
struct RowLook {
    colors: bool,
    badges: bool,
    icons: bool,
}

/// What the rows were built from; the rows stay while this does.
#[derive(Clone, PartialEq)]
struct RowsKey {
    doc: DocId,
    source: Source,
    version: u64,
    generation: u64,
    sort: SortBy,
    filter: String,
    filter_on_type: bool,
    collapsed: u64,
    diagnostics: u64,
    settings: u64,
}

/// A document's folded paths.
#[derive(Default)]
struct Collapse {
    paths: HashSet<Vec<usize>>,
    /// `outline.collapseItems: alwaysCollapse` has been applied to this document's tree.
    seeded: bool,
}

/// The model of the document the view shows.
#[derive(Clone)]
struct Model {
    doc: DocId,
    source: Source,
    /// The server symbols' text version, or the build of the syntax outline.
    version: u64,
    /// Bumped when the symbols were replaced (a version of the same source can be rebuilt).
    generation: u64,
    symbols: Rc<Vec<Symbol>>,
    name: String,
}

pub struct OutlineView {
    pub(crate) state: OutlineState,
    /// The folder `state` was read for (`None`: not read yet).
    state_for: Option<Option<std::path::PathBuf>>,
    pub(crate) focus: FocusHandle,
    pub(crate) focused: bool,
    pub(crate) hovered: bool,
    pub(crate) scroll: UniformListScrollHandle,
    /// The selected row, by symbol path.
    pub(crate) selected: Option<Vec<usize>>,
    /// The type-to-filter text.
    pub(crate) filter: String,
    pub(crate) server: HashMap<DocId, ServerSymbols>,
    /// Requests in flight: the buffer version each asked about.
    inflight: HashMap<DocId, u64>,
    collapse: Vec<(DocId, Collapse)>,
    collapse_rev: u64,
    model: Option<Model>,
    generation: u64,
    rows: Rc<Vec<OutlineRow>>,
    rows_key: Option<RowsKey>,
    message: Option<Message>,
    loading_task: Option<gpui::Task<()>>,
    show_loading: bool,
    /// The document that became active and has had no symbols since: only it says "Loading".
    awaiting: Option<DocId>,
    /// The document the last sync was for.
    last_doc: Option<DocId>,
    /// What Follow Cursor last revealed (document, cursor, symbols generation).
    followed: Option<(DocId, usize, u64)>,
    /// `outlineAllCollapsed`, worked out when the rows were built.
    all_collapsed: bool,
    open_epoch: u64,
    /// How many times the syntax symbols were copied. For tests.
    pub(crate) syntax_copies: Cell<u64>,
    /// How many boolean settings were read. For tests.
    pub(crate) bool_reads: Cell<u64>,
    /// How many times the rows were built. For tests.
    pub(crate) builds: Rc<Cell<u64>>,
    /// The request count per document. For tests.
    pub(crate) requests: Cell<u64>,
}

impl OutlineView {
    pub(crate) fn new(cx: &mut Context<Workbench>) -> Self {
        OutlineView {
            state: OutlineState::default(),
            state_for: None,
            focus: cx.focus_handle(),
            focused: false,
            hovered: false,
            scroll: UniformListScrollHandle::new(),
            selected: None,
            filter: String::new(),
            server: HashMap::new(),
            inflight: HashMap::new(),
            collapse: Vec::new(),
            collapse_rev: 0,
            model: None,
            generation: 0,
            rows: Rc::default(),
            rows_key: None,
            message: Some(Message::NoEditor),
            loading_task: None,
            show_loading: false,
            awaiting: None,
            last_doc: None,
            followed: None,
            all_collapsed: false,
            open_epoch: 0,
            syntax_copies: Cell::new(0),
            bool_reads: Cell::new(0),
            builds: Rc::default(),
            requests: Cell::new(0),
        }
    }

    fn collapse_for(&mut self, doc: DocId) -> &mut Collapse {
        if let Some(i) = self.collapse.iter().position(|(d, _)| *d == doc) {
            // Most recently used last.
            let entry = self.collapse.remove(i);
            self.collapse.push(entry);
        } else {
            self.collapse.push((doc, Collapse::default()));
            if self.collapse.len() > REMEMBERED_DOCS {
                self.collapse.remove(0);
            }
        }
        &mut self.collapse.last_mut().expect("just pushed").1
    }
}

fn one_of<T>(c: &Option<lsp::OneOf<bool, T>>) -> bool {
    match c {
        Some(lsp::OneOf::Left(b)) => *b,
        Some(lsp::OneOf::Right(_)) => true,
        None => false,
    }
}

impl Workbench {
    fn outline_bool(&self, key: &str, default: bool) -> bool {
        self.outline
            .bool_reads
            .set(self.outline.bool_reads.get() + 1);
        self.settings
            .value(key)
            .and_then(|v| v.as_bool())
            .unwrap_or(default)
    }

    /// Whether `id`'s server answers `textDocument/documentSymbol`: its capabilities, or a
    /// registration it made at run time.
    pub(crate) fn outline_has_provider(&self, id: DocId) -> bool {
        let Some(server) = self.server_for(id) else {
            return false;
        };
        one_of(&server.capabilities.document_symbol_provider)
            || self.server_registered(id, "textDocument/documentSymbol")
    }

    /// Ask for `id`'s symbols when the ones held are for an older text (or there are none):
    /// at once for a document with none (and on `rebuild`, when the typing pause ended),
    /// otherwise the pause's timer asks.
    pub(crate) fn outline_request_if_needed(
        &mut self,
        id: DocId,
        version: u64,
        rebuild: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.outline_has_provider(id) {
            return;
        }
        let held = self.outline.server.get(&id).map(|s| s.version);
        if held == Some(version) || self.outline.inflight.get(&id) == Some(&version) {
            return;
        }
        if held.is_some() && !rebuild {
            return;
        }
        let Some(doc) = self.doc(id).filter(|d| !d.loading) else {
            return;
        };
        let Some(path) = doc.path.clone() else { return };
        let Some(server) = self.server_for(id) else {
            return;
        };
        let request = server.server.request::<DocumentSymbolRequest>(
            nv_lsp::document_symbol::request_params(nv_lsp::path_to_uri(&path)),
        );
        self.outline.inflight.insert(id, version);
        self.outline.requests.set(self.outline.requests.get() + 1);
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let reply = request.await;
            crate::documents::update_workbench_app(&this, window, cx, move |wb, cx| {
                wb.outline_reply(id, version, reply, cx)
            })
            .await;
        })
        .detach();
        self.outline_start_loading_timer(cx);
    }

    fn outline_start_loading_timer(&mut self, cx: &mut Context<Self>) {
        if self.outline.loading_task.is_some() {
            return;
        }
        let timer = cx.background_executor().timer(LOADING_DELAY);
        let window = self.window;
        self.outline.loading_task = Some(cx.spawn(async move |this, cx| {
            timer.await;
            crate::documents::update_workbench_app(&this, window, cx, move |wb, cx| {
                wb.outline.loading_task = None;
                wb.outline.show_loading = true;
                wb.outline_sync(false, cx);
                cx.notify();
            })
            .await;
        }));
    }

    fn outline_reply(
        &mut self,
        id: DocId,
        version: u64,
        reply: Result<Option<lsp::DocumentSymbolResponse>, nv_lsp::RequestError>,
        cx: &mut Context<Self>,
    ) {
        if self.outline.inflight.get(&id) == Some(&version) {
            self.outline.inflight.remove(&id);
        }
        if self.outline.inflight.is_empty() {
            self.outline.loading_task = None;
            self.outline.show_loading = false;
        }
        if self.outline.awaiting == Some(id) {
            self.outline.awaiting = None;
        }
        let Some(view) = self.doc(id).map(|d| d.cursor_view().clone()) else {
            return;
        };
        let (current, rope) = view.update(cx, |v, _| {
            let e = v.editor();
            (e.version(), e.rope().clone())
        });
        // The text moved on while the server worked: its answer is for text that is gone.
        if current != version {
            return;
        }
        match reply {
            Ok(response) => {
                let symbols = nv_lsp::document_symbol::symbols_from_result(response, &rope);
                self.outline.server.insert(
                    id,
                    ServerSymbols {
                        version,
                        symbols: Rc::new(symbols),
                    },
                );
            }
            Err(err) => {
                if !err.is_cancelled() {
                    tracing::warn!(%err, "document symbols failed");
                }
                // Nothing came: the syntax outline stands.
                self.outline.server.remove(&id);
            }
        }
        self.refresh_breadcrumbs(cx);
        self.outline_sync(false, cx);
        cx.notify();
    }

    /// The servers changed (one started, stopped or restarted): what they said is stale.
    pub(crate) fn outline_servers_changed(&mut self, cx: &mut Context<Self>) {
        self.outline.server.clear();
        self.outline.inflight.clear();
        self.refresh_breadcrumbs(cx);
    }

    pub(crate) fn outline_document_closed(&mut self, id: DocId) {
        self.outline.server.remove(&id);
        self.outline.inflight.remove(&id);
        self.outline.collapse.retain(|(d, _)| *d != id);
        if self.outline.model.as_ref().is_some_and(|m| m.doc == id) {
            self.outline.model = None;
            self.outline.rows_key = None;
            self.outline.rows = Rc::default();
            self.outline.selected = None;
        }
    }

    /// The view state the folder remembers (`outline/state`), read once per folder.
    fn outline_load_state(&mut self, cx: &mut Context<Self>) {
        if self.outline.state_for.as_ref() == Some(&self.folder) {
            return;
        }
        let stored = crate::folder::storage(cx)
            .and_then(|s| s.view_state(self.folder.as_deref(), nv_lsp::outline::STORAGE_KEY))
            .map(OutlineState::from_json);
        self.outline.state = stored.unwrap_or_default();
        self.outline.state_for = Some(self.folder.clone());
    }

    fn outline_persist_state(&self, cx: &mut Context<Self>) {
        let (folder, text) = (self.folder.clone(), self.outline.state.to_json());
        crate::folder::update_storage(cx, |s| {
            s.set_view_state(folder.as_deref(), nv_lsp::outline::STORAGE_KEY, text)
        });
    }

    /// The Outline pane is there and open.
    pub(crate) fn outline_shown(&self) -> bool {
        !self.panes.is_collapsed(OUTLINE) && self.panes.is_visible(OUTLINE)
    }

    /// Bring the view in line with the active editor: pick its model (the server's symbols,
    /// else the syntax outline), and build the rows when anything they depend on changed.
    /// `rebuild` is the end of a typing pause: the syntax outline is walked again.
    pub(crate) fn outline_sync(&mut self, rebuild: bool, cx: &mut Context<Self>) {
        self.outline_load_state(cx);
        if !self.outline_shown() {
            self.outline.rows_key = None;
            return;
        }
        let Some(doc) = self.active_document().filter(|d| !d.loading) else {
            self.outline.model = None;
            self.outline.rows = Rc::default();
            self.outline.rows_key = None;
            self.outline.all_collapsed = false;
            self.outline.message = Some(Message::NoEditor);
            return;
        };
        let (id, name) = (doc.id, doc.file_name());
        let view = doc.cursor_view().clone();
        let provider = self.outline_has_provider(id);
        let server = provider
            .then(|| self.outline.server.get(&id).cloned())
            .flatten();
        // The syntax symbols already held, by the version they were built for.
        let held_syntax = self
            .outline
            .model
            .as_ref()
            .filter(|m| m.doc == id && m.source == Source::Syntax)
            .map(|m| m.version);
        let copies = &self.outline.syntax_copies;
        let (head, syntax) = view.update(cx, |v, cx| {
            v.update_editor(cx, |e| {
                let head = e.selections().primary().head;
                if server.is_some() {
                    return (head, None);
                }
                let fresh = e.last_document_symbols().is_none_or(|(_, f)| f);
                if fresh || rebuild {
                    e.refresh_document_symbols();
                }
                let built = e.last_document_symbols_build();
                // Copied only when the outline was rebuilt: not on every cursor move.
                let symbols = built.map(|b| {
                    if held_syntax == Some(b) {
                        Vec::new()
                    } else {
                        copies.set(copies.get() + 1);
                        e.last_document_symbols()
                            .map_or_else(Vec::new, |(s, _)| s.to_vec())
                    }
                });
                (head, built.zip(symbols))
            })
        });
        let (source, held_version, symbols) = match (server, syntax) {
            (Some(s), _) => (Source::Server, s.version, s.symbols.clone()),
            (None, Some((built, symbols))) => {
                // The same Rc while the outline was not rebuilt.
                match &self.outline.model {
                    Some(m) if m.doc == id && m.source == Source::Syntax && m.version == built => {
                        (Source::Syntax, built, m.symbols.clone())
                    }
                    _ => (Source::Syntax, built, Rc::new(symbols)),
                }
            }
            // No build has the number 0: the first one that comes is taken as new.
            (None, None) => (Source::Syntax, 0, Rc::new(Vec::new())),
        };
        let same = self.outline.model.as_ref().is_some_and(|m| {
            m.doc == id
                && m.source == source
                && m.version == held_version
                && Rc::ptr_eq(&m.symbols, &symbols)
        });
        if !same {
            self.outline.generation += 1;
            self.outline.model = Some(Model {
                doc: id,
                source,
                version: held_version,
                generation: self.outline.generation,
                symbols,
                name,
            });
        } else if let Some(m) = &mut self.outline.model {
            m.name = name;
        }
        let model = self.outline.model.clone().expect("set above");
        // The loading message belongs to a document that just became active and is waiting for
        // its first symbols, once the delay passed; a re-request while typing never flips it.
        if self.outline.last_doc != Some(id) {
            self.outline.last_doc = Some(id);
            self.outline.awaiting = Some(id);
            self.outline.followed = None;
        }
        let pending = self.outline.inflight.contains_key(&id);
        let loading = pending && self.outline.awaiting == Some(id);
        self.outline.message = if !model.symbols.is_empty() {
            None
        } else if loading {
            // Nothing is shown during the first moments of the request.
            self.outline
                .show_loading
                .then(|| Message::Loading(model.name.clone()))
        } else {
            Some(Message::NoSymbols(model.name.clone()))
        };
        // A document opened for the first time folds as `outline.collapseItems` says.
        let always_collapse = self
            .settings
            .value("outline.collapseItems")
            .and_then(|v| v.as_str().map(|s| s == "alwaysCollapse"))
            .unwrap_or(false);
        if !model.symbols.is_empty() {
            let symbols = model.symbols.clone();
            let c = self.outline.collapse_for(id);
            if !c.seeded {
                c.seeded = true;
                if always_collapse {
                    collect_parents(&symbols, &mut Vec::new(), &mut c.paths);
                    self.outline.collapse_rev += 1;
                }
            }
        }
        let key = RowsKey {
            doc: id,
            source: model.source,
            version: model.version,
            generation: model.generation,
            sort: self.outline.state.sort_by,
            filter: self.outline.filter.clone(),
            filter_on_type: self.outline.state.filter_on_type,
            collapsed: self.outline.collapse_rev,
            diagnostics: self.diagnostics().map_or(0, |d| d.version()),
            settings: self.settings.revision(),
        };
        if self.outline.rows_key.as_ref() != Some(&key) {
            self.outline_build_rows(&model, &view, cx);
            self.outline.rows_key = Some(key);
        }
        if self.outline.state.follow_cursor
            && self.outline.followed != Some((id, head, model.generation))
        {
            self.outline.followed = Some((id, head, model.generation));
            self.outline_follow(&model, &view, head, cx);
        }
    }

    fn outline_build_rows(
        &mut self,
        model: &Model,
        view: &gpui::Entity<nv_editor_view::EditorView>,
        cx: &mut Context<Self>,
    ) {
        let kinds = KindFilter::from_settings(&|key| self.settings.value(key)?.as_bool());
        let problems_on = self.outline_bool("problems.visibility", true)
            && self.outline_bool("outline.problems.enabled", true);
        let markers: Vec<(Range<usize>, nv_lsp::Severity)> = match (problems_on, self.diagnostics())
        {
            (true, Some(store)) => {
                let doc = self.doc(model.doc);
                let paths = doc
                    .into_iter()
                    .flat_map(|d| [d.path.clone(), d.key.clone()]);
                let rope = view.read(cx).editor().rope().clone();
                paths
                    .flatten()
                    .find_map(|p| {
                        let found: Vec<_> = store
                            .markers(&p)
                            .into_iter()
                            .filter(|m| {
                                matches!(
                                    m.severity,
                                    nv_lsp::Severity::Error | nv_lsp::Severity::Warning
                                )
                            })
                            .map(|m| (nv_lsp::to_byte_range(&rope, &m.range), m.severity))
                            .collect();
                        (!found.is_empty()).then_some(found)
                    })
                    .unwrap_or_default()
            }
            _ => Vec::new(),
        };
        let by_path = problems_by_path(&model.symbols, &markers);
        let lookup = |path: &[usize]| by_path.get(path).copied();
        let mode = if self.outline.state.filter_on_type {
            FilterMode::Hide
        } else {
            FilterMode::Highlight
        };
        let collapsed = self
            .outline
            .collapse
            .iter()
            .find(|(d, _)| *d == model.doc)
            .map(|(_, c)| c.paths.clone())
            .unwrap_or_default();
        let rows = rows_with(
            &model.symbols,
            self.outline.state.sort_by,
            &self.outline.filter,
            mode,
            &collapsed,
            &kinds,
            &lookup,
        );
        let filtering = !self.outline.filter.is_empty();
        self.outline.rows = Rc::new(
            rows.into_iter()
                .map(|r| OutlineRow {
                    has_children: !r.symbol.children.is_empty(),
                    collapsed: !filtering && collapsed.contains(&r.path),
                    path: r.path,
                    depth: r.depth,
                    name: r.symbol.name.clone(),
                    detail: r.symbol.detail.clone(),
                    kind: r.symbol.kind,
                    deprecated: r.symbol.deprecated,
                    matches: r.name_matches,
                    problems: r.problems,
                })
                .collect(),
        );
        self.outline.all_collapsed = model
            .symbols
            .iter()
            .enumerate()
            .all(|(i, s)| s.children.is_empty() || collapsed.contains([i].as_slice()));
        self.outline.builds.set(self.outline.builds.get() + 1);
        // A selection that is no longer a row goes.
        if let Some(sel) = &self.outline.selected
            && !self.outline.rows.iter().any(|r| &r.path == sel)
        {
            self.outline.selected = None;
        }
    }

    /// Follow cursor (`reveal`): the symbol around the cursor is selected, its collapsed
    /// ancestors opened; the list scrolls (centred) only when its row is out of view. A symbol
    /// the filter hides gives way to its nearest visible ancestor.
    fn outline_follow(
        &mut self,
        model: &Model,
        view: &gpui::Entity<nv_editor_view::EditorView>,
        head: usize,
        cx: &mut Context<Self>,
    ) {
        let target = reveal_path(&model.symbols, head);
        if target.is_empty() {
            return;
        }
        let c = self.outline.collapse_for(model.doc);
        let before = c.paths.len();
        for n in 1..target.len() {
            c.paths.remove(&target[..n]);
        }
        if c.paths.len() != before {
            self.outline.collapse_rev += 1;
            self.outline_build_rows(model, view, cx);
            if let Some(key) = &mut self.outline.rows_key {
                key.collapsed = self.outline.collapse_rev;
            }
        }
        let mut path = target;
        while !path.is_empty() {
            if let Some(ix) = self.outline.rows.iter().position(|r| r.path == path) {
                self.outline.selected = Some(path);
                // The list scrolls only when the row is out of its viewport.
                self.outline
                    .scroll
                    .scroll_to_item(ix, gpui::ScrollStrategy::Center);
                return;
            }
            path.pop();
        }
    }

    // ---- state ---------------------------------------------------------------------------

    fn outline_set_state(&mut self, state: OutlineState, cx: &mut Context<Self>) {
        if self.outline.state == state {
            return;
        }
        self.outline.state = state;
        self.outline_persist_state(cx);
        self.outline_sync(false, cx);
        cx.notify();
    }

    pub fn outline_state(&self) -> OutlineState {
        self.outline.state.clone()
    }

    pub(crate) fn outline_toggle_follow_cursor(&mut self, cx: &mut Context<Self>) {
        let mut s = self.outline.state.clone();
        s.follow_cursor = !s.follow_cursor;
        self.outline.followed = None;
        self.outline_set_state(s, cx);
    }

    pub(crate) fn outline_toggle_filter_on_type(&mut self, cx: &mut Context<Self>) {
        let mut s = self.outline.state.clone();
        s.filter_on_type = !s.filter_on_type;
        self.outline_set_state(s, cx);
    }

    pub(crate) fn outline_sort(&mut self, sort: SortBy, cx: &mut Context<Self>) {
        let mut s = self.outline.state.clone();
        s.sort_by = sort;
        self.outline_set_state(s, cx);
    }

    /// `outline.collapse`.
    pub(crate) fn outline_collapse_all(&mut self, cx: &mut Context<Self>) {
        let Some(model) = self.outline.model.clone() else {
            return;
        };
        let c = self.outline.collapse_for(model.doc);
        c.seeded = true;
        collect_parents(&model.symbols, &mut Vec::new(), &mut c.paths);
        self.outline.collapse_rev += 1;
        self.outline_sync(false, cx);
        cx.notify();
    }

    /// `outline.expand`.
    pub(crate) fn outline_expand_all(&mut self, cx: &mut Context<Self>) {
        let Some(model) = self.outline.model.clone() else {
            return;
        };
        let c = self.outline.collapse_for(model.doc);
        c.seeded = true;
        c.paths.clear();
        self.outline.collapse_rev += 1;
        self.outline_sync(false, cx);
        cx.notify();
    }

    /// `outlineAllCollapsed`: every top-level symbol is a leaf or folded (worked out when the
    /// rows were built).
    pub(crate) fn outline_all_collapsed(&self) -> bool {
        self.outline.all_collapsed
    }

    /// Whether the Outline lists anything (without copying the rows).
    pub(crate) fn outline_has_rows(&self) -> bool {
        !self.outline.rows.is_empty()
    }

    /// The rows now shown. For tests.
    #[doc(hidden)]
    pub fn outline_rows(&self) -> Vec<OutlineRow> {
        self.outline.rows.as_ref().clone()
    }

    #[doc(hidden)]
    pub fn outline_remembered_docs(&self) -> usize {
        self.outline.collapse.len()
    }

    #[doc(hidden)]
    pub fn outline_focus(&self) -> FocusHandle {
        self.outline.focus.clone()
    }

    #[doc(hidden)]
    pub fn outline_resync(&mut self, cx: &mut Context<Self>) {
        self.outline_sync(false, cx);
    }

    #[doc(hidden)]
    pub fn outline_message(&self) -> Option<String> {
        self.outline.message.as_ref().map(Message::text)
    }

    #[doc(hidden)]
    pub fn outline_source(&self) -> Option<Source> {
        self.outline.model.as_ref().map(|m| m.source)
    }

    #[doc(hidden)]
    pub fn outline_selected(&self) -> Option<Vec<usize>> {
        self.outline.selected.clone()
    }

    #[doc(hidden)]
    pub fn outline_builds(&self) -> u64 {
        self.outline.builds.get()
    }

    #[doc(hidden)]
    pub fn outline_syntax_copies(&self) -> u64 {
        self.outline.syntax_copies.get()
    }

    #[doc(hidden)]
    pub fn outline_bool_reads(&self) -> u64 {
        self.outline.bool_reads.get()
    }

    #[doc(hidden)]
    pub fn outline_scroll_top(&self) -> usize {
        let offset = self.outline.scroll.0.borrow().base_handle.offset();
        (-offset.y / gpui::px(l::LIST_ROW_HEIGHT)).floor().max(0.) as usize
    }

    #[doc(hidden)]
    pub fn outline_requests(&self) -> u64 {
        self.outline.requests.get()
    }

    // ---- opening a row ---------------------------------------------------------------------

    /// A click on a row: after a pause, or at once on the second click of a double click, the
    /// editor goes to the symbol: the cursor to the start of its name, or on a double click
    /// the whole symbol selected (`OutlineElement.reveal`).
    fn outline_click(
        &mut self,
        path: Vec<usize>,
        ev: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.outline.focus.clone(), cx);
        self.outline.selected = Some(path.clone());
        let double = ev.click_count() >= 2;
        self.outline.open_epoch += 1;
        let epoch = self.outline.open_epoch;
        if double {
            self.outline_reveal(&path, true, window, cx);
        } else {
            let timer = cx.background_executor().timer(OPEN_DELAY);
            cx.spawn_in(window, async move |this, cx| {
                timer.await;
                crate::documents::update_workbench(&this, cx, |wb, window, cx| {
                    if wb.outline.open_epoch == epoch {
                        wb.outline_reveal(&path, false, window, cx);
                    }
                })
                .await;
            })
            .detach();
        }
        cx.notify();
    }

    fn outline_reveal(
        &mut self,
        path: &[usize],
        select: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(model) = self.outline.model.clone() else {
            return;
        };
        let Some(symbol) = nv_syntax::symbol_at_indices(&model.symbols, path) else {
            return;
        };
        let target = if select {
            symbol.range.clone()
        } else {
            symbol.selection_range.start..symbol.selection_range.start
        };
        let Some(view) = self.doc(model.doc).map(|d| d.cursor_view().clone()) else {
            return;
        };
        view.update(cx, |v, cx| {
            v.update_editor(cx, |e| e.select_and_reveal(target))
        });
        if select {
            self.focus_active_editor(window, cx);
        }
        cx.notify();
    }

    // ---- keyboard ----------------------------------------------------------------------------

    /// A `list.*` command on the Outline tree.
    pub(crate) fn outline_list_command(
        &mut self,
        command: crate::lists::ListCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::lists::ListCommand as C;
        let rows = self.outline.rows.clone();
        let current = self
            .outline
            .selected
            .as_ref()
            .and_then(|p| rows.iter().position(|r| &r.path == p));
        let select = |wb: &mut Workbench, ix: usize| {
            wb.outline.selected = Some(rows[ix].path.clone());
            wb.outline
                .scroll
                .scroll_to_item(ix, gpui::ScrollStrategy::Nearest);
        };
        match command {
            C::Move(mv) => {
                if let Some(ix) = crate::lists::move_row(current, rows.len(), mv) {
                    select(self, ix);
                }
            }
            C::Select => {
                if let Some(ix) = current {
                    let path = rows[ix].path.clone();
                    self.outline_reveal(&path, false, window, cx);
                }
            }
            C::ToggleExpand => {
                if let Some(ix) = current {
                    self.outline_toggle(&rows[ix].path.clone(), None, cx);
                }
            }
            C::Expand => {
                if let Some(ix) = current {
                    let row = &rows[ix];
                    if row.has_children && row.collapsed {
                        self.outline_toggle(&row.path.clone(), Some(false), cx);
                    } else if row.has_children && ix + 1 < rows.len() {
                        select(self, ix + 1);
                    }
                }
            }
            C::Collapse => {
                if let Some(ix) = current {
                    let row = &rows[ix];
                    if row.has_children && !row.collapsed {
                        self.outline_toggle(&row.path.clone(), Some(true), cx);
                    } else if row.path.len() > 1 {
                        let parent = &row.path[..row.path.len() - 1];
                        if let Some(p) = rows.iter().position(|r| r.path == parent) {
                            select(self, p);
                        }
                    }
                }
            }
            C::CollapseAll => self.outline_collapse_all(cx),
            C::Clear => {
                if self.outline.filter.is_empty() {
                    self.outline.selected = None;
                } else {
                    self.outline.filter.clear();
                    self.outline_sync(false, cx);
                }
            }
        }
        cx.notify();
    }

    /// Fold or unfold a symbol (`collapsed`: the state wanted; `None`: flip).
    pub(crate) fn outline_toggle(
        &mut self,
        path: &[usize],
        collapsed: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.outline.model.as_ref().map(|m| m.doc) else {
            return;
        };
        let c = self.outline.collapse_for(doc);
        let now = c.paths.contains(path);
        match collapsed.unwrap_or(!now) {
            true => c.paths.insert(path.to_vec()),
            false => c.paths.remove(path),
        };
        self.outline.collapse_rev += 1;
        self.outline_sync(false, cx);
    }

    /// Type to filter: a printable key adds to the filter, backspace takes one away, escape
    /// clears it.
    fn outline_key(&mut self, ev: &gpui::KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let m = &ev.keystroke.modifiers;
        if m.control || m.platform || m.alt {
            return false;
        }
        let before = self.outline.filter.clone();
        match ev.keystroke.key.as_str() {
            "backspace" => {
                self.outline.filter.pop();
            }
            "escape" if !self.outline.filter.is_empty() => self.outline.filter.clear(),
            _ => match &ev.keystroke.key_char {
                Some(text) if text.chars().all(|c| !c.is_control()) && !text.is_empty() => {
                    self.outline.filter.push_str(text)
                }
                _ => return false,
            },
        }
        if self.outline.filter != before {
            self.outline_sync(false, cx);
            cx.notify();
        }
        true
    }

    /// `outline.focus`: show the Explorer, open the pane and focus its tree.
    pub fn focus_outline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_visible = true;
        self.sidebar_view = crate::search_view::SidebarView::Explorer;
        self.panes.set_visible(OUTLINE, true);
        self.panes.set_collapsed(OUTLINE, false);
        self.outline_sync(false, cx);
        window.focus(&self.outline.focus.clone(), cx);
        cx.notify();
    }

    pub(crate) fn write_outline_context(&self, keys: &mut nv_keymap::ContextKeys) {
        keys.set_bool("outlineFollowsCursor", self.outline.state.follow_cursor);
        keys.set_bool("outlineFiltersOnType", self.outline.state.filter_on_type);
        keys.set("outlineSortMode", self.outline.state.sort_by as u8 as f64);
        keys.set_bool("outlineAllCollapsed", self.outline_all_collapsed());
        keys.set_bool(
            "outlineFocused",
            self.outline.focused && !self.panes.is_collapsed(OUTLINE),
        );
    }

    // ---- drawing -----------------------------------------------------------------------------

    /// The pane's body, `body` tall.
    pub(crate) fn render_outline_body(&self, body: f32, cx: &Context<Self>) -> AnyElement {
        let t = cx.theme();
        let frame = div()
            .id("outline-body")
            .debug_selector(|| "outline-body".into())
            .track_focus(&self.outline.focus)
            .on_key_down(cx.listener(|wb, ev: &gpui::KeyDownEvent, _, cx| {
                if wb.outline_key(ev, cx) {
                    cx.stop_propagation();
                }
            }))
            .relative()
            .flex_none()
            .h(px(body))
            .w_full()
            .overflow_hidden();
        if let Some(message) = &self.outline.message {
            return frame
                .child(
                    div()
                        .debug_selector(|| "outline-message".into())
                        .px(px(22.))
                        .pt(px(10.))
                        .opacity(0.5)
                        .text_color(color(t, "sideBar.foreground"))
                        .child(message.text()),
                )
                .into_any_element();
        }
        let rows = self.outline.rows.clone();
        let count = rows.len();
        let list = uniform_list(
            "outline-tree",
            count,
            cx.processor(
                move |wb: &mut Workbench, range: Range<usize>, _window, cx| {
                    let rows = wb.outline.rows.clone();
                    let look = wb.outline_row_look();
                    range
                        .filter_map(|ix| {
                            Some(crate::parts::list_item(wb.render_outline_row(
                                ix,
                                rows.get(ix)?,
                                look,
                                cx,
                            )))
                        })
                        .collect()
                },
            ),
        )
        .track_scroll(&self.outline.scroll)
        .debug_selector(|| "outline-tree".into())
        .size_full();
        frame
            .child(list)
            .when(!self.outline.filter.is_empty(), |d| {
                d.child(
                    div()
                        .debug_selector(|| "outline-find".into())
                        .absolute()
                        .top(px(4.))
                        .right(px(18.))
                        .px(px(6.))
                        .h(px(22.))
                        .flex()
                        .items_center()
                        .border_1()
                        .border_color(color(t, "focusBorder"))
                        .bg(color(t, "editorWidget.background"))
                        .text_color(color(t, "input.foreground"))
                        .child(self.outline.filter.clone()),
                )
            })
            .into_any_element()
    }

    /// The settings a row draws with, read once per frame.
    fn outline_row_look(&self) -> RowLook {
        let problems_on = self.outline_bool("problems.visibility", true);
        RowLook {
            colors: problems_on && self.outline_bool("outline.problems.colors", true),
            badges: problems_on && self.outline_bool("outline.problems.badges", true),
            icons: self.outline_bool("outline.icons", true),
        }
    }

    fn render_outline_row(
        &self,
        ix: usize,
        row: &OutlineRow,
        look: RowLook,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let t = cx.theme();
        let selected = self.outline.selected.as_ref() == Some(&row.path);
        let focused = self.outline.focused;
        let on_selection = selected && focused;
        let fg = if on_selection {
            color(t, "list.activeSelectionForeground")
        } else {
            color(t, "sideBar.foreground")
        };
        let (problem_colors, problem_badges) = (look.colors, look.badges);
        let problem_color = row.problems.map(|p| {
            color(
                t,
                if p.top == nv_lsp::Severity::Error {
                    "list.errorForeground"
                } else {
                    "list.warningForeground"
                },
            )
        });
        // A selected focused row keeps its own colours (`color: inherit !important`).
        let label_color = problem_color
            .filter(|_| problem_colors && !on_selection)
            .unwrap_or(fg);
        let path = row.path.clone();
        let toggle_path = row.path.clone();
        let tip = format!("{} ({})", row.name, row.kind.label());
        let name: AnyElement = if row.matches.is_empty() {
            row.name.clone().into_any_element()
        } else {
            let style = gpui::HighlightStyle {
                font_weight: Some(FontWeight::BOLD),
                color: Some(color(t, "list.highlightForeground")),
                ..gpui::HighlightStyle::default()
            };
            gpui::StyledText::new(row.name.clone())
                .with_highlights(row.matches.iter().map(|r| (r.clone(), style)))
                .into_any_element()
        };
        let badge = row.problems.filter(|_| problem_badges).map(|p| {
            let c = problem_color.unwrap_or(fg);
            let c = if on_selection { fg } else { c };
            let title = strings::problem_title(p.count);
            let base = div()
                .id(("outline-badge", ix))
                .debug_selector(move || format!("outline-badge-{ix}"))
                .tooltip(move |_, cx| {
                    cx.new(|_| crate::code_actions::ReasonTip(title.clone()))
                        .into()
                })
                .flex_none()
                .ml_auto()
                .pl(px(5.))
                .text_color(c);
            if p.count == 0 {
                // `.bubble`: the codicon at 14px, 0.4 opacity, 8px of padding.
                base.pr(px(8.))
                    .opacity(0.4)
                    .child(icon(Icon::CircleFilled, px(14.), c))
                    .into_any_element()
            } else {
                base.pr(px(12.))
                    .opacity(0.75)
                    .text_size(px(13. * 0.9))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(problem_badge(p.count))
                    .into_any_element()
            }
        });
        let icons_on = look.icons;
        div()
            .id(("outline-row", ix))
            .debug_selector(move || format!("outline-row-{ix}"))
            .h(px(l::LIST_ROW_HEIGHT))
            .mx(px(l::LIST_ROW_INSET))
            .flex()
            .items_center()
            .rounded(px(l::LIST_ROW_RADIUS))
            .text_color(fg)
            .when(on_selection, |d| {
                d.bg(color(t, "list.activeSelectionBackground"))
            })
            .when(selected && !focused, |d| {
                d.bg(color(t, "list.inactiveSelectionBackground"))
            })
            .when(!selected, |d| {
                d.hover(|d| d.bg(color(t, "list.hoverBackground")))
            })
            .child(div().flex_none().w(px(l::tree_indent(row.depth))))
            .child(
                div()
                    .id(("outline-twistie", ix))
                    .debug_selector(move || format!("outline-twistie-{ix}"))
                    .flex_none()
                    .w(px(l::TREE_TWISTIE_WIDTH))
                    .mr(px(l::TREE_TWISTIE_PADDING))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(row.has_children, |d| {
                        d.child(icon(
                            if row.collapsed {
                                Icon::ChevronRight
                            } else {
                                Icon::ChevronDown
                            },
                            px(16.),
                            fg,
                        ))
                        .on_click(cx.listener(
                            move |wb, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                wb.outline_toggle(&toggle_path, None, cx);
                                cx.notify();
                            },
                        ))
                    }),
            )
            .when(icons_on, |d| {
                d.child(div().flex_none().pr(px(6.)).child(icon(
                    Icon::by_name(row.kind.codicon()).unwrap_or(Icon::SymbolMisc),
                    px(16.),
                    if on_selection {
                        fg
                    } else {
                        color(t, row.kind.color_key())
                    },
                )))
            })
            .child(
                div()
                    .id(("outline-label", ix))
                    .debug_selector(move || format!("outline-label-{ix}"))
                    .flex()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_color(label_color)
                    .when(row.deprecated, |d| d.line_through())
                    .tooltip(move |_, cx| {
                        cx.new(|_| crate::code_actions::ReasonTip(tip.clone()))
                            .into()
                    })
                    .child(name)
                    .children(row.detail.clone().map(|detail| {
                        div()
                            .ml(px(6.))
                            .opacity(0.7)
                            .text_size(px(13. * 0.9))
                            .child(detail)
                    })),
            )
            .children(badge)
            .on_click(cx.listener(move |wb, ev: &ClickEvent, window, cx| {
                wb.outline_click(path.clone(), ev, window, cx)
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
            )
    }

    /// A pane's header: the twistie, the upper-case title and the actions; a click folds the
    /// pane, a right click offers Hide.
    pub(crate) fn render_pane_header(
        &self,
        id: &'static str,
        title: &'static str,
        description: Option<String>,
        collapsed: bool,
        actions: Vec<AnyElement>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = cx.theme();
        let fg = color(t, "sideBarSectionHeader.foreground");
        div()
            .id(format!("{id}-header"))
            .debug_selector(move || format!("{id}-header"))
            .flex_none()
            .h(px(l::PANE_HEADER_HEIGHT))
            .pr(px(l::LIST_ROW_INSET))
            .flex()
            .items_center()
            .text_size(px(l::PANE_HEADER_FONT))
            .font_weight(FontWeight::BOLD)
            .text_color(fg)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |wb, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    wb.show_view_header_menu(
                        id,
                        crate::context_menus::pointer_anchor(ev.position),
                        window,
                        cx,
                    );
                }),
            )
            .on_click(cx.listener(move |wb, _, _, cx| {
                wb.panes.toggle(id);
                wb.outline_sync(false, cx);
                wb.timeline_sync(cx);
                wb.note_session_dirty(cx);
                cx.notify();
            }))
            .child(div().mx(px(l::PANE_HEADER_TWISTIE_MARGIN)).child(icon(
                if collapsed {
                    Icon::ChevronRight
                } else {
                    Icon::ChevronDown
                },
                px(16.),
                fg,
            )))
            .child(
                div()
                    .debug_selector(move || format!("{id}-title"))
                    .flex_none()
                    .child(title.to_uppercase()),
            )
            // `updateTitleDescription`: normal weight, dimmed, after the title.
            .children(description.map(|d| {
                div()
                    .debug_selector(move || format!("{id}-description"))
                    .ml(px(10.))
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .font_weight(FontWeight::NORMAL)
                    .opacity(0.6)
                    .child(d)
            }))
            .child(div().flex_1())
            .children(actions)
            .into_any_element()
    }

    /// The Outline pane's box in the container, when it shows.
    pub(crate) fn render_outline_pane(&self, b: &PaneBox, cx: &Context<Self>) -> AnyElement {
        let collapsed = self.panes.is_collapsed(OUTLINE);
        let show_actions = self.outline.focused || self.outline.hovered;
        let t = cx.theme();
        let fg = color(t, "icon.foreground");
        let button = |id: &'static str, i: Icon, command: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .size(px(l::TOOLBAR_BUTTON))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(l::LIST_ROW_RADIUS))
                .hover(|d| d.bg(color(t, "toolbar.hoverBackground")))
                .child(icon(i, px(l::TOOLBAR_ICON), fg))
                .on_click(cx.listener(move |wb, _, window, cx| {
                    cx.stop_propagation();
                    wb.run_command(command, window, cx)
                }))
        };
        let actions: Vec<AnyElement> = if collapsed || !show_actions {
            Vec::new()
        } else {
            vec![
                if self.outline_all_collapsed() {
                    button("outline-expand", Icon::ExpandAll, "outline.expand")
                } else {
                    button("outline-collapse", Icon::CollapseAll, "outline.collapse")
                }
                .into_any_element(),
                div()
                    .id("outline-more")
                    .debug_selector(|| "outline-more".into())
                    .relative()
                    .size(px(l::TOOLBAR_BUTTON))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(l::LIST_ROW_RADIUS))
                    .hover(|d| d.bg(color(t, "toolbar.hoverBackground")))
                    .child(icon(Icon::Ellipsis, px(l::TOOLBAR_ICON), fg))
                    .child(self.track_bounds("outline-more", 0))
                    .on_click(cx.listener(|wb, ev: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        let anchor = wb.button_anchor("outline-more", 0, ev.position());
                        wb.show_outline_menu(anchor, window, cx)
                    }))
                    .into_any_element(),
            ]
        };
        let header = self.render_pane_header(OUTLINE, "Outline", None, collapsed, actions, cx);
        let body = (!collapsed).then(|| self.render_outline_body(b.body, cx));
        div()
            .id("outline-pane")
            .debug_selector(|| "outline-pane".into())
            .flex_none()
            .h(px(b.header + b.body))
            .w_full()
            .flex()
            .flex_col()
            .on_hover(cx.listener(|wb, hovered: &bool, _, cx| {
                wb.outline.hovered = *hovered;
                cx.notify();
            }))
            .child(header)
            .children(body)
            .into_any_element()
    }

    /// The view title's "..." (`MenuId.ViewTitle` rows of the `config` and `sort` groups).
    pub(crate) fn show_outline_menu(
        &mut self,
        anchor: nv_widgets::context_menu::Rect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut keys = self.overflow_keys();
        keys.set("view", VIEW_ID);
        self.write_outline_context(&mut keys);
        self.show_context_menu(
            crate::context_menus::MenuRequest {
                menu: crate::context_menus::VIEW_TITLE,
                keys,
                args: nv_command::Args::none(),
                anchor,
                restore: crate::context_menus::Restore::Previous,
                label_arg: None,
                target: crate::context_menus::MenuTarget::Global,
            },
            window,
            cx,
        );
    }
}

/// The paths of every symbol with children (what Collapse All folds).
fn collect_parents(symbols: &[Symbol], path: &mut Vec<usize>, out: &mut HashSet<Vec<usize>>) {
    for (i, s) in symbols.iter().enumerate() {
        if s.children.is_empty() {
            continue;
        }
        path.push(i);
        out.insert(path.clone());
        collect_parents(&s.children, path, out);
        path.pop();
    }
}

pub(crate) fn register_outline_commands(
    reg: &mut nv_command::Registry<crate::globals::AppHandler>,
) {
    use crate::commands::register_on_workbench as register;
    // `outline.focus` is the view's focus command (`focus_views`).
    register(
        reg,
        "outline.collapse",
        "Collapse All",
        None,
        |wb, _, cx| wb.outline_collapse_all(cx),
    );
    register(reg, "outline.expand", "Expand All", None, |wb, _, cx| {
        wb.outline_expand_all(cx)
    });
    register(
        reg,
        "outline.followCursor",
        "Follow Cursor",
        None,
        |wb, _, cx| wb.outline_toggle_follow_cursor(cx),
    );
    register(
        reg,
        "outline.filterOnType",
        "Filter on Type",
        None,
        |wb, _, cx| wb.outline_toggle_filter_on_type(cx),
    );
    register(
        reg,
        "outline.sortByPosition",
        "Sort By: Position",
        None,
        |wb, _, cx| wb.outline_sort(SortBy::Position, cx),
    );
    register(
        reg,
        "outline.sortByName",
        "Sort By: Name",
        None,
        |wb, _, cx| wb.outline_sort(SortBy::Name, cx),
    );
    register(
        reg,
        "outline.sortByKind",
        "Sort By: Category",
        None,
        |wb, _, cx| wb.outline_sort(SortBy::Kind, cx),
    );
}
