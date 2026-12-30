//! The References view (the built-in `references-view` extension: Find All References,
//! shift+alt+F12; Find All Implementations): the locations in the side bar's References
//! container, by file, each file collapsed but the one holding the location nearest the
//! cursor, which is selected. A click, or enter, opens a location; F4 and shift+F4 walk them
//! from the selection; Refresh runs the search again and Clear empties the view.
use crate::{
    definition::GotoKind,
    documents::update_workbench,
    file_icons::file_icon,
    folder,
    globals::ThemeExt,
    layout as l,
    search_view::{SidebarView, results_message},
    theme_ext::color,
    workbench::Workbench,
};
use futures::future::BoxFuture;
use gpui::{
    AnyElement, ClickEvent, Context, FocusHandle, Focusable, KeyDownEvent, UniformListScrollHandle,
    Window, div, prelude::*, px, uniform_list,
};
use nv_icons::{Icon, icon};
use nv_lsp::lsp::{
    self, GotoDefinitionParams, ReferenceContext, ReferenceParams, TextDocumentIdentifier,
    TextDocumentPositionParams,
    request::{GotoImplementation, References},
};
use nv_lsp::{ReferencesModel, RequestError};
use std::{collections::HashSet, ops::Range, path::PathBuf};

/// `tree.message` without results.
pub const NO_RESULTS: &str = "No results.";

/// One row of the tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefRow {
    /// A file (its group index).
    File(usize),
    /// A location (its index in the model).
    Reference(usize),
}

pub struct ReferencesView {
    /// References or Implementations (the input's type).
    kind: GotoKind,
    /// What was searched: the file and position (none after Clear).
    origin: Option<(PathBuf, lsp::Position)>,
    /// The result, once it arrived.
    model: Option<ReferencesModel>,
    /// Each location's label (`getPreviewChunks`) and where the location is in it.
    previews: Vec<(String, Range<usize>)>,
    /// The expanded files (group indices); files start collapsed.
    expanded: HashSet<usize>,
    selected: Option<RefRow>,
    epoch: u64,
    pub(crate) focus: FocusHandle,
    /// The tree has the keyboard (kept by its focus and blur events, for the context keys).
    pub(crate) focused: bool,
    _focus_subscriptions: Vec<gpui::Subscription>,
    scroll: UniformListScrollHandle,
}

impl ReferencesView {
    fn new(kind: GotoKind, window: &mut Window, cx: &mut Context<Workbench>) -> Self {
        let focus = cx.focus_handle();
        let subscriptions = vec![
            cx.on_focus(&focus, window, |wb: &mut Workbench, _, cx| {
                if let Some(view) = &mut wb.references {
                    view.focused = true;
                }
                cx.notify();
            }),
            cx.on_blur(&focus, window, |wb: &mut Workbench, _, cx| {
                if let Some(view) = &mut wb.references {
                    view.focused = false;
                }
                cx.notify();
            }),
        ];
        ReferencesView {
            kind,
            origin: None,
            model: None,
            previews: Vec::new(),
            expanded: HashSet::new(),
            selected: None,
            epoch: 0,
            focus,
            focused: false,
            _focus_subscriptions: subscriptions,
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// The view's title: `References`, or `References: Implementations` (the container's
    /// title, then the view's when they differ).
    pub fn title(&self) -> &'static str {
        match self.kind {
            GotoKind::Implementation => "References: Implementations",
            _ => "References",
        }
    }

    /// The message above the tree: `3 results in 2 files`, `No results.`, or none while
    /// the search runs.
    pub fn message(&self) -> Option<String> {
        match &self.model {
            None if self.origin.is_some() => None,
            None => Some(NO_RESULTS.to_string()),
            Some(m) if m.is_empty() => Some(NO_RESULTS.to_string()),
            Some(m) => Some(results_message(m.references.len(), m.group_ranges().len())),
        }
    }

    pub fn rows(&self) -> Vec<RefRow> {
        let Some(model) = &self.model else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        for (g, range) in model.group_ranges().into_iter().enumerate() {
            rows.push(RefRow::File(g));
            if self.expanded.contains(&g) {
                rows.extend(range.map(RefRow::Reference));
            }
        }
        rows
    }

    pub fn selected(&self) -> Option<RefRow> {
        self.selected
    }

    /// A row's text: a file's name, or a location's preview.
    pub fn label(&self, row: RefRow) -> String {
        match row {
            RefRow::File(g) => self
                .file_path(g)
                .map(|p| folder::folder_name(&p))
                .unwrap_or_default(),
            RefRow::Reference(r) => self
                .previews
                .get(r)
                .map(|p| p.0.clone())
                .unwrap_or_default(),
        }
    }

    fn file_path(&self, g: usize) -> Option<PathBuf> {
        let model = self.model.as_ref()?;
        let range = model.group_ranges().get(g)?.clone();
        Some(model.references[range.start].path.clone())
    }

    /// The group holding location `r`.
    fn group_of(&self, r: usize) -> Option<usize> {
        self.model
            .as_ref()?
            .group_ranges()
            .iter()
            .position(|g| g.contains(&r))
    }

    /// Select `row` (expanding a location's file) and scroll it into view.
    fn select(&mut self, row: RefRow) {
        if let RefRow::Reference(r) = row
            && let Some(g) = self.group_of(r)
        {
            self.expanded.insert(g);
        }
        self.selected = Some(row);
        if let Some(ix) = self.rows().iter().position(|x| *x == row) {
            self.scroll.scroll_to_item(ix, gpui::ScrollStrategy::Center);
        }
    }
}

type Reply = Result<ReferencesModel, RequestError>;

impl GotoKind {
    /// `vscode.executeReferenceProvider` (with the declaration) and
    /// `vscode.executeImplementationProvider`.
    fn view_request(
        self,
        server: &nv_lsp::LanguageServer,
        position: TextDocumentPositionParams,
    ) -> BoxFuture<'static, Reply> {
        match self {
            GotoKind::Implementation => {
                let request = server.request::<GotoImplementation>(GotoDefinitionParams {
                    text_document_position_params: position,
                    work_done_progress_params: Default::default(),
                    partial_result_params: Default::default(),
                });
                Box::pin(async move { request.await.map(ReferencesModel::from_response) })
            }
            _ => {
                let request = server.request::<References>(ReferenceParams {
                    text_document_position: position,
                    work_done_progress_params: Default::default(),
                    partial_result_params: Default::default(),
                    context: ReferenceContext {
                        include_declaration: true,
                    },
                });
                Box::pin(async move { request.await.map(ReferencesModel::from_locations) })
            }
        }
    }
}

impl Workbench {
    /// `references-view.findReferences` / `references-view.findImplementations`: search at
    /// the cursor and show the result in the References view.
    pub fn find_all(&mut self, kind: GotoKind, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, position)) = self.active_document().and_then(|d| {
            let editor = d.cursor_view().read(cx).editor();
            let head = editor.selections().primary().head;
            Some((d.path.clone()?, nv_lsp::to_position(&editor.rope(), head)))
        }) else {
            return;
        };
        self.search_references(kind, path, position, window, cx);
    }

    /// `setInput`: the view shows, focused, and fills in when the server answers. Without a
    /// server that answers `kind` there, the view is cleared instead.
    fn search_references(
        &mut self,
        kind: GotoKind,
        path: PathBuf,
        position: lsp::Position,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request = self
            .documents
            .iter()
            .find(|d| !d.loading && d.path.as_deref() == Some(path.as_path()))
            .filter(|d| self.goto_supported(kind, d.id))
            .and_then(|d| self.server_for(d.id))
            .map(|s| {
                kind.view_request(
                    s.server,
                    TextDocumentPositionParams {
                        text_document: TextDocumentIdentifier {
                            uri: nv_lsp::path_to_uri(&path),
                        },
                        position,
                    },
                )
            });
        let Some(request) = request else {
            self.clear_references(cx);
            return;
        };
        let view = self
            .references
            .get_or_insert_with(|| ReferencesView::new(kind, window, cx));
        // A search of another type starts without the old message.
        if view.kind != kind {
            view.model = None;
        }
        view.kind = kind;
        view.origin = Some((path, position));
        view.epoch += 1;
        let epoch = view.epoch;
        self.show_references(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let reply = request.await;
            update_workbench(&this, cx, move |wb, _, cx| {
                wb.on_references(epoch, reply, cx)
            })
            .await;
        })
        .detach();
    }

    fn on_references(&mut self, epoch: u64, reply: Reply, cx: &mut Context<Self>) {
        if self.references.as_ref().is_none_or(|v| v.epoch != epoch) {
            return;
        }
        let model = match reply {
            Ok(model) => model,
            Err(err) => {
                if !err.is_cancelled() {
                    tracing::warn!(%err, "references request failed");
                    self.show_error(err.to_string());
                }
                ReferencesModel::default()
            }
        };
        // Each location's line: an open editor's text now; the other files are read in the
        // background and their lines fill in (the rows show at once).
        let mut previews: Vec<(String, Range<usize>)> =
            vec![(String::new(), 0..0); model.references.len()];
        let mut unopened: Vec<(PathBuf, Vec<(usize, lsp::Range)>)> = Vec::new();
        for group in model.group_ranges() {
            let path = model.references[group.start].path.clone();
            let open = self
                .documents
                .iter()
                .find(|d| !d.loading && d.path.as_deref() == Some(path.as_path()))
                .map(|d| d.cursor_view().read(cx).editor().rope().clone());
            match open {
                Some(rope) => {
                    for i in group {
                        previews[i] = crate::peek::preview_text(&rope, &model.references[i].range);
                    }
                }
                None => unopened.push((
                    path,
                    group.map(|i| (i, model.references[i].range)).collect(),
                )),
            }
        }
        let Some(view) = self.references.as_mut() else {
            return;
        };
        let nearest = view
            .origin
            .as_ref()
            .and_then(|(p, pos)| model.view_nearest(p, *pos));
        view.model = Some(model);
        view.previews = previews;
        view.expanded.clear();
        view.selected = None;
        if let Some(n) = nearest {
            view.select(RefRow::Reference(n));
        }
        cx.notify();
        let window = self.window;
        for (path, locations) in unopened {
            cx.spawn(async move |this, cx| {
                let lines = cx
                    .background_spawn(async move {
                        let rope = crate::peek::read_preview_text(&path)?;
                        Some(
                            locations
                                .into_iter()
                                .map(|(i, range)| (i, crate::peek::preview_text(&rope, &range)))
                                .collect::<Vec<_>>(),
                        )
                    })
                    .await;
                let Some(lines) = lines else { return };
                crate::documents::update_workbench_app(&this, window, cx, |wb, cx| {
                    let Some(view) = wb.references.as_mut().filter(|v| v.epoch == epoch) else {
                        return;
                    };
                    for (i, preview) in lines {
                        if let Some(slot) = view.previews.get_mut(i) {
                            *slot = preview;
                        }
                    }
                    cx.notify();
                })
                .await;
            })
            .detach();
        }
    }

    /// `references-view.tree.focus`: the side bar shows the view, focused.
    fn show_references(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = &self.references else {
            return;
        };
        self.sidebar_visible = true;
        self.sidebar_view = SidebarView::References;
        window.focus(&view.focus, cx);
        cx.notify();
    }

    /// An activity bar click on References.
    pub(crate) fn show_references_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_references(window, cx);
    }

    /// `references-view.clear`: the view stays, empty.
    pub fn clear_references(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = &mut self.references {
            view.origin = None;
            view.model = None;
            view.previews.clear();
            view.expanded.clear();
            view.selected = None;
            view.epoch += 1;
            view.kind = GotoKind::References;
        }
        cx.notify();
    }

    /// `references-view.refresh`: the same search again.
    pub fn refresh_references(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((kind, (path, position))) = self
            .references
            .as_ref()
            .and_then(|v| Some((v.kind, v.origin.clone()?)))
        else {
            return;
        };
        self.search_references(kind, path, position, window, cx);
    }

    /// `references-view.next` / `references-view.prev` (F4, shift+F4): from the selection
    /// (else the location nearest the cursor) to the next location, which opens.
    pub fn references_next(&mut self, next: bool, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.active_document().and_then(|d| {
            let editor = d.cursor_view().read(cx).editor();
            Some((
                d.path.clone()?,
                nv_lsp::to_position(&editor.rope(), editor.selections().primary().head),
            ))
        });
        let Some(view) = &self.references else { return };
        let Some(model) = &view.model else { return };
        let anchor = view.selected.or_else(|| {
            let (path, position) = active?;
            model.view_nearest(&path, position).map(RefRow::Reference)
        });
        let groups = model.group_ranges();
        let n = groups.len();
        let target = match anchor {
            Some(RefRow::Reference(r)) => model.next_or_previous(r, next),
            Some(RefRow::File(g)) if g < n => Some(if next {
                groups[(g + 1) % n].start
            } else {
                groups[(g + n - 1) % n].end - 1
            }),
            _ => None,
        };
        if let Some(target) = target {
            self.open_references_row(target, window, cx);
        }
    }

    /// Select location `r` and open it (`vscode.open` at its start): the editor takes the
    /// focus.
    fn open_references_row(&mut self, r: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = &mut self.references else {
            return;
        };
        let Some(reference) = view
            .model
            .as_ref()
            .and_then(|m| m.references.get(r).cloned())
        else {
            return;
        };
        view.select(RefRow::Reference(r));
        let start = lsp::Range::new(reference.range.start, reference.range.start);
        self.pending_lsp_selection = Some((reference.path.clone(), start));
        self.preserve_focus = false;
        self.open_path_with(reference.path, nv_workspace::OpenMode::Preview, window, cx);
        self.apply_pending_lsp_selection(cx);
        if let Some(view) = self.active_view() {
            let handle = view.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        cx.notify();
    }

    /// A click on a row: a file toggles, a location opens.
    fn click_references_row(&mut self, row: RefRow, window: &mut Window, cx: &mut Context<Self>) {
        match row {
            RefRow::File(g) => {
                if let Some(view) = &mut self.references {
                    if !view.expanded.remove(&g) {
                        view.expanded.insert(g);
                    }
                    view.selected = Some(row);
                    window.focus(&view.focus, cx);
                }
                cx.notify();
            }
            RefRow::Reference(r) => self.open_references_row(r, window, cx),
        }
    }

    /// Up and down move the selection, right and left expand and collapse a file (left on a
    /// location selects its file), enter opens a location or toggles a file.
    fn on_references_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ev.keystroke.modifiers.modified() {
            return;
        }
        let Some(view) = &mut self.references else {
            return;
        };
        let rows = view.rows();
        let at = view
            .selected
            .and_then(|s| rows.iter().position(|r| *r == s));
        match ev.keystroke.key.as_str() {
            "down" | "up" if !rows.is_empty() => {
                let ix = match (at, ev.keystroke.key.as_str()) {
                    (None, _) => 0,
                    (Some(i), "down") => (i + 1).min(rows.len() - 1),
                    (Some(i), _) => i.saturating_sub(1),
                };
                view.select(rows[ix]);
            }
            "right" => {
                if let Some(RefRow::File(g)) = view.selected {
                    view.expanded.insert(g);
                }
            }
            "left" => match view.selected {
                Some(RefRow::File(g)) => {
                    view.expanded.remove(&g);
                }
                Some(RefRow::Reference(r)) => {
                    if let Some(g) = view.group_of(r) {
                        view.select(RefRow::File(g));
                    }
                }
                None => {}
            },
            "enter" => match view.selected {
                Some(row) => self.click_references_row(row, window, cx),
                None => return,
            },
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The References view while it is active (tests read it).
    pub fn references_view(&self) -> Option<&ReferencesView> {
        self.references.as_ref()
    }

    /// `reference-list.isActive`, `reference-list.hasResult`, `references-view.canNavigate`.
    pub(crate) fn write_references_context(&self, keys: &mut nv_keymap::ContextKeys) {
        let view = self.references.as_ref();
        keys.set_bool("reference-list.isActive", view.is_some());
        keys.set_bool(
            "reference-list.hasResult",
            view.is_some_and(|v| v.origin.is_some()),
        );
        keys.set_bool(
            "references-view.canNavigate",
            view.is_some_and(|v| v.model.is_some()),
        );
    }

    /// The view's title actions: Refresh and Clear, with a result.
    pub(crate) fn render_references_actions(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = cx.theme();
        if self.references.as_ref().is_none_or(|v| v.origin.is_none()) {
            return Vec::new();
        }
        [
            (
                "references-refresh",
                Icon::Refresh,
                "references-view.refresh",
            ),
            ("references-clear", Icon::ClearAll, "references-view.clear"),
        ]
        .into_iter()
        .map(|(id, i, command)| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .size(px(l::TOOLBAR_BUTTON))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(l::LIST_ROW_RADIUS))
                .hover(|d| d.bg(color(t, "toolbar.hoverBackground")))
                .on_click(cx.listener(move |wb, _, window, cx| wb.run_command(command, window, cx)))
                .child(icon(i, px(16.), color(t, "icon.foreground")))
                .into_any_element()
        })
        .collect()
    }

    pub(crate) fn render_references(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let Some(view) = &self.references else {
            return div().into_any_element();
        };
        let t = cx.theme();
        // `.tree-explorer-viewlet-tree-view .message`: 4px 12px 4px 18px, the text 4px more.
        let message = view.message().map(|m| {
            div()
                .debug_selector(|| "references-message".into())
                .pt(px(4.))
                .pr(px(12.))
                .pb(px(8.))
                .pl(px(18.))
                .text_color(color(t, "sideBar.foreground"))
                .child(m)
        });
        let focused = view.focus.is_focused(window);
        let count = view.rows().len();
        let list = uniform_list(
            "references-tree",
            count,
            cx.processor(move |wb: &mut Workbench, range: Range<usize>, _, cx| {
                let Some(view) = &wb.references else {
                    return Vec::new();
                };
                let rows = view.rows();
                range
                    .filter_map(|ix| {
                        Some(crate::parts::list_item(wb.render_references_row(
                            ix,
                            *rows.get(ix)?,
                            focused,
                            cx,
                        )))
                    })
                    .collect()
            }),
        )
        .track_scroll(&view.scroll)
        .flex_1();
        div()
            .id("references-view")
            .debug_selector(|| "references-view".into())
            .track_focus(&view.focus)
            .on_key_down(
                cx.listener(|wb, ev: &KeyDownEvent, window, cx| {
                    wb.on_references_key(ev, window, cx)
                }),
            )
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .children(message)
            .child(list)
            .into_any_element()
    }

    fn render_references_row(
        &self,
        ix: usize,
        row: RefRow,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let t = cx.theme();
        let fg = color(t, "sideBar.foreground");
        let view = self.references.as_ref();
        let selected = view.and_then(|v| v.selected) == Some(row);
        let (sel_bg, sel_fg) = if focused {
            (
                color(t, "list.activeSelectionBackground"),
                color(t, "list.activeSelectionForeground"),
            )
        } else {
            (
                color(t, "list.inactiveSelectionBackground"),
                color(t, "list.inactiveSelectionForeground"),
            )
        };
        let base = div()
            .id(("references-row", ix))
            .debug_selector(move || format!("references-row-{ix}"))
            .h(px(l::LIST_ROW_HEIGHT))
            .mx(px(l::LIST_ROW_INSET))
            .flex()
            .items_center()
            .whitespace_nowrap()
            .overflow_hidden()
            .rounded(px(l::LIST_ROW_RADIUS))
            .text_color(fg)
            .when(selected, |d| d.bg(sel_bg).text_color(sel_fg))
            .when(selected && focused, |d| {
                d.border_1().border_color(color(t, "list.focusOutline"))
            })
            .when(!selected, |d| {
                d.hover(|d| d.bg(color(t, "list.hoverBackground")))
            })
            .on_click(cx.listener(move |wb, _: &ClickEvent, window, cx| {
                wb.click_references_row(row, window, cx)
            }));
        let Some(view) = view else { return base };
        match row {
            RefRow::File(g) => {
                let Some(path) = view.file_path(g) else {
                    return base;
                };
                let expanded = view.expanded.contains(&g);
                let dir = path
                    .parent()
                    .map(|p| match &self.folder {
                        Some(root) => p
                            .strip_prefix(root)
                            .map(|r| r.display().to_string())
                            .unwrap_or_else(|_| folder::tildify(p)),
                        None => folder::tildify(p),
                    })
                    .unwrap_or_default();
                base.child(
                    div()
                        .flex_none()
                        .w(px(l::TREE_TWISTIE_WIDTH))
                        .mr(px(l::TREE_TWISTIE_PADDING))
                        .flex()
                        .justify_center()
                        .child(icon(
                            if expanded {
                                Icon::ChevronDown
                            } else {
                                Icon::ChevronRight
                            },
                            px(16.),
                            color(t, "icon.foreground"),
                        )),
                )
                .child(file_icon(&path, 13., fg, cx))
                .child(div().flex_none().child(folder::folder_name(&path)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .ml(px(6.))
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_size(px(12.))
                        .text_color(color(t, "descriptionForeground"))
                        .child(dir),
                )
            }
            RefRow::Reference(r) => {
                let (text, hl) = view.previews.get(r).cloned().unwrap_or_default();
                let clamp = |i: usize| {
                    let mut i = i.min(text.len());
                    while !text.is_char_boundary(i) {
                        i -= 1;
                    }
                    i
                };
                let (a, b) = (clamp(hl.start), clamp(hl.end));
                let highlight = if selected {
                    sel_fg
                } else {
                    color(t, "list.highlightForeground")
                };
                base.child(div().flex_none().w(px(l::TREE_INDENT
                    + l::TREE_TWISTIE_WIDTH
                    + l::TREE_TWISTIE_PADDING)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .overflow_hidden()
                            .child(text[..a].to_string())
                            // `.monaco-highlighted-label .highlight`: bold, the list's
                            // highlight color.
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(highlight)
                                    .child(text[a..b].to_string()),
                            )
                            .child(text[b..].to_string()),
                    )
            }
        }
    }
}

pub(crate) fn register_references_commands(
    reg: &mut nv_command::Registry<crate::globals::AppHandler>,
) {
    type Run = fn(&mut Workbench, &mut Window, &mut Context<Workbench>);
    let commands: [(&'static str, &'static str, Run); 6] = [
        (
            "references-view.findReferences",
            "Find All References",
            |wb, window, cx| wb.find_all(GotoKind::References, window, cx),
        ),
        (
            "references-view.findImplementations",
            "Find All Implementations",
            |wb, window, cx| wb.find_all(GotoKind::Implementation, window, cx),
        ),
        ("references-view.clear", "Clear", |wb, _, cx| {
            wb.clear_references(cx)
        }),
        ("references-view.refresh", "Refresh", |wb, window, cx| {
            wb.refresh_references(window, cx)
        }),
        (
            "references-view.next",
            "Go to Next Reference",
            |wb, window, cx| wb.references_next(true, window, cx),
        ),
        (
            "references-view.prev",
            "Go to Previous Reference",
            |wb, window, cx| wb.references_next(false, window, cx),
        ),
    ];
    for (id, title, run) in commands {
        reg.register(
            nv_command::CommandMeta {
                id: nv_command::CommandId(id),
                title,
                // Next and Previous have no category.
                category: (!id.ends_with(".next") && !id.ends_with(".prev"))
                    .then_some("References"),
            },
            std::rc::Rc::new(move |_, _window, cx| Workbench::update_active(cx, run)),
        )
        .expect("unique");
    }
}
