//! The breadcrumb picker (VS Code `BreadcrumbsFilePicker` and `BreadcrumbsOutlinePicker`
//! in a context view under the item, pointing at it with an arrow). A folder or file
//! breadcrumb shows the folder holding it with it selected; a symbol breadcrumb shows the
//! file's outline, collapsed but for the path to that symbol, with it selected, and each
//! symbol it moves to is previewed in the editor (revealed, its lines highlighted; the
//! editor scrolls back if nothing is picked). A click or Enter opens the file (a folder
//! expands instead) or reveals the symbol, and closes the picker; Escape, a press outside
//! it or the focus leaving it closes it.
//!
//! Its tree behaves like VS Code's workbench trees: typing moves to the next row whose
//! label starts with (or contains) the typed chars (`workbench.list.typeNavigationMode:
//! automatic`), and ⌥⌘F or F3 (`list.find`) opens the find widget, which highlights the
//! rows matching its pattern (fuzzily by default) or, with its Filter toggle, hides the
//! others.
use crate::{
    breadcrumbs::{CrumbKind, path_segments},
    documents::{DocId, update_workbench},
    file_icons::file_icon,
    globals::ThemeExt,
    layout::{self as l, LIST_ROW_HEIGHT},
    quick_input::byte_ranges,
    theme_ext::{color, hsla_of},
    workbench::Workbench,
};
use gpui::{
    AnyElement, App, Bounds, BoxShadow, ClickEvent, Context, Entity, Focusable, HighlightStyle,
    Hsla, KeyDownEvent, MouseButton, Pixels, Size, StyledText, Subscription, Task,
    UniformListScrollHandle, Window, canvas, div, hsla, point, prelude::*, px, uniform_list,
};
use nv_icons::{Icon, icon};
use nv_syntax::{Symbol, SymbolKind};
use nv_widgets::{TextInput, TextInputEvent, TextInputStyle};
use nv_workspace::{
    EntryKind, ExcludeSet, FileTree, GitIgnore, OpenMode, filters, read_dir_entries,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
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
/// The tree's `paddingTop` while its find widget is open (`AbstractFindController.open`).
pub const FIND_PADDING_TOP: f32 = 30.;
/// `.monaco-tree-type-filter{padding:3px;max-width:200px;margin:0 10px 0 6px}`, its bottom
/// corners rounded 4px.
const FIND_PADDING: f32 = 3.;
const FIND_MAX_WIDTH: f32 = 200.;
const FIND_MARGIN_RIGHT: f32 = 10.;
const FIND_MARGIN_LEFT: f32 = 6.;
const FIND_RADIUS: f32 = 4.;
/// `.monaco-tree-type-filter-input .monaco-inputbox{height:23px}`, the text padded 4px.
const FIND_INPUT_HEIGHT: f32 = 23.;
const FIND_INPUT_PADDING_X: f32 = 4.;
/// `.monaco-findInput>.controls{right:2px}` and the tree filter's `top:2px`, from the input
/// box's outer edge.
const FIND_CONTROLS_INSET: f32 = 2.;
/// [`TextInput`]'s own horizontal padding.
const TEXT_INPUT_PADDING_X: f32 = 8.;
/// `.monaco-tree-type-filter-actionbar{margin-left:4px}`, `.action-label{padding:2px}`.
const FIND_ACTIONS_GAP: f32 = 4.;
const FIND_ACTION_SIZE: f32 = 20.;
/// `.monaco-icon-label-container .label-description{opacity:.7;margin-left:.5em;
/// font-size:.9em}` on a 13px row.
const DETAIL_SIZE: f32 = 13. * 0.9;
const DETAIL_OPACITY: f32 = 0.7;
/// `.vs .monaco-icon-label ... .label-description{opacity:.95}` (light themes).
const DETAIL_OPACITY_LIGHT: f32 = 0.95;
/// The list's type navigation (`TypeNavigationController`): typed chars add up until the
/// keyboard has been still this long.
pub const TYPE_NAVIGATION_TIMEOUT: Duration = Duration::from_millis(800);
/// The find widget's placeholder (`nls` "Type to search", "Type to filter" with Filter on).
pub const FIND_PLACEHOLDER: &str = "Type to search";
pub const FILTER_PLACEHOLDER: &str = "Type to filter";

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
    /// The tree's height (VS Code `_layout`): its rows, and the find widget's room while it
    /// is open, at most the room under the arrow.
    pub fn tree_height(&self, rows: usize, find_open: bool) -> f32 {
        let padding = if find_open { FIND_PADDING_TOP } else { 0. };
        (self.max_height - 2. * PICKER_ARROW)
            .min(rows as f32 * LIST_ROW_HEIGHT + padding)
            .max(0.)
    }
}

/// A symbol tree row.
#[derive(Clone, Debug, PartialEq, Eq)]
struct SymbolRow {
    /// Child indices from the top level.
    path: Vec<usize>,
    depth: usize,
    name: String,
    kind: SymbolKind,
    has_children: bool,
    expanded: bool,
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

    /// Every symbol as a row, with whether it is visible (its ancestors are expanded).
    fn all_rows(&self) -> Vec<(SymbolRow, bool)> {
        let mut out = Vec::new();
        self.push_rows(&self.symbols, &mut Vec::new(), true, &mut out);
        out
    }

    fn push_rows(
        &self,
        level: &[Symbol],
        path: &mut Vec<usize>,
        shown: bool,
        out: &mut Vec<(SymbolRow, bool)>,
    ) {
        for (i, s) in level.iter().enumerate() {
            path.push(i);
            let expanded = !s.children.is_empty() && self.expanded.contains(path);
            out.push((
                SymbolRow {
                    path: path.clone(),
                    depth: path.len() - 1,
                    name: s.name.clone(),
                    kind: s.kind,
                    has_children: !s.children.is_empty(),
                    expanded,
                },
                shown,
            ));
            self.push_rows(&s.children, path, shown && expanded, out);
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

    /// Expand or collapse a symbol with children; false when nothing changed.
    fn set_expanded(&mut self, path: &[usize], expand: bool) -> bool {
        if self.symbol(path).is_none_or(|s| s.children.is_empty()) {
            return false;
        }
        if expand {
            self.expanded.insert(path.to_vec())
        } else {
            self.expanded.remove(path)
        }
    }
}

/// What the picker lists.
pub enum PickerTree {
    Files(Box<FileTree>),
    Symbols(SymbolTree),
}

/// A node of the picker's tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeId {
    Path(PathBuf),
    Symbol(Vec<usize>),
}

/// A row as the picker draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerRow {
    pub id: NodeId,
    pub depth: usize,
    pub label: String,
    /// A symbol's detail, drawn after its name.
    pub detail: Option<String>,
    pub icon: PickerIcon,
    pub expandable: bool,
    pub expanded: bool,
    /// The tree's focus row (VS Code's picker moves the focus, not the selection).
    pub selected: bool,
    /// The bytes of `label` the find pattern matched (drawn in the highlight colour).
    pub highlights: Vec<Range<usize>>,
    /// The find pattern matches the label (always, without a pattern).
    pub matched: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickerIcon {
    File(PathBuf),
    /// Folders have no icon in the Seti theme.
    Folder,
    Symbol(SymbolKind),
}

/// The find widget's pattern and toggles (VS Code's defaults: `workbench.list.
/// defaultFindMode: highlight`, `defaultFindMatchType: fuzzy`). The pattern is empty while
/// the widget is closed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FindState {
    pub pattern: String,
    /// The Filter toggle: rows that do not match (nor hold a match) are hidden.
    pub filter: bool,
    /// The Fuzzy Match toggle off: the pattern must be a substring of the label.
    pub contiguous: bool,
}

/// The rows the picker shows for a [`FindState`], and how many nodes match.
pub struct PickerView {
    pub rows: Vec<PickerRow>,
    /// Every node of the tree, collapsed ones' children too (`FindFilter.totalCount`).
    pub total: usize,
    /// The nodes the pattern matches (`FindFilter.matchCount`).
    pub matched: usize,
    finding: bool,
}

impl PickerView {
    pub fn selected(&self) -> Option<usize> {
        self.rows.iter().position(|r| r.selected)
    }

    /// `FindController.shouldAllowFocus`: while finding with more than one match, keyboard
    /// focus moves between the matches only.
    pub fn focusable(&self, ix: usize) -> bool {
        !self.finding
            || (self.total > 0 && self.matched <= 1)
            || self.rows.get(ix).is_some_and(|r| r.matched)
    }

    /// The find widget's no-results state: a pattern that matches nothing.
    pub fn no_matches(&self) -> bool {
        self.finding && self.total > 0 && self.matched == 0
    }
}

/// A node of the tree, shown or not.
struct Node {
    row: PickerRow,
    /// Its ancestors are all expanded.
    shown: bool,
}

impl PickerTree {
    /// Every node, depth first.
    fn nodes(&self) -> Vec<Node> {
        let node = |id, depth, label, detail, icon, expandable, expanded, shown| Node {
            row: PickerRow {
                id,
                depth,
                label,
                detail,
                icon,
                expandable,
                expanded,
                selected: false,
                highlights: Vec::new(),
                matched: true,
            },
            shown,
        };
        match self {
            PickerTree::Files(t) => t
                .loaded_rows()
                .into_iter()
                .map(|(r, shown)| {
                    let dir = r.kind == EntryKind::Dir;
                    let icon = if dir {
                        PickerIcon::Folder
                    } else {
                        PickerIcon::File(r.path.clone())
                    };
                    node(
                        NodeId::Path(r.path),
                        r.depth,
                        r.name,
                        None,
                        icon,
                        dir,
                        r.expanded,
                        shown,
                    )
                })
                .collect(),
            PickerTree::Symbols(t) => t
                .all_rows()
                .into_iter()
                .map(|(r, shown)| {
                    let detail = t.symbol(&r.path).and_then(|s| s.detail.clone());
                    node(
                        NodeId::Symbol(r.path),
                        r.depth,
                        r.name,
                        detail,
                        PickerIcon::Symbol(r.kind),
                        r.has_children,
                        r.expanded,
                        shown,
                    )
                })
                .collect(),
        }
    }

    fn selected_id(&self) -> Option<NodeId> {
        match self {
            PickerTree::Files(t) => t.selected().map(|p| NodeId::Path(p.to_path_buf())),
            PickerTree::Symbols(t) => t.selected().map(|p| NodeId::Symbol(p.to_vec())),
        }
    }

    pub fn select(&mut self, id: &NodeId) {
        match (self, id) {
            (PickerTree::Files(t), NodeId::Path(p)) => t.select(p),
            (PickerTree::Symbols(t), NodeId::Symbol(p)) => t.select(p.clone()),
            _ => {}
        }
    }

    /// Expand or collapse `id`: whether anything changed, and a folder that must be listed.
    fn set_expanded(&mut self, id: &NodeId, expand: bool) -> (bool, Option<PathBuf>) {
        match (self, id) {
            (PickerTree::Files(t), NodeId::Path(p)) => {
                if t.kind(p) != Some(EntryKind::Dir) || t.is_expanded(p) == expand {
                    return (false, None);
                }
                if expand {
                    (true, t.expand(p).then(|| p.clone()))
                } else {
                    t.collapse(p);
                    (true, None)
                }
            }
            (PickerTree::Symbols(t), NodeId::Symbol(p)) => (t.set_expanded(p, expand), None),
            _ => (false, None),
        }
    }

    /// Expand a collapsed node or collapse an expanded one; a folder that must be listed.
    pub fn toggle(&mut self, id: &NodeId) -> Option<PathBuf> {
        let expanded = self
            .nodes()
            .iter()
            .any(|n| &n.row.id == id && n.row.expanded);
        self.set_expanded(id, !expanded).1
    }

    /// The rows to draw for `find`: the visible nodes, with the pattern's matches; with the
    /// Filter toggle, only the nodes that match or hold a match (`TreeVisibility.Recurse`).
    pub fn view(&self, find: &FindState) -> PickerView {
        let nodes = self.nodes();
        let selected = self.selected_id();
        let pattern = find.pattern.as_str();
        let matches: Vec<Option<Vec<Range<usize>>>> = nodes
            .iter()
            .map(|n| {
                if pattern.is_empty() {
                    Some(Vec::new())
                } else if find.contiguous {
                    filters::contiguous_match(pattern, &n.row.label)
                } else {
                    filters::matches_fuzzy2(pattern, &n.row.label)
                }
            })
            .collect();
        let matched = matches.iter().filter(|m| m.is_some()).count();
        let mut visible = vec![true; nodes.len()];
        if find.filter && !pattern.is_empty() {
            // Depth first backwards: a node's children come before it, so `below[d + 1]`
            // says whether one of them is visible.
            let deepest = nodes.iter().map(|n| n.row.depth).max().unwrap_or(0);
            let mut below = vec![false; deepest + 2];
            for (i, n) in nodes.iter().enumerate().rev() {
                let d = n.row.depth;
                let v = matches[i].is_some() || below[d + 1];
                below[d + 1] = false;
                below[d] |= v;
                visible[i] = v;
            }
        }
        let total = nodes.len();
        let rows = nodes
            .into_iter()
            .zip(matches)
            .zip(visible)
            .filter(|((n, _), v)| n.shown && *v)
            .map(|((n, m), _)| {
                let mut row = n.row;
                row.selected = selected.as_ref() == Some(&row.id);
                row.matched = m.is_some();
                row.highlights = byte_ranges(&row.label, &m.unwrap_or_default());
                row
            })
            .collect();
        PickerView {
            rows,
            total,
            matched,
            finding: !pattern.is_empty(),
        }
    }

    /// The tree's keys (`list.focusDown`/`Up`/`First`/`Last`, `list.expand`,
    /// `list.collapse`) over the rows `find` shows. Returns a folder that must be listed.
    pub fn navigate(&mut self, key: &str, find: &FindState) -> Option<PathBuf> {
        let view = self.view(find);
        self.navigate_in(key, &view)
    }

    /// [`navigate`](Self::navigate) over `view`, this tree's view for the find state.
    fn navigate_in(&mut self, key: &str, view: &PickerView) -> Option<PathBuf> {
        let rows = &view.rows;
        let n = rows.len();
        if n == 0 {
            return None;
        }
        let at = view.selected();
        let next = |from: usize| (from..n).find(|&i| view.focusable(i));
        let prev = |from: usize| (0..=from.min(n - 1)).rev().find(|&i| view.focusable(i));
        let target = match key {
            "down" => next(at.map_or(0, |i| i + 1)),
            "up" => match at {
                Some(0) => None,
                Some(i) => prev(i - 1),
                None => prev(0),
            },
            "home" => next(0),
            "end" => prev(n - 1),
            // `onRightArrow`: expand, or move to the first child.
            "right" => {
                let i = at?;
                let (changed, load) = self.set_expanded(&rows[i].id, true);
                if changed {
                    return load;
                }
                rows.get(i + 1)
                    .filter(|r| r.depth > rows[i].depth)
                    .map(|_| i + 1)
            }
            // `onLeftArrow`: collapse, or move to the parent.
            "left" => {
                let i = at?;
                if self.set_expanded(&rows[i].id, false).0 {
                    return None;
                }
                (0..i).rev().find(|&j| rows[j].depth < rows[i].depth)
            }
            _ => None,
        };
        if let Some(t) = target {
            self.select(&rows[t].id);
        }
        None
    }

    /// Type navigation (`TypeNavigationController.onInput`): from the row after the
    /// selected one (from it while still typing), wrapping, the first whose label starts
    /// with `word` or holds it as one fuzzy run of two chars or more.
    pub fn type_navigate(&mut self, word: &str, from_next: bool, find: &FindState) {
        let view = self.view(find);
        self.type_navigate_in(word, from_next, &view);
    }

    fn type_navigate_in(&mut self, word: &str, from_next: bool, view: &PickerView) {
        let n = view.rows.len();
        let start = view.selected().unwrap_or(0);
        let delta = usize::from(from_next);
        let hit = (0..n).map(|i| (start + i + delta) % n).find(|&ix| {
            let label = &view.rows[ix].label;
            filters::matches_prefix(word, label)
                || filters::matches_fuzzy2(word, label)
                    .is_some_and(|m| m.len() == 1 && m[0].len() > 1)
        });
        if let Some(ix) = hit {
            self.select(&view.rows[ix].id);
        }
    }

    /// `applyPattern`: from the selected row, wrapping, the first that matches.
    fn select_first_match(&mut self, view: &PickerView) {
        let n = view.rows.len();
        let start = view.selected().unwrap_or(0);
        if let Some(ix) = (0..n)
            .map(|i| (start + i) % n)
            .find(|&i| view.rows[i].matched)
        {
            self.select(&view.rows[ix].id);
        }
    }
}

pub struct BreadcrumbPicker {
    /// The group and breadcrumb it was opened from.
    pub group: usize,
    pub item: usize,
    pub doc: DocId,
    tree: PickerTree,
    pub frame: PickerFrame,
    pub(crate) scroll: UniformListScrollHandle,
    find: FindState,
    /// The view of `tree` for `find`, until either changes ([`BreadcrumbPicker::update`]).
    view: RefCell<Option<Rc<PickerView>>>,
    view_builds: Cell<usize>,
    /// The open find widget's input.
    pub(crate) find_input: Option<(Entity<TextInput>, Subscription)>,
    /// The pattern when the find widget last closed; it opens with it again.
    previous_pattern: String,
    /// Type navigation: the chars typed so far, and the pause that forgets them.
    typed: String,
    typed_clear: Option<Task<()>>,
    /// The editor's scroll (row, x) before the symbol previews, restored if nothing is
    /// picked (VS Code's `captureViewState`).
    view_state: Option<(f32, f32)>,
}

impl BreadcrumbPicker {
    fn new(
        (group, item, doc): (usize, usize, DocId),
        tree: PickerTree,
        frame: PickerFrame,
        view_state: Option<(f32, f32)>,
    ) -> Self {
        Self {
            group,
            item,
            doc,
            tree,
            frame,
            scroll: UniformListScrollHandle::new(),
            find: FindState::default(),
            view: RefCell::new(None),
            view_builds: Cell::new(0),
            find_input: None,
            previous_pattern: String::new(),
            typed: String::new(),
            typed_clear: None,
            view_state,
        }
    }

    pub fn rows(&self) -> Vec<PickerRow> {
        self.view().rows.clone()
    }

    pub fn find(&self) -> &FindState {
        &self.find
    }

    /// The rows for the find state, computed once per change of the tree or find state.
    pub fn view(&self) -> Rc<PickerView> {
        if let Some(view) = self.view.borrow().as_ref() {
            return view.clone();
        }
        let view = Rc::new(self.tree.view(&self.find));
        self.view_builds.set(self.view_builds.get() + 1);
        *self.view.borrow_mut() = Some(view.clone());
        view
    }

    /// How many times the view was computed.
    #[doc(hidden)]
    pub fn view_builds(&self) -> usize {
        self.view_builds.get()
    }

    /// Change the tree or the find state (with their current view); the view is computed
    /// again when next used. A focus the Filter hides moves to the first row shown, so Enter
    /// still opens a row.
    fn update<R>(
        &mut self,
        f: impl FnOnce(&mut PickerTree, &mut FindState, &PickerView) -> R,
    ) -> R {
        let view = self.view();
        let r = f(&mut self.tree, &mut self.find, &view);
        *self.view.get_mut() = None;
        if self.find.filter && !self.find.pattern.is_empty() {
            let view = self.view();
            if view.selected().is_none()
                && let Some(first) = view.rows.first()
            {
                self.tree.select(&first.id);
                *self.view.get_mut() = None;
            }
        }
        r
    }

    pub fn find_open(&self) -> bool {
        self.find_input.is_some()
    }

    /// The selected node, if it is drawn (a filter can hide it).
    fn selection(&self) -> Option<NodeId> {
        self.view()
            .rows
            .iter()
            .find(|r| r.selected)
            .map(|r| r.id.clone())
    }

    fn selected_row(&self) -> Option<usize> {
        self.view().selected()
    }

    /// Whether row `ix` is in the list's viewport (VS Code `getRelativeTop` not null).
    fn row_in_view(&self, ix: usize) -> bool {
        let handle = &self.scroll.0.borrow().base_handle;
        let height = handle.bounds().size.height.as_f32();
        let top = -handle.offset().y.as_f32();
        let padding = if self.find_open() {
            FIND_PADDING_TOP
        } else {
            0.
        };
        let y = padding + ix as f32 * LIST_ROW_HEIGHT;
        height <= 0. || (y + LIST_ROW_HEIGHT > top && y < top + height)
    }
}

/// How a picker row draws. The picker only moves the tree's focus (`setFocus`, no
/// `selectionNavigation`), so its row is `.monaco-list-row.focused`, never `.selected`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PickerRowStyle {
    pub background: Option<Hsla>,
    pub foreground: Hsla,
    /// `outline: 1px solid; outline-offset: -1px`.
    pub outline: Option<Hsla>,
    pub highlight: Hsla,
    pub detail_opacity: f32,
}

/// The list styles for a row (`focused` is the tree's focus row) while the tree has the
/// focus (`tree_focused`) or not (its find input has it):
/// `.monaco-list:focus .monaco-list-row.focused { background-color: list.focusBackground;
/// color: list.focusForeground; outline: 1px solid list.focusOutline }`,
/// `.monaco-list .monaco-list-row.focused { background-color: list.inactiveFocusBackground;
/// outline: 1px dotted list.inactiveFocusOutline }`, `.monaco-list .monaco-list-row.focused
/// .highlight{color: list.focusHighlightForeground}` (`list.highlightForeground` under
/// `.monaco-list:not(:focus)`), and `.monaco-list-row.focused .label-description{opacity:1}`.
pub fn picker_row_style(
    theme: &nv_theme::Theme,
    focused: bool,
    tree_focused: bool,
) -> PickerRowStyle {
    let get = |key: &str| theme.color(key).map(hsla_of);
    let foreground = color(theme, "foreground");
    let detail_opacity = match theme.kind {
        _ if focused => 1.,
        nv_theme::ThemeKind::Light | nv_theme::ThemeKind::HighContrastLight => DETAIL_OPACITY_LIGHT,
        nv_theme::ThemeKind::Dark | nv_theme::ThemeKind::HighContrastDark => DETAIL_OPACITY,
    };
    let highlight = color(theme, "list.highlightForeground");
    if !focused {
        return PickerRowStyle {
            background: None,
            foreground,
            outline: None,
            highlight,
            detail_opacity,
        };
    }
    if tree_focused {
        PickerRowStyle {
            background: get("list.focusBackground"),
            foreground: get("list.focusForeground").unwrap_or(foreground),
            outline: get("list.focusOutline"),
            highlight: color(theme, "list.focusHighlightForeground"),
            detail_opacity,
        }
    } else {
        PickerRowStyle {
            background: get("list.inactiveFocusBackground"),
            foreground,
            outline: get("list.inactiveFocusOutline"),
            highlight,
            detail_opacity,
        }
    }
}

impl PickerRowStyle {
    /// A match in the label: recoloured, not bold (`.monaco-list .monaco-list-row
    /// .monaco-highlighted-label .highlight{color}`; the bold `.highlighting-tree` rule
    /// matches nothing in 1.140.0's picker).
    pub fn highlight_style(&self) -> HighlightStyle {
        HighlightStyle {
            color: Some(self.highlight),
            ..Default::default()
        }
    }
}

/// `this._treeContainer.style.boxShadow = "var(--vscode-shadow-lg)"`:
/// `0 0 12px rgba(0, 0, 0, .14)`.
pub fn picker_shadow() -> BoxShadow {
    BoxShadow {
        color: hsla(0., 0., 0., 0.14),
        offset: point(px(0.), px(0.)),
        blur_radius: px(12.),
        spread_radius: px(0.),
        inset: false,
    }
}

/// The find input's colours (its box draws the background and border).
fn find_input_style(cx: &App) -> TextInputStyle {
    let t = cx.theme();
    TextInputStyle {
        background: gpui::transparent_black(),
        foreground: color(t, "input.foreground"),
        placeholder: color(t, "input.placeholderForeground"),
        selection: color(t, "editor.selectionBackground"),
        cursor: color(t, "editorCursor.foreground"),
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
        let (doc_id, view) = (doc.id, doc.cursor_view().clone());
        let frame = picker_frame(bounds, click_x, window.viewport_size());
        // An open one is hidden without a pick (its preview undone before this one's
        // starts).
        self.take_breadcrumb_picker(false, cx);
        let mut view_state = None;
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
                let v = view.read(cx);
                view_state = Some((v.editor().scroll_row(), v.scroll_x()));
                PickerTree::Symbols(SymbolTree::new(symbols, select))
            }
        };
        self.picker_ignore_once = None;
        self.breadcrumb_picker = Some(BreadcrumbPicker::new(
            (group, item, doc_id),
            tree,
            frame,
            view_state,
        ));
        // VS Code reveals the picked element in the middle of the tree.
        self.scroll_picker_to_selection(gpui::ScrollStrategy::Center);
        self.preview_picker_selection(cx);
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
                let Some(p) = &mut wb.breadcrumb_picker else {
                    return;
                };
                let center = select.is_some();
                p.update(|tree, _, _| {
                    let PickerTree::Files(tree) = tree else {
                        return;
                    };
                    match result {
                        Ok(entries) => tree.set_children(&dir, entries),
                        Err(err) => {
                            tracing::debug!(dir = %dir.display(), %err, "cannot list");
                            tree.set_load_failed(&dir);
                        }
                    }
                    if let Some(path) = select {
                        tree.select(&path);
                    }
                });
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

    /// The symbol picker's preview of its selection (VS Code `_previewElement`, the
    /// outline's `preview`): the symbol revealed in its editor if out of view, its lines
    /// highlighted.
    fn preview_picker_selection(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &self.breadcrumb_picker else {
            return;
        };
        let PickerTree::Symbols(t) = &p.tree else {
            return;
        };
        let range = match p.selection() {
            Some(NodeId::Symbol(path)) => t.symbol(&path).map(|s| s.range.clone()),
            _ => None,
        };
        if let Some(view) = self.doc(p.doc).map(|d| d.cursor_view().clone()) {
            view.update(cx, |v, cx| {
                if let Some(r) = &range {
                    v.update_editor(cx, |e| e.reveal_range_center_if_outside(r.clone()));
                }
                v.set_range_highlight(range, cx);
            });
        }
    }

    /// Take the picker down: the preview's highlight goes, and without a pick the editor
    /// scrolls back to where it was (VS Code's `onHide`: `didPick || restoreViewState()`).
    pub(crate) fn take_breadcrumb_picker(
        &mut self,
        picked: bool,
        cx: &mut Context<Self>,
    ) -> Option<BreadcrumbPicker> {
        let p = self.breadcrumb_picker.take()?;
        if let Some(view) = self.doc(p.doc).map(|d| d.cursor_view().clone()) {
            view.update(cx, |v, cx| {
                v.set_range_highlight(None, cx);
                if let (false, Some((row, x))) = (picked, p.view_state) {
                    v.update_editor(cx, |e| e.set_scroll_row(row));
                    v.set_scroll_x(x, cx);
                }
            });
        }
        cx.notify();
        Some(p)
    }

    /// Close the picker; `focus_editor` gives the focus back to the active editor (Escape,
    /// a pick).
    pub fn close_breadcrumb_picker(
        &mut self,
        focus_editor: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.take_breadcrumb_picker(false, cx).is_some() && focus_editor {
            self.focus_active_editor(window, cx);
        }
    }

    /// The picker's keys, as VS Code's tree binds them: the list commands, `list.find`
    /// (⌥⌘F, F3) and `list.closeFind`, and type navigation.
    pub(crate) fn picker_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = &self.breadcrumb_picker else {
            return;
        };
        let ks = &ev.keystroke;
        let m = ks.modifiers;
        let key = ks.key.as_str();
        let in_find = p
            .find_input
            .as_ref()
            .is_some_and(|(input, _)| input.focus_handle(cx).is_focused(window));
        let find_open = p.find_open();
        if (key == "f" && m.platform && m.alt && !m.control && !m.shift)
            || (key == "f3" && !m.modified())
        {
            cx.stop_propagation();
            self.open_picker_find(window, cx);
            return;
        }
        if m.control || m.alt || m.platform || m.function {
            return;
        }
        if in_find {
            // The input keeps its own keys; Escape closes the widget, and Enter or Down
            // gives the tree the focus.
            match key {
                "escape" if !m.shift => {
                    cx.stop_propagation();
                    self.close_picker_find(window, cx);
                }
                "enter" | "down" if !m.shift => {
                    cx.stop_propagation();
                    window.focus(&self.picker_focus, cx);
                    cx.notify();
                }
                _ => {}
            }
            return;
        }
        match key {
            "escape" if !m.shift => {
                cx.stop_propagation();
                if find_open {
                    self.close_picker_find(window, cx);
                } else {
                    self.close_breadcrumb_picker(true, window, cx);
                }
            }
            "enter" if !m.shift => {
                cx.stop_propagation();
                self.pick_in_picker(window, cx);
            }
            "down" | "up" | "home" | "end" | "right" | "left" if !m.shift => {
                cx.stop_propagation();
                let Some(p) = &mut self.breadcrumb_picker else {
                    return;
                };
                let before = p.selection();
                let load = p.update(|tree, _, view| tree.navigate_in(key, view));
                let moved = p.selection() != before;
                if let Some(dir) = load {
                    self.load_picker_dir(dir, None, window, cx);
                }
                self.picker_moved(moved, gpui::ScrollStrategy::Nearest, cx);
            }
            _ => {
                // `mightProducePrintableCharacter`: letters, digits and punctuation.
                let typed = ks
                    .key_char
                    .clone()
                    .or_else(|| (key.chars().count() == 1).then(|| key.to_string()))
                    .filter(|c| {
                        let mut chars = c.chars();
                        chars
                            .next()
                            .is_some_and(|c| !c.is_whitespace() && !c.is_control())
                            && chars.next().is_none()
                    });
                if let Some(c) = typed {
                    cx.stop_propagation();
                    self.picker_type(&c, window, cx);
                }
            }
        }
    }

    /// After the selection may have moved: keep it in view, preview it if it moved.
    fn picker_moved(
        &mut self,
        moved: bool,
        strategy: gpui::ScrollStrategy,
        cx: &mut Context<Self>,
    ) {
        self.scroll_picker_to_selection(strategy);
        if moved {
            self.preview_picker_selection(cx);
        }
        cx.notify();
    }

    /// A typed char: type navigation with the chars typed since the keyboard was last
    /// still for [`TYPE_NAVIGATION_TIMEOUT`].
    fn picker_type(&mut self, c: &str, window: &mut Window, cx: &mut Context<Self>) {
        let timer = cx.background_executor().timer(TYPE_NAVIGATION_TIMEOUT);
        let clear = cx.spawn_in(window, async move |this, cx| {
            timer.await;
            update_workbench(&this, cx, |wb, _, _| {
                if let Some(p) = &mut wb.breadcrumb_picker {
                    p.typed.clear();
                }
            })
            .await;
        });
        let Some(p) = &mut self.breadcrumb_picker else {
            return;
        };
        let from_next = p.typed.is_empty();
        p.typed.push_str(c);
        p.typed_clear = Some(clear);
        let before = p.selection();
        let typed = p.typed.clone();
        p.update(|tree, _, view| tree.type_navigate_in(&typed, from_next, view));
        let moved = p.selection() != before;
        self.picker_moved(moved, gpui::ScrollStrategy::Nearest, cx);
    }

    /// `list.find`: open the find widget with its last pattern selected, or focus it.
    fn open_picker_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let style = find_input_style(cx);
        let Some(p) = &mut self.breadcrumb_picker else {
            return;
        };
        if let Some((input, _)) = &p.find_input {
            let input = input.clone();
            window.focus(&input.focus_handle(cx), cx);
            input.update(cx, |i, cx| i.select_all(cx));
            return;
        }
        let placeholder = if p.find.filter {
            FILTER_PLACEHOLDER
        } else {
            FIND_PLACEHOLDER
        };
        let previous = p.previous_pattern.clone();
        let input = cx.new(|cx| {
            let mut input = TextInput::new(placeholder, style, cx);
            input.set_text(previous.clone(), cx);
            input.select_all(cx);
            input
        });
        let changed = cx.subscribe(&input, |wb, input, ev: &TextInputEvent, cx| {
            if *ev == TextInputEvent::Changed {
                let pattern = input.read(cx).text().to_string();
                wb.set_picker_pattern(pattern, cx);
            }
        });
        window.focus(&input.focus_handle(cx), cx);
        p.find_input = Some((input, changed));
        self.set_picker_pattern(previous, cx);
    }

    /// `list.closeFind`: the pattern is kept for next time and cleared, and the tree gets
    /// the focus.
    fn close_picker_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.breadcrumb_picker else {
            return;
        };
        let Some(input) = p.find_input.take() else {
            return;
        };
        p.previous_pattern = p.find.pattern.clone();
        window.focus(&self.picker_focus, cx);
        drop(input);
        self.set_picker_pattern(String::new(), cx);
    }

    /// The find pattern changed (`applyPattern`): the first match from the selection is
    /// selected, and revealed in the middle if it is out of view.
    fn set_picker_pattern(&mut self, pattern: String, cx: &mut Context<Self>) {
        let Some(p) = &mut self.breadcrumb_picker else {
            return;
        };
        let before = p.selection();
        p.update(|_, find, _| find.pattern = pattern);
        if !p.find.pattern.is_empty() {
            p.update(|tree, _, view| tree.select_first_match(view));
        }
        if let Some(ix) = p.selected_row()
            && !p.row_in_view(ix)
        {
            p.scroll.scroll_to_item(ix, gpui::ScrollStrategy::Center);
        }
        let moved = p.selection() != before;
        if moved {
            self.preview_picker_selection(cx);
        }
        cx.notify();
    }

    /// The find widget's Filter (`filter`) or Fuzzy Match toggle.
    fn toggle_picker_find_option(&mut self, filter: bool, cx: &mut Context<Self>) {
        let Some(p) = &mut self.breadcrumb_picker else {
            return;
        };
        let before = p.selection();
        if filter {
            p.update(|_, find, _| find.filter = !find.filter);
            let placeholder = if p.find.filter {
                FILTER_PLACEHOLDER
            } else {
                FIND_PLACEHOLDER
            };
            if let Some((input, _)) = &p.find_input {
                input.update(cx, |i, cx| i.set_placeholder(placeholder, cx));
            }
        } else {
            p.update(|_, find, _| find.contiguous = !find.contiguous);
        }
        let moved = p.selection() != before;
        if moved {
            self.preview_picker_selection(cx);
        }
        cx.notify();
    }

    /// A click on picker row `ix`: select it, then open it (a symbol's twistie only
    /// toggles it, VS Code's `expandOnlyOnTwistieClick`).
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
        let Some(row) = p.view().rows.get(ix).cloned() else {
            return;
        };
        if twistie && row.expandable && matches!(p.tree, PickerTree::Symbols(_)) {
            p.update(|tree, _, _| tree.toggle(&row.id));
            cx.notify();
            return;
        }
        p.update(|tree, _, _| tree.select(&row.id));
        self.pick_in_picker(window, cx);
    }

    /// Open the selected row: a file opens (as a preview, like VS Code's picker) in the
    /// picker's group, a folder expands or collapses, a symbol is revealed in its editor.
    fn pick_in_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.breadcrumb_picker else {
            return;
        };
        let group = p.group;
        // A row the filter hides is not focused in VS Code: nothing to open.
        let Some(sel) = p.selection() else {
            return;
        };
        match (&p.tree, sel) {
            (PickerTree::Files(t), NodeId::Path(sel)) => {
                if t.kind(&sel) == Some(EntryKind::Dir) {
                    let load = p.update(|tree, _, _| match tree {
                        PickerTree::Files(t) => t.toggle(&sel),
                        PickerTree::Symbols(_) => false,
                    });
                    if load {
                        self.load_picker_dir(sel, None, window, cx);
                    }
                    cx.notify();
                    return;
                }
                self.take_breadcrumb_picker(true, cx);
                self.focus_group(group, window, cx);
                self.open_path_with(sel, OpenMode::Preview, window, cx);
            }
            (PickerTree::Symbols(t), NodeId::Symbol(sel)) => {
                let Some(start) = t.symbol(&sel).map(|s| s.selection_range.start) else {
                    return;
                };
                let doc = p.doc;
                self.take_breadcrumb_picker(true, cx);
                if let Some(view) = self.doc(doc).map(|d| d.cursor_view().clone()) {
                    view.update(cx, |v, cx| {
                        v.update_editor(cx, |e| e.select_and_reveal(start..start))
                    });
                }
                self.focus_active_editor(window, cx);
            }
            _ => {}
        }
        cx.notify();
    }

    /// The picker over the workbench, under the breadcrumb it was opened from.
    pub(crate) fn render_breadcrumb_picker(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.breadcrumbs_enabled() {
            return None;
        }
        let p = self.breadcrumb_picker.as_ref()?;
        let t = cx.theme();
        let bg = color(t, "breadcrumbPicker.background");
        let f = p.frame;
        let view = p.view();
        let find_open = p.find_open();
        let height = f.tree_height(view.rows.len(), find_open);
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
        let styles = [false, true].map(|row| picker_row_style(t, row, self.picker_focused));
        let hover = color(t, "list.hoverBackground");
        let list = uniform_list(
            "breadcrumb-picker-tree",
            view.rows.len(),
            cx.processor(
                move |wb: &mut Workbench, range: std::ops::Range<usize>, _, cx| {
                    let Some(view) = wb.breadcrumb_picker.as_ref().map(|p| p.view()) else {
                        return Vec::new();
                    };
                    range
                        .filter_map(|ix| {
                            let r = view.rows.get(ix)?.clone();
                            let style = styles[r.selected as usize];
                            let row_fg = style.foreground;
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
                            let hl = style.highlight_style();
                            let name = StyledText::new(r.label.clone())
                                .with_highlights(r.highlights.iter().map(|h| (h.clone(), hl)));
                            let detail = r.detail.map(|d| {
                                div()
                                    .flex_none()
                                    .ml(px(DETAIL_SIZE * 0.5))
                                    .text_size(px(DETAIL_SIZE))
                                    .opacity(style.detail_opacity)
                                    .child(d)
                            });
                            Some(
                                div()
                                    .id(("breadcrumb-picker-row", ix))
                                    .debug_selector(move || format!("breadcrumb-picker-row-{ix}"))
                                    .w_full()
                                    .h(px(LIST_ROW_HEIGHT))
                                    .relative()
                                    .flex()
                                    .items_center()
                                    .rounded(px(l::LIST_ROW_RADIUS))
                                    .text_color(row_fg)
                                    .when_some(style.background, |d, bg| d.bg(bg))
                                    .when_some(style.outline, |d, outline| {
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
                                    // `.monaco-icon-label-container`: the name, then the
                                    // detail, ellipsized together.
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .items_center()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(
                                                div()
                                                    .debug_selector(move || {
                                                        format!("breadcrumb-picker-label-{ix}")
                                                    })
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .text_ellipsis()
                                                    .child(name),
                                            )
                                            .children(detail),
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
        .w_full()
        .h(px(height))
        // The find widget's room (`paddingTop: 30`) is the list's own padding: its rows
        // scroll through it, beside the widget.
        .when(find_open, |d| d.pt(px(FIND_PADDING_TOP)));
        let find = p
            .find_input
            .as_ref()
            .map(|(input, _)| self.render_picker_find(input, &view, f.width, window, cx));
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
                .children(self.covers_pages())
                .child(
                    // `_treeContainer.style.width = width`: content-box, its border outside.
                    div()
                        .debug_selector(|| "breadcrumb-picker-tree".into())
                        .w(px(f.width + 2.))
                        .pt(px(TREE_PADDING_TOP))
                        .bg(bg)
                        .rounded(px(RADIUS))
                        .border_1()
                        .border_color(color(t, "widget.border"))
                        .shadow(vec![picker_shadow()])
                        .text_size(px(13.))
                        .child(div().relative().w_full().child(list).children(find)),
                )
                .into_any_element(),
        )
    }

    /// The tree's find widget (`.monaco-tree-type-filter`) at the top right of the tree:
    /// the input with its Filter and Fuzzy Match toggles, and Close.
    fn render_picker_find(
        &self,
        input: &Entity<TextInput>,
        view: &PickerView,
        tree_width: f32,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = cx.theme();
        let Some(p) = &self.breadcrumb_picker else {
            return div().into_any_element();
        };
        let icon_fg = color(t, "icon.foreground");
        let toggle = |id: &'static str, i: Icon, on: bool, filter: bool| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .flex_none()
                .size(px(l::FIND_TOGGLE_SIZE))
                .ml(px(l::FIND_TOGGLE_GAP))
                // `.monaco-tree-type-filter-input .monaco-findInput>.controls{top:2px}`:
                // from the input box's top, inside its 1px border.
                .self_start()
                .mt(px(FIND_CONTROLS_INSET - 1.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(l::FIND_TOGGLE_RADIUS))
                .border_1()
                .when(on, |d| {
                    d.bg(color(t, "inputOption.activeBackground"))
                        .border_color(color(t, "inputOption.activeBorder"))
                })
                .when(!on, |d| {
                    d.border_color(gpui::transparent_black())
                        .hover(|d| d.bg(color(t, "inputOption.hoverBackground")))
                })
                .child(icon(
                    i,
                    px(16.),
                    if on {
                        color(t, "inputOption.activeForeground")
                    } else {
                        icon_fg
                    },
                ))
                .on_click(cx.listener(move |wb, _: &ClickEvent, _, cx| {
                    wb.toggle_picker_find_option(filter, cx)
                }))
        };
        // No results: the input's warning border (`showMessage({ type: Warning })`).
        let border = if view.no_matches() {
            color(t, "inputValidation.warningBorder")
        } else if input.focus_handle(cx).is_focused(window) {
            color(t, "focusBorder")
        } else {
            color(t, "input.border")
        };
        // `max-width: 200px` holds the content box: with the padding and border, 208.
        let width = (FIND_MAX_WIDTH + 2. * FIND_PADDING + 2.)
            .min(tree_width - FIND_MARGIN_LEFT - FIND_MARGIN_RIGHT);
        div()
            .debug_selector(|| "breadcrumb-picker-find".into())
            .absolute()
            .top_0()
            .right(px(FIND_MARGIN_RIGHT))
            .w(px(width.max(0.)))
            .flex()
            .items_center()
            .p(px(FIND_PADDING))
            .bg(color(t, "listFilterWidget.background"))
            .border_1()
            .border_color(color(t, "widget.border"))
            .rounded_bl(px(FIND_RADIUS))
            .rounded_br(px(FIND_RADIUS))
            .shadow(vec![gpui::BoxShadow {
                color: color(t, "listFilterWidget.shadow"),
                offset: gpui::point(px(0.), px(0.)),
                blur_radius: px(8.),
                spread_radius: px(2.),
                inset: false,
            }])
            .child(
                div()
                    .debug_selector(|| "breadcrumb-picker-find-input".into())
                    .flex_1()
                    .min_w_0()
                    .h(px(FIND_INPUT_HEIGHT))
                    .pr(px(FIND_CONTROLS_INSET - 1.))
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .rounded(px(l::FIND_INPUT_RADIUS))
                    .bg(color(t, "input.background"))
                    .border_1()
                    .border_color(border)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .ml(px(FIND_INPUT_PADDING_X - TEXT_INPUT_PADDING_X))
                            .child(input.clone()),
                    )
                    .child(toggle(
                        "breadcrumb-picker-find-filter",
                        Icon::ListFilter,
                        p.find.filter,
                        true,
                    ))
                    .child(toggle(
                        "breadcrumb-picker-find-fuzzy",
                        Icon::SearchFuzzy,
                        !p.find.contiguous,
                        false,
                    )),
            )
            .child(
                div()
                    .id("breadcrumb-picker-find-close")
                    .debug_selector(|| "breadcrumb-picker-find-close".into())
                    .flex_none()
                    .size(px(FIND_ACTION_SIZE))
                    .ml(px(FIND_ACTIONS_GAP))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(l::FIND_TOGGLE_RADIUS))
                    .hover(|d| d.bg(color(t, "toolbar.hoverBackground")))
                    .child(icon(Icon::Close, px(16.), icon_fg))
                    .on_click(cx.listener(|wb, _: &ClickEvent, window, cx| {
                        wb.close_picker_find(window, cx)
                    })),
            )
            .into_any_element()
    }
}
