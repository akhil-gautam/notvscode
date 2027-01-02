//! A window's state between launches: [`capture_window`] reads it off a window, the debounced
//! save keeps it in `storage.json` ([`Workbench::note_session_dirty`]), and
//! [`Workbench::restore_session`] puts it on a new window.
//!
//! Restoring goes through the ordinary open paths: the folder through `open_folder_now`
//! (which decides Workspace Trust before anything the folder controls runs) and each file
//! through `open_path_with`, whose load ends in `lsp_open`, the only way a document reaches a
//! language server. Nothing here starts a server, a terminal or an agent.
use crate::{
    documents::{DocId, PaneDoc, PaneKind, absolute_clean},
    folder::{flush_storage, storage, update_storage},
    panel::PanelView,
    search_view::SidebarView,
    workbench::Workbench,
    zen::{ZenExit, ZenSettings},
};
use crate::{layout::PanelPosition, part_sizes::Part};
use gpui::{App, Context, Entity, Global, Window};
use nv_editor_view::EditorView;
use nv_text::{Point, SelRange, Selections};
use nv_workspace::{
    GroupId, OpenMode,
    session::{
        GroupSession, LayoutSession, MAX_SELECTIONS, SavedBounds, SelectionPos, TabSession,
        ViewState, WindowMode, WindowSession,
    },
};
use std::{path::PathBuf, time::Duration};

/// How long after the first change the session is written.
pub const SAVE_DELAY: Duration = Duration::from_secs(5);

/// Present when this process must not read or write the session (the parity capture's pinned
/// window).
struct SessionWritesOff;

impl Global for SessionWritesOff {}

/// The session is neither read nor written for the rest of the process.
pub fn disable_session_writes(cx: &mut App) {
    cx.set_global(SessionWritesOff);
}

fn writes_enabled(cx: &App) -> bool {
    !cx.has_global::<SessionWritesOff>()
}

/// A window's session bookkeeping.
pub(crate) struct WindowState {
    /// Names this window's entry in `storage.json` (and, later, its backup folder).
    pub backup_id: String,
    /// A save is waiting for [`SAVE_DELAY`].
    save_scheduled: bool,
    /// The app is quitting: this window's close is not a close the session remembers.
    pub quitting: bool,
    /// View state waiting for its file's text.
    pending_views: Vec<PendingView>,
    /// How many scheduled saves have run (for tests).
    saves_run: usize,
}

struct PendingView {
    path: PathBuf,
    group: GroupId,
    view: ViewState,
}

impl WindowState {
    pub fn new() -> Self {
        Self {
            backup_id: nv_workspace::session::new_backup_id(),
            save_scheduled: false,
            quitting: false,
            pending_views: Vec::new(),
            saves_run: 0,
        }
    }
}

/// The layout of a window nobody has touched.
fn default_layout() -> LayoutSession {
    LayoutSession {
        sidebar_visible: true,
        sidebar_view: "explorer".into(),
        sidebar_width: None,
        panel_visible: false,
        panel_view: "terminal".into(),
        panel_height: None,
        panel_maximized: false,
        aux_width: None,
        panel_width: None,
        panel_position: Some("bottom".into()),
        sidebar_position: None,
        centered: Some(false),
        aux_visible: true,
        zen: None,
        aux_maximized: None,
    }
}

/// Nothing worth remembering: no folder, no tabs, the default layout.
fn is_hollow(ws: &WindowSession) -> bool {
    ws.folder.is_none() && ws.groups.is_empty() && ws.layout == default_layout()
}

fn sidebar_name(view: SidebarView) -> &'static str {
    match view {
        // The placeholders have nothing worth restoring; the format stays as it was.
        SidebarView::Explorer
        | SidebarView::RunAndDebug
        | SidebarView::Extensions
        | SidebarView::Extension(_) => "explorer",
        SidebarView::Search => "search",
        SidebarView::Scm => "scm",
        SidebarView::References => "references",
    }
}

fn panel_name(view: PanelView) -> &'static str {
    match view {
        PanelView::Problems => "problems",
        PanelView::Output => "output",
        PanelView::DebugConsole => "debugConsole",
        PanelView::Terminal => "terminal",
        PanelView::Ports => "ports",
        // Whether it is there is not known before its extension runs.
        PanelView::Extension(..) => "terminal",
    }
}

fn panel_view_named(name: &str) -> Option<PanelView> {
    PanelView::ALL.into_iter().find(|v| panel_name(*v) == name)
}

fn pane_name(kind: &PaneKind) -> &'static str {
    match kind {
        PaneKind::WorkspaceTrust => "workspaceTrust",
        PaneKind::Settings => "settings",
        PaneKind::Keybindings => "keybindings",
        PaneKind::Welcome => "welcome",
        PaneKind::Git => "git",
        PaneKind::Page(_) => "page",
        PaneKind::Extension(_) => "extension",
    }
}

fn selection_pos(rope: &nv_text::Rope, range: &SelRange) -> SelectionPos {
    let anchor = rope.offset_to_point(range.anchor);
    let head = rope.offset_to_point(range.head);
    SelectionPos {
        anchor_line: anchor.row as u32,
        anchor_col: anchor.col as u32,
        head_line: head.row as u32,
        head_col: head.col as u32,
    }
}

/// The selections (the primary first), folds and scroll position of a view. The top is a buffer
/// line and column plus a fraction of a row, not a display row.
pub(crate) fn view_state(view: &Entity<EditorView>, cx: &App) -> ViewState {
    let v = view.read(cx);
    let editor = v.editor();
    let rope = editor.rope();
    let selections = editor.selections();
    let primary = selections.primary_index();
    let ranges = selections.ranges();
    let mut positions = vec![selection_pos(&rope, &ranges[primary])];
    positions.extend(
        ranges
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != primary)
            .map(|(_, r)| selection_pos(&rope, r)),
    );
    positions.truncate(MAX_SELECTIONS);
    // The top is a text position: a restored view wraps and folds only when it first paints.
    let top = editor.view_top();
    let line = rope.byte_to_line(top.offset);
    ViewState {
        selections: positions,
        scroll_top: line as f32 + top.fraction,
        scroll_col: (top.offset - rope.line_to_byte(line)) as u32,
        scroll_left: v.scroll_position().1,
        folded: editor.folded_ranges(),
    }
}

/// Puts the selections and scroll position of `state` back on `view`.
pub(crate) fn apply_view_state(view: &Entity<EditorView>, state: &ViewState, cx: &mut App) {
    view.update(cx, |v, cx| {
        v.update_editor(cx, |e| {
            let rope = e.rope();
            let offset =
                |line: u32, col: u32| rope.point_to_offset(Point::new(line as usize, col as usize));
            let ranges: Vec<SelRange> = state
                .selections
                .iter()
                .map(|s| {
                    SelRange::new(
                        offset(s.anchor_line, s.anchor_col),
                        offset(s.head_line, s.head_col),
                    )
                })
                .collect();
            if !ranges.is_empty() {
                e.set_selections(Selections::from_ranges(ranges, 0));
            }
            if !state.folded.is_empty() {
                e.refresh_folding();
                e.apply_folded_ranges(&state.folded);
            }
            // Fold first: the view wraps at its first paint, which keeps this line on top.
            let top = if state.scroll_top.is_finite() {
                state.scroll_top.max(0.0)
            } else {
                0.0
            };
            let last = rope.len_lines().saturating_sub(1);
            let line = (top.floor() as usize).min(last);
            let range = rope.line_range(line);
            e.set_view_top(nv_editor::ViewTop {
                offset: (range.start + state.scroll_col as usize).min(range.end),
                fraction: top.fract(),
            });
        });
        v.set_scroll_x(state.scroll_left, cx);
    });
}

/// What `window` remembers: its folder, bounds, layout and editors. Untitled and diff editors
/// are not part of it (nothing of them is kept), and nor is whether a file is modified.
pub fn capture_window(wb: &Workbench, window: &Window, cx: &App) -> WindowSession {
    let (mode, bounds) = match window.window_bounds() {
        gpui::WindowBounds::Windowed(b) => (WindowMode::Normal, b),
        gpui::WindowBounds::Maximized(b) => (WindowMode::Maximized, b),
        gpui::WindowBounds::Fullscreen(b) => (WindowMode::Fullscreen, b),
    };
    let bounds = SavedBounds {
        x: f32::from(bounds.origin.x),
        y: f32::from(bounds.origin.y),
        width: f32::from(bounds.size.width),
        height: f32::from(bounds.size.height),
    };
    let sizes = wb.groups.sizes();
    let mut groups: Vec<GroupSession> = Vec::new();
    let mut skipped = Vec::new();
    let mut active_group = 0;
    for (gi, group) in wb.groups.groups().iter().enumerate() {
        let mut tabs = Vec::new();
        let mut active = None;
        for (ti, tab) in group.tabs().iter().enumerate() {
            let Some(doc) = wb.doc(tab.doc) else { continue };
            let of_extension =
                |p: &PaneDoc| matches!(p.kind, PaneKind::Page(_) | PaneKind::Extension(_));
            let saved = if doc.pane.as_ref().is_some_and(of_extension) {
                // Only its extension, or the store, could bring it back.
                continue;
            } else if let Some(pane) = &doc.pane {
                TabSession::Pane {
                    pane: pane_name(&pane.kind).into(),
                }
            } else if doc.untitled.is_some() || doc.diff.is_some() {
                continue;
            } else if let Some(path) = &doc.path {
                let view = match doc.view_in(group.id) {
                    Some(v) if !doc.loading => Some(view_state(v, cx)),
                    _ => wb
                        .session
                        .pending_views
                        .iter()
                        .find(|p| p.group == group.id && p.path == *path)
                        .map(|p| p.view.clone()),
                };
                TabSession::File {
                    path: path.clone(),
                    preview: tab.preview,
                    sticky: group.is_sticky(ti),
                    view,
                }
            } else {
                continue;
            };
            if group.active_index() == Some(ti) {
                active = Some(tabs.len());
            }
            tabs.push(saved);
        }
        if tabs.is_empty() {
            skipped.push(group.id);
            continue;
        }
        if gi == wb.groups.active_index() {
            active_group = groups.len();
        }
        groups.push(GroupSession {
            active: active.or(Some(0)),
            tabs,
            share: sizes.get(gi).copied().unwrap_or(0.0),
        });
    }
    let total: f32 = groups.iter().map(|g| g.share).sum();
    if total > f32::EPSILON {
        groups.iter_mut().for_each(|g| g.share /= total);
    }
    // The tree of the groups that are saved: a group with nothing to save is collapsed out of
    // it, so its leaves are exactly `groups`.
    let grid = (!groups.is_empty()).then(|| wb.groups.layout_without(&skipped));
    WindowSession {
        folder: wb.folder.clone(),
        bounds: Some(bounds),
        mode,
        layout: wb.layout_state(),
        grid,
        groups,
        active_group,
        // Only a level that differs from the configured one is this window's own.
        zoom_level: cx
            .try_global::<nv_editor_view::zoom::WindowZoom>()
            .map(|z| z.level(window.window_handle().window_id()))
            .filter(|l| *l != wb.configured_window_zoom()),
        backup_id: wb.session.backup_id.clone(),
    }
}

impl Workbench {
    /// The part sizes, positions and visibility the window keeps. A size is saved only once
    /// the user sized the part (a part nobody sized follows the window's defaults).
    pub fn layout_state(&self) -> LayoutSession {
        let sized = |part: Part| self.sized.contains(&part).then(|| self.sizes.get(part));
        LayoutSession {
            sidebar_visible: self.sidebar_visible,
            sidebar_view: sidebar_name(self.sidebar_view).into(),
            sidebar_width: sized(Part::SideBar),
            aux_width: sized(Part::AuxBar),
            panel_visible: self.panel_visible,
            panel_view: panel_name(self.panel_view).into(),
            panel_height: sized(Part::Panel),
            panel_width: self.panel_width_sized.then_some(self.sizes.panel_width),
            panel_position: Some(self.panel_position.as_str().into()),
            // `workbench.sideBar.location` decides the side (bundle ~18860008), never the session.
            sidebar_position: None,
            centered: Some(self.centered_flag()),
            panel_maximized: self.panel_maximized,
            aux_visible: self.aux_visible,
            zen: self.zen_exit_info().map(|exit| exit.to_session()),
            aux_maximized: self.aux_maximized,
        }
    }

    /// Put a saved layout back. Fields are set, not toggled: no focus moves and no terminal
    /// starts. A layout without a side bar view is one that was never saved and changes
    /// nothing.
    pub fn apply_layout_state(&mut self, layout: &LayoutSession) {
        if layout.sidebar_view.is_empty() {
            return;
        }
        self.sidebar_visible = layout.sidebar_visible;
        self.sidebar_view = match layout.sidebar_view.as_str() {
            "search" => SidebarView::Search,
            "scm" => SidebarView::Scm,
            _ => SidebarView::Explorer,
        };
        self.panel_visible = layout.panel_visible;
        if let Some(view) = panel_view_named(&layout.panel_view) {
            self.panel_view = view;
        }
        self.panel_maximized = layout.panel_maximized;
        self.aux_visible = layout.aux_visible;
        self.aux_maximized = layout.aux_maximized;
        // The sizes and positions of 7C-T9b; a session from before them has none of these.
        let finite = |v: Option<f32>| v.filter(|v| v.is_finite() && *v >= 0.0);
        for (part, saved) in [
            (Part::SideBar, finite(layout.sidebar_width)),
            (Part::AuxBar, finite(layout.aux_width)),
            (Part::Panel, finite(layout.panel_height)),
        ] {
            if let Some(size) = saved {
                self.sizes.set(part, size);
                self.sized.insert(part);
            }
        }
        if let Some(width) = finite(layout.panel_width) {
            self.sizes.panel_width = width;
            self.panel_width_sized = true;
        }
        if let Some(pos) = &layout.panel_position {
            self.panel_position =
                PanelPosition::parse(Some(&serde_json::Value::from(pos.as_str())));
        }
        if let Some(centered) = layout.centered {
            self.centered = centered;
        }
    }

    /// Open the folder, put the layout back and open the tabs of `ws` in this (new) window.
    /// The folder is opened first, so Workspace Trust is decided before the files load; a
    /// folder or file that is gone is skipped. With `restore_editors` false only the folder
    /// and the layout come back.
    pub fn restore_session(
        &mut self,
        ws: WindowSession,
        restore_editors: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !ws.backup_id.is_empty() {
            self.session.backup_id = ws.backup_id.clone();
        }
        if let Some(folder) = ws.folder.as_ref().filter(|f| f.is_dir()) {
            let folder = folder.canonicalize().unwrap_or_else(|_| folder.clone());
            self.open_folder_now(folder, window, cx);
        } else if self.folder.is_none() {
            // The empty window is the saved one again: its own trust decision applies.
            self.refresh_trust(window, cx);
        }
        self.apply_layout_state(&ws.layout);
        if let Some(level) = ws.zoom_level {
            use gpui::BorrowAppContext as _;
            let id = window.window_handle().window_id();
            cx.default_global::<nv_editor_view::zoom::WindowZoom>();
            cx.update_global::<nv_editor_view::zoom::WindowZoom, _>(|z, _| z.set(id, level));
        }
        if let Some(saved) = &ws.layout.zen {
            if ZenSettings::read(&self.settings).restore {
                self.restore_zen_mode(Some(ZenExit::from_session(saved)), window, cx);
            } else {
                self.drop_saved_zen_mode(saved, window, cx);
            }
        }
        let empty = self.groups.groups().iter().all(|g| g.tabs().is_empty());
        // The restored tabs are not the user opening an editor: a maximized chat stays so.
        let maximized = self.aux_maximized.take();
        if restore_editors && empty {
            self.restore_groups(&ws, window, cx);
        }
        // Hot exit: the unsaved text comes back, dirty.
        self.restore_backups(window, cx);
        self.aux_maximized = maximized;
        if maximized.is_some() {
            self.focus_main_part(window, cx);
        }
        self.sync_editor_state(window, cx);
        cx.notify();
    }

    fn restore_groups(&mut self, ws: &WindowSession, window: &mut Window, cx: &mut Context<Self>) {
        // A group none of whose tabs can come back is not made.
        let comes_back = |t: &TabSession| match t {
            TabSession::File { path, .. } => std::fs::metadata(path).is_ok_and(|m| m.is_file()),
            TabSession::Pane { pane } => {
                pane == "workspaceTrust" || pane == "settings" || pane == "keybindings"
            }
            TabSession::Untitled { .. } => false,
        };
        let kept: Vec<usize> = (0..ws.groups.len())
            .filter(|&i| ws.groups[i].tabs.iter().any(comes_back))
            .collect();
        let groups: Vec<&GroupSession> = kept.iter().map(|&i| &ws.groups[i]).collect();
        // The saved active group, or the next one that is made, or the last.
        let active_group = kept
            .iter()
            .position(|&i| i >= ws.active_group)
            .unwrap_or(kept.len().saturating_sub(1));
        // The folder opens before any tab (and so before trust could be asked about one).
        debug_assert!(
            ws.folder.as_deref().is_none_or(|f| !f.is_dir()) || self.folder.is_some(),
            "restore_groups runs after the folder is open"
        );
        for _ in 1..groups.len() {
            self.groups.split_right();
        }
        // The saved tree (2D layouts, nested sizes) replaces the columns just made, when its
        // leaves are exactly the groups that come back.
        let grid = ws
            .grid
            .as_ref()
            .filter(|g| nv_workspace::grid::leaf_count(g) == groups.len());
        if let Some(grid) = grid {
            self.groups.apply_layout(grid);
        }
        let mut shares = Vec::new();
        for (i, saved) in groups.iter().enumerate() {
            self.groups.focus_group(i);
            let group_id = self.groups.groups()[i].id;
            let mut shown: Vec<Option<DocId>> = Vec::new();
            for tab in &saved.tabs {
                let id = match tab {
                    TabSession::File {
                        path,
                        preview,
                        sticky,
                        view,
                    } => {
                        let id = self.restore_file(path, *preview, i, window, cx);
                        if let Some(id) = id {
                            if *sticky {
                                self.groups.stick(i, id);
                            }
                            if let Some(view) = view {
                                self.session.pending_views.push(PendingView {
                                    path: absolute_clean(path.clone()),
                                    group: group_id,
                                    view: view.clone(),
                                });
                            }
                        }
                        id
                    }
                    TabSession::Pane { pane } if pane == "workspaceTrust" => {
                        Some(self.open_pane(PaneKind::WorkspaceTrust, window, cx))
                    }
                    TabSession::Pane { pane } if pane == "settings" => {
                        Some(self.open_pane(PaneKind::Settings, window, cx))
                    }
                    TabSession::Pane { pane } if pane == "keybindings" => {
                        Some(self.open_pane(PaneKind::Keybindings, window, cx))
                    }
                    TabSession::Pane { pane } if pane == "welcome" => {
                        Some(self.open_pane(PaneKind::Welcome, window, cx))
                    }
                    TabSession::Pane { pane } if pane == "git" => {
                        Some(self.open_pane(PaneKind::Git, window, cx))
                    }
                    // Untitled editors keep nothing yet, and an unknown pane is not ours.
                    TabSession::Untitled { .. } | TabSession::Pane { .. } => None,
                };
                shown.push(id);
            }
            // The saved active tab, or the next one that survived, or the last.
            let wanted = saved.active.unwrap_or(0);
            let id = shown
                .iter()
                .skip(wanted)
                .flatten()
                .next()
                .or_else(|| shown.iter().flatten().next_back())
                .copied();
            if let Some(index) = id.and_then(|id| self.groups.groups()[i].index_of(id)) {
                self.groups.activate(i, index);
            }
            shares.push(saved.share);
        }
        if grid.is_none() && self.groups.len() == shares.len() {
            self.groups.set_sizes(&shares);
        }
        self.groups.focus_group(active_group);
        self.sync_views(window, cx);
        let loaded: Vec<DocId> = self
            .documents
            .iter()
            .filter(|d| !d.loading)
            .map(|d| d.id)
            .collect();
        for id in loaded {
            self.apply_restored_view_state(id, cx);
        }
        self.focus_active_editor(window, cx);
    }

    /// Open `path` as a tab of group `group` through the ordinary open (`None` when the file
    /// is gone).
    fn restore_file(
        &mut self,
        path: &std::path::Path,
        preview: bool,
        group: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<DocId> {
        if !std::fs::metadata(path).is_ok_and(|m| m.is_file()) {
            return None;
        }
        let path = absolute_clean(path.to_path_buf());
        let mode = if preview {
            OpenMode::Preview
        } else {
            OpenMode::Pinned
        };
        match self.doc_for_path(&path) {
            Some(id) => {
                // Open in another group already: this one shows it too.
                if !self.groups.groups()[group].contains(id) {
                    let mode = if self.settings.settings().workbench.enable_preview {
                        mode
                    } else {
                        OpenMode::Pinned
                    };
                    let replaced = self.groups.open(id, mode, Some(group));
                    self.drop_unshown(replaced);
                }
                Some(id)
            }
            None => {
                self.open_path_with(path.clone(), mode, window, cx);
                self.doc_for_path(&path)
            }
        }
    }

    /// The saved cursor and scroll of `id`'s views, once its text is there (and unless
    /// `workbench.editor.restoreViewState` is off for its language).
    pub(crate) fn apply_restored_view_state(&mut self, id: DocId, cx: &mut Context<Self>) {
        let Some(path) = self.doc(id).and_then(|d| d.path.clone()) else {
            return;
        };
        if !self.session.pending_views.iter().any(|p| p.path == path) {
            return;
        }
        let language = self
            .language_for(&path)
            .map_or("plaintext", |l| l.config.id);
        let restore = self
            .settings
            .for_language(language)
            .workbench
            .restore_view_state;
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.session.pending_views)
            .into_iter()
            .partition(|p| p.path == path);
        self.session.pending_views = rest;
        if !restore {
            return;
        }
        for pending in mine {
            let Some(view) = self.doc(id).and_then(|d| d.view_in(pending.group).cloned()) else {
                continue;
            };
            apply_view_state(&view, &pending.view, cx);
        }
    }

    /// `state` waits for `path`'s text, to be put on its view in `group` once it has loaded.
    pub(crate) fn queue_view_state(&mut self, path: PathBuf, group: GroupId, state: ViewState) {
        self.session.pending_views.push(PendingView {
            path,
            group,
            view: state,
        });
    }

    /// Something the session keeps changed: write it [`SAVE_DELAY`] after the first change
    /// (later changes in the meantime go along with it).
    pub fn note_session_dirty(&mut self, cx: &mut Context<Self>) {
        if self.session.save_scheduled || !writes_enabled(cx) {
            return;
        }
        self.session.save_scheduled = true;
        let handle = self.window;
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            // Not dropped when the app is busy: `save_scheduled` would stay set and no later
            // change would be saved.
            crate::documents::update_window_workbench(handle, cx, |wb, window, cx| {
                wb.session.save_scheduled = false;
                wb.session.saves_run += 1;
                wb.save_session_entry(window, cx);
            })
            .await;
        })
        .detach();
    }

    /// How many of the saves [`Self::note_session_dirty`] schedules have run (for tests).
    #[doc(hidden)]
    pub fn session_saves_for_test(&self) -> usize {
        self.session.saves_run
    }

    /// Write this window's entry (or take it out, when there is nothing to remember).
    pub(crate) fn save_session_entry(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !writes_enabled(cx) {
            return;
        }
        // `onWillSaveState`: the Source Control input's histories and draft.
        self.scm_input_save_state(cx);
        let ws = capture_window(self, window, cx);
        let hollow = is_hollow(&ws);
        let listed = storage(cx).and_then(|s| {
            s.session
                .windows
                .iter()
                .find(|w| w.backup_id == ws.backup_id)
                .cloned()
        });
        if listed.as_ref() == Some(&ws) || (hollow && listed.is_none()) {
            return;
        }
        update_storage(cx, |s| {
            s.session.windows.retain(|w| w.backup_id != ws.backup_id);
            if !hollow {
                s.session.windows.push(ws);
                s.session.version = nv_workspace::session::SESSION_VERSION;
            }
        });
    }

    /// The window is closing. Unless the app is quitting (which keeps every window), the
    /// session forgets it: the last one to close is what `window.restoreWindows: one`
    /// reopens. Written at once. The last window to close leaves its bounds to the next
    /// window this process opens with none open.
    pub(crate) fn record_window_closed(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.session.quitting {
            return;
        }
        let me = window.window_handle().window_id();
        let others_remain = cx
            .windows()
            .iter()
            .any(|w| w.window_id() != me && w.downcast::<Workbench>().is_some());
        if !others_remain {
            cx.set_global(crate::window::LastClosedWindow(window.window_bounds()));
        }
        if !writes_enabled(cx) {
            return;
        }
        self.scm_input_save_state(cx);
        let ws = capture_window(self, window, cx);
        let hollow = is_hollow(&ws);
        update_storage(cx, |s| {
            if hollow {
                s.session.windows.retain(|w| w.backup_id != ws.backup_id);
                // The last window to close was an empty one: that is what reopens.
                if !others_remain {
                    s.session.windows.clear();
                    s.session.last_active = None;
                }
            } else {
                s.session.close_window(ws, others_remain);
                s.session.version = nv_workspace::session::SESSION_VERSION;
            }
        });
        flush_storage(cx);
    }

    /// The quit went ahead for this window: its entry as it is now, and the window is no
    /// longer one that closes by itself.
    pub(crate) fn save_session_for_quit(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.save_session_entry(window, cx);
        self.session.quitting = true;
    }
}

/// Quit: every window's session, written now. The focused window is the one `window.
/// restoreWindows: one` reopens.
pub fn save_all_windows(cx: &mut App) {
    if !writes_enabled(cx) {
        return;
    }
    let focused = cx.active_window();
    let mut sessions: Vec<WindowSession> = Vec::new();
    let mut last_active = None;
    // The focused window is an empty one: it is what reopens, so no project window's entry
    // stays as the one to restore.
    let mut focused_hollow = false;
    let mut seen = 0;
    for handle in cx.windows() {
        let Some(wb) = handle.downcast::<Workbench>() else {
            continue;
        };
        let Ok(ws) = wb.update(cx, |wb, window, cx| {
            wb.scm_input_save_state(cx);
            capture_window(wb, window, cx)
        }) else {
            continue;
        };
        seen += 1;
        if is_hollow(&ws) {
            focused_hollow |= Some(handle) == focused;
            continue;
        }
        if Some(handle) == focused {
            last_active = Some(ws.clone());
        }
        sessions.push(ws);
    }
    // No window to read (they are closing already): what each close recorded stays.
    if seen == 0 {
        return;
    }
    // Only empty windows are left: an empty window is what reopens (as when one closes last).
    let only_empty = sessions.is_empty();
    update_storage(cx, move |s| {
        s.session.windows = sessions;
        if last_active.is_some() {
            s.session.last_active = last_active;
        } else if only_empty || focused_hollow {
            s.session.last_active = None;
        }
        s.session.version = nv_workspace::session::SESSION_VERSION;
    });
    flush_storage(cx);
}
