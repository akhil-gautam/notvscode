//! Parameter hints (VS Code `parameterHintsModel.ts` and `parameterHintsWidget.ts`). Typing
//! one of the server's signature help trigger characters asks for signature help once
//! typing pauses for 120ms, as do its retrigger characters, edits and cursor moves while
//! hints show or are asked for; `editor.action.triggerParameterHints` (shift+cmd+space)
//! asks at once. The widget sits above the cursor when it fits: the signature in the
//! editor's font with the active parameter bold in `editorHoverWidget.highlightForeground`,
//! then the parameter's and the signature's documentation. With several signatures, Up
//! and Down (and alt+Up/Down, ctrl+P/N) go through them, wrapping with
//! `editor.parameterHints.cycle`. Escape, the editor losing focus, or an answer with no
//! signatures hides it.
use crate::{
    documents::{DocId, update_workbench},
    globals::ThemeExt,
    markdown_view::{self, MarkdownStyle, Node},
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{
    App, BoxShadow, Context, Entity, FontWeight, Hsla, MouseButton, Render, StyledText, TextRun,
    WeakEntity, Window, div, font, point, prelude::*, px, rgba,
};
use nv_editor_view::{ContentWidget, EditorView, Placement};
use nv_icons::{Icon, icon};
use nv_keymap::ContextKeys;
use nv_lsp::lsp::{
    Documentation, MarkupKind, ParameterLabel, SignatureHelp, SignatureHelpContext,
    SignatureHelpParams, SignatureHelpTriggerKind, SignatureInformation, TextDocumentIdentifier,
    TextDocumentPositionParams, request::SignatureHelpRequest,
};
use std::{ops::Range, time::Duration};

/// The widget's content widget id.
pub(crate) const PARAMETER_HINTS_WIDGET: &str = "editor.widget.parameterHintsWidget";
/// `ParameterHintsModel.DEFAULT_DELAY`.
const DELAY: Duration = Duration::from_millis(120);
/// `.phwrapper{max-width:440px}`, inside a 1px border.
const MAX_WIDTH: f32 = 440.0;
const BORDER: f32 = 1.0;
/// `cornerRadius.large`.
const RADIUS: f32 = 8.0;

/// Why hints are asked for (`SignatureHelpTriggerKind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HintTrigger {
    Invoke,
    Character(char),
    ContentChange,
}

/// Triggers pending together become one (`mergeTriggerContexts`): an invoke wins, a
/// content change keeps what was there, a character replaces it.
fn merge(previous: Option<HintTrigger>, next: HintTrigger) -> HintTrigger {
    match next {
        HintTrigger::ContentChange => previous.unwrap_or(next),
        _ => next,
    }
}

/// Where the parameter `index` is in `sig`'s label, in bytes (`getParameterLabelOffsets`):
/// its offsets (UTF-16), or the first place its name stands alone in the label.
pub fn parameter_range(sig: &SignatureInformation, index: u32) -> Option<Range<usize>> {
    let param = sig.parameters.as_ref()?.get(index as usize)?;
    let label = &sig.label;
    match &param.label {
        ParameterLabel::LabelOffsets([start, end]) => {
            let byte = |units: u32| {
                let mut count = 0u32;
                for (i, c) in label.char_indices() {
                    if count >= units {
                        return Some(i);
                    }
                    count += c.len_utf16() as u32;
                }
                (count >= units).then_some(label.len())
            };
            let (s, e) = (byte(*start)?, byte(*end)?);
            (s <= e).then_some(s..e)
        }
        ParameterLabel::Simple(name) => {
            if name.is_empty() {
                return None;
            }
            // `(\W|^)name(?=\W|$)`, `\W` being anything but `[A-Za-z0-9_]`.
            let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
            label.match_indices(name.as_str()).find_map(|(i, _)| {
                let before = label[..i].chars().next_back();
                let after = label[i + name.len()..].chars().next();
                (before.is_none_or(|c| !word(c)) && after.is_none_or(|c| !word(c)))
                    .then_some(i..i + name.len())
            })
        }
    }
}

/// Documentation as the widget shows it.
#[derive(Clone, Debug)]
pub enum Doc {
    Plain(String),
    Markdown(Vec<Node>),
}

/// The most of a plain text shown (VS Code cuts a completion item's `detail` at this).
pub(crate) const MAX_PLAIN_CHARS: usize = 100_000;

/// `s` cut to [`MAX_PLAIN_CHARS`] characters.
pub(crate) fn capped(s: &str) -> String {
    match s.char_indices().nth(MAX_PLAIN_CHARS) {
        Some((end, _)) => s[..end].to_string(),
        None => s.to_string(),
    }
}

impl Doc {
    pub(crate) fn new(doc: &Documentation, style: &MarkdownStyle, wb: &Workbench) -> Option<Doc> {
        match doc {
            Documentation::String(s) if !s.trim().is_empty() => Some(Doc::Plain(capped(s))),
            Documentation::MarkupContent(m) if !m.value.trim().is_empty() => Some(match m.kind {
                MarkupKind::PlainText => Doc::Plain(capped(&m.value)),
                MarkupKind::Markdown => Doc::Markdown(markdown_view::build(
                    &nv_lsp::markdown::parse(&m.value),
                    style,
                    &wb.languages,
                )),
            }),
            _ => None,
        }
    }

    pub(crate) fn text(&self) -> String {
        match self {
            Doc::Plain(s) => s.clone(),
            Doc::Markdown(nodes) => nodes
                .iter()
                .filter_map(|n| match n {
                    Node::Text { text, .. } | Node::Code { text, .. } => Some(text.to_string()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }
}

pub struct ParameterHintsWidget {
    label: String,
    active: Option<Range<usize>>,
    param_doc: Option<Doc>,
    signature_doc: Option<Doc>,
    /// `activeSignature` and how many there are.
    index: usize,
    count: usize,
    style: MarkdownStyle,
    highlight: Hsla,
    max_height: f32,
    workbench: WeakEntity<Workbench>,
}

impl ParameterHintsWidget {
    /// The signature with the active parameter in brackets, e.g. `f([a: i32], b: i32)`.
    pub fn signature(&self) -> String {
        match &self.active {
            Some(r) => format!(
                "{}[{}]{}",
                &self.label[..r.start],
                &self.label[r.clone()],
                &self.label[r.end..]
            ),
            None => self.label.clone(),
        }
    }

    /// The documentation shown, parameter first.
    pub fn docs(&self) -> Vec<String> {
        [&self.param_doc, &self.signature_doc]
            .into_iter()
            .flatten()
            .map(Doc::text)
            .collect()
    }

    /// `1/2`: the overload counter, padded to the count's width.
    pub fn overloads(&self) -> String {
        let width = self.count.to_string().len();
        format!("{:0width$}/{}", self.index + 1, self.count)
    }

    fn render_doc(&self, doc: &Doc, id: &str) -> gpui::AnyElement {
        match doc {
            Doc::Plain(s) => div().my(px(8.0)).child(s.clone()).into_any_element(),
            Doc::Markdown(nodes) => div()
                .my(px(8.0))
                .child(markdown_view::render(nodes, &self.style, id))
                .into_any_element(),
        }
    }
}

impl Render for ParameterHintsWidget {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let (border, background, foreground) = (
            color(t, "editorHoverWidget.border"),
            color(t, "editorHoverWidget.background"),
            color(t, "editorHoverWidget.foreground"),
        );
        let s = &self.style;
        let code = |len: usize, bold: bool, color: Hsla| {
            let mut f = font(s.code_font.clone());
            if bold {
                f.weight = FontWeight::BOLD;
            }
            TextRun {
                len,
                font: f,
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            }
        };
        let runs = match &self.active {
            Some(r) => [
                code(r.start, false, foreground),
                code(r.len(), true, self.highlight),
                code(self.label.len() - r.end, false, foreground),
            ]
            .into_iter()
            .filter(|r| r.len > 0)
            .collect(),
            None => vec![code(self.label.len(), false, foreground)],
        };
        let has_docs = self.param_doc.is_some() || self.signature_doc.is_some();
        let faded = border.opacity(0.5);
        let signature = div()
            .px(px(5.0))
            .py(px(4.0))
            .when(has_docs, |d| d.border_b_1().border_color(faded))
            .child(StyledText::new(self.label.clone()).with_runs(runs));
        let docs = div()
            .pl(px(5.0))
            .pr(px(10.0))
            .min_w_0()
            .children(
                self.param_doc
                    .as_ref()
                    .map(|d| self.render_doc(d, "hint-param-doc")),
            )
            .children(
                self.signature_doc
                    .as_ref()
                    .map(|d| self.render_doc(d, "hint-doc")),
            );
        let multiple = self.count > 1;
        let body = div()
            .id("parameter-hints-body")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .overflow_y_scroll()
            .when(multiple, |d| d.border_l_1().border_color(faded))
            .child(signature)
            .when(has_docs, |d| d.child(docs));
        let button = |ic: Icon, delta: i32, cx: &mut Context<Self>| {
            div()
                .size(px(16.0))
                .cursor_pointer()
                .child(icon(ic, px(16.0), foreground))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        if let Some(wb) = this.workbench.upgrade() {
                            wb.update(cx, |wb, cx| wb.parameter_hints_step(delta, window, cx));
                        }
                    }),
                )
        };
        let controls = multiple.then(|| {
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_end()
                .min_w(px(22.0))
                .px(px(2.0))
                .child(button(Icon::ChevronUp, -1, cx))
                .child(
                    div()
                        .h(px(12.0))
                        .line_height(px(12.0))
                        .font_family(s.code_font.clone())
                        .child(self.overloads()),
                )
                .child(button(Icon::ChevronDown, 1, cx))
        });
        div()
            .id("parameter-hints")
            .debug_selector(|| "parameter-hints-widget".into())
            .flex()
            .flex_row()
            .max_w(px(MAX_WIDTH + 2.0 * BORDER))
            .max_h(px(self.max_height))
            .when(multiple, |d| d.min_h(px(3.3 * s.font_size)))
            .border_1()
            .border_color(border)
            .rounded(px(RADIUS))
            .overflow_hidden()
            .bg(background)
            .text_color(foreground)
            .shadow(vec![BoxShadow {
                // `--vscode-shadow-lg: 0 0 12px rgba(0, 0, 0, .14)`.
                color: Hsla::from(rgba(0x0000_0024)),
                offset: point(px(0.), px(0.)),
                blur_radius: px(12.),
                spread_radius: px(0.),
                inset: false,
            }])
            .font_family(s.ui_font.clone())
            .text_size(px(s.font_size))
            .line_height(px(s.line_height))
            .children(controls)
            .child(body)
    }
}

/// The hints of one document: asked for, and shown.
#[derive(Default)]
pub(crate) struct ParameterHintsState {
    doc: Option<DocId>,
    pending: Option<HintTrigger>,
    /// Numbers triggers: a timer or reply of an older one does nothing.
    epoch: u64,
    /// A trigger waits for its delay.
    waiting: bool,
    /// A request is out.
    requesting: bool,
    active: Option<SignatureHelp>,
    shown: Option<(Entity<EditorView>, Entity<ParameterHintsWidget>)>,
    /// The request in flight: dropping it cancels the request at the server.
    task: Option<gpui::Task<()>>,
}

impl ParameterHintsState {
    /// `isTriggered`.
    fn triggered(&self) -> bool {
        self.waiting || self.requesting || self.active.is_some()
    }
}

impl Workbench {
    pub fn parameter_hints_widget(&self) -> Option<Entity<ParameterHintsWidget>> {
        self.parameter_hints.shown.as_ref().map(|(_, w)| w.clone())
    }

    /// `editor.action.triggerParameterHints`.
    pub fn trigger_parameter_hints(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.editor_command_target(window, cx) else {
            return;
        };
        let id = doc.id;
        self.parameter_hints_trigger(id, HintTrigger::Invoke, Duration::ZERO, window, cx);
    }

    fn parameter_hints_trigger(
        &mut self,
        id: DocId,
        trigger: HintTrigger,
        delay: Duration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .server_for(id)
            .is_none_or(|s| s.capabilities.signature_help_provider.is_none())
        {
            return;
        }
        if self.parameter_hints.doc != Some(id) {
            self.parameter_hints_cancel(cx);
            self.parameter_hints.doc = Some(id);
        }
        let s = &mut self.parameter_hints;
        s.pending = Some(merge(s.pending, trigger));
        s.epoch += 1;
        s.waiting = true;
        let epoch = s.epoch;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            update_workbench(&this, cx, move |wb, window, cx| {
                if wb.parameter_hints.epoch == epoch {
                    wb.parameter_hints_request(id, epoch, window, cx);
                }
            })
            .await;
        })
        .detach();
    }

    fn parameter_hints_request(
        &mut self,
        id: DocId,
        epoch: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.parameter_hints.waiting = false;
        let Some(trigger) = self.parameter_hints.pending.take() else {
            return;
        };
        // The server must have the text typed so far.
        self.lsp_changed(id, cx);
        let Some(doc) = self.doc(id).filter(|d| !d.loading) else {
            return;
        };
        let Some(path) = doc.path.clone() else { return };
        let (rope, head) = {
            let editor = doc.cursor_view().read(cx).editor();
            (editor.rope().clone(), editor.selections().primary().head)
        };
        let s = &self.parameter_hints;
        let (trigger_kind, trigger_character) = match trigger {
            HintTrigger::Invoke => (SignatureHelpTriggerKind::INVOKED, None),
            HintTrigger::Character(c) => (
                SignatureHelpTriggerKind::TRIGGER_CHARACTER,
                Some(c.to_string()),
            ),
            HintTrigger::ContentChange => (SignatureHelpTriggerKind::CONTENT_CHANGE, None),
        };
        let context = SignatureHelpContext {
            trigger_kind,
            trigger_character,
            is_retrigger: s.active.is_some() || s.requesting,
            active_signature_help: s.active.clone(),
        };
        let Some(server) = self.server_for(id) else {
            return;
        };
        let request = server
            .server
            .request::<SignatureHelpRequest>(SignatureHelpParams {
                context: Some(context),
                text_document_position_params: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier {
                        uri: nv_lsp::path_to_uri(&path),
                    },
                    position: nv_lsp::to_position(&rope, head),
                },
                work_done_progress_params: Default::default(),
            });
        self.parameter_hints.requesting = true;
        self.parameter_hints.task = Some(cx.spawn_in(window, async move |this, cx| {
            let reply = request.await;
            update_workbench(&this, cx, move |wb, _, cx| {
                if wb.parameter_hints.epoch != epoch {
                    return;
                }
                wb.parameter_hints.requesting = false;
                let help = match reply {
                    Ok(h) => h,
                    Err(err) => {
                        if !err.is_cancelled() {
                            tracing::warn!(%err, "signature help failed");
                        }
                        None
                    }
                };
                match help.filter(|h| !h.signatures.is_empty()) {
                    Some(mut help) => {
                        let last = help.signatures.len() as u32 - 1;
                        help.active_signature = Some(help.active_signature.unwrap_or(0).min(last));
                        wb.parameter_hints.active = Some(help);
                        wb.parameter_hints_show(cx);
                    }
                    None => wb.parameter_hints_cancel(cx),
                }
            })
            .await;
        }));
    }

    /// Show the active hints at the cursor.
    fn parameter_hints_show(&mut self, cx: &mut Context<Self>) {
        let (Some(id), Some(help)) = (
            self.parameter_hints.doc,
            self.parameter_hints.active.clone(),
        ) else {
            return;
        };
        let Some(doc) = self.doc(id) else { return };
        let view = doc.cursor_view().clone();
        let (head, editor_style) = {
            let v = view.read(cx);
            (v.editor().selections().primary().head, v.zoomed_style(cx))
        };
        let index = help.active_signature.unwrap_or(0) as usize;
        let Some(sig) = help.signatures.get(index) else {
            return;
        };
        let t = cx.theme();
        let style = MarkdownStyle {
            ui_font: ".SystemUIFont".into(),
            code_font: editor_style.font_family.clone(),
            font_size: editor_style.font_size.as_f32(),
            line_height: editor_style.line_height.as_f32(),
            foreground: color(t, "editorHoverWidget.foreground"),
            link: color(t, "textLink.foreground"),
            code_background: color(t, "textCodeBlock.background"),
            tokens: editor_style.tokens.clone(),
        };
        let highlight = color(t, "editorHoverWidget.highlightForeground");
        // The signature's own active parameter, else the help's (`activeParameter ?? 0`).
        let param = sig.active_parameter.or(help.active_parameter).unwrap_or(0);
        let param_doc = sig
            .parameters
            .as_ref()
            .and_then(|p| p.get(param as usize))
            .and_then(|p| p.documentation.as_ref())
            .and_then(|d| Doc::new(d, &style, self));
        let signature_doc = sig
            .documentation
            .as_ref()
            .and_then(|d| Doc::new(d, &style, self));
        let max_height = view
            .read(cx)
            .last_bounds()
            .map_or(250.0, |b| (b.size.height.as_f32() / 4.0).max(250.0));
        let workbench = cx.entity().downgrade();
        let widget = cx.new(|_| ParameterHintsWidget {
            label: sig.label.clone(),
            active: parameter_range(sig, param),
            param_doc,
            signature_doc,
            index,
            count: help.signatures.len(),
            style,
            highlight,
            max_height,
            workbench,
        });
        if let Some((old, _)) = self.parameter_hints.shown.take()
            && old != view
        {
            old.update(cx, |v, cx| {
                v.set_content_widget(PARAMETER_HINTS_WIDGET, None, cx)
            });
        }
        view.update(cx, |v, cx| {
            v.set_content_widget(
                PARAMETER_HINTS_WIDGET,
                Some(ContentWidget {
                    view: widget.clone().into(),
                    offset: head,
                    placement: Placement::Above,
                    width: MAX_WIDTH + 2.0 * BORDER,
                    height: max_height,
                    measure: true,
                }),
                cx,
            )
        });
        self.parameter_hints.shown = Some((view, widget));
        cx.notify();
    }

    /// `closeParameterHints`, and every other way the hints end.
    pub fn parameter_hints_cancel(&mut self, cx: &mut Context<Self>) {
        let s = &mut self.parameter_hints;
        s.epoch += 1;
        s.task = None;
        s.pending = None;
        s.waiting = false;
        s.requesting = false;
        s.active = None;
        s.doc = None;
        if let Some((view, _)) = s.shown.take() {
            view.update(cx, |v, cx| {
                v.set_content_widget(PARAMETER_HINTS_WIDGET, None, cx)
            });
            cx.notify();
        }
    }

    /// Document `id` closed (its editor, and the hints in it, go with it).
    pub(crate) fn parameter_hints_document_closed(&mut self, id: DocId) {
        let s = &mut self.parameter_hints;
        if s.doc == Some(id) {
            s.epoch += 1;
            s.task = None;
            s.pending = None;
            s.waiting = false;
            s.requesting = false;
            s.active = None;
            s.doc = None;
            s.shown = None;
        }
    }

    /// `showNextParameterHint` (1) and `showPrevParameterHint` (-1).
    pub fn parameter_hints_step(&mut self, delta: i32, _: &mut Window, cx: &mut Context<Self>) {
        let Some(help) = &mut self.parameter_hints.active else {
            return;
        };
        let count = help.signatures.len() as i64;
        let at = help.active_signature.unwrap_or(0) as i64;
        let doc = self.parameter_hints.doc;
        let cycle = doc
            .and_then(|id| self.doc(id))
            .map(|d| {
                self.settings
                    .for_language(d.cursor_view().read(cx).editor().language().id)
                    .editor
                    .parameter_hints
                    .cycle
            })
            .unwrap_or(true);
        let Some(help) = &mut self.parameter_hints.active else {
            return;
        };
        let next = at + delta as i64;
        let wraps = next < 0 || next >= count;
        if (count < 2 || wraps) && !cycle {
            self.parameter_hints_cancel(cx);
            return;
        }
        help.active_signature = Some(next.rem_euclid(count) as u32);
        self.parameter_hints_show(cx);
    }

    /// Text was typed in document `id` (`onDidType`).
    pub(crate) fn parameter_hints_typed(
        &mut self,
        id: DocId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.doc(id) else { return };
        let (c, language) = {
            let editor = doc.cursor_view().read(cx).editor();
            let head = editor.selections().primary().head;
            let rope = editor.rope();
            let line_start = rope.line_to_byte(rope.byte_to_line(head));
            (
                rope.slice(line_start..head).chars().next_back(),
                editor.language().id,
            )
        };
        let Some(c) = c else { return };
        if !self
            .settings
            .for_language(language)
            .editor
            .parameter_hints
            .enabled
        {
            return;
        }
        let Some(provider) = self
            .server_for(id)
            .and_then(|s| s.capabilities.signature_help_provider.clone())
        else {
            return;
        };
        let has = |chars: &Option<Vec<String>>| chars.iter().flatten().any(|s| s.starts_with(c));
        let triggered = self.parameter_hints.doc == Some(id) && self.parameter_hints.triggered();
        let retrigger = has(&provider.trigger_characters) || has(&provider.retrigger_characters);
        if has(&provider.trigger_characters) || (triggered && retrigger) {
            self.parameter_hints_trigger(id, HintTrigger::Character(c), DELAY, window, cx);
        }
    }

    /// Document `id`'s text or cursor changed: ask again while hints are up, and keep the
    /// widget at the cursor.
    pub(crate) fn parameter_hints_changed(
        &mut self,
        id: DocId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.parameter_hints.doc != Some(id) || !self.parameter_hints.triggered() {
            return;
        }
        if let Some((view, _)) = &self.parameter_hints.shown {
            view.update(cx, |v, cx| {
                let head = v.editor().selections().primary().head;
                if let Some(mut w) = v.content_widget(PARAMETER_HINTS_WIDGET).cloned()
                    && w.offset != head
                {
                    w.offset = head;
                    v.set_content_widget(PARAMETER_HINTS_WIDGET, Some(w), cx);
                }
            });
        }
        self.parameter_hints_trigger(id, HintTrigger::ContentChange, DELAY, window, cx);
    }

    /// `parameterHintsVisible` and `parameterHintsMultipleSignatures`, for `view` (VS Code:
    /// `this.keyVisible=aJ.Visible.bindTo(i)`, the editor's scoped context).
    pub(crate) fn write_parameter_hints_context(
        &self,
        view: &Entity<EditorView>,
        keys: &mut ContextKeys,
    ) {
        let s = &self.parameter_hints;
        let visible = s.shown.as_ref().is_some_and(|(v, _)| v == view);
        let multiple = s.active.as_ref().is_some_and(|h| h.signatures.len() > 1);
        keys.set_bool("parameterHintsVisible", visible);
        keys.set_bool("parameterHintsMultipleSignatures", visible && multiple);
    }
}

pub(crate) fn register_parameter_hints_commands(
    reg: &mut nv_command::Registry<crate::globals::AppHandler>,
) {
    type Run = fn(&mut Workbench, &mut Window, &mut Context<Workbench>);
    let commands: [(&'static str, &'static str, Run); 4] = [
        (
            "editor.action.triggerParameterHints",
            "Trigger Parameter Hints",
            |wb, window, cx| wb.trigger_parameter_hints(window, cx),
        ),
        (
            "closeParameterHints",
            "Close Parameter Hints",
            |wb, _, cx| wb.parameter_hints_cancel(cx),
        ),
        (
            "showNextParameterHint",
            "Show Next Parameter Hint",
            |wb, window, cx| wb.parameter_hints_step(1, window, cx),
        ),
        (
            "showPrevParameterHint",
            "Show Previous Parameter Hint",
            |wb, window, cx| wb.parameter_hints_step(-1, window, cx),
        ),
    ];
    for (id, title, run) in commands {
        reg.register(
            nv_command::CommandMeta {
                id: nv_command::CommandId(id),
                title,
                category: None,
            },
            std::rc::Rc::new(move |_, _window, cx: &mut App| Workbench::update_active(cx, run)),
        )
        .expect("unique");
    }
}
