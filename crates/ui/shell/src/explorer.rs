//! The Explorer view's folder tree (`workbench.explorer.fileView`): the open folder's
//! entries loaded one directory at a time off the UI thread, kept in step with the disk by
//! a recursive watch, VS Code's list keyboard commands while it has focus, single click to
//! preview and double click to pin, and `explorer.autoReveal` of the active editor. With
//! no folder it shows VS Code's "no folder" welcome.
use crate::{
    file_icons::file_icon,
    globals::{AppHandler, ThemeExt},
    layout::{self as l, ShellColors},
    settings::FileWatching,
    theme_ext::{color, hsla_of},
    workbench::Workbench,
};
use futures::StreamExt;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, UniformListScrollHandle, Window, div, prelude::*,
    px, uniform_list,
};
use nv_command::Registry;
use nv_fs::watch::{WatchBatch, Watcher};
use nv_icons::{Icon, icon};
use nv_keymap::ContextKeys;
use nv_workspace::{EntryKind, ExcludeSet, FileTree, GitIgnore, OpenMode, read_dir_entries};
use std::{path::PathBuf, rc::Rc, time::Duration};

/// VS Code's welcome text in the Explorer without a folder.
pub const NO_FOLDER_MESSAGE: &str = "You have not yet opened a folder.";
/// The welcome view's button.
pub const OPEN_FOLDER_BUTTON: &str = "Open Folder";

/// How long disk events must be quiet before the tree re-reads folders.
const WATCH_DEBOUNCE: Duration = Duration::from_millis(100);

/// `list.*` and explorer plumbing: bound to keys, never listed in the command palette.
pub const HIDDEN_EXPLORER_COMMANDS: [&str; 14] = [
    "list.focusDown",
    "list.focusUp",
    "list.focusFirst",
    "list.focusLast",
    "list.focusPageDown",
    "list.focusPageUp",
    "list.expand",
    "list.collapse",
    "list.collapseAll",
    "list.toggleExpand",
    "list.select",
    "list.clear",
    "explorer.openAndPassFocus",
    "filesExplorer.openFilePreserveFocus",
];

pub struct Explorer {
    pub tree: FileTree,
    pub(crate) scroll: UniformListScrollHandle,
    /// A path to select once its folders are loaded (`explorer.autoReveal`).
    pending_reveal: Option<PathBuf>,
    /// `files.exclude` and `explorer.excludeGitIgnore` the tree filters with.
    filter: (Vec<(String, nv_settings::ExcludeValue)>, bool),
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
            filter,
            _watcher: watcher,
        });
        self.load_dir(root, window, cx);
        if let Some(path) = self.active_document().and_then(|d| d.path.clone()) {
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
                if this
                    .update_in(cx, |wb, window, cx| {
                        wb.on_disk_changes(&batch.paths, batch.rescan, window, cx)
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Some(watcher)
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
            self.update_file_index(paths);
        }
        cx.notify();
    }

    /// Read `dir` on a background thread and put its entries in the tree.
    pub(crate) fn load_dir(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let read = dir.clone();
        let task = cx
            .background_executor()
            .spawn(async move { read_dir_entries(&read) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |wb, window, cx| {
                let Some(explorer) = &mut wb.explorer else {
                    return;
                };
                match result {
                    Ok(entries) => explorer.tree.set_children(&dir, entries),
                    // A folder that vanished is dropped by its parent's next listing.
                    Err(err) => tracing::debug!(dir = %dir.display(), %err, "cannot list"),
                }
                if let Some(path) = explorer.pending_reveal.take() {
                    wb.reveal_in_explorer(path, window, cx);
                }
                cx.notify();
            })
            .ok();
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
        if let Some(e) = &self.explorer
            && let Some(sel) = e.tree.selected()
            && let Some(ix) = e.tree.rows().iter().position(|r| r.path == sel)
        {
            e.scroll.scroll_to_item(ix, gpui::ScrollStrategy::Nearest);
        }
    }

    /// The explorer's `when` keys for the current focus and selection.
    pub(crate) fn write_explorer_context(&self, ctx: &mut ContextKeys) {
        let focused = self.explorer_focused;
        let tree = self.explorer.as_ref().map(|e| &e.tree);
        let selected = tree.and_then(|t| Some((t, t.selected()?)));
        let is_dir = selected.is_some_and(|(t, p)| t.kind(p) == Some(EntryKind::Dir));
        let expanded = selected.is_some_and(|(t, p)| is_dir && t.is_expanded(p));
        let has_parent = selected.is_some_and(|(t, p)| p.parent() != Some(t.root()));
        let has_child = expanded
            && selected.is_some_and(|(t, p)| t.rows().iter().any(|r| r.path.parent() == Some(p)));
        ctx.set_bool("listFocus", focused && tree.is_some());
        ctx.set_bool("listHasSelectionOrFocus", focused && selected.is_some());
        ctx.set_bool("filesExplorerFocus", focused && tree.is_some());
        ctx.set_bool("explorerViewletFocus", focused);
        ctx.set_bool("foldersViewVisible", self.sidebar_visible && tree.is_some());
        ctx.set_bool("explorerResourceIsFolder", is_dir);
        ctx.set_bool("explorerResourceIsRoot", false);
        ctx.set_bool("viewContainer.workbench.view.explorer.enabled", true);
        ctx.set_bool("treeElementCanCollapse", expanded);
        ctx.set_bool("treeElementCanExpand", is_dir && !expanded);
        ctx.set_bool("treeElementHasParent", has_parent);
        ctx.set_bool("treeElementHasChild", has_child);
    }

    /// `workbench.view.explorer` (Shift+Cmd+E): show the side bar and focus the tree.
    pub fn focus_explorer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_visible = true;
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

    pub(crate) fn render_explorer(&self, c: &ShellColors, cx: &Context<Self>) -> AnyElement {
        let t = cx.theme();
        let Some(explorer) = &self.explorer else {
            return self.render_no_folder(cx);
        };
        let header_fg = color(t, "sideBarSectionHeader.foreground");
        let name = crate::folder::folder_name(explorer.tree.root()).to_uppercase();
        let header = div()
            .debug_selector(|| "explorer-folder-header".into())
            .flex_none()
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
            .child(name);
        let rows = explorer.tree.rows();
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
        let fg = color(t, "sideBar.foreground");
        let ignored_fg = color(t, "list.deemphasizedForeground");
        let hover = color(t, "list.hoverBackground");
        let outline = color(t, "list.focusOutline");
        let list = uniform_list(
            "explorer-tree",
            rows.len(),
            cx.processor(
                move |wb: &mut Workbench, range: std::ops::Range<usize>, _window, cx| {
                    let Some(e) = &wb.explorer else {
                        return Vec::new();
                    };
                    let rows = e.tree.rows();
                    range
                        .filter_map(|ix| {
                            let row = rows.get(ix)?.clone();
                            let is_sel = selected.as_ref() == Some(&row.path);
                            let row_fg = if is_sel {
                                sel_fg
                            } else if row.ignored {
                                ignored_fg
                            } else {
                                fg
                            };
                            let twistie = (row.kind == EntryKind::Dir).then(|| {
                                let i = if row.expanded {
                                    Icon::ChevronDown
                                } else {
                                    Icon::ChevronRight
                                };
                                icon(i, px(16.), row_fg)
                            });
                            let path = row.path.clone();
                            let el = div()
                                .id(("explorer-row", ix))
                                .debug_selector(move || format!("explorer-row-{ix}"))
                                .h(px(l::LIST_ROW_HEIGHT))
                                .mx(px(l::LIST_ROW_INSET))
                                .flex()
                                .items_center()
                                .rounded(px(l::LIST_ROW_RADIUS))
                                .text_color(row_fg)
                                .when(is_sel, |d| d.bg(sel_bg))
                                .when(is_sel && focused, |d| d.border_1().border_color(outline))
                                .when(!is_sel, |d| d.hover(|d| d.bg(hover)))
                                .child(div().flex_none().w(px(row.depth as f32 * l::TREE_INDENT)))
                                .child(
                                    div()
                                        .flex_none()
                                        .w(px(l::TREE_TWISTIE_WIDTH))
                                        .mr(px(l::TREE_TWISTIE_PADDING))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .children(twistie),
                                )
                                .when(row.kind == EntryKind::File, |d| {
                                    d.child(file_icon(&row.path, 13., row_fg, cx))
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .child(row.name.clone()),
                                )
                                .on_click(cx.listener(move |wb, ev: &ClickEvent, window, cx| {
                                    wb.click_row(path.clone(), ev, window, cx)
                                }));
                            Some(el)
                        })
                        .collect()
                },
            ),
        )
        .track_scroll(&explorer.scroll)
        .flex_1();
        div()
            .id("explorer")
            .debug_selector(|| "explorer".into())
            .track_focus(&self.explorer_focus)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(header)
            .child(list)
            .into_any_element()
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

fn register(
    reg: &mut Registry<AppHandler>,
    id: &'static str,
    title: &'static str,
    category: Option<&'static str>,
    f: impl Fn(&mut Workbench, &mut Window, &mut Context<Workbench>) + Copy + 'static,
) {
    reg.register(
        nv_command::CommandMeta {
            id: nv_command::CommandId(id),
            title,
            category,
        },
        Rc::new(move |_, _window, cx| Workbench::update_active(cx, f)),
    )
    .expect("unique");
}

/// Rows a page move covers (the tree's height over the row height, VS Code's page size).
const PAGE_ROWS: usize = 20;

pub fn register_explorer_commands(reg: &mut Registry<AppHandler>) {
    register(reg, "list.focusDown", "Focus Down", None, |wb, w, cx| {
        wb.tree_command(w, cx, |t| {
            t.key_down();
            None
        })
    });
    register(reg, "list.focusUp", "Focus Up", None, |wb, w, cx| {
        wb.tree_command(w, cx, |t| {
            t.key_up();
            None
        })
    });
    register(reg, "list.focusFirst", "Focus First", None, |wb, w, cx| {
        wb.tree_command(w, cx, |t| {
            t.key_home();
            None
        })
    });
    register(reg, "list.focusLast", "Focus Last", None, |wb, w, cx| {
        wb.tree_command(w, cx, |t| {
            t.key_end();
            None
        })
    });
    register(
        reg,
        "list.focusPageDown",
        "Focus Page Down",
        None,
        |wb, w, cx| {
            wb.tree_command(w, cx, |t| {
                for _ in 0..PAGE_ROWS - 1 {
                    t.key_down();
                }
                None
            })
        },
    );
    register(
        reg,
        "list.focusPageUp",
        "Focus Page Up",
        None,
        |wb, w, cx| {
            wb.tree_command(w, cx, |t| {
                for _ in 0..PAGE_ROWS - 1 {
                    t.key_up();
                }
                None
            })
        },
    );
    register(reg, "list.expand", "Expand", None, |wb, w, cx| {
        wb.tree_command(w, cx, FileTree::key_right)
    });
    register(reg, "list.collapse", "Collapse", None, |wb, w, cx| {
        wb.tree_command(w, cx, |t| {
            t.key_left();
            None
        })
    });
    register(
        reg,
        "list.collapseAll",
        "Collapse All",
        None,
        |wb, w, cx| {
            wb.tree_command(w, cx, |t| {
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
            })
        },
    );
    register(
        reg,
        "list.toggleExpand",
        "Toggle Expand",
        None,
        |wb, w, cx| {
            wb.tree_command(w, cx, |t| {
                let sel = t.selected()?.to_path_buf();
                (t.kind(&sel) == Some(EntryKind::Dir) && t.toggle(&sel)).then_some(sel)
            })
        },
    );
    register(reg, "list.select", "Select", None, |wb, w, cx| {
        wb.open_selected(false, false, w, cx)
    });
    register(reg, "list.clear", "Clear", None, |wb, w, cx| {
        wb.tree_command(w, cx, |t| {
            t.clear_selection();
            None
        })
    });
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
        Workbench::focus_explorer,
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
                wb.reveal_in_explorer(path, w, cx);
            }
        },
    );
}
