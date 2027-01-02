//! The Explorer view's folder tree (`workbench.explorer.fileView`): the open folder's
//! entries loaded one directory at a time off the UI thread, kept in step with the disk by
//! a recursive watch, VS Code's list keyboard commands while it has focus, single click to
//! preview and double click to pin, and `explorer.autoReveal` of the active editor. With
//! no folder it shows VS Code's "no folder" welcome.
use crate::commands::register_on_workbench as register;
use crate::explorer_ops::{DraggedEntry, EditKind};
use crate::lists::{ListCommand, ListMove};
use crate::{
    documents::update_workbench,
    file_icons::file_icon,
    globals::{AppHandler, ThemeExt},
    layout::{self as l, ShellColors},
    settings::FileWatching,
    theme_ext::{color, hsla_of},
    workbench::Workbench,
};
use futures::StreamExt;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, MouseButton, MouseDownEvent,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use nv_command::Registry;
use nv_fs::watch::{WatchBatch, Watcher};
use nv_icons::{Icon, icon};
use nv_keymap::ContextKeys;
use nv_workspace::{EntryKind, ExcludeSet, FileTree, GitIgnore, OpenMode, read_dir_entries};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// VS Code's welcome text in the Explorer without a folder.
pub const NO_FOLDER_MESSAGE: &str = "You have not yet opened a folder.";
/// The welcome view's button.
pub const OPEN_FOLDER_BUTTON: &str = "Open Folder";

/// How long disk events must be quiet before the tree re-reads folders.
const WATCH_DEBOUNCE: Duration = Duration::from_millis(100);

/// A row of the tree list.
#[derive(Clone, Debug)]
enum ViewRow {
    Entry(nv_workspace::Row),
    /// The New File / New Folder box.
    New {
        depth: usize,
        folder: bool,
    },
}

/// The rows the list shows, without copying them: the tree's shared rows, and where the
/// New File / New Folder box sits among them. A row is cloned only when it is drawn.
struct ViewRows {
    rows: std::rc::Rc<Vec<nv_workspace::Row>>,
    /// (index, depth, is a folder)
    new_box: Option<(usize, usize, bool)>,
}

impl ViewRows {
    fn len(&self) -> usize {
        self.rows.len() + usize::from(self.new_box.is_some())
    }

    fn get(&self, ix: usize) -> Option<ViewRow> {
        match self.new_box {
            Some((at, depth, folder)) if ix == at => Some(ViewRow::New { depth, folder }),
            Some((at, ..)) if ix > at => self.rows.get(ix - 1).cloned().map(ViewRow::Entry),
            _ => self.rows.get(ix).cloned().map(ViewRow::Entry),
        }
    }

    /// The row the inline box edits: (index, depth).
    fn edited(&self, kind: &EditKind) -> Option<(usize, usize)> {
        match kind {
            EditKind::New { .. } => self.new_box.map(|(at, depth, _)| (at, depth)),
            EditKind::Rename { path } => {
                let i = self.rows.iter().position(|r| &r.path == path)?;
                let shifted = self.new_box.is_some_and(|(at, ..)| i >= at);
                Some((i + usize::from(shifted), self.rows[i].depth))
            }
        }
    }
}

struct RowColors {
    fg: gpui::Hsla,
    ignored: gpui::Hsla,
    hover: gpui::Hsla,
    outline: gpui::Hsla,
    drop: gpui::Hsla,
    input_border: gpui::Hsla,
    error_border: gpui::Hsla,
    sel_bg: gpui::Hsla,
    sel_fg: gpui::Hsla,
}

impl Explorer {
    /// How far the list is scrolled, pixels (negative: down). For tests.
    #[doc(hidden)]
    pub fn scroll_offset_y(&self) -> f32 {
        f32::from(self.scroll.0.borrow().base_handle.offset().y)
    }
}

pub struct Explorer {
    pub tree: FileTree,
    pub(crate) scroll: UniformListScrollHandle,
    /// A path to select once its folders are loaded (`explorer.autoReveal`).
    pub(crate) pending_reveal: Option<PathBuf>,
    /// The inline New File / New Folder / Rename box.
    pub edit: Option<crate::explorer_ops::ExplorerEdit>,
    /// `files.exclude` and `explorer.excludeGitIgnore` the tree filters with.
    filter: (Vec<(String, nv_settings::ExcludeValue)>, bool),
    /// Whether listings carry modification times (`explorer.sortOrder` `modified`).
    timed: bool,
    _watcher: Option<Watcher>,
}

impl Workbench {
    /// Build the tree for the open folder (or drop it without one) and read the root.
    pub(crate) fn reset_explorer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.folder.clone() else {
            self.explorer = None;
            return;
        };
        let s = self.settings.settings();
        let filter = (s.files.exclude.clone(), s.explorer.exclude_git_ignore);
        let tree = FileTree::new(
            &root,
            ExcludeSet::new(&filter.0),
            GitIgnore::new(&root, false),
            filter.1,
        );
        let watcher = if cx.has_global::<FileWatching>() {
            self.watch_folder(&root, window, cx)
        } else {
            None
        };
        self.explorer = Some(Explorer {
            tree,
            scroll: UniformListScrollHandle::new(),
            pending_reveal: None,
            edit: None,
            filter,
            timed: false,
            _watcher: watcher,
        });
        self.apply_explorer_view_settings(false, window, cx);
        self.load_dir(root, window, cx);
        self.revealed_editor = self
            .active_document()
            .and_then(|d| Some((d.id, d.path.clone()?)));
        if let Some((_, path)) = self.revealed_editor.clone() {
            self.reveal_in_explorer(path, window, cx);
        }
    }

    fn watch_folder(
        &mut self,
        root: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Watcher> {
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<WatchBatch>();
        let watcher = match Watcher::new(root, true, WATCH_DEBOUNCE, move |batch| {
            let _ = tx.unbounded_send(batch);
        }) {
            Ok(w) => w,
            Err(err) => {
                tracing::info!(%err, "folder is not watched");
                return None;
            }
        };
        cx.spawn_in(window, async move |this, cx| {
            while let Some(batch) = rx.next().await {
                let applied = update_workbench(&this, cx, |wb, window, cx| {
                    wb.on_disk_changes(&batch.paths, batch.rescan, window, cx)
                });
                if applied.await.is_none() {
                    break;
                }
            }
        })
        .detach();
        Some(watcher)
    }

    /// `explorer.sortOrder` and its options, and `explorer.compactFolders`, onto the tree. A
    /// switch to `modified` re-reads the loaded folders (the times come with the listing).
    pub(crate) fn apply_explorer_view_settings(
        &mut self,
        reload: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let s = self.settings.settings();
        let options = nv_workspace::SortOptions {
            order: nv_workspace::SortOrder::from_setting(s.explorer.sort_order),
            lexicographic: nv_workspace::Lexicographic::from_setting(
                s.explorer.sort_order_lexicographic_options,
            ),
            reverse: s.explorer.sort_order_reverse,
        };
        let compact = s.explorer.compact_folders;
        let timed = options.order == nv_workspace::SortOrder::Modified;
        let Some(e) = &mut self.explorer else { return };
        let changed = e.tree.set_sort(options) | (e.tree.is_compact() != compact);
        e.tree.set_compact(compact);
        let reread = timed && !e.timed;
        e.timed = timed;
        if reread && reload {
            for dir in e.tree.loaded_dirs() {
                self.load_dir(dir, window, cx);
            }
        }
        if changed {
            cx.notify();
        }
    }

    /// Settings changed: re-filter the tree if its exclude rules did.
    pub(crate) fn refilter_explorer(&mut self) {
        let s = self.settings.settings();
        let filter = (s.files.exclude.clone(), s.explorer.exclude_git_ignore);
        if let Some(e) = &mut self.explorer
            && e.filter != filter
        {
            let root = e.tree.root().to_path_buf();
            e.tree.set_filter(
                ExcludeSet::new(&filter.0),
                GitIgnore::new(&root, false),
                filter.1,
            );
            e.filter = filter;
        }
    }

    /// Files changed on disk: re-read the affected folders and update Quick Open's index.
    pub fn on_disk_changes(
        &mut self,
        paths: &[PathBuf],
        rescan: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.read_only_cache.take();
        self.nav_files_changed(paths);
        self.exthost_files_changed(paths, cx);
        self.chat_files_changed(paths, rescan, cx);
        // `files.watcherExclude`: nothing looks at these (a rescan names no paths).
        let watched: Vec<PathBuf>;
        let paths = match self.folder.as_deref() {
            Some(root) if !paths.is_empty() => {
                let exclude =
                    ExcludeSet::positive_only(&self.settings.settings().files.watcher_exclude);
                watched = paths
                    .iter()
                    .filter(|p| {
                        p.strip_prefix(root).map_or(true, |rel| {
                            !exclude
                                .is_excluded(&rel.to_string_lossy().replace('\\', "/"), &|_| false)
                        })
                    })
                    .cloned()
                    .collect();
                &watched[..]
            }
            _ => paths,
        };
        let dirs = self
            .explorer
            .as_mut()
            .map(|e| e.tree.dirs_to_reload(paths, rescan))
            .unwrap_or_default();
        for dir in dirs {
            self.load_dir(dir, window, cx);
        }
        if rescan {
            self.rebuild_file_index(window, cx);
        } else {
            self.update_file_index(paths, window, cx);
        }
        // Open documents follow their files.
        self.check_documents_on_disk((!rescan).then_some(paths), window, cx);
        self.scm_files_changed(paths, rescan, window, cx);
        self.lsp_files_changed(paths, cx);
        cx.notify();
    }

    /// Read `dir` on a background thread and put its entries in the tree.
    pub(crate) fn load_dir(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let read = dir.clone();
        let timed = self.explorer.as_ref().is_some_and(|e| e.timed);
        let task = cx.background_executor().spawn(async move {
            if timed {
                nv_workspace::read_dir_entries_with_times(&read)
            } else {
                read_dir_entries(&read)
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            update_workbench(&this, cx, |wb, window, cx| {
                let Some(explorer) = &mut wb.explorer else {
                    return;
                };
                let mut chain_next = None;
                match result {
                    Ok(entries) => {
                        explorer.tree.set_children(&dir, entries);
                        // A compact chain opens whole, one folder after the other.
                        chain_next = explorer.tree.auto_expand_single_child(&dir);
                    }
                    // Shown empty until it is expanded again, changes or is refreshed (a
                    // vanished folder is dropped by its parent's next listing); a reveal
                    // waiting on it stops there.
                    Err(err) => {
                        tracing::warn!(dir = %dir.display(), %err, "cannot list");
                        explorer.tree.set_load_failed(&dir);
                    }
                }
                let pending = explorer.pending_reveal.take();
                if let Some(next) = chain_next {
                    wb.load_dir(next, window, cx);
                }
                if let Some(path) = pending {
                    wb.reveal_in_explorer(path, window, cx);
                }
                cx.notify();
            })
            .await;
        })
        .detach();
    }

    /// Expand the folders above `path`, select it and scroll it into view (loading folders
    /// first as needed). Paths outside the folder are ignored.
    pub fn reveal_in_explorer(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(explorer) = &mut self.explorer else {
            return;
        };
        if !path.starts_with(explorer.tree.root()) {
            return;
        }
        let to_load = explorer.tree.reveal(&path);
        if let Some(dir) = to_load.into_iter().next() {
            explorer.pending_reveal = Some(path);
            self.load_dir(dir, window, cx);
            return;
        }
        self.scroll_explorer_to_selection();
        cx.notify();
    }

    fn scroll_explorer_to_selection(&mut self) {
        // `explorer.autoReveal: "focusNoScroll"`: selected, not scrolled to.
        if std::mem::take(&mut self.reveal_without_scroll) {
            return;
        }
        if let Some(e) = &self.explorer
            && let Some(sel) = e.tree.selected()
            && let Some(ix) = e.tree.rows_shared().iter().position(|r| r.path == sel)
        {
            e.scroll.scroll_to_item(ix, gpui::ScrollStrategy::Nearest);
        }
    }

    /// [`is_read_only`] of the selection, looked up once: the context keys are rebuilt on every
    /// keystroke. A different selection or a change on disk asks again.
    fn selection_read_only(&self, epoch: u64, path: &Path) -> bool {
        let mut cache = self.read_only_cache.borrow_mut();
        if let Some((cached_epoch, cached, read_only)) = &*cache
            && *cached_epoch == epoch
            && cached == path
        {
            return *read_only;
        }
        self.read_only_lookups.set(self.read_only_lookups.get() + 1);
        let read_only = is_read_only(path);
        *cache = Some((epoch, path.to_path_buf(), read_only));
        read_only
    }

    /// How many times this window looked the selection's writability up on disk. For tests.
    #[doc(hidden)]
    pub fn read_only_lookups(&self) -> usize {
        self.read_only_lookups.get()
    }

    /// The explorer's `when` keys for the current focus and selection.
    pub(crate) fn write_explorer_context(&self, ctx: &mut ContextKeys, cx: &gpui::App) {
        let focused = self.explorer_focused;
        let tree = self.explorer.as_ref().map(|e| &e.tree);
        let selected = tree.and_then(|t| Some((t, t.selected()?)));
        // The tree's own keys hold only while it is the focused list (VS Code binds them in the
        // tree element's scoped context).
        let tree_focused = self.focused_list(cx) == Some(crate::lists::FocusedList::Explorer);
        let is_dir = selected.is_some_and(|(t, p)| t.kind(p) == Some(EntryKind::Dir));
        let expanded = selected.is_some_and(|(t, p)| is_dir && t.is_expanded(p));
        let has_parent = selected.is_some_and(|(t, p)| p.parent() != Some(t.root()));
        let has_child = expanded && selected.is_some_and(|(t, p)| t.has_visible_children(p));
        ctx.set_bool("filesExplorerFocus", focused && tree.is_some());
        ctx.set_bool("explorerViewletFocus", focused);
        ctx.set_bool(
            "foldersViewVisible",
            self.sidebar_visible
                && self.sidebar_view == crate::search_view::SidebarView::Explorer
                && tree.is_some(),
        );
        ctx.set_bool("fileCopied", self.explorer_clipboard.is_some());
        ctx.set_bool(
            "explorerResourceCut",
            self.explorer_clipboard.as_ref().is_some_and(|c| c.cut),
        );
        ctx.set_bool("explorerResourceIsFolder", is_dir);
        ctx.set_bool("explorerResourceIsRoot", false);
        ctx.set_bool(
            "explorerResourceReadonly",
            selected.is_some_and(|(t, p)| self.selection_read_only(t.selection_epoch(), p)),
        );
        ctx.set_bool("explorerResourceMoveableToTrash", true);
        ctx.set_bool("viewContainer.workbench.view.explorer.enabled", true);
        // The activity bar always has the Run and Debug and Extensions containers (they
        // open a view that says they are unavailable).
        ctx.set_bool("viewContainer.workbench.view.debug.enabled", true);
        ctx.set_bool("viewContainer.workbench.view.extensions.enabled", true);
        ctx.set_bool("treeElementCanCollapse", tree_focused && expanded);
        ctx.set_bool("treeElementCanExpand", tree_focused && is_dir && !expanded);
        ctx.set_bool("treeElementHasParent", tree_focused && has_parent);
        ctx.set_bool("treeElementHasChild", tree_focused && has_child);
    }

    /// `workbench.view.explorer` (Shift+Cmd+E): show and focus the Explorer, or, when it
    /// is showing and has focus, focus the active editor (VS Code's
    /// `registerOpenViewContainerAction`).
    pub fn show_explorer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let showing =
            self.sidebar_visible && self.sidebar_view == crate::search_view::SidebarView::Explorer;
        if showing && self.explorer_focus.contains_focused(window, cx) {
            self.focus_active_editor(window, cx);
            cx.notify();
            return;
        }
        self.focus_explorer(window, cx);
    }

    /// Show the side bar's Explorer and focus the tree.
    pub fn focus_explorer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_visible = true;
        self.sidebar_view = crate::search_view::SidebarView::Explorer;
        window.focus(&self.explorer_focus, cx);
        if let Some(e) = &mut self.explorer
            && e.tree.selected().is_none()
        {
            e.tree.key_home();
        }
        cx.notify();
    }

    fn tree_command(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut FileTree) -> Option<PathBuf>,
    ) {
        let Some(e) = &mut self.explorer else { return };
        if let Some(dir) = f(&mut e.tree) {
            self.load_dir(dir, window, cx);
        }
        self.scroll_explorer_to_selection();
        cx.notify();
    }

    /// Open the selected file: pinned with focus in the editor, or as a preview keeping
    /// focus in the tree. A selected folder toggles instead.
    /// The Explorer's selected file or folder.
    pub(crate) fn explorer_selected(&self) -> Option<std::path::PathBuf> {
        self.explorer
            .as_ref()
            .and_then(|e| e.tree.selected().map(|p| p.to_path_buf()))
    }

    fn open_selected(
        &mut self,
        pinned: bool,
        keep_focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(e) = &mut self.explorer else { return };
        let Some(sel) = e.tree.selected().map(|p| p.to_path_buf()) else {
            return;
        };
        if e.tree.kind(&sel) == Some(EntryKind::Dir) {
            if e.tree.toggle(&sel) {
                self.load_dir(sel, window, cx);
            }
            cx.notify();
            return;
        }
        let mode = if pinned {
            OpenMode::Pinned
        } else {
            OpenMode::Preview
        };
        self.preserve_focus = keep_focus;
        self.open_path_with(sel, mode, window, cx);
    }

    /// A click on one folder of a compact row (`a/b/c`): that folder is selected, and the
    /// row's last folder opens or closes.
    fn click_part(
        &mut self,
        part: PathBuf,
        last: PathBuf,
        _ev: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.explorer_focus, cx);
        let Some(e) = &mut self.explorer else { return };
        e.tree.select(&part);
        if e.tree.toggle(&last) {
            self.load_dir(last, window, cx);
        }
        cx.notify();
    }

    fn click_row(
        &mut self,
        path: PathBuf,
        ev: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.explorer_focus, cx);
        let Some(e) = &mut self.explorer else { return };
        e.tree.select(&path);
        if e.tree.kind(&path) == Some(EntryKind::Dir) {
            if ev.click_count() == 1 && e.tree.toggle(&path) {
                self.load_dir(path, window, cx);
            }
            cx.notify();
            return;
        }
        // Single click previews and keeps focus here; double click pins and focuses the
        // editor (`workbench.list.openMode` `singleClick`).
        let double = ev.click_count() >= 2;
        self.open_selected(double, !double, window, cx);
    }

    /// The rows the list shows: the tree's, with the New File / New Folder box as the
    /// first child of its folder.
    fn view_rows(&self) -> ViewRows {
        let Some(e) = &self.explorer else {
            return ViewRows {
                rows: Default::default(),
                new_box: None,
            };
        };
        let rows = e.tree.rows_shared();
        let new_box = match e.edit.as_ref().map(|x| &x.kind) {
            Some(EditKind::New { parent, folder }) => {
                let (at, depth) = if parent == e.tree.root() {
                    (0, 0)
                } else {
                    match rows
                        .iter()
                        .position(|r| &r.path == parent || r.compressed.contains(parent))
                    {
                        Some(i) => (i + 1, rows[i].depth + 1),
                        None => (0, 0),
                    }
                };
                Some((at, depth, *folder))
            }
            _ => None,
        };
        ViewRows { rows, new_box }
    }

    /// The Explorer container: the Open Editors view (when shown) above the Folders view,
    /// which takes the height the first leaves.
    pub(crate) fn render_explorer(&self, c: &ShellColors, cx: &Context<Self>) -> AnyElement {
        let folders = match &self.explorer {
            Some(_) => self.render_folders(c, cx),
            None => self.render_no_folder(cx),
        };
        let open_editors = self.render_open_editors(cx);
        // The panes below Open Editors share what is left of the container (Folders flexes).
        let used = open_editors.as_ref().map_or(0., |_| {
            l::PANE_HEADER_HEIGHT
                + if self.open_editors.collapsed {
                    0.
                } else {
                    self.open_editors_body_height()
                }
        });
        let total = (self.panes_height.get() - used).max(0.);
        let boxes = self.panes.layout(crate::panes::EXPLORER, total);
        let outline = boxes
            .iter()
            .find(|b| b.id == crate::panes::OUTLINE)
            .map(|b| self.render_outline_pane(b, cx));
        let timeline = boxes
            .iter()
            .find(|b| b.id == crate::panes::TIMELINE)
            .map(|b| self.render_timeline_pane(b, cx));
        let measure = self.panes_height.clone();
        div()
            .debug_selector(|| "explorer-views".into())
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                gpui::canvas(
                    move |b, _, _| measure.set(f32::from(b.size.height)),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .children(open_editors)
            .child(div().flex_1().min_h_0().flex().flex_col().child(folders))
            .children(outline)
            .children(timeline)
            .into_any_element()
    }

    fn render_folders(&self, c: &ShellColors, cx: &Context<Self>) -> AnyElement {
        let t = cx.theme();
        let Some(explorer) = &self.explorer else {
            return self.render_no_folder(cx);
        };
        let header_fg = color(t, "sideBarSectionHeader.foreground");
        let name = crate::folder::folder_name(explorer.tree.root()).to_uppercase();
        // While focus is within the view (the tree, or its inline box) or the pointer is.
        let show_actions =
            self.explorer_focused || explorer.edit.is_some() || self.explorer_hovered;
        let action = |id: &'static str, i: Icon, command: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .size(px(l::TOOLBAR_BUTTON))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(l::LIST_ROW_RADIUS))
                .hover(|d| d.bg(color(t, "toolbar.hoverBackground")))
                .child(icon(i, px(16.), color(t, "icon.foreground")))
                .on_click(cx.listener(move |wb, _, window, cx| {
                    cx.stop_propagation();
                    wb.run_command(command, window, cx)
                }))
        };
        let header = div()
            .debug_selector(|| "explorer-folder-header".into())
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|wb, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    wb.show_view_header_menu(
                        "workbench.explorer.fileView",
                        crate::context_menus::pointer_anchor(ev.position),
                        window,
                        cx,
                    );
                }),
            )
            .flex_none()
            .h(px(l::PANE_HEADER_HEIGHT))
            .pr(px(l::LIST_ROW_INSET))
            .flex()
            .items_center()
            .text_size(px(l::PANE_HEADER_FONT))
            .font_weight(FontWeight::BOLD)
            .text_color(header_fg)
            .child(div().mx(px(l::PANE_HEADER_TWISTIE_MARGIN)).child(icon(
                Icon::ChevronDown,
                px(16.),
                header_fg,
            )))
            .child(div().flex_1().min_w_0().overflow_hidden().child(name))
            .when(show_actions, |d| {
                d.child(action(
                    "explorer-new-file",
                    Icon::NewFile,
                    "explorer.newFile",
                ))
                .child(action(
                    "explorer-new-folder",
                    Icon::NewFolder,
                    "explorer.newFolder",
                ))
                .child(action(
                    "explorer-refresh",
                    Icon::Refresh,
                    "workbench.files.action.refreshFilesExplorer",
                ))
                .child(action(
                    "explorer-collapse",
                    Icon::CollapseAll,
                    "workbench.files.action.collapseExplorerFolders",
                ))
            });
        let rows = self.view_rows();
        let count = rows.len();
        let focused = self.explorer_focused;
        let selected = explorer.tree.selected().map(|p| p.to_path_buf());
        let (sel_bg, sel_fg) = if focused {
            (
                color(t, "list.activeSelectionBackground"),
                color(t, "list.activeSelectionForeground"),
            )
        } else {
            (
                hsla_of(c.list_selection_background),
                hsla_of(c.list_selection_foreground),
            )
        };
        let colors = RowColors {
            fg: color(t, "sideBar.foreground"),
            ignored: color(t, "list.deemphasizedForeground"),
            hover: color(t, "list.hoverBackground"),
            outline: color(t, "list.focusOutline"),
            drop: color(t, "list.dropBackground"),
            input_border: color(t, "focusBorder"),
            error_border: color(t, "inputValidation.errorBorder"),
            sel_bg,
            sel_fg,
        };
        let list = uniform_list(
            "explorer-tree",
            count,
            cx.processor(
                move |wb: &mut Workbench, range: std::ops::Range<usize>, _window, cx| {
                    let rows = wb.view_rows();
                    range
                        .filter_map(|ix| {
                            let row = rows.get(ix)?;
                            Some(crate::parts::list_item(wb.render_tree_row(
                                ix,
                                row,
                                selected.as_deref(),
                                focused,
                                &colors,
                                cx,
                            )))
                        })
                        .collect()
                },
            ),
        )
        .track_scroll(&explorer.scroll)
        .debug_selector(|| "explorer-tree".into())
        .flex_1();
        let root = explorer.tree.root().to_path_buf();
        let message = self.render_edit_message(&rows, cx);
        div()
            .id("explorer")
            .debug_selector(|| "explorer".into())
            .track_focus(&self.explorer_focus)
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .on_hover(cx.listener(|wb, hovered: &bool, _, cx| {
                wb.explorer_hovered = *hovered;
                cx.notify();
            }))
            .on_drop(cx.listener(move |wb, d: &DraggedEntry, window, cx| {
                wb.drop_entry(d.path.clone(), root.clone(), window, cx)
            }))
            // Rows handle their own right click; the rest of the view is the folder's.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|wb, ev: &MouseDownEvent, window, cx| {
                    // The view takes the focus on a press; the menu is to have it.
                    window.prevent_default();
                    wb.show_explorer_context_menu(None, ev.position, window, cx)
                }),
            )
            // The header has its own menu (Hide), which keeps the press from the folder's.
            .child(header)
            .child(list)
            .children(message)
            .into_any_element()
    }

    fn render_tree_row(
        &self,
        ix: usize,
        row: ViewRow,
        selected: Option<&std::path::Path>,
        focused: bool,
        k: &RowColors,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let (depth, kind, name, path, expanded, ignored) = match &row {
            ViewRow::Entry(r) => (
                r.depth,
                r.kind,
                r.name.clone(),
                Some(r.path.clone()),
                r.expanded,
                r.ignored,
            ),
            ViewRow::New { depth, folder } => (
                *depth,
                if *folder {
                    EntryKind::Dir
                } else {
                    EntryKind::File
                },
                String::new(),
                None,
                false,
                false,
            ),
        };
        let edit = self.explorer.as_ref().and_then(|e| e.edit.as_ref());
        let editing = match (&row, edit.map(|e| &e.kind)) {
            (ViewRow::New { .. }, Some(EditKind::New { .. })) => true,
            (ViewRow::Entry(r), Some(EditKind::Rename { path })) => &r.path == path,
            _ => false,
        };
        // A compact row (`a/b/c`) is selected while any folder of its chain is.
        let chain: &[PathBuf] = match &row {
            ViewRow::Entry(r) => &r.compressed,
            ViewRow::New { .. } => &[],
        };
        let is_sel = !editing
            && path.is_some()
            && (path.as_deref() == selected
                || selected.is_some_and(|s| chain.iter().any(|p| p == s)));
        let settings = self.settings.settings();
        let (deco_colors, deco_badges) = (
            settings.explorer.decorations_colors,
            settings.explorer.decorations_badges,
        );
        let deco = path
            .as_deref()
            .filter(|_| !editing)
            .and_then(|p| self.explorer_decoration(p));
        let deco_color = deco
            .as_ref()
            .and_then(|d| d.color)
            .filter(|_| deco_colors)
            .map(|key| color(cx.theme(), key));
        let strike = deco.as_ref().is_some_and(|d| d.strikethrough);
        let cut = path.as_deref().is_some_and(|p| {
            self.explorer_clipboard
                .as_ref()
                .is_some_and(|c| c.is_cut(p))
        });
        let row_fg = if is_sel {
            k.sel_fg
        } else if ignored {
            k.ignored
        } else {
            k.fg
        };
        let twistie = (kind == EntryKind::Dir).then(|| {
            let i = if expanded {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            };
            div()
                .debug_selector(move || format!("explorer-chevron-{ix}"))
                .relative()
                .left(px(l::TREE_TWISTIE_SHIFT))
                .child(icon(i, px(16.), row_fg))
        });
        // The box's icon follows the name being typed (VS Code's `updateLabel`).
        let icon_path = match edit.filter(|_| editing) {
            Some(e) => PathBuf::from(e.input.read(cx).text()),
            None => path.clone().unwrap_or_else(|| PathBuf::from(&name)),
        };
        let label: AnyElement = match edit.filter(|_| editing) {
            Some(e) => {
                let border = if e
                    .problem
                    .as_ref()
                    .is_some_and(|p| p.severity() == nv_workspace::Severity::Error)
                {
                    k.error_border
                } else {
                    k.input_border
                };
                div()
                    .debug_selector(|| "explorer-edit".into())
                    .flex_1()
                    .min_w_0()
                    .h(px(l::LIST_ROW_HEIGHT))
                    .border_1()
                    .border_color(border)
                    .flex()
                    .items_center()
                    .on_key_down(cx.listener(|wb, ev: &gpui::KeyDownEvent, window, cx| {
                        wb.on_edit_key(ev, window, cx)
                    }))
                    .child(e.input.clone())
                    .into_any_element()
            }
            None => {
                let base = div()
                    .debug_selector(move || format!("explorer-label-{ix}"))
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .when_some(deco_color, |d, c| d.text_color(c))
                    .when(strike, |d| d.line_through());
                if chain.len() > 1 {
                    // `a/b/c`: each folder of the chain is its own click target.
                    let last = path.clone().unwrap_or_default();
                    let mut label = base.flex().whitespace_nowrap();
                    for (k, (part, dir)) in name.split('/').zip(chain).enumerate() {
                        if k > 0 {
                            label = label.child("/");
                        }
                        let (dir, last) = (dir.clone(), last.clone());
                        label = label.child(
                            div()
                                .id(("explorer-part", ix * 256 + k))
                                .debug_selector(move || format!("explorer-part-{ix}-{k}"))
                                .child(part.to_string())
                                .on_click(cx.listener(move |wb, ev: &ClickEvent, window, cx| {
                                    cx.stop_propagation();
                                    wb.click_part(dir.clone(), last.clone(), ev, window, cx)
                                })),
                        );
                    }
                    label.into_any_element()
                } else {
                    base.child(name.clone()).into_any_element()
                }
            }
        };
        // The badge: the status letter or problem count, or the dot a folder shows for what
        // is below it (`.monaco-icon-label::after`).
        let badge = deco
            .as_ref()
            .and_then(|d| d.badge.clone())
            .filter(|_| deco_badges && !editing)
            .map(|badge| {
                let fg = deco_color.unwrap_or(row_fg);
                match badge {
                    crate::tab_decorations::Badge::Icon("circle-filled") => div()
                        .debug_selector(move || format!("explorer-badge-{ix}"))
                        .flex_none()
                        .mr(px(14.))
                        .opacity(0.4)
                        .child(icon(Icon::CircleFilled, px(14.), fg)),
                    crate::tab_decorations::Badge::Icon(name) => div()
                        .debug_selector(move || format!("explorer-badge-{ix}"))
                        .flex_none()
                        .mx(px(5.))
                        .children(
                            Icon::ALL
                                .iter()
                                .find(|i| i.name() == name)
                                .map(|i| icon(*i, px(14.), fg)),
                        ),
                    crate::tab_decorations::Badge::Text(text) => div()
                        .debug_selector(move || format!("explorer-badge-{ix}"))
                        .flex_none()
                        .ml(px(5.))
                        .mr(px(16.))
                        .opacity(0.75)
                        .text_size(px(13. * 0.9))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(fg)
                        .child(text),
                }
            });
        let mut el = div()
            .id(("explorer-row", ix))
            .debug_selector(move || format!("explorer-row-{ix}"))
            .h(px(l::LIST_ROW_HEIGHT))
            .mx(px(l::LIST_ROW_INSET))
            .flex()
            .items_center()
            .relative()
            .rounded(px(l::LIST_ROW_RADIUS))
            .text_color(row_fg)
            .when(is_sel, |d| d.bg(k.sel_bg))
            // `.explorer-item.cut { opacity: .5 }`
            .when(cut, |d| {
                d.opacity(0.5).child(
                    div()
                        .absolute()
                        .debug_selector(move || format!("explorer-cut-{ix}")),
                )
            })
            // `outline: 1px solid; outline-offset: -1px`: drawn over the row, taking no room.
            .when(is_sel && focused, |d| {
                d.child(
                    div()
                        .debug_selector(|| "explorer-focus-outline".into())
                        .absolute()
                        .inset_0()
                        .rounded(px(l::LIST_ROW_RADIUS))
                        .border_1()
                        .border_color(k.outline),
                )
            })
            .when(!is_sel && !editing, |d| d.hover(|d| d.bg(k.hover)))
            .child(div().flex_none().w(px(l::tree_indent(depth))))
            .child(
                div()
                    .debug_selector(move || format!("explorer-twistie-{ix}"))
                    .flex_none()
                    .w(px(l::TREE_TWISTIE_WIDTH))
                    .mr(px(l::TREE_TWISTIE_PADDING))
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(twistie),
            )
            .when(kind == EntryKind::File, |d| {
                d.child(file_icon(&icon_path, 13., row_fg, cx))
            })
            .child(label)
            .children(badge);
        if editing {
            // The inline box is a text field: a right click there is not the tree's.
            el = el.on_mouse_down(
                MouseButton::Right,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            );
        }
        if let Some(path) = path.filter(|_| !editing) {
            let drop_target = if kind == EntryKind::Dir {
                path.clone()
            } else {
                path.parent().map(PathBuf::from).unwrap_or_default()
            };
            let click_path = path.clone();
            let menu_path = path.clone();
            el = el
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |wb, ev: &MouseDownEvent, window, cx| {
                        wb.show_explorer_context_menu(
                            Some(menu_path.clone()),
                            ev.position,
                            window,
                            cx,
                        );
                        cx.stop_propagation();
                    }),
                )
                .on_click(cx.listener(move |wb, ev: &ClickEvent, window, cx| {
                    wb.click_row(click_path.clone(), ev, window, cx)
                }))
                .on_drag(
                    DraggedEntry {
                        path: path.clone(),
                        name: name.clone().into(),
                    },
                    |d, _, _, cx| cx.new(|_| d.clone()),
                )
                .drag_over::<DraggedEntry>({
                    let drop = k.drop;
                    move |s, _, _, _| s.bg(drop)
                })
                .on_drop(cx.listener(move |wb, d: &DraggedEntry, window, cx| {
                    cx.stop_propagation();
                    wb.drop_entry(d.path.clone(), drop_target.clone(), window, cx)
                }));
        }
        el
    }

    /// The inline box's validation message, under its row (VS Code's input message box).
    fn render_edit_message(&self, rows: &ViewRows, cx: &Context<Self>) -> Option<AnyElement> {
        let e = self.explorer.as_ref()?;
        let edit = e.edit.as_ref()?;
        let problem = edit.problem.as_ref()?;
        let (ix, depth) = rows.edited(&edit.kind)?;
        let scroll = f32::from(e.scroll.0.borrow().base_handle.offset().y);
        let top = l::PANE_HEADER_HEIGHT + (ix + 1) as f32 * l::LIST_ROW_HEIGHT + scroll;
        let left = l::LIST_ROW_INSET
            + l::tree_indent(depth)
            + l::TREE_TWISTIE_WIDTH
            + l::TREE_TWISTIE_PADDING
            + crate::file_icons::FILE_ICON_WIDTH
            + crate::file_icons::FILE_ICON_GAP;
        let t = cx.theme();
        let (bg, border, fg) = match problem.severity() {
            nv_workspace::Severity::Error => (
                color(t, "inputValidation.errorBackground"),
                color(t, "inputValidation.errorBorder"),
                color(t, "inputValidation.errorForeground"),
            ),
            nv_workspace::Severity::Warning => (
                color(t, "inputValidation.warningBackground"),
                color(t, "inputValidation.warningBorder"),
                color(t, "inputValidation.warningForeground"),
            ),
        };
        // VS Code renders the message as Markdown: `**name**` is bold.
        let text = problem.message().replace("**", "");
        Some(
            div()
                .debug_selector(|| "explorer-edit-message".into())
                .absolute()
                .top(px(top))
                .left(px(left))
                .right(px(l::LIST_ROW_INSET))
                .p(px(l::INPUT_MESSAGE_PADDING))
                .bg(bg)
                .border_1()
                .border_color(border)
                .text_color(fg)
                .text_size(px(12.))
                .child(text)
                .into_any_element(),
        )
    }

    fn render_no_folder(&self, cx: &Context<Self>) -> AnyElement {
        let t = cx.theme();
        let header_fg = color(t, "sideBarSectionHeader.foreground");
        div()
            .id("explorer")
            .debug_selector(|| "explorer".into())
            .track_focus(&self.explorer_focus)
            .flex_1()
            .flex()
            .flex_col()
            // The "No Folder Opened" view takes dropped folders as a workspace
            // (`allowWorkspaceOpen: true`).
            .on_drop(cx.listener(|wb, paths: &gpui::ExternalPaths, window, cx| {
                wb.drop_external_paths_with(paths.paths().to_vec(), None, true, window, cx)
            }))
            .child(
                div()
                    .debug_selector(|| "explorer-folder-header".into())
                    .h(px(l::PANE_HEADER_HEIGHT))
                    .flex()
                    .items_center()
                    .text_size(px(l::PANE_HEADER_FONT))
                    .font_weight(FontWeight::BOLD)
                    .text_color(header_fg)
                    .child(div().mx(px(l::PANE_HEADER_TWISTIE_MARGIN)).child(icon(
                        Icon::ChevronDown,
                        px(16.),
                        header_fg,
                    )))
                    .child("NO FOLDER OPENED"),
            )
            .child(
                div()
                    .px(px(l::WELCOME_PADDING_X))
                    .flex()
                    .flex_col()
                    .text_color(color(t, "sideBar.foreground"))
                    .child(div().mt(px(l::WELCOME_GAP)).child(NO_FOLDER_MESSAGE))
                    .child(
                        div()
                            .id("explorer-open-folder")
                            .debug_selector(|| "explorer-open-folder".into())
                            .mt(px(l::WELCOME_GAP))
                            .w_full()
                            .max_w(px(l::WELCOME_BUTTON_MAX_WIDTH))
                            .h(px(l::WELCOME_BUTTON_HEIGHT))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(l::WELCOME_BUTTON_RADIUS))
                            .bg(color(t, "button.background"))
                            .text_color(color(t, "button.foreground"))
                            .hover(|d| d.bg(color(t, "button.hoverBackground")))
                            .child(OPEN_FOLDER_BUTTON)
                            .on_click(
                                cx.listener(|wb, _, window, cx| wb.open_folder_dialog(window, cx)),
                            ),
                    ),
            )
            .into_any_element()
    }
}

impl Workbench {
    /// Rows a page move covers: the rows the tree shows (its height over the row height,
    /// VS Code's page size).
    fn explorer_page_rows(&self) -> usize {
        let height = self.explorer.as_ref().map_or(0., |e| {
            f32::from(e.scroll.0.borrow().base_handle.bounds().size.height)
        });
        ((height / l::LIST_ROW_HEIGHT).floor() as usize).max(1)
    }
}

impl Workbench {
    /// A `list.*` command while the tree has the focus.
    pub(crate) fn explorer_list_command(
        &mut self,
        command: ListCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            ListCommand::Move(mv) => {
                let page = self.explorer_page_rows().saturating_sub(1).max(1);
                self.tree_command(window, cx, |t| {
                    match mv {
                        ListMove::Down => t.key_down(),
                        ListMove::Up => t.key_up(),
                        ListMove::First => t.key_home(),
                        ListMove::Last => t.key_end(),
                        ListMove::PageDown => (0..page).for_each(|_| t.key_down()),
                        ListMove::PageUp => (0..page).for_each(|_| t.key_up()),
                    }
                    None
                })
            }
            ListCommand::Expand => self.tree_command(window, cx, FileTree::key_right),
            ListCommand::Collapse => self.tree_command(window, cx, |t| {
                t.key_left();
                None
            }),
            ListCommand::CollapseAll => self.tree_command(window, cx, |t| {
                t.collapse_all();
                // The selection moves to its top-level folder, which stays visible.
                if let Some(sel) = t.selected().map(|p| p.to_path_buf()) {
                    let root = t.root().to_path_buf();
                    if let Some(top) = sel.ancestors().find(|a| a.parent() == Some(root.as_path()))
                    {
                        let top = top.to_path_buf();
                        t.select(&top);
                    }
                }
                None
            }),
            ListCommand::ToggleExpand => self.tree_command(window, cx, |t| {
                let sel = t.selected()?.to_path_buf();
                (t.kind(&sel) == Some(EntryKind::Dir) && t.toggle(&sel)).then_some(sel)
            }),
            ListCommand::Select => self.open_selected(false, false, window, cx),
            ListCommand::Clear => self.tree_command(window, cx, |t| {
                t.clear_selection();
                None
            }),
        }
    }
}

pub fn register_explorer_commands(reg: &mut Registry<AppHandler>) {
    register(
        reg,
        "explorer.openAndPassFocus",
        "Open and Pass Focus",
        None,
        |wb, w, cx| wb.open_selected(true, false, w, cx),
    );
    register(
        reg,
        "filesExplorer.openFilePreserveFocus",
        "Open File and Preserve Focus",
        None,
        |wb, w, cx| wb.open_selected(false, true, w, cx),
    );
    register(
        reg,
        "workbench.view.explorer",
        "Show Explorer",
        Some("View"),
        Workbench::show_explorer,
    );
    register(
        reg,
        "workbench.files.action.collapseExplorerFolders",
        "Collapse Folders in Explorer",
        None,
        |wb, w, cx| {
            wb.tree_command(w, cx, |t| {
                t.collapse_all();
                t.clear_selection();
                None
            })
        },
    );
    register(
        reg,
        "workbench.files.action.refreshFilesExplorer",
        "Refresh Explorer",
        None,
        |wb, w, cx| wb.on_disk_changes(&[], true, w, cx),
    );
    register(
        reg,
        "workbench.files.action.showActiveFileInExplorer",
        "Reveal Active File in Explorer View",
        Some("File"),
        |wb, w, cx| {
            if let Some(path) = wb.active_document().and_then(|d| d.path.clone()) {
                wb.sidebar_visible = true;
                wb.sidebar_view = crate::search_view::SidebarView::Explorer;
                wb.reveal_in_explorer(path, w, cx);
            }
        },
    );
}

/// `explorerResourceReadonly`: this user may not write the entry. VS Code reads the owner bit
/// (`stat.permissions`), which says nothing about what this user can do (a folder root owns,
/// an ACL, a read-only volume), so ask the system, as `write_atomic` does: EACCES and EROFS
/// count, and EPERM (an immutable flag, a sandbox) is a refusal too. (A name that cannot be looked at is not called read-only; the operation will
/// say what is wrong.)
#[doc(hidden)]
pub fn is_read_only(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        // SAFETY: `c` is a NUL-terminated path that outlives the call.
        if unsafe { libc::access(c.as_ptr(), libc::W_OK) } == 0 {
            return false;
        }
        matches!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::EACCES | libc::EROFS | libc::EPERM)
        )
    }
    #[cfg(not(unix))]
    {
        std::fs::metadata(path).is_ok_and(|m| m.permissions().readonly())
    }
}
