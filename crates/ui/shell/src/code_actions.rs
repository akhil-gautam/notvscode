//! Code actions (VS Code `codeActionController.ts`, `codeActionModel.ts`, `actionList.ts` and
//! `lightBulbWidget.ts`). Quick Fix... (cmd+.), Refactor... (ctrl+shift+r) and Source
//! Action... ask the document's server for `textDocument/codeAction` over the selection,
//! with the problems it touches, and list the answer below the cursor under group headers
//! (`editor.codeActionWidget.showHeaders`); up and down move through it, Enter or a click
//! applies one (resolving its edit first when the server left it out, then running its
//! command), Escape closes it. Nothing to offer shows "No code actions available" at the
//! cursor. 250ms after the cursor moves or the problems change, the same request runs on
//! its own and a light bulb shows where there are actions (`editor.lightbulb.enabled`); it
//! turns into the autofix bulb when one of them is a preferred quick fix, and a click on it
//! opens the list.
use crate::{
    documents::{DocId, update_workbench},
    exthost_providers::is_extensions,
    globals::ThemeExt,
    theme_ext::{color, hsla_of},
    workbench::Workbench,
};
use futures::future::BoxFuture;
use gpui::{
    AnyElement, App, BoxShadow, Context, Entity, FontWeight, Hsla, MouseButton, Render,
    ScrollHandle, WeakEntity, Window, div, font, point, prelude::*, px, rgba,
};
use nv_editor_view::{ContentWidget, EditorView, Placement};
use nv_icons::{Icon, icon};
use nv_keymap::ContextKeys;
use nv_lsp::code_action::{
    Filter, LightbulbSpot, MenuItem, has_auto_fix, lightbulb_spot, menu_items, normalize,
    sort_actions, whitespace_enclosed,
};
use nv_lsp::lsp::{
    self, CodeAction, CodeActionContext, CodeActionKind, CodeActionParams,
    CodeActionProviderCapability, CodeActionTriggerKind, TextDocumentIdentifier,
    request::{CodeActionRequest, CodeActionResolveRequest},
};
use nv_settings::Lightbulb;
use std::time::Duration;

/// The action list's and the light bulb's content widget ids.
pub(crate) const ACTION_WIDGET: &str = "action-widget";
pub(crate) const LIGHTBULB_WIDGET: &str = "LightBulbWidget";
/// `CodeActionOracle`'s delay after a cursor move or a problems change.
const AUTO_TRIGGER_DELAY: Duration = Duration::from_millis(250);
/// `.action-widget`: `font-size`, `min-width`, `padding`, `cornerRadius.large`.
const FONT_SIZE: f32 = 13.0;
const MIN_WIDTH: f32 = 100.0;
const PADDING: f32 = 4.0;
const RADIUS: f32 = 8.0;
/// `ActionList` row height; `cornerRadius.medium` for the focused row.
const ROW_HEIGHT: f32 = 24.0;
const ROW_RADIUS: f32 = 6.0;
/// `.monaco-list-row.action .codicon{font-size:12px}`.
const ROW_ICON: f32 = 12.0;
/// The light bulb's codicon.
const BULB_SIZE: f32 = 16.0;
const NO_CODE_ACTIONS: &str = "No code actions available";
const NO_REFACTORINGS: &str = "No refactorings available";
const NO_SOURCE_ACTIONS: &str = "No source actions available";

/// The action list.
pub struct CodeActionWidget {
    actions: Vec<CodeAction>,
    items: Vec<MenuItem>,
    /// The focused row: always an action.
    focused: usize,
    /// The list scrolls to keep the focused row in view (`List.reveal`).
    scroll: ScrollHandle,
    /// The most height it takes: the room on the roomier side of the line.
    max_height: f32,
    workbench: WeakEntity<Workbench>,
}

impl CodeActionWidget {
    /// Each row's text, headers as `# Title` (for tests).
    pub fn rows(&self) -> Vec<String> {
        self.items
            .iter()
            .map(|i| match i {
                MenuItem::Header(g) => format!("# {}", g.title),
                MenuItem::Action { index, .. } => self.actions[*index].title.clone(),
            })
            .collect()
    }

    /// The focused action's title.
    pub fn focused(&self) -> Option<&str> {
        match self.items.get(self.focused)? {
            MenuItem::Action { index, .. } => Some(&self.actions[*index].title),
            MenuItem::Header(_) => None,
        }
    }

    /// Each action row's codicon.
    pub fn icons(&self) -> Vec<Icon> {
        self.items
            .iter()
            .filter_map(|i| match i {
                MenuItem::Action { group, .. } => Some(row_icon(group.icon)),
                MenuItem::Header(_) => None,
            })
            .collect()
    }

    /// `focusNext` / `focusPrevious`: the next action row, wrapping around.
    fn step(&mut self, delta: isize) {
        let n = self.items.len() as isize;
        let mut ix = self.focused as isize;
        for _ in 0..n {
            ix = (ix + delta).rem_euclid(n);
            if matches!(self.items[ix as usize], MenuItem::Action { .. }) {
                self.focused = ix as usize;
                self.scroll.scroll_to_item(self.focused);
                return;
            }
        }
    }

    fn action_at(&self, row: usize) -> Option<CodeAction> {
        match self.items.get(row)? {
            MenuItem::Action { index, .. } => self.actions.get(*index).cloned(),
            MenuItem::Header(_) => None,
        }
    }

    fn row_title(&self, row: usize) -> String {
        match self.items.get(row) {
            Some(MenuItem::Action { index, .. }) => self.actions[*index].title.clone(),
            _ => String::new(),
        }
    }

    /// Why the action on `row` cannot be chosen.
    pub fn tooltip_at(&self, row: usize) -> Option<&str> {
        match self.items.get(row)? {
            MenuItem::Action { index, .. } => self.actions[*index]
                .disabled
                .as_ref()
                .map(|d| d.reason.as_str()),
            MenuItem::Header(_) => None,
        }
    }

    /// The text colour and the background of action row `row`: a disabled row is
    /// `disabledForeground` on nothing, focused or hovered or not (`option-disabled`).
    pub fn row_look(&self, row: usize, cx: &App) -> Option<(Hsla, Option<Hsla>)> {
        if !matches!(self.items.get(row)?, MenuItem::Action { .. }) {
            return None;
        }
        let t = cx.theme();
        if self.tooltip_at(row).is_some() {
            return Some((color(t, "disabledForeground"), None));
        }
        let focused = row == self.focused;
        let foreground = match (focused, t.color("list.hoverForeground").map(hsla_of)) {
            (true, Some(c)) => c,
            _ => color(t, "menu.foreground"),
        };
        let background = focused.then(|| color(t, "list.hoverBackground"));
        Some((foreground, background))
    }

    fn render_row(&self, row: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme();
        let base = div()
            .id(("action-row", row))
            .flex()
            .flex_none()
            .items_center()
            .h(px(ROW_HEIGHT))
            .pl(px(6.))
            .pr(px(12.))
            .whitespace_nowrap();
        match self.items[row] {
            MenuItem::Header(g) => base
                .debug_selector(move || format!("action-header-{row}"))
                .when(row > 0, |d| d.mt(px(2.)))
                // A click on a header does nothing (and not the editor's either).
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .text_color(color(t, "descriptionForeground"))
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(11.))
                .child(g.title)
                .into_any_element(),
            MenuItem::Action { group, .. } => {
                // A group's own icon takes the row's colour; the light bulb has its own.
                let (foreground, background) = self.row_look(row, cx).unwrap_or_default();
                let icon_color = match group.icon {
                    Some(_) => None,
                    None => Some(color(t, "editorLightBulb.foreground")),
                };
                let workbench = self.workbench.clone();
                let reason = self.tooltip_at(row).map(str::to_string);
                let disabled = reason.is_some();
                base.debug_selector(move || format!("action-row-{row}"))
                    .gap(px(6.))
                    .when(!disabled, |d| d.cursor_pointer())
                    .rounded(px(ROW_RADIUS))
                    .text_color(foreground)
                    .when_some(background, |d, bg| d.bg(bg))
                    // `option-disabled` rows take no focus or hover, and say why.
                    .when_some(reason, |d, reason| {
                        d.tooltip(move |_, cx| cx.new(|_| ReasonTip(reason.clone())).into())
                    })
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.focused != row && this.tooltip_at(row).is_none() {
                            this.focused = row;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        if let Some(wb) = workbench.upgrade() {
                            wb.update(cx, |wb, cx| wb.code_action_accept_row(row, window, cx));
                        }
                    })
                    .child(icon(
                        row_icon(group.icon),
                        px(ROW_ICON),
                        if disabled {
                            foreground
                        } else {
                            icon_color.unwrap_or(foreground)
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(self.row_title(row)),
                    )
                    .into_any_element()
            }
        }
    }
}

/// A disabled row's reason, on hover: the hover widget's look, at most as wide as its
/// markdown, wrapping.
pub struct ReasonTip(pub String);

/// The hover widget's markdown width.
const TIP_MAX_WIDTH: f32 = 500.0;

impl Render for ReasonTip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        div()
            .debug_selector(|| "reason-tip".into())
            .max_w(px(TIP_MAX_WIDTH))
            .px(px(8.))
            .py(px(4.))
            .text_size(px(12.))
            .border_1()
            .border_color(color(t, "editorHoverWidget.border"))
            .rounded(px(RADIUS))
            .bg(color(t, "editorHoverWidget.background"))
            .text_color(color(t, "editorHoverWidget.foreground"))
            // `--vscode-shadow-lg: 0 0 12px rgba(0, 0, 0, .14)`.
            .shadow(vec![BoxShadow {
                color: Hsla::from(rgba(0x0000_0024)),
                offset: point(px(0.), px(0.)),
                blur_radius: px(12.),
                spread_radius: px(0.),
                inset: false,
            }])
            .child(self.0.clone())
    }
}

fn row_icon(name: Option<&str>) -> Icon {
    match name {
        // Codicons' `wrench` is `symbol-property`'s glyph.
        Some("wrench") => Icon::SymbolProperty,
        name => name.and_then(Icon::by_name).unwrap_or(Icon::LightBulb),
    }
}

impl Render for CodeActionWidget {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Vec<AnyElement> = (0..self.items.len())
            .map(|row| self.render_row(row, cx))
            .collect();
        let t = cx.theme();
        div()
            .id("action-widget")
            .debug_selector(|| "action-widget".into())
            .flex()
            .flex_col()
            .min_w(px(MIN_WIDTH))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .max_h(px(self.max_height))
            .p(px(PADDING))
            .border_1()
            .border_color(color(t, "editorHoverWidget.border"))
            .rounded(px(RADIUS))
            .bg(color(t, "menu.background"))
            .text_color(color(t, "menu.foreground"))
            // `--vscode-shadow-lg: 0 0 12px rgba(0, 0, 0, .14)`.
            .shadow(vec![BoxShadow {
                color: Hsla::from(rgba(0x0000_0024)),
                offset: point(px(0.), px(0.)),
                blur_radius: px(12.),
                spread_radius: px(0.),
                inset: false,
            }])
            .font_family(".SystemUIFont")
            .text_size(px(FONT_SIZE))
            .line_height(px(ROW_HEIGHT))
            .children(rows)
    }
}

/// The light bulb.
pub struct LightbulbWidget {
    autofix: bool,
    width: f32,
    height: f32,
    workbench: WeakEntity<Workbench>,
}

impl LightbulbWidget {
    /// `lightbulb-autofix` with a preferred quick fix, else `light-bulb`.
    pub fn icon(&self) -> Icon {
        if self.autofix {
            Icon::LightbulbAutofix
        } else {
            Icon::LightBulb
        }
    }
}

impl Render for LightbulbWidget {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let bulb = color(t, "editorLightBulb.foreground");
        let tint = if self.autofix {
            t.color("editorLightBulbAutoFix.foreground")
                .map_or(bulb, hsla_of)
        } else {
            bulb
        };
        div()
            .id("lightbulb")
            .debug_selector(|| "lightbulb".into())
            .flex()
            .items_center()
            .justify_center()
            .w(px(self.width))
            .h(px(self.height))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(wb) = this.workbench.upgrade() {
                        wb.update(cx, |wb, cx| wb.code_action_lightbulb_click(cx));
                    }
                }),
            )
            .child(icon(self.icon(), px(BULB_SIZE), tint))
    }
}

/// The action list and light bulb shown, and the requests for them.
#[derive(Default)]
pub(crate) struct CodeActionState {
    /// Numbers invoked requests: a reply for an older one is dropped.
    epoch: u64,
    /// Numbers automatic triggers (their wait and their request).
    auto_epoch: u64,
    /// The 250 ms wait before an automatic trigger: replacing it cancels the old timer task.
    auto_wait_task: Option<gpui::Task<()>>,
    /// The requests in flight: dropping one cancels it at the server.
    invoke_task: Option<gpui::Task<()>>,
    auto_task: Option<gpui::Task<()>>,
    menu: Option<Menu>,
    bulb: Option<Bulb>,
}

struct Menu {
    doc: DocId,
    view: Entity<EditorView>,
    widget: Entity<CodeActionWidget>,
}

struct Bulb {
    doc: DocId,
    view: Entity<EditorView>,
    widget: Entity<LightbulbWidget>,
    /// The actions it offers, and where the list opens.
    actions: Vec<CodeAction>,
    offset: usize,
    /// The text it was worked out for.
    version: u64,
}

/// What an invoked request asks for, and what it says when there is nothing.
struct Invoke {
    filter: Filter,
    none: &'static str,
}

impl Workbench {
    pub fn code_action_widget(&self) -> Option<Entity<CodeActionWidget>> {
        self.code_actions.menu.as_ref().map(|m| m.widget.clone())
    }

    pub fn lightbulb_widget(&self) -> Option<Entity<LightbulbWidget>> {
        self.code_actions.bulb.as_ref().map(|b| b.widget.clone())
    }

    /// `editor.action.quickFix`: every action but source actions.
    pub fn quick_fix(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The Source Control input's fixes are git's (`git.inputValidation`), not a server's.
        if self.scm_input_focused(window, cx) {
            self.scm_input_quick_fix(window, cx);
            return;
        }
        let invoke = Invoke {
            filter: Filter::default(),
            none: NO_CODE_ACTIONS,
        };
        self.code_action_invoke(invoke, window, cx);
    }

    /// `editor.action.refactor`.
    pub fn refactor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let invoke = Invoke {
            filter: Filter {
                include: Some(CodeActionKind::REFACTOR.as_str().to_string()),
                ..Default::default()
            },
            none: NO_REFACTORINGS,
        };
        self.code_action_invoke(invoke, window, cx);
    }

    /// `editor.action.sourceAction`.
    pub fn source_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let invoke = Invoke {
            filter: Filter {
                include: Some(CodeActionKind::SOURCE.as_str().to_string()),
                include_source_actions: true,
                ..Default::default()
            },
            none: NO_SOURCE_ACTIONS,
        };
        self.code_action_invoke(invoke, window, cx);
    }

    fn code_action_invoke(&mut self, invoke: Invoke, window: &mut Window, cx: &mut Context<Self>) {
        self.code_action_hide_menu(cx);
        let Some(doc) = self
            .editor_command_target(window, cx)
            .filter(|d| !d.loading)
        else {
            return;
        };
        let (id, view) = (doc.id, doc.cursor_view().clone());
        let (head, version) = {
            let editor = view.read(cx).editor();
            (editor.selections().primary().head, editor.version())
        };
        self.code_actions.epoch += 1;
        self.code_actions.invoke_task = None;
        let epoch = self.code_actions.epoch;
        let Some(request) = self.code_action_request(id, &invoke.filter, true, false, cx) else {
            view.update(cx, |v, cx| v.show_message(invoke.none, head, cx));
            return;
        };
        self.code_actions.invoke_task = Some(cx.spawn_in(window, async move |this, cx| {
            let actions = request.await;
            update_workbench(&this, cx, move |wb, _, cx| {
                let Some(doc) = wb.doc(id) else { return };
                let editor = doc.cursor_view().read(cx).editor();
                if wb.code_actions.epoch != epoch
                    || editor.version() != version
                    || editor.selections().primary().head != head
                    || !doc.cursor_view().read(cx).is_focused()
                {
                    return;
                }
                if actions.is_empty() {
                    let view = doc.cursor_view().clone();
                    view.update(cx, |v, cx| v.show_message(invoke.none, head, cx));
                    return;
                }
                wb.code_action_show_menu(id, actions, head, cx);
            })
            .await;
        }));
    }

    /// `getCodeActions` for the selection of document `id`: the kept actions of its server and
    /// of extensions in order, or `None` when nobody has any of the kinds asked for.
    pub(crate) fn code_action_request(
        &self,
        id: DocId,
        filter: &Filter,
        invoked: bool,
        whole: bool,
        cx: &Context<Self>,
    ) -> Option<BoxFuture<'static, Vec<CodeAction>>> {
        let editor = self.doc(id)?.cursor_view().read(cx).editor();
        let rope = editor.rope().clone();
        let sel = editor.selections().primary();
        // Code actions on save ask about the whole document.
        let range = if whole {
            nv_lsp::to_range(&rope, 0..rope.len_bytes())
        } else {
            nv_lsp::to_range(&rope, sel.start()..sel.end())
        };
        let server = self.code_action_server_request(id, range, filter, invoked);
        let extensions = self.exthost_code_actions(id, &range, filter, invoked, cx);
        if server.is_none() && extensions.is_none() {
            return None;
        }
        let filter = filter.clone();
        // An explicit Refactor... or Source Action... also lists what nobody can offer here,
        // with its reason (`includeDisabledActions`).
        let keep_disabled = invoked && filter.include.is_some();
        Some(Box::pin(async move {
            let of = |r: Option<BoxFuture<'static, Vec<CodeAction>>>| async move {
                match r {
                    Some(r) => r.await,
                    None => Vec::new(),
                }
            };
            let (server, extensions) = futures::join!(of(server), of(extensions));
            let mut actions: Vec<CodeAction> = server
                .into_iter()
                .chain(extensions)
                .filter(|a| filter.allows(a) && (keep_disabled || a.disabled.is_none()))
                .collect();
            sort_actions(&mut actions);
            actions
        }))
    }

    /// The document's server's part of [`code_action_request`](Self::code_action_request).
    fn code_action_server_request(
        &self,
        id: DocId,
        range: lsp::Range,
        filter: &Filter,
        invoked: bool,
    ) -> Option<BoxFuture<'static, Vec<CodeAction>>> {
        let path = self.doc(id)?.path.clone()?;
        let server = self.server_for(id)?;
        match &server.capabilities.code_action_provider {
            None | Some(CodeActionProviderCapability::Simple(false)) => return None,
            Some(CodeActionProviderCapability::Simple(true)) => {}
            Some(CodeActionProviderCapability::Options(o)) => {
                if let Some(kinds) = &o.code_action_kinds
                    && !kinds.iter().any(|k| filter.may_include(k.as_str()))
                {
                    return None;
                }
            }
        }
        // The problems the range touches (`Range.intersectRanges`).
        let diagnostics = self
            .diagnostics()
            .map(|store| {
                store
                    .markers(&path)
                    .into_iter()
                    .filter(|m| m.range.start <= range.end && range.start <= m.range.end)
                    .map(|m| m.diagnostic.clone())
                    .collect()
            })
            .unwrap_or_default();
        let request = server
            .server
            .request::<CodeActionRequest>(CodeActionParams {
                text_document: TextDocumentIdentifier {
                    uri: nv_lsp::path_to_uri(&path),
                },
                range,
                context: CodeActionContext {
                    diagnostics,
                    only: filter
                        .include
                        .clone()
                        .map(|k| vec![CodeActionKind::from(k)]),
                    trigger_kind: Some(if invoked {
                        CodeActionTriggerKind::INVOKED
                    } else {
                        CodeActionTriggerKind::AUTOMATIC
                    }),
                },
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            });
        Some(Box::pin(async move {
            let reply = match request.await {
                Ok(reply) => reply.unwrap_or_default(),
                Err(err) => {
                    if !err.is_cancelled() {
                        tracing::warn!(%err, "code actions failed");
                    }
                    Vec::new()
                }
            };
            reply.into_iter().map(normalize).collect()
        }))
    }

    /// Show `actions` in the list below `offset`, the first action focused.
    fn code_action_show_menu(
        &mut self,
        id: DocId,
        actions: Vec<CodeAction>,
        offset: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.doc(id) else { return };
        let view = doc.cursor_view().clone();
        let headers = {
            let language = view.read(cx).editor().language().id;
            self.settings
                .for_language(language)
                .editor
                .code_action_headers
        };
        // The disabled ones only show when nothing else does.
        let actions = if actions.iter().any(|a| a.disabled.is_none()) {
            actions
                .into_iter()
                .filter(|a| a.disabled.is_none())
                .collect()
        } else {
            actions
        };
        let items = menu_items(&actions, headers);
        let focused = items
            .iter()
            .position(|i| matches!(i, MenuItem::Action { .. }))
            .unwrap_or(0);
        let workbench = cx.entity().downgrade();
        let max_height = view.read(cx).line_box(offset).map_or(10_000.0, |b| {
            (b.editor_height - b.bottom).max(b.top).max(ROW_HEIGHT)
        });
        let widget = cx.new(|_| CodeActionWidget {
            actions,
            items,
            focused,
            scroll: ScrollHandle::new(),
            max_height,
            workbench,
        });
        view.update(cx, |v, cx| {
            // `toCoords` reveals the position first.
            v.update_editor(cx, |e| e.reveal_offset_center_if_outside(offset));
            // `max-width: 80vw`, of the editor here.
            let width = v.line_box(offset).map_or(800.0, |b| b.editor_width * 0.8);
            v.set_content_widget(
                ACTION_WIDGET,
                Some(ContentWidget {
                    view: widget.clone().into(),
                    offset,
                    placement: Placement::Below,
                    width,
                    height: 10_000.0,
                    measure: true,
                }),
                cx,
            )
        });
        self.code_actions.menu = Some(Menu {
            doc: id,
            view,
            widget,
        });
        cx.notify();
    }

    /// Document `id` closed (its editor, and the list and bulb in it, go with it).
    pub(crate) fn code_action_document_closed(&mut self, id: DocId) {
        let state = &mut self.code_actions;
        let mut closed = false;
        if state.menu.as_ref().is_some_and(|m| m.doc == id) {
            state.menu = None;
            closed = true;
        }
        if state.bulb.as_ref().is_some_and(|b| b.doc == id) {
            state.bulb = None;
            closed = true;
        }
        if closed {
            state.epoch += 1;
            state.auto_epoch += 1;
            state.invoke_task = None;
            state.auto_wait_task = None;
            state.auto_task = None;
        }
    }

    /// `hideCodeActionWidget`.
    pub fn code_action_hide_menu(&mut self, cx: &mut Context<Self>) {
        if let Some(m) = self.code_actions.menu.take() {
            m.view
                .update(cx, |v, cx| v.set_content_widget(ACTION_WIDGET, None, cx));
            cx.notify();
        }
    }

    /// `selectNextCodeAction` and `selectPrevCodeAction`.
    pub fn code_action_select(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(m) = &self.code_actions.menu {
            m.widget.update(cx, |w, cx| {
                w.step(delta);
                cx.notify();
            });
        }
    }

    /// `acceptSelectedCodeAction`.
    pub fn code_action_accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = &self.code_actions.menu else {
            return;
        };
        let row = m.widget.read(cx).focused;
        self.code_action_accept_row(row, window, cx);
    }

    /// Apply the action on list row `row` (a click, or Enter on the focused one).
    pub(crate) fn code_action_accept_row(
        &mut self,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(m) = &self.code_actions.menu else {
            return;
        };
        let (id, action) = (m.doc, m.widget.read(cx).action_at(row));
        let Some(action) = action.filter(|a| a.disabled.is_none()) else {
            return;
        };
        self.code_action_hide_menu(cx);
        self.code_action_apply(id, action, window, cx);
    }

    /// `applyCodeAction`: resolve the edit when the server left it out, apply it, then run
    /// the command.
    fn code_action_apply(
        &mut self,
        id: DocId,
        action: CodeAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if is_extensions(&action) {
            return self.code_action_apply_extensions(id, action, window, cx);
        }
        let resolves = self.server_for(id).is_some_and(|s| {
            matches!(
                &s.capabilities.code_action_provider,
                Some(CodeActionProviderCapability::Options(o)) if o.resolve_provider == Some(true)
            )
        });
        if action.edit.is_some() || !resolves || (action.data.is_none() && action.command.is_some())
        {
            self.code_action_finish(id, action, window, cx);
            return;
        }
        let Some(server) = self.server_for(id) else {
            return;
        };
        let request = server
            .server
            .request::<CodeActionResolveRequest>(action.clone());
        cx.spawn_in(window, async move |this, cx| {
            let mut action = action;
            let mut failed = None;
            match request.await {
                Ok(resolved) => action.edit = resolved.edit,
                Err(err) => {
                    tracing::warn!(%err, "code action resolve failed");
                    failed = Some(format!("{}: {err}", action.title));
                }
            }
            update_workbench(&this, cx, move |wb, window, cx| {
                if let Some(message) = failed {
                    wb.show_error(message);
                    cx.notify();
                    return;
                }
                wb.code_action_finish(id, action, window, cx);
            })
            .await;
        })
        .detach();
    }

    /// [`code_action_apply`](Self::code_action_apply) for an action of an extension.
    fn code_action_apply_extensions(
        &mut self,
        id: DocId,
        action: CodeAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(resolve) = self.exthost_resolve(&action, cx) else {
            return self.code_action_finish(id, action, window, cx);
        };
        cx.spawn_in(window, async move |this, cx| {
            let resolved = resolve.await;
            update_workbench(&this, cx, move |wb, window, cx| match resolved {
                Ok(action) => wb.code_action_finish(id, action, window, cx),
                Err(err) => {
                    wb.show_error(format!("{}: {err}", action.title));
                    cx.notify();
                }
            })
            .await;
        })
        .detach();
    }

    fn code_action_finish(
        &mut self,
        id: DocId,
        action: CodeAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A command that fails, or that nobody has, is shown (WB 2458865: `executeCommand`'s
        // error goes to `notificationService.error`).
        let Some(edit) = &action.edit else {
            if let Some(command) = &action.command {
                self.lsp_run_command(id, command, window, cx);
            }
            return;
        };
        // The command runs once the edit is in, and not at all if it fails.
        let title = action.title.clone();
        let command = action.command.clone();
        self.apply_refactoring_edit(
            edit,
            Box::new(move |wb, result, window, cx| match result {
                Err(err) => {
                    tracing::warn!(%err, title, "code action edit failed");
                    wb.show_error(format!("{title}: {err}"));
                    cx.notify();
                }
                Ok(()) => {
                    if let Some(command) = &command {
                        wb.lsp_run_command(id, command, window, cx);
                    }
                }
            }),
            window,
            cx,
        );
    }

    /// The editor of document `id` changed: the list closes, and the light bulb is worked
    /// out again once the cursor rests (`CodeActionOracle._tryAutoTrigger`).
    pub(crate) fn code_action_changed(
        &mut self,
        id: DocId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.code_actions.menu.as_ref().is_some_and(|m| m.doc == id) {
            self.code_action_hide_menu(cx);
        }
        let edited = self
            .code_actions
            .bulb
            .as_ref()
            .is_some_and(|b| b.doc == id && b.view.read(cx).editor().version() != b.version);
        if edited {
            self.code_action_hide_bulb(cx);
        }
        // Only the focused editor has a light bulb: an edit made to another document (a
        // rename, a format) leaves the focused editor's pending trigger alone.
        if self
            .doc(id)
            .is_some_and(|d| d.cursor_view().read(cx).is_focused())
        {
            self.code_action_schedule(id, window, cx);
        }
    }

    /// The problems changed: the focused editor's light bulb is worked out again.
    pub(crate) fn code_action_markers_changed(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focused = self
            .documents
            .iter()
            .find(|d| d.cursor_view().read(cx).is_focused())
            .map(|d| d.id);
        if let Some(id) = focused {
            self.code_action_schedule(id, window, cx);
        }
    }

    /// The editor of document `id` lost focus.
    pub(crate) fn code_action_blurred(&mut self, id: DocId, cx: &mut Context<Self>) {
        if self.code_actions.menu.as_ref().is_some_and(|m| m.doc == id) {
            self.code_action_hide_menu(cx);
        }
        if self.code_actions.bulb.as_ref().is_some_and(|b| b.doc == id) {
            self.code_action_hide_bulb(cx);
        }
        self.code_actions.auto_epoch += 1;
        self.code_actions.auto_wait_task = None;
        self.code_actions.auto_task = None;
    }

    fn code_action_schedule(&mut self, id: DocId, window: &mut Window, cx: &mut Context<Self>) {
        self.code_actions.auto_epoch += 1;
        self.code_actions.auto_task = None;
        let epoch = self.code_actions.auto_epoch;
        self.code_actions.auto_wait_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(AUTO_TRIGGER_DELAY).await;
            update_workbench(&this, cx, move |wb, window, cx| {
                if wb.code_actions.auto_epoch == epoch {
                    wb.code_action_auto(id, epoch, window, cx);
                }
            })
            .await;
        }));
    }

    /// `CodeActionOracle.trigger` with an automatic trigger.
    fn code_action_auto(
        &mut self,
        id: DocId,
        epoch: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.doc(id).filter(|d| !d.loading) else {
            return;
        };
        let view = doc.cursor_view().clone();
        let (lightbulb, head, version, enclosed, read_only) = {
            let v = view.read(cx);
            let editor = v.editor();
            let setting = self
                .settings
                .for_language(editor.language().id)
                .editor
                .lightbulb;
            let sel = editor.selections().primary();
            let rope = editor.rope();
            let line = rope.byte_to_line(sel.head);
            let line_start = rope.line_to_byte(line);
            let text = rope.slice(rope.line_range(line)).to_string();
            let text = text.trim_end_matches(['\n', '\r']);
            let column = rope.slice(line_start..sel.head).chars().count();
            (
                setting,
                sel.head,
                editor.version(),
                sel.is_empty() && whitespace_enclosed(text, column),
                editor.options.read_only,
            )
        };
        if lightbulb == Lightbulb::Off
            || read_only
            || (lightbulb == Lightbulb::OnCode && enclosed)
            || !view.read(cx).is_focused()
        {
            self.code_action_hide_bulb(cx);
            return;
        }
        let Some(request) = self.code_action_request(id, &Filter::default(), false, false, cx)
        else {
            self.code_action_hide_bulb(cx);
            return;
        };
        self.code_actions.auto_task = Some(cx.spawn_in(window, async move |this, cx| {
            let actions = request.await;
            update_workbench(&this, cx, move |wb, _, cx| {
                let Some(doc) = wb.doc(id) else { return };
                let editor = doc.cursor_view().read(cx).editor();
                if wb.code_actions.auto_epoch != epoch
                    || editor.version() != version
                    || editor.selections().primary().head != head
                {
                    return;
                }
                wb.code_action_update_bulb(id, actions, cx);
            })
            .await;
        }));
    }

    /// `LightBulbWidget.update`.
    fn code_action_update_bulb(
        &mut self,
        id: DocId,
        actions: Vec<CodeAction>,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.doc(id) else { return };
        let view = doc.cursor_view().clone();
        if actions.is_empty() || !view.read(cx).is_focused() {
            self.code_action_hide_bulb(cx);
            return;
        }
        let (spot, anchor, version, style) = {
            let v = view.read(cx);
            let editor = v.editor();
            let rope = editor.rope();
            let head = editor.selections().primary().head;
            let line = rope.byte_to_line(head);
            let column = rope.slice(rope.line_to_byte(line)..head).chars().count();
            let style = v.zoomed_style(cx);
            let space_width = {
                let ts = cx.text_system();
                let font_id = ts.resolve_font(&font(style.font_family.clone()));
                ts.advance(font_id, style.font_size, ' ')
                    .map_or(style.font_size.as_f32() * 0.6, |s| s.width.as_f32())
            };
            let line_text = |i: usize| {
                let text = rope.slice(rope.line_range(i)).to_string();
                text.trim_end_matches(['\n', '\r']).to_string()
            };
            let spot = lightbulb_spot(
                rope.len_lines(),
                line_text,
                line,
                column,
                editor.options.tab_size as usize,
                space_width,
            );
            let anchor = match spot {
                LightbulbSpot::Line { line, column } => {
                    let start = rope.line_to_byte(line);
                    let text = line_text(line);
                    let byte = text
                        .char_indices()
                        .nth(column)
                        .map_or(text.len(), |(b, _)| b);
                    start + byte
                }
                LightbulbSpot::Gutter | LightbulbSpot::Hidden => rope.line_to_byte(line),
            };
            (spot, anchor, editor.version(), style)
        };
        let lh = style.line_height.as_f32();
        let (placement, width, height) = match spot {
            LightbulbSpot::Hidden => {
                self.code_action_hide_bulb(cx);
                return;
            }
            LightbulbSpot::Line { .. } => (Placement::Exact { dx: 0.0 }, BULB_SIZE, BULB_SIZE),
            // The glyph margin is a line height wide.
            LightbulbSpot::Gutter => (Placement::Gutter, lh.trunc(), lh),
        };
        let autofix = has_auto_fix(&actions);
        let workbench = cx.entity().downgrade();
        let widget = cx.new(|_| LightbulbWidget {
            autofix,
            width,
            height,
            workbench,
        });
        if let Some(old) = self.code_actions.bulb.take()
            && old.view != view
        {
            old.view
                .update(cx, |v, cx| v.set_content_widget(LIGHTBULB_WIDGET, None, cx));
        }
        view.update(cx, |v, cx| {
            v.set_content_widget(
                LIGHTBULB_WIDGET,
                Some(ContentWidget {
                    view: widget.clone().into(),
                    offset: anchor,
                    placement,
                    width,
                    height,
                    measure: false,
                }),
                cx,
            )
        });
        self.code_actions.bulb = Some(Bulb {
            doc: id,
            view,
            widget,
            actions,
            offset: anchor,
            version,
        });
        cx.notify();
    }

    fn code_action_hide_bulb(&mut self, cx: &mut Context<Self>) {
        if let Some(b) = self.code_actions.bulb.take() {
            b.view
                .update(cx, |v, cx| v.set_content_widget(LIGHTBULB_WIDGET, None, cx));
            cx.notify();
        }
    }

    /// A click on the light bulb opens the list of its actions below it.
    pub(crate) fn code_action_lightbulb_click(&mut self, cx: &mut Context<Self>) {
        let Some(b) = &self.code_actions.bulb else {
            return;
        };
        let (id, actions, offset) = (b.doc, b.actions.clone(), b.offset);
        self.code_action_show_menu(id, actions, offset, cx);
    }

    /// `codeActionMenuVisible`, for `view`: the menu keeps the focus in the editor it opened
    /// from, so the key holds while that editor has the focus.
    pub(crate) fn write_code_action_context(
        &self,
        view: &Entity<EditorView>,
        keys: &mut ContextKeys,
    ) {
        let visible = self
            .code_actions
            .menu
            .as_ref()
            .is_some_and(|m| m.view == *view);
        keys.set_bool("codeActionMenuVisible", visible);
    }
}

pub(crate) fn register_code_action_commands(
    reg: &mut nv_command::Registry<crate::globals::AppHandler>,
) {
    type Run = fn(&mut Workbench, &mut Window, &mut Context<Workbench>);
    let commands: [(&'static str, &'static str, Run); 7] = [
        (
            "editor.action.quickFix",
            "Quick Fix...",
            |wb, window, cx| wb.quick_fix(window, cx),
        ),
        ("editor.action.refactor", "Refactor...", |wb, window, cx| {
            wb.refactor(window, cx)
        }),
        (
            "editor.action.sourceAction",
            "Source Action...",
            |wb, window, cx| wb.source_action(window, cx),
        ),
        (
            "acceptSelectedCodeAction",
            "Accept selected action",
            |wb, window, cx| wb.code_action_accept(window, cx),
        ),
        ("hideCodeActionWidget", "Hide action widget", |wb, _, cx| {
            wb.code_action_hide_menu(cx)
        }),
        ("selectNextCodeAction", "Select next action", |wb, _, cx| {
            wb.code_action_select(1, cx)
        }),
        (
            "selectPrevCodeAction",
            "Select previous action",
            |wb, _, cx| wb.code_action_select(-1, cx),
        ),
    ];
    for (id, title, run) in commands {
        reg.register(
            nv_command::CommandMeta {
                id: nv_command::CommandId(id),
                title,
                category: None,
            },
            std::rc::Rc::new(move |_, _window, cx| Workbench::update_active(cx, run)),
        )
        .expect("unique");
    }
}
