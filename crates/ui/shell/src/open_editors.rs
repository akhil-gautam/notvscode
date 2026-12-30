//! The Open Editors view of the Explorer (`workbench.explorer.openEditorsView`, VS Code's
//! `OpenEditorsView`): a list of every open editor, one group row per group when there is more
//! than one, shown above the Folders section. Hidden by default (`hideByDefault`); Cmd+K E or
//! the views menu shows it. Only the rows in view are built, from the groups, on demand.
use crate::{
    documents::DocId,
    globals::{AppHandler, ThemeExt},
    layout::{self as l, OPEN_EDITORS_ITEM_HEIGHT},
    theme_ext::{color, hsla_of},
    workbench::Workbench,
};
use gpui::{
    AnyElement, App, ClickEvent, Context, FocusHandle, FontWeight, MouseButton, MouseDownEvent,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use nv_icons::{Icon, icon};
use nv_workspace::{GroupId, compare_file_names_default};
use std::{cmp::Ordering, ops::Range};

/// `DEFAULT_VISIBLE_OPEN_EDITORS`: rows shown before the body scrolls.
pub const DEFAULT_VISIBLE_OPEN_EDITORS: usize = 9;
/// `DEFAULT_MIN_VISIBLE_OPEN_EDITORS`: rows of height the body always keeps.
pub const DEFAULT_MIN_VISIBLE_OPEN_EDITORS: usize = 0;

/// The view's id (`OpenEditorsView.ID`).
pub const VIEW_ID: &str = "workbench.explorer.openEditorsView";

/// `explorer.openEditors.sortOrder`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortOrder {
    EditorOrder,
    Alphabetical,
    FullPath,
}

impl SortOrder {
    /// The setting's value; anything else is the default, `editorOrder`.
    pub fn from_setting(value: Option<&str>) -> SortOrder {
        match value {
            Some("alphabetical") => SortOrder::Alphabetical,
            Some("fullPath") => SortOrder::FullPath,
            _ => SortOrder::EditorOrder,
        }
    }
}

/// A row of the list.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Group {
        group: GroupId,
        label: String,
    },
    Editor {
        group: GroupId,
        doc: DocId,
        name: String,
        description: String,
        preview: bool,
        dirty: bool,
        pinned: bool,
    },
}

/// The view's own state.
pub struct OpenEditors {
    /// `views.workbench.explorer.openEditorsView.visible` (hidden by default).
    pub(crate) visible: bool,
    pub(crate) collapsed: bool,
    pub(crate) focus: FocusHandle,
    /// The list has the keyboard focus.
    pub(crate) focused: bool,
    pub(crate) hovered: bool,
    /// The focused row.
    pub(crate) cursor: Option<usize>,
    pub(crate) scroll: UniformListScrollHandle,
}

impl OpenEditors {
    pub(crate) fn new(cx: &mut App) -> Self {
        Self {
            visible: false,
            collapsed: false,
            focus: cx.focus_handle(),
            focused: false,
            hovered: false,
            cursor: None,
            scroll: UniformListScrollHandle::new(),
        }
    }
}

/// The body's height: `min(visible, max(min_visible, rows)) * 22` (group headers count as
/// rows).
pub fn body_height(row_count: usize, visible: usize, min_visible: usize) -> f32 {
    visible.min(min_visible.max(row_count)) as f32 * OPEN_EDITORS_ITEM_HEIGHT
}

/// The header's `{0} unsaved` counter while the view is collapsed.
pub fn dirty_counter(count: usize) -> Option<String> {
    (count > 0).then(|| format!("{count} unsaved"))
}

/// How many rows the list has: a row per editor, and per group when there are several.
pub fn row_count(wb: &Workbench) -> usize {
    let groups = wb.groups.groups();
    let tabs: usize = groups.iter().map(|g| g.tabs().len()).sum();
    tabs + if groups.len() > 1 { groups.len() } else { 0 }
}

/// Every row, in order. The view builds only [`rows_in`] what is in view.
pub fn rows(wb: &Workbench, order: SortOrder, cx: &App) -> Vec<Row> {
    rows_in(wb, order, 0..usize::MAX, cx)
}

/// The rows `range` covers (the view's `getElements`), built from the groups without
/// touching the rows before the range.
pub fn rows_in(wb: &Workbench, order: SortOrder, range: Range<usize>, cx: &App) -> Vec<Row> {
    let groups = wb.groups.groups();
    let headers = groups.len() > 1;
    let mut out = Vec::new();
    let mut at = 0usize;
    for (gi, group) in groups.iter().enumerate() {
        if at >= range.end {
            break;
        }
        let len = group.tabs().len() + usize::from(headers);
        if at + len <= range.start {
            at += len;
            continue;
        }
        if headers {
            if range.contains(&at) {
                out.push(Row::Group {
                    group: group.id,
                    label: format!("Group {}", gi + 1),
                });
            }
            at += 1;
        }
        // The editor order (the default) needs no lookup tables: the sorted orders look names and
        // paths up once per tab so that the comparators below only borrow.
        let sorted: Option<Vec<usize>> = match order {
            SortOrder::EditorOrder => None,
            _ => {
                let mut tabs: Vec<usize> = (0..group.tabs().len()).collect();
                let docs: Vec<_> = group.tabs().iter().map(|t| wb.doc(t.doc)).collect();
                let names: Vec<String> = docs
                    .iter()
                    .map(|d| d.map(|d| d.file_name()).unwrap_or_default())
                    .collect();
                let paths: Vec<Option<&std::path::Path>> = docs
                    .iter()
                    .map(|d| d.and_then(|d| d.path.as_deref()))
                    .collect();
                match order {
                    SortOrder::EditorOrder => {}
                    SortOrder::Alphabetical => {
                        tabs.sort_by(|a, b| compare_file_names_default(&names[*a], &names[*b]));
                    }
                    SortOrder::FullPath => tabs.sort_by(|a, b| {
                        match (paths[*a], paths[*b]) {
                            // `compare(resource, resource)` of two editors with no file: by name.
                            (None, None) => compare_file_names_default(&names[*a], &names[*b]),
                            // A resource that is not a file (an untitled editor) sorts first.
                            (None, Some(_)) => Ordering::Less,
                            (Some(_), None) => Ordering::Greater,
                            (Some(x), Some(y)) => x.to_string_lossy().cmp(&y.to_string_lossy()),
                        }
                    }),
                }
                Some(tabs)
            }
        };
        for k in 0..group.tabs().len() {
            let ix = sorted.as_ref().map_or(k, |t| t[k]);
            if !range.contains(&at) {
                at += 1;
                if at >= range.end {
                    break;
                }
                continue;
            }
            at += 1;
            let tab = group.tabs()[ix];
            let Some(doc) = wb.doc(tab.doc) else { continue };
            out.push(Row::Editor {
                group: group.id,
                doc: tab.doc,
                name: doc.file_name(),
                description: wb.open_editors_description(tab.doc),
                preview: tab.preview,
                dirty: doc.is_dirty(cx),
                pinned: group.is_sticky(ix),
            });
        }
    }
    out
}

impl Workbench {
    /// `saveAll` over the editors of `groups`: only the dirty ones are saved, so a clean
    /// file is not rewritten and a clean untitled editor raises no Save As.
    pub(crate) fn save_dirty_in_groups(
        &mut self,
        groups: &[usize],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut seen = Vec::new();
        for &group in groups {
            for doc in self.group_docs(group) {
                if seen.contains(&doc) {
                    continue;
                }
                seen.push(doc);
                if self.doc(doc).is_some_and(|d| d.is_dirty(cx)) {
                    self.save_document(doc, false, window, cx).detach();
                }
            }
        }
    }

    /// The dimmed text after an editor's name: its folder relative to the open folder (a file
    /// in the folder itself has none), or the folder's own path when it lies outside; an
    /// untitled editor's `Untitled-N` when that differs from its name.
    fn open_editors_description(&self, id: DocId) -> String {
        let Some(doc) = self.doc(id) else {
            return String::new();
        };
        match (doc.file(), &self.folder) {
            (Some(path), Some(root)) => {
                match path.parent().and_then(|p| p.strip_prefix(root).ok()) {
                    Some(rest) => rest.to_string_lossy().into_owned(),
                    None => doc.description().unwrap_or_default(),
                }
            }
            _ => doc.description().unwrap_or_default(),
        }
    }

    /// `explorer.openEditors.sortOrder`.
    pub fn open_editors_sort_order(&self) -> SortOrder {
        SortOrder::from_setting(
            self.settings
                .value("explorer.openEditors.sortOrder")
                .as_ref()
                .and_then(|v| v.as_str()),
        )
    }

    /// `explorer.openEditors.visible` and `.minVisible`, at their minimums when below them.
    pub fn open_editors_limits(&self) -> (usize, usize) {
        let number = |key: &str, default: usize, min: usize| {
            self.settings
                .value(key)
                .and_then(|v| v.as_f64())
                .filter(|n| n.is_finite())
                .map_or(default, |n| (n.max(min as f64)) as usize)
        };
        (
            number(
                "explorer.openEditors.visible",
                DEFAULT_VISIBLE_OPEN_EDITORS,
                1,
            ),
            number(
                "explorer.openEditors.minVisible",
                DEFAULT_MIN_VISIBLE_OPEN_EDITORS,
                0,
            ),
        )
    }

    /// The body's height now.
    pub fn open_editors_body_height(&self) -> f32 {
        let (visible, min_visible) = self.open_editors_limits();
        body_height(row_count(self), visible, min_visible)
    }

    /// How many editors have unsaved changes.
    fn open_editors_dirty_count(&self, cx: &App) -> usize {
        self.groups
            .groups()
            .iter()
            .flat_map(|g| g.tabs())
            .filter(|t| self.doc(t.doc).is_some_and(|d| d.is_dirty(cx)))
            .count()
    }

    pub fn open_editors_visible(&self) -> bool {
        self.open_editors.visible
    }

    pub fn set_open_editors_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.open_editors.visible != visible {
            self.open_editors.visible = visible;
            self.note_session_dirty(cx);
            cx.notify();
        }
    }

    /// The view's persisted state, `(visible, collapsed)`; 7C stores it with the window.
    pub fn open_editors_state(&self) -> (bool, bool) {
        (self.open_editors.visible, self.open_editors.collapsed)
    }

    pub fn set_open_editors_state(
        &mut self,
        visible: bool,
        collapsed: bool,
        cx: &mut Context<Self>,
    ) {
        self.open_editors.visible = visible;
        self.open_editors.collapsed = collapsed;
        cx.notify();
    }

    /// `workbench.files.action.focusOpenEditorsView`: show the Explorer and the view, expand it
    /// and focus its list.
    pub fn focus_open_editors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_visible = true;
        self.sidebar_view = crate::search_view::SidebarView::Explorer;
        self.open_editors.visible = true;
        self.open_editors.collapsed = false;
        if self.open_editors.cursor.is_none() {
            self.open_editors.cursor = self.open_editors_active_row(cx);
        }
        window.focus(&self.open_editors.focus, cx);
        self.note_session_dirty(cx);
        cx.notify();
    }

    /// The row of the active editor of the active group.
    fn open_editors_active_row(&self, cx: &App) -> Option<usize> {
        let order = self.open_editors_sort_order();
        let active = self.groups.active_group().id;
        let doc = self.groups.active_doc()?;
        rows(self, order, cx).iter().position(
            |r| matches!(r, Row::Editor { group, doc: d, .. } if *group == active && *d == doc),
        )
    }

    /// The `openEditorsVisible` / `openEditorsFocus` context keys, and the view's `.active`
    /// key, which VS Code sets while the view is registered, shown or not.
    pub(crate) fn write_open_editors_context(&self, keys: &mut nv_keymap::ContextKeys) {
        keys.set_bool("openEditorsVisible", self.open_editors.visible);
        keys.set_bool("openEditorsFocus", self.open_editors.focused);
        keys.set_bool("workbench.explorer.openEditorsView.active", true);
    }

    /// A `list.*` command while the Open Editors list has the focus.
    pub(crate) fn open_editors_list_command(
        &mut self,
        command: crate::lists::ListCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::lists::{ListCommand, ListMove};
        let count = row_count(self);
        let cursor = self.open_editors.cursor;
        let page = ((self.open_editors_body_height() / OPEN_EDITORS_ITEM_HEIGHT) as usize)
            .saturating_sub(1)
            .max(1);
        match command {
            ListCommand::Move(mv) if count > 0 => {
                let last = count - 1;
                let next = match (mv, cursor) {
                    (ListMove::Down, Some(c)) => (c + 1).min(last),
                    (ListMove::Up, Some(c)) => c.saturating_sub(1),
                    (ListMove::Down | ListMove::First, None) | (ListMove::First, _) => 0,
                    (ListMove::Up | ListMove::Last, None) | (ListMove::Last, _) => last,
                    (ListMove::PageDown, c) => (c.unwrap_or(0) + page).min(last),
                    (ListMove::PageUp, c) => c.unwrap_or(0).saturating_sub(page),
                };
                self.open_editors.cursor = Some(next);
                self.open_editors
                    .scroll
                    .scroll_to_item(next, gpui::ScrollStrategy::Nearest);
                cx.notify();
            }
            ListCommand::Select => {
                if let Some(c) = cursor {
                    self.open_open_editors_row(c, true, window, cx);
                }
            }
            ListCommand::Clear => {
                self.open_editors.cursor = None;
                cx.notify();
            }
            _ => {}
        }
    }

    /// Opens row `ix`: the editor shows in its group; the group's editor takes the focus when
    /// `focus_editor` holds (Enter, a double click).
    pub(crate) fn open_open_editors_row(
        &mut self,
        ix: usize,
        focus_editor: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let order = self.open_editors_sort_order();
        let Some(row) = rows_in(self, order, ix..ix + 1, cx).pop() else {
            return;
        };
        self.open_editors.cursor = Some(ix);
        let (group, doc) = match row {
            Row::Group { group, .. } => (group, None),
            Row::Editor { group, doc, .. } => (group, Some(doc)),
        };
        let Some(gi) = self.groups.index_of_group(group) else {
            return;
        };
        match doc.and_then(|d| self.groups.groups()[gi].index_of(d)) {
            Some(tab) => self.groups.activate(gi, tab),
            None => {
                self.groups.focus_group(gi);
            }
        }
        if focus_editor {
            self.focus_active_editor(window, cx);
        } else {
            // The view keeps the focus; the editor shows.
            let had = std::mem::replace(&mut self.preserve_focus, true);
            self.focus_active_editor(window, cx);
            self.preserve_focus = had;
        }
        cx.notify();
    }

    /// The Open Editors section for the Explorer: header, and below it the list unless
    /// collapsed. `None` while the view is hidden.
    pub(crate) fn render_open_editors(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if !self.open_editors.visible {
            return None;
        }
        let t = cx.theme();
        let header_fg = color(t, "sideBarSectionHeader.foreground");
        let collapsed = self.open_editors.collapsed;
        let focused = self.open_editors.focused;
        let show_actions = focused || self.open_editors.hovered;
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
        let dirty = self.open_editors_dirty_count(cx);
        let counter = collapsed.then(|| dirty_counter(dirty)).flatten();
        // `workbench.action.toggleEditorGroupLayout` shows with more than one group, once the
        // command exists.
        let flip = self.groups.len() > 1
            && crate::commands::is_registered(cx, "workbench.action.toggleEditorGroupLayout");
        let header = div()
            .id("open-editors-header")
            .debug_selector(|| "open-editors-header".into())
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|wb, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    wb.show_view_header_menu(
                        VIEW_ID,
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
            .on_click(cx.listener(|wb, _, _, cx| {
                wb.open_editors.collapsed = !wb.open_editors.collapsed;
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
                header_fg,
            )))
            .child(
                div()
                    .debug_selector(|| "open-editors-title".into())
                    .flex_none()
                    .child("OPEN EDITORS"),
            )
            .children(counter.map(|text| {
                div()
                    .debug_selector(|| "open-editors-unsaved".into())
                    .ml(px(l::PANE_HEADER_TWISTIE_MARGIN * 4.))
                    .flex_none()
                    .font_weight(FontWeight::NORMAL)
                    .child(text)
            }))
            .child(div().flex_1())
            .when(show_actions, |d| {
                d.when(flip, |d| {
                    d.child(action(
                        "open-editors-flip",
                        Icon::EditorLayout,
                        "workbench.action.toggleEditorGroupLayout",
                    ))
                })
                .child(action(
                    "open-editors-save-all",
                    Icon::SaveAll,
                    "workbench.action.files.saveAll",
                ))
                .child(action(
                    "open-editors-close-all",
                    Icon::CloseAll,
                    "openEditors.closeAll",
                ))
                .child(action(
                    "open-editors-new-file",
                    Icon::NewFile,
                    "openEditors.newUntitledFile",
                ))
            });
        let count = row_count(self);
        let order = self.open_editors_sort_order();
        let height = self.open_editors_body_height();
        let colors = RowColors::resolve(self, cx);
        let list = uniform_list(
            "open-editors-list",
            count,
            cx.processor(
                move |wb: &mut Workbench, range: Range<usize>, _window, cx| {
                    let first = range.start;
                    rows_in(wb, order, range, cx)
                        .into_iter()
                        .enumerate()
                        .map(|(i, row)| {
                            crate::parts::list_item(wb.render_open_editors_row(
                                first + i,
                                row,
                                &colors,
                                cx,
                            ))
                        })
                        .collect()
                },
            ),
        )
        .track_scroll(&self.open_editors.scroll)
        .debug_selector(|| "open-editors-list".into())
        .h(px(height))
        .flex_none();
        Some(
            div()
                .id("open-editors")
                .debug_selector(|| "open-editors".into())
                .track_focus(&self.open_editors.focus)
                .flex_none()
                .flex()
                .flex_col()
                .on_hover(cx.listener(|wb, hovered: &bool, _, cx| {
                    wb.open_editors.hovered = *hovered;
                    cx.notify();
                }))
                // A tab dropped on the view joins the group it was dropped on, or the active one.
                .on_drop(
                    cx.listener(move |wb, tab: &crate::parts::DraggedTab, window, cx| {
                        if order == SortOrder::EditorOrder {
                            let to = wb.groups.active_index();
                            wb.drop_tab_from(tab.group, tab.doc, to, None, window, cx);
                        }
                    }),
                )
                .child(header)
                .when(!collapsed, |d| d.child(list))
                .into_any_element(),
        )
    }

    fn render_open_editors_row(
        &self,
        ix: usize,
        row: Row,
        k: &RowColors,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let focused = self.open_editors.focused;
        let is_cursor = focused && self.open_editors.cursor == Some(ix);
        let base = div()
            .id(("open-editors-row", ix))
            .debug_selector(move || format!("open-editors-row-{ix}"))
            .h(px(OPEN_EDITORS_ITEM_HEIGHT))
            .mx(px(l::LIST_ROW_INSET))
            .pl(px(l::LIST_ROW_PADDING))
            .pr(px(l::LIST_ROW_PADDING / 2.))
            .flex()
            .items_center()
            .relative()
            .rounded(px(l::LIST_ROW_RADIUS))
            .when(is_cursor, |d| {
                d.child(
                    div()
                        .debug_selector(|| "open-editors-focus-outline".into())
                        .absolute()
                        .inset_0()
                        .rounded(px(l::LIST_ROW_RADIUS))
                        .border_1()
                        .border_color(k.outline),
                )
            });
        match row {
            Row::Group { group, label } => {
                let gi = self.groups.index_of_group(group).unwrap_or_default();
                let actions = |id: &'static str, i: Icon| {
                    div()
                        .id((id, ix))
                        .debug_selector(move || format!("{id}-{ix}"))
                        .size(px(l::TOOLBAR_BUTTON))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(i, px(16.), k.fg))
                };
                base.text_color(k.fg)
                    .hover(|d| d.bg(k.hover))
                    .child(div().flex_1().min_w_0().overflow_hidden().child(label))
                    .child(
                        actions("open-editors-group-save-all", Icon::SaveAll).on_click(
                            cx.listener(move |wb, _, window, cx| {
                                cx.stop_propagation();
                                wb.save_dirty_in_groups(&[gi], window, cx);
                            }),
                        ),
                    )
                    .child(
                        actions("open-editors-group-close-all", Icon::CloseAll).on_click(
                            cx.listener(move |wb, _, window, cx| {
                                cx.stop_propagation();
                                let docs = wb.group_docs(gi);
                                wb.close_docs(gi, docs, window, cx);
                            }),
                        ),
                    )
                    .on_click(cx.listener(move |wb, _: &ClickEvent, window, cx| {
                        wb.open_open_editors_row(ix, false, window, cx)
                    }))
            }
            Row::Editor {
                group,
                doc,
                name,
                description,
                preview,
                dirty,
                pinned,
            } => {
                let gi = self.groups.index_of_group(group).unwrap_or_default();
                let tab_ix = self
                    .groups
                    .groups()
                    .get(gi)
                    .and_then(|g| g.index_of(doc))
                    .unwrap_or_default();
                let selected = gi == self.groups.active_index()
                    && self.groups.active_group().active_doc() == Some(doc);
                let rendered = self.decoration_entry(doc);
                let t = cx.theme();
                let fg = if selected { k.sel_fg } else { k.fg };
                let name_color = rendered
                    .as_ref()
                    .and_then(|e| e.rendered.color)
                    .map(|key| color(t, key));
                let strike = rendered.as_ref().is_some_and(|e| e.rendered.strikethrough);
                let badge = rendered.as_ref().and_then(|e| e.rendered.badge.clone());
                let path = self
                    .doc(doc)
                    .map(|d| d.icon_path().to_path_buf())
                    .unwrap_or_default();
                let key: gpui::SharedString = format!("open-editor-{ix}").into();
                let (dot, cross) = crate::parts::tab_close_glyphs(false, dirty, false);
                let (hover_dot, hover_cross) = crate::parts::tab_close_glyphs(false, dirty, true);
                let glyph = |i: Icon, selector: &'static str, opacity: f32, hover: f32| {
                    div()
                        .debug_selector(move || format!("{selector}-{ix}"))
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .opacity(opacity)
                        .group_hover(key.clone(), move |s| s.opacity(hover))
                        .child(icon(i, px(l::TOOLBAR_ICON), fg))
                };
                let button = div()
                    .id(("open-editors-action", ix))
                    .debug_selector(move || format!("open-editors-action-{ix}"))
                    .relative()
                    .flex_none()
                    .size(px(l::TOOLBAR_ICON + 2.))
                    .rounded(px(l::tokens::RADIUS_SMALL))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .when(pinned, |d| {
                        d.child(glyph(Icon::Pinned, "open-editors-unpin", 1., 1.))
                    })
                    .when(!pinned, |d| {
                        d.child(glyph(
                            Icon::CircleFilled,
                            "open-editors-dirty",
                            dot,
                            hover_dot,
                        ))
                        .child(glyph(
                            Icon::Close,
                            "open-editors-close",
                            cross,
                            hover_cross,
                        ))
                    })
                    .on_click(cx.listener(move |wb, _, window, cx| {
                        cx.stop_propagation();
                        if pinned {
                            wb.groups.unstick(gi, doc);
                            cx.notify();
                        } else {
                            wb.close(gi, doc, window, cx);
                        }
                    }));
                let dragged = crate::parts::DraggedTab {
                    doc,
                    group: gi,
                    label: name.clone().into(),
                    path: path.clone(),
                };
                let has_description = !description.is_empty();
                let reorder = self.open_editors_sort_order() == SortOrder::EditorOrder;
                base.group(key.clone())
                    .when(selected, |d| d.bg(k.sel_bg))
                    .when(!selected, |d| d.hover(|d| d.bg(k.hover)))
                    .text_color(fg)
                    .child(
                        div()
                            .flex_none()
                            .mr(px(l::LIST_ROW_PADDING / 2.))
                            .child(crate::file_icons::file_icon(&path, 13., fg, cx)),
                    )
                    .child(
                        div()
                            .debug_selector(move || format!("open-editors-name-{ix}"))
                            .flex_none()
                            .max_w_full()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .when(preview, |d| d.italic())
                            .when(strike, |d| d.line_through())
                            .when_some(name_color, |d, c| d.text_color(c))
                            .child(name),
                    )
                    .when(has_description, |d| {
                        d.child(
                            div()
                                .debug_selector(move || format!("open-editors-description-{ix}"))
                                .flex_1()
                                .min_w_0()
                                .ml(px(l::TAB_DESCRIPTION_GAP))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(l::TAB_DESCRIPTION_FONT))
                                .opacity(l::TAB_DESCRIPTION_OPACITY)
                                .when(preview, |d| d.italic())
                                .child(description),
                        )
                    })
                    .when(!has_description, |d| d.child(div().flex_1()))
                    .when_some(badge, |d, badge| {
                        d.child(
                            div()
                                .debug_selector(move || format!("open-editors-badge-{ix}"))
                                .flex_none()
                                .mx(px(l::TAB_DESCRIPTION_GAP))
                                .child(match badge {
                                    crate::tab_decorations::Badge::Icon(name) => {
                                        match Icon::ALL.iter().find(|i| i.name() == name) {
                                            Some(i) => icon(*i, px(l::TOOLBAR_ICON), fg),
                                            None => div(),
                                        }
                                    }
                                    crate::tab_decorations::Badge::Text(text) => div().child(text),
                                }),
                        )
                    })
                    .child(button)
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |wb, ev: &MouseDownEvent, window, cx| {
                            wb.show_open_editors_context_menu(ix, ev.position, window, cx);
                            cx.stop_propagation();
                        }),
                    )
                    // Middle click closes the editor (`onMouseMiddleClick`), unless a pinned
                    // editor is kept by `workbench.editor.preventPinnedEditorClose`.
                    .on_mouse_up(
                        MouseButton::Middle,
                        cx.listener(move |wb, _: &gpui::MouseUpEvent, window, cx| {
                            wb.close_tab_with_mouse(gi, doc, window, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .on_click(cx.listener(move |wb, ev: &ClickEvent, window, cx| {
                        wb.open_open_editors_row(ix, ev.click_count() >= 2, window, cx)
                    }))
                    .when(reorder, |d| {
                        d.on_drag(dragged, |tab, _, _, cx| cx.new(|_| tab.clone()))
                            .drag_over::<crate::parts::DraggedTab>({
                                let drop = k.drop;
                                move |s, _, _, _| s.bg(drop)
                            })
                            .on_drop(cx.listener(
                                move |wb, tab: &crate::parts::DraggedTab, window, cx| {
                                    cx.stop_propagation();
                                    wb.drop_tab_from(
                                        tab.group,
                                        tab.doc,
                                        gi,
                                        Some(tab_ix),
                                        window,
                                        cx,
                                    )
                                },
                            ))
                    })
            }
        }
    }
}

struct RowColors {
    fg: gpui::Hsla,
    hover: gpui::Hsla,
    outline: gpui::Hsla,
    drop: gpui::Hsla,
    sel_bg: gpui::Hsla,
    sel_fg: gpui::Hsla,
}

impl RowColors {
    fn resolve(wb: &Workbench, cx: &App) -> RowColors {
        let t = cx.theme();
        let (sel_bg, sel_fg) = if wb.open_editors.focused {
            (
                color(t, "list.activeSelectionBackground"),
                color(t, "list.activeSelectionForeground"),
            )
        } else {
            (
                t.color("list.inactiveSelectionBackground")
                    .map(hsla_of)
                    .unwrap_or_else(|| color(t, "list.activeSelectionBackground")),
                t.color("list.inactiveSelectionForeground")
                    .map(hsla_of)
                    .unwrap_or_else(|| color(t, "sideBar.foreground")),
            )
        };
        RowColors {
            fg: color(t, "sideBar.foreground"),
            hover: color(t, "list.hoverBackground"),
            outline: color(t, "list.focusOutline"),
            drop: color(t, "list.dropBackground"),
            sel_bg,
            sel_fg,
        }
    }
}

pub(crate) fn register_open_editors_commands(reg: &mut nv_command::Registry<AppHandler>) {
    use crate::commands::register_on_workbench as register;
    // `workbench.files.action.focusOpenEditorsView` is the view's focus command
    // (`focus_views`): category Explorer, the container's title.
    // `handler:(s,o,e)=>{...i.groupedEditors.length ? groups of the context : getGroups(1)}`
    // then `saveAll` of those groups: the context's group, every group without one.
    reg.register(
        crate::commands::meta(
            "workbench.files.action.saveAllInGroup",
            "Save All in Group",
            "File",
        ),
        std::rc::Rc::new(|args: &nv_command::Args, _window, cx| {
            let args = args.clone();
            Workbench::update_active(cx, move |wb, window, cx| {
                let groups: Vec<usize> = match args.get::<usize>("group") {
                    Some(group) if group < wb.groups.len() => vec![group],
                    _ => (0..wb.groups.len()).collect(),
                };
                wb.save_dirty_in_groups(&groups, window, cx);
            })
        }),
    )
    .expect("unique");
    register(
        reg,
        "openEditors.closeAll",
        "Close All Editors",
        None,
        |wb, w, cx| wb.run_command("workbench.action.closeAllEditors", w, cx),
    );
    register(
        reg,
        "openEditors.newUntitledFile",
        "New Untitled Text File",
        None,
        |wb, w, cx| wb.run_command("workbench.action.files.newUntitledFile", w, cx),
    );
}
