//! The breadcrumb picker (VS Code `BreadcrumbsFilePicker` and `BreadcrumbsOutlinePicker`
//! in a context view under the item, pointing at it with an arrow). A folder or file
//! breadcrumb shows the folder holding it with it selected; a symbol breadcrumb shows the
//! file's outline, collapsed but for the path to that symbol, with it selected. A click or
//! Enter opens the file (a folder expands instead) or reveals the symbol, and closes the
//! picker; Escape, a press outside it or the focus leaving it closes it.
use crate::{
    breadcrumbs::{CrumbKind, path_segments},
    documents::{DocId, update_workbench},
    file_icons::file_icon,
    globals::ThemeExt,
    layout::{self as l, LIST_ROW_HEIGHT},
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{
    AnyElement, Bounds, ClickEvent, Context, KeyDownEvent, MouseButton, Pixels, Size,
    UniformListScrollHandle, Window, canvas, div, prelude::*, px, uniform_list,
};
use nv_icons::{Icon, icon};
use nv_syntax::{Symbol, SymbolKind};
use nv_workspace::{EntryKind, ExcludeSet, FileTree, GitIgnore, OpenMode, read_dir_entries};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

/// `getAnchor`'s arrow size: the arrow is twice as wide and points up from 8px under the
/// item.
pub const PICKER_ARROW: f32 = 8.;
/// `getAnchor`: `innerWidth - 8` is the room the picker keeps inside.
const WINDOW_MARGIN: f32 = 8.;
/// `getAnchor`: at most 70% of the window's height, 300px.
const MAX_HEIGHT: f32 = 300.;
const MIN_WIDTH: f32 = 240.;
/// `this._treeContainer.style.paddingTop = "2px"`, `borderRadius = "3px"`.
const TREE_PADDING_TOP: f32 = 2.;
const RADIUS: f32 = 3.;

/// Where the picker goes, in window coordinates: its top left (under the arrow), its
/// width, the most height it may take (arrow included) and the arrow's offset from its
/// left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PickerFrame {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub max_height: f32,
    pub arrow_offset: f32,
}

/// VS Code `BreadcrumbsControl` `getAnchor`, for an item at `item` clicked at window x
/// `click_x` (`None` from the keyboard) in a window of `window`.
pub fn picker_frame(
    item: Bounds<Pixels>,
    click_x: Option<f32>,
    window: Size<Pixels>,
) -> PickerFrame {
    let room = window.width.as_f32() - WINDOW_MARGIN;
    let height = window.height.as_f32();
    let width = room.min(MIN_WIDTH.max(room / 4.17));
    let y = item.bottom().as_f32() + PICKER_ARROW;
    let mut max_height = (height * 0.7).min(MAX_HEIGHT);
    if y + max_height >= height {
        max_height = height - y - 30.;
    }
    let mut x = item.left().as_f32();
    if x + width >= room {
        x = room - width;
    }
    let arrow_offset = match click_x {
        Some(at) => {
            let limit = width - 2. * PICKER_ARROW;
            let mut p = at - x;
            if p > limit {
                x = (room - width).min(x + p - limit);
                p = limit;
            }
            p
        }
        None => item.left().as_f32() + item.size.width.as_f32() * 0.3 - x,
    };
    PickerFrame {
        x,
        y,
        width,
        max_height: max_height.max(0.),
        arrow_offset: arrow_offset.max(0.),
    }
}

impl PickerFrame {
    /// The tree's height (VS Code `_layout`): its rows, at most the room under the arrow.
    pub fn tree_height(&self, rows: usize) -> f32 {
        (self.max_height - 2. * PICKER_ARROW)
            .min(rows as f32 * LIST_ROW_HEIGHT)
            .max(0.)
    }
}

/// A symbol tree row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SymbolRow {
    /// Child indices from the top level.
    pub path: Vec<usize>,
    pub depth: usize,
    pub name: String,
    pub kind: SymbolKind,
    pub has_children: bool,
    pub expanded: bool,
}

/// The outline as a tree (VS Code's outline picker: `collapseByDefault`, the picked symbol
/// revealed).
pub struct SymbolTree {
    symbols: Vec<Symbol>,
    expanded: HashSet<Vec<usize>>,
    selected: Option<Vec<usize>>,
}

impl SymbolTree {
    /// Collapsed, but for the ancestors of `select`, which is selected.
    pub fn new(symbols: Vec<Symbol>, select: Vec<usize>) -> Self {
        let expanded = (1..select.len()).map(|n| select[..n].to_vec()).collect();
        let selected = nv_syntax::symbol_at_indices(&symbols, &select).map(|_| select);
        Self {
            symbols,
            expanded,
            selected,
        }
    }

    pub fn rows(&self) -> Vec<SymbolRow> {
        let mut out = Vec::new();
        self.push_rows(&self.symbols, &mut Vec::new(), &mut out);
        out
    }

    fn push_rows(&self, level: &[Symbol], path: &mut Vec<usize>, out: &mut Vec<SymbolRow>) {
        for (i, s) in level.iter().enumerate() {
            path.push(i);
            let expanded = !s.children.is_empty() && self.expanded.contains(path);
            out.push(SymbolRow {
                path: path.clone(),
                depth: path.len() - 1,
                name: s.name.clone(),
                kind: s.kind,
                has_children: !s.children.is_empty(),
                expanded,
            });
            if expanded {
                self.push_rows(&s.children, path, out);
            }
            path.pop();
        }
    }

    pub fn selected(&self) -> Option<&[usize]> {
        self.selected.as_deref()
    }

    pub fn symbol(&self, path: &[usize]) -> Option<&Symbol> {
        nv_syntax::symbol_at_indices(&self.symbols, path)
    }

    pub fn select(&mut self, path: Vec<usize>) {
        if self.symbol(&path).is_some() {
            self.selected = Some(path);
        }
    }

    /// Expand or collapse a symbol with children.
    pub fn toggle(&mut self, path: &[usize]) {
        if self.symbol(path).is_some_and(|s| !s.children.is_empty()) && !self.expanded.remove(path)
        {
            self.expanded.insert(path.to_vec());
        }
    }

    fn move_by(&mut self, f: impl FnOnce(Option<usize>, usize) -> usize) {
        let rows = self.rows();
        if rows.is_empty() {
            return;
        }
        let at = self
            .selected
            .as_ref()
            .and_then(|s| rows.iter().position(|r| &r.path == s));
        let ix = f(at, rows.len()).min(rows.len() - 1);
        self.selected = Some(rows[ix].path.clone());
    }

    /// `list.focusDown` / `list.focusUp` / `list.focusFirst` / `list.focusLast`.
    pub fn key_down(&mut self) {
        self.move_by(|at, _| at.map_or(0, |i| i + 1));
    }
    pub fn key_up(&mut self) {
        self.move_by(|at, _| at.map_or(0, |i| i.saturating_sub(1)));
    }
    pub fn key_home(&mut self) {
        self.move_by(|_, _| 0);
    }
    pub fn key_end(&mut self) {
        self.move_by(|_, n| n - 1);
    }

    /// `list.expand`: expand a collapsed symbol, or move to the first child.
    pub fn key_right(&mut self) {
        let Some(sel) = self.selected.clone() else {
            return;
        };
        if self.symbol(&sel).is_none_or(|s| s.children.is_empty()) {
            return;
        }
        if self.expanded.insert(sel.clone()) {
            return;
        }
        let mut child = sel;
        child.push(0);
        self.selected = Some(child);
    }

    /// `list.collapse`: collapse an expanded symbol, or move to the parent.
    pub fn key_left(&mut self) {
        let Some(mut sel) = self.selected.clone() else {
            return;
        };
        if self.expanded.remove(&sel) {
            return;
        }
        if sel.len() > 1 {
            sel.pop();
            self.selected = Some(sel);
        }
    }
}

/// What the picker lists.
pub enum PickerTree {
    Files(Box<FileTree>),
    Symbols(SymbolTree),
}

/// A row as the picker draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerRow {
    pub depth: usize,
    pub label: String,
    pub icon: PickerIcon,
    pub expandable: bool,
    pub expanded: bool,
    pub selected: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickerIcon {
    File(PathBuf),
    /// Folders have no icon in the Seti theme.
    Folder,
    Symbol(SymbolKind),
}

pub struct BreadcrumbPicker {
    /// The group and breadcrumb it was opened from.
    pub group: usize,
    pub item: usize,
    pub doc: DocId,
    pub tree: PickerTree,
    pub frame: PickerFrame,
    pub(crate) scroll: UniformListScrollHandle,
}

impl BreadcrumbPicker {
    pub fn rows(&self) -> Vec<PickerRow> {
        match &self.tree {
            PickerTree::Files(t) => {
                let selected = t.selected();
                t.rows()
                    .into_iter()
                    .map(|r| PickerRow {
                        depth: r.depth,
                        selected: selected == Some(r.path.as_path()),
                        icon: match r.kind {
                            EntryKind::Dir => PickerIcon::Folder,
                            _ => PickerIcon::File(r.path.clone()),
                        },
                        label: r.name,
                        expandable: r.kind == EntryKind::Dir,
                        expanded: r.expanded,
                    })
                    .collect()
            }
            PickerTree::Symbols(t) => {
                let selected = t.selected();
                t.rows()
                    .into_iter()
                    .map(|r| PickerRow {
                        depth: r.depth,
                        selected: selected == Some(r.path.as_slice()),
                        label: r.name,
                        icon: PickerIcon::Symbol(r.kind),
                        expandable: r.has_children,
                        expanded: r.expanded,
                    })
                    .collect()
            }
        }
    }

    fn selected_row(&self) -> Option<usize> {
        self.rows().iter().position(|r| r.selected)
    }
}

impl Workbench {
    /// A click on breadcrumb `item` of group `group`: open its picker, or close the one it
    /// has open.
    pub fn toggle_breadcrumb_picker(
        &mut self,
        group: usize,
        item: usize,
        click_x: Option<f32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The press that closed the picker was on its own crumb (VS Code's
        // `_breadcrumbsPickerIgnoreOnceItem`): the click only closes it.
        if self.picker_ignore_once.take() == Some((group, item)) {
            self.focus_active_editor(window, cx);
            return;
        }
        if self
            .breadcrumb_picker
            .as_ref()
            .is_some_and(|p| p.group == group && p.item == item)
        {
            self.close_breadcrumb_picker(true, window, cx);
            return;
        }
        self.open_breadcrumb_picker(group, item, click_x, window, cx);
    }

    /// Open the picker for breadcrumb `item` of group `group` (see the module docs).
    pub fn open_breadcrumb_picker(
        &mut self,
        group: usize,
        item: usize,
        click_x: Option<f32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self
            .groups
            .groups()
            .get(group)
            .and_then(|g| g.active_doc())
            .and_then(|id| self.doc(id))
        else {
            return;
        };
        // Untitled editors have no file to list or outline to show here.
        let Some(path) = doc.path.clone() else {
            return;
        };
        let crumbs = self.crumbs(doc);
        let (Some(crumb), Some(bounds)) = (crumbs.get(item), self.crumb_bounds(group, item)) else {
            return;
        };
        let (doc_id, view) = (doc.id, doc.view.clone());
        let frame = picker_frame(bounds, click_x, window.viewport_size());
        let tree = match crumb.kind {
            CrumbKind::Folder | CrumbKind::File => {
                let n = path_segments(&path, self.folder.as_deref()).len();
                let Some(target) = path.ancestors().nth(n.saturating_sub(1 + item)) else {
                    return;
                };
                let Some(dir) = target.parent().map(Path::to_path_buf) else {
                    return;
                };
                let s = self.settings.settings();
                let root = self.folder.clone().unwrap_or_else(|| dir.clone());
                let mut tree = FileTree::new(
                    &dir,
                    ExcludeSet::new(&s.files.exclude),
                    GitIgnore::new(&root, false),
                    s.explorer.exclude_git_ignore,
                );
                tree.select(target);
                self.load_picker_dir(dir, Some(target.to_path_buf()), window, cx);
                PickerTree::Files(Box::new(tree))
            }
            CrumbKind::Symbol(_) => {
                let path_crumbs = crumbs
                    .iter()
                    .filter(|c| !matches!(c.kind, CrumbKind::Symbol(_)))
                    .count();
                let depth = item + 1 - path_crumbs;
                // The outline the crumbs were read from (the last one, until it is built
                // again after an edit), on the clicked crumb's symbol.
                let mut select = self
                    .breadcrumb_symbols
                    .get(&doc_id)
                    .map(|s| s.indices.clone())
                    .unwrap_or_default();
                select.truncate(depth);
                let symbols = view.update(cx, |v, cx| {
                    v.update_editor(cx, |e| match e.last_document_symbols() {
                        Some((symbols, _)) => symbols.to_vec(),
                        None => e.document_symbols().to_vec(),
                    })
                });
                PickerTree::Symbols(SymbolTree::new(symbols, select))
            }
        };
        self.picker_ignore_once = None;
        self.breadcrumb_picker = Some(BreadcrumbPicker {
            group,
            item,
            doc: doc_id,
            tree,
            frame,
            scroll: UniformListScrollHandle::new(),
        });
        // VS Code reveals the picked element in the middle of the tree.
        self.scroll_picker_to_selection(gpui::ScrollStrategy::Center);
        window.focus(&self.picker_focus, cx);
        cx.notify();
    }

    /// Where group `group`'s breadcrumb `item` was drawn (window coordinates).
    fn crumb_bounds(&self, group: usize, item: usize) -> Option<Bounds<Pixels>> {
        let scrolls = self.breadcrumb_scroll.borrow();
        let handle = &scrolls.get(&group)?.handle;
        let mut b = handle.bounds_for_item(item)?;
        b.origin.x += handle.offset().x;
        Some(b)
    }

    /// List `dir` for the file picker, off the main thread; `select` is selected once it
    /// is listed.
    fn load_picker_dir(
        &mut self,
        dir: PathBuf,
        select: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let read = dir.clone();
        let task = cx
            .background_executor()
            .spawn(async move { read_dir_entries(&read) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            update_workbench(&this, cx, |wb, _, cx| {
                let Some(BreadcrumbPicker {
                    tree: PickerTree::Files(tree),
                    ..
                }) = &mut wb.breadcrumb_picker
                else {
                    return;
                };
                match result {
                    Ok(entries) => tree.set_children(&dir, entries),
                    Err(err) => {
                        tracing::debug!(dir = %dir.display(), %err, "cannot list");
                        tree.set_load_failed(&dir);
                    }
                }
                let center = select.is_some();
                if let Some(path) = select {
                    tree.select(&path);
                }
                wb.scroll_picker_to_selection(if center {
                    gpui::ScrollStrategy::Center
                } else {
                    gpui::ScrollStrategy::Nearest
                });
                cx.notify();
            })
            .await;
        })
        .detach();
    }

    fn scroll_picker_to_selection(&mut self, strategy: gpui::ScrollStrategy) {
        if let Some(p) = &self.breadcrumb_picker
            && let Some(ix) = p.selected_row()
        {
            p.scroll.scroll_to_item(ix, strategy);
        }
    }

    /// Close the picker; `focus_editor` gives the focus back to the active editor (Escape,
    /// a pick).
    pub fn close_breadcrumb_picker(
        &mut self,
        focus_editor: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.breadcrumb_picker.take().is_some() {
            if focus_editor {
                self.focus_active_editor(window, cx);
            }
            cx.notify();
        }
    }

    /// The picker's keys, as VS Code's tree list commands bind them.
    pub(crate) fn picker_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let m = ev.keystroke.modifiers;
        if m.control || m.alt || m.platform || m.shift {
            return;
        }
        let Some(p) = &mut self.breadcrumb_picker else {
            return;
        };
        let mut load = None;
        match (&mut p.tree, ev.keystroke.key.as_str()) {
            (_, "escape") => {
                cx.stop_propagation();
                self.close_breadcrumb_picker(true, window, cx);
                return;
            }
            (_, "enter") => {
                cx.stop_propagation();
                self.pick_in_picker(window, cx);
                return;
            }
            (PickerTree::Files(t), "down") => t.key_down(),
            (PickerTree::Files(t), "up") => t.key_up(),
            (PickerTree::Files(t), "home") => t.key_home(),
            (PickerTree::Files(t), "end") => t.key_end(),
            (PickerTree::Files(t), "right") => load = t.key_right(),
            (PickerTree::Files(t), "left") => t.key_left(),
            (PickerTree::Symbols(t), "down") => t.key_down(),
            (PickerTree::Symbols(t), "up") => t.key_up(),
            (PickerTree::Symbols(t), "home") => t.key_home(),
            (PickerTree::Symbols(t), "end") => t.key_end(),
            (PickerTree::Symbols(t), "right") => t.key_right(),
            (PickerTree::Symbols(t), "left") => t.key_left(),
            _ => return,
        }
        cx.stop_propagation();
        if let Some(dir) = load {
            self.load_picker_dir(dir, None, window, cx);
        }
        self.scroll_picker_to_selection(gpui::ScrollStrategy::Nearest);
        cx.notify();
    }

    /// A click on picker row `ix`: select it, then open it (a twistie only toggles).
    fn click_picker_row(
        &mut self,
        ix: usize,
        twistie: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = &mut self.breadcrumb_picker else {
            return;
        };
        match &mut p.tree {
            PickerTree::Files(t) => {
                let Some(row) = t.rows().into_iter().nth(ix) else {
                    return;
                };
                t.select(&row.path);
            }
            PickerTree::Symbols(t) => {
                let Some(row) = t.rows().into_iter().nth(ix) else {
                    return;
                };
                if twistie && row.has_children {
                    t.toggle(&row.path);
                    cx.notify();
                    return;
                }
                t.select(row.path);
            }
        }
        self.pick_in_picker(window, cx);
    }

    /// Open the selected row: a file opens (as a preview, like VS Code's picker) in the
    /// picker's group, a folder expands or collapses, a symbol is revealed in its editor.
    fn pick_in_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.breadcrumb_picker else {
            return;
        };
        let group = p.group;
        match &mut p.tree {
            PickerTree::Files(t) => {
                let Some(sel) = t.selected().map(Path::to_path_buf) else {
                    return;
                };
                if t.kind(&sel) == Some(EntryKind::Dir) {
                    if t.toggle(&sel) {
                        self.load_picker_dir(sel, None, window, cx);
                    }
                    cx.notify();
                    return;
                }
                self.breadcrumb_picker = None;
                self.focus_group(group, window, cx);
                self.open_path_with(sel, OpenMode::Preview, window, cx);
            }
            PickerTree::Symbols(t) => {
                let Some(start) = t
                    .selected()
                    .and_then(|s| t.symbol(s))
                    .map(|s| s.selection_range.start)
                else {
                    return;
                };
                let doc = p.doc;
                self.breadcrumb_picker = None;
                if let Some(view) = self.doc(doc).map(|d| d.view.clone()) {
                    view.update(cx, |v, cx| {
                        v.update_editor(cx, |e| e.select_and_reveal(start..start))
                    });
                }
                self.focus_active_editor(window, cx);
            }
        }
        cx.notify();
    }

    /// The picker over the workbench, under the breadcrumb it was opened from.
    pub(crate) fn render_breadcrumb_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.breadcrumb_picker.as_ref()?;
        let t = cx.theme();
        let bg = color(t, "breadcrumbPicker.background");
        let f = p.frame;
        let rows = p.rows();
        let height = f.tree_height(rows.len());
        let arrow_x = f.arrow_offset;
        // `.arrow`: a 0-width box with 8px solid borders, only the bottom one coloured:
        // an up-pointing triangle 16px wide whose tip is 8px over the tree.
        let arrow = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let o = bounds.origin;
                let pt = |x: f32, y: f32| gpui::point(o.x + px(x), o.y + px(y));
                let mut path = gpui::PathBuilder::fill();
                path.move_to(pt(arrow_x, PICKER_ARROW));
                path.line_to(pt(arrow_x + PICKER_ARROW, 0.));
                path.line_to(pt(arrow_x + 2. * PICKER_ARROW, PICKER_ARROW));
                path.close();
                match path.build() {
                    Ok(path) => window.paint_path(path, bg),
                    Err(err) => tracing::warn!(%err, "picker arrow"),
                }
            },
        )
        .absolute()
        .top(px(-PICKER_ARROW))
        .left_0()
        .w(px(f.width))
        .h(px(PICKER_ARROW));
        let focused = self.picker_focused;
        let (sel_bg, sel_fg) = (
            color(t, "list.activeSelectionBackground"),
            color(t, "list.activeSelectionForeground"),
        );
        let fg = color(t, "foreground");
        let hover = color(t, "list.hoverBackground");
        let outline = color(t, "list.focusOutline");
        let list = uniform_list(
            "breadcrumb-picker-tree",
            rows.len(),
            cx.processor(
                move |wb: &mut Workbench, range: std::ops::Range<usize>, _, cx| {
                    let rows = wb
                        .breadcrumb_picker
                        .as_ref()
                        .map(|p| p.rows())
                        .unwrap_or_default();
                    range
                        .filter_map(|ix| {
                            let r = rows.get(ix)?.clone();
                            let row_fg = if r.selected { sel_fg } else { fg };
                            let twistie = r.expandable.then(|| {
                                let i = if r.expanded {
                                    Icon::ChevronDown
                                } else {
                                    Icon::ChevronRight
                                };
                                div().relative().left(px(l::TREE_TWISTIE_SHIFT)).child(icon(
                                    i,
                                    px(16.),
                                    row_fg,
                                ))
                            });
                            let lead: Option<AnyElement> = match &r.icon {
                                PickerIcon::File(path) => {
                                    Some(file_icon(path, 13., row_fg, cx).into_any_element())
                                }
                                PickerIcon::Folder => None,
                                PickerIcon::Symbol(kind) => {
                                    Some(crate::breadcrumbs::symbol_icon(*kind, cx))
                                }
                            };
                            Some(
                                div()
                                    .id(("breadcrumb-picker-row", ix))
                                    .debug_selector(move || format!("breadcrumb-picker-row-{ix}"))
                                    .h(px(LIST_ROW_HEIGHT))
                                    .mx(px(l::LIST_ROW_INSET))
                                    .relative()
                                    .flex()
                                    .items_center()
                                    .rounded(px(l::LIST_ROW_RADIUS))
                                    .text_color(row_fg)
                                    .when(r.selected, |d| d.bg(sel_bg))
                                    .when(r.selected && focused, |d| {
                                        d.child(
                                            div()
                                                .absolute()
                                                .inset_0()
                                                .rounded(px(l::LIST_ROW_RADIUS))
                                                .border_1()
                                                .border_color(outline),
                                        )
                                    })
                                    .when(!r.selected, |d| d.hover(|d| d.bg(hover)))
                                    .child(div().flex_none().w(px(l::tree_indent(r.depth))))
                                    .child(
                                        div()
                                            .id(("breadcrumb-picker-twistie", ix))
                                            .flex_none()
                                            .w(px(l::TREE_TWISTIE_WIDTH))
                                            .mr(px(l::TREE_TWISTIE_PADDING))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .children(twistie)
                                            .on_click(cx.listener(
                                                move |wb, _: &ClickEvent, w, cx| {
                                                    cx.stop_propagation();
                                                    wb.click_picker_row(ix, true, w, cx)
                                                },
                                            )),
                                    )
                                    .children(lead)
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .child(r.label),
                                    )
                                    .on_click(cx.listener(move |wb, _: &ClickEvent, w, cx| {
                                        wb.click_picker_row(ix, false, w, cx)
                                    })),
                            )
                        })
                        .collect()
                },
            ),
        )
        .track_scroll(&p.scroll)
        .h(px(height));
        Some(
            div()
                .debug_selector(|| "breadcrumb-picker".into())
                .id("breadcrumb-picker")
                .track_focus(&self.picker_focus)
                .on_key_down(
                    cx.listener(|wb, ev: &KeyDownEvent, window, cx| wb.picker_key(ev, window, cx)),
                )
                .on_mouse_down_out(cx.listener(|wb, ev: &gpui::MouseDownEvent, window, cx| {
                    wb.picker_ignore_once = wb.breadcrumb_picker.as_ref().and_then(|p| {
                        let b = wb.crumb_bounds(p.group, p.item)?;
                        b.contains(&ev.position).then_some((p.group, p.item))
                    });
                    wb.close_breadcrumb_picker(false, window, cx)
                }))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .occlude()
                .absolute()
                .left(px(f.x))
                .top(px(f.y))
                .w(px(f.width))
                .child(arrow)
                .child(
                    div()
                        .debug_selector(|| "breadcrumb-picker-tree".into())
                        .w_full()
                        .pt(px(TREE_PADDING_TOP))
                        .bg(bg)
                        .rounded(px(RADIUS))
                        .border_1()
                        .border_color(color(t, "widget.border"))
                        .shadow_lg()
                        .text_size(px(13.))
                        .child(list),
                )
                .into_any_element(),
        )
    }
}
