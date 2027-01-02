//! The hover (VS Code `ContentHoverController` with `MarkerHoverParticipant` and
//! `MarkdownHoverParticipant`). Resting the pointer on text for `editor.hover.delay` shows
//! the problems there and the document's server's `textDocument/hover`, problems first,
//! above the line when it fits (`editor.hover.above`). It stays while the pointer is in its
//! range, or over it (`editor.hover.sticky`), and goes `editor.hover.hidingDelay` after the
//! pointer leaves both. A key, an edit, a cursor move or the editor losing focus hides it
//! at once. `editor.action.showHover` (cmd+k cmd+i) shows it at the cursor without the
//! delay.
use crate::{
    definition::word_at,
    documents::{DocId, update_workbench},
    globals::ThemeExt,
    markdown_view::{self, LinkTrust, MarkdownStyle, Node},
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{
    BoxShadow, Context, Entity, Hsla, Render, ScrollHandle, StyledText, TextRun, WeakEntity,
    Window, div, font, point, prelude::*, px, rgba,
};
use nv_editor_view::{ContentWidget, EditorView, Placement};
use nv_lsp::lsp::{
    Hover, HoverContents, HoverParams, MarkupContent, MarkupKind, TextDocumentIdentifier,
    TextDocumentPositionParams, request::HoverRequest,
};
use std::{ops::Range, time::Duration};

/// One row of a text hover: its text, whether it is markdown, and what its `command:` links
/// may run.
pub(crate) struct HoverRow {
    pub(crate) text: String,
    pub(crate) markdown: bool,
    pub(crate) trust: markdown_view::LinkTrust,
}

/// The hover's content widget id.
pub(crate) const HOVER_WIDGET: &str = "editor.contrib.resizableContentHoverWidget";
/// `cornerRadius.large`.
const RADIUS: f32 = 8.0;
/// `.markdown-hover>.hover-contents` `max-width`, and its `padding: 4px 8px`.
const MARKDOWN_MAX_WIDTH: f32 = 500.0;
const PADDING_X: f32 = 8.0;
const PADDING_Y: f32 = 4.0;

/// One row of the hover.
#[derive(Clone, Debug)]
pub enum HoverPart {
    /// A problem: its message, `source(code)`, and its related information.
    Marker {
        message: String,
        details: Option<String>,
        related: Vec<(String, String)>,
    },
    Markdown(Vec<Node>),
}

pub struct HoverWidget {
    parts: Vec<HoverPart>,
    style: MarkdownStyle,
    max_width: f32,
    max_height: f32,
    scroll: ScrollHandle,
    workbench: WeakEntity<Workbench>,
}

impl HoverWidget {
    pub fn parts(&self) -> &[HoverPart] {
        &self.parts
    }

    /// Every link of the markdown rows with its row's trust (for tests).
    pub fn links(&self) -> Vec<(String, markdown_view::LinkTrust)> {
        self.parts
            .iter()
            .flat_map(|p| match p {
                HoverPart::Markdown(nodes) => markdown_view::links(nodes),
                HoverPart::Marker { .. } => Vec::new(),
            })
            .collect()
    }

    /// The text of every row, a line each (for tests).
    pub fn text(&self) -> Vec<String> {
        fn nodes_text(nodes: &[Node], out: &mut Vec<String>) {
            for n in nodes {
                match n {
                    Node::Text { text, .. } | Node::Code { text, .. } => out.push(text.to_string()),
                    Node::List { items, .. } => items.iter().for_each(|i| nodes_text(i, out)),
                    Node::Quote(inner) => nodes_text(inner, out),
                    Node::Rule => out.push("---".into()),
                }
            }
        }
        let mut out = Vec::new();
        for p in &self.parts {
            match p {
                HoverPart::Marker {
                    message, details, ..
                } => out.push(match details {
                    Some(d) => format!("{message} {d}"),
                    None => message.clone(),
                }),
                HoverPart::Markdown(nodes) => nodes_text(nodes, &mut out),
            }
        }
        out
    }

    fn render_marker(
        &self,
        message: &str,
        details: Option<&str>,
        related: &[(String, String)],
    ) -> gpui::AnyElement {
        let s = &self.style;
        let run = |len: usize, color: Hsla| TextRun {
            len,
            font: font(s.code_font.clone()),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        // `opacity: 0.6; padding-left: 6px` after the message: a space and a faded run.
        let mut text = message.to_string();
        let mut runs = vec![run(message.len(), s.foreground)];
        if let Some(d) = details {
            text.push(' ');
            text.push_str(d);
            runs.push(run(1 + d.len(), s.foreground.opacity(0.6)));
        }
        let mut row = div()
            .flex()
            .flex_col()
            .px(px(PADDING_X))
            .py(px(PADDING_Y))
            .font_family(s.code_font.clone())
            .child(StyledText::new(text).with_runs(runs));
        for (location, message) in related {
            let text = format!("{location}{message}");
            let runs = vec![
                run(location.len(), s.link),
                run(message.len(), s.foreground),
            ];
            row = row.child(
                div()
                    .mt(px(8.0))
                    .child(StyledText::new(text).with_runs(runs)),
            );
        }
        row.into_any_element()
    }
}

impl Render for HoverWidget {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let (border, background, foreground, shadow) = (
            color(t, "editorHoverWidget.border"),
            color(t, "editorHoverWidget.background"),
            color(t, "editorHoverWidget.foreground"),
            // `--vscode-shadow-lg: 0 0 12px rgba(0, 0, 0, .14)`.
            Hsla::from(rgba(0x0000_0024)),
        );
        let s = &self.style;
        let rows: Vec<_> = self
            .parts
            .iter()
            .enumerate()
            .map(|(ix, part)| match part {
                HoverPart::Marker {
                    message,
                    details,
                    related,
                } => self.render_marker(message, details.as_deref(), related),
                HoverPart::Markdown(nodes) => div()
                    .max_w(px(MARKDOWN_MAX_WIDTH + 2.0 * PADDING_X))
                    .px(px(PADDING_X))
                    .py(px(PADDING_Y))
                    .child(markdown_view::render(nodes, s, &format!("hover-link-{ix}")))
                    .into_any_element(),
            })
            .collect();
        div()
            .id("hover")
            .debug_selector(|| "hover-widget".into())
            .flex()
            .flex_col()
            .max_w(px(self.max_width))
            .max_h(px(self.max_height))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .border_1()
            .border_color(border)
            .rounded(px(RADIUS))
            .bg(background)
            .text_color(foreground)
            .shadow(vec![BoxShadow {
                color: shadow,
                offset: point(px(0.), px(0.)),
                blur_radius: px(12.),
                spread_radius: px(0.),
                inset: false,
            }])
            .font_family(s.ui_font.clone())
            .text_size(px(s.font_size))
            .line_height(px(s.line_height))
            .on_hover(cx.listener(|this, over: &bool, window, cx| {
                let over = *over;
                if let Some(wb) = this.workbench.upgrade() {
                    wb.update(cx, |wb, cx| wb.hover_widget_hovered(over, window, cx));
                }
            }))
            .children(rows)
    }
}

/// The hover shown, or being worked out.
#[derive(Default)]
pub(crate) struct HoverState {
    shown: Option<Shown>,
    /// Numbers computations: a timer or reply of an older one does nothing.
    epoch: u64,
    /// The document, view and word the pending computation is for.
    pending: Option<(DocId, gpui::EntityId, Range<usize>)>,
    /// Numbers scheduled hides: moving back cancels one.
    hide_epoch: u64,
    /// The pointer is over the hover.
    over: bool,
    /// The request in flight: dropping it cancels the request at the server.
    task: Option<gpui::Task<()>>,
}

struct Shown {
    doc: DocId,
    view: Entity<EditorView>,
    /// What it is about: the server's range, else the word, else the offset.
    range: Range<usize>,
    widget: Entity<HoverWidget>,
}

impl HoverState {
    /// The document closed: drop its hover and pending work and cancel its task.
    pub(crate) fn document_closed(&mut self, doc: DocId) {
        let shown_here = self.shown.as_ref().is_some_and(|s| s.doc == doc);
        let pending_here = self.pending.as_ref().is_some_and(|p| p.0 == doc);
        if shown_here || pending_here {
            self.shown = None;
            self.pending = None;
            self.task = None;
            self.epoch += 1;
            self.over = false;
        }
    }

    /// One of the document's views was pruned: drop a hover held on that view.
    pub(crate) fn view_pruned(&mut self, view: gpui::EntityId) {
        let shown_here = self
            .shown
            .as_ref()
            .is_some_and(|s| s.view.entity_id() == view);
        let pending_here = self.pending.as_ref().is_some_and(|p| p.1 == view);
        if shown_here || pending_here {
            self.shown = None;
            self.pending = None;
            self.task = None;
            self.epoch += 1;
            self.over = false;
        }
    }
}

impl Workbench {
    pub fn hover_widget(&self) -> Option<Entity<HoverWidget>> {
        self.hover.shown.as_ref().map(|s| s.widget.clone())
    }

    /// The view the hover is on, if any. For tests.
    #[doc(hidden)]
    pub fn hovered_view_for_test(&self) -> Option<gpui::EntityId> {
        self.hover.shown.as_ref().map(|s| s.view.entity_id())
    }

    /// The pointer rests over `offset` of document `id` (`None`: it left the text).
    pub(crate) fn hover_mouse(
        &mut self,
        id: DocId,
        from: gpui::EntityId,
        offset: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.doc(id) else { return };
        // The view the pointer is over, which the active group need not show.
        let view = doc.view_by_id(from).unwrap_or(doc.cursor_view()).clone();
        let language = view.read(cx).editor().language().id;
        let settings = self.settings.for_language(language).editor.hover.clone();
        let Some(offset) = offset else {
            self.hover.pending = None;
            self.hover.epoch += 1;
            self.hover.task = None;
            self.hover_schedule_hide(window, cx);
            return;
        };
        if !settings.enabled {
            return;
        }
        if let Some(s) = &self.hover.shown {
            if s.doc == id && s.view == view && (s.range.contains(&offset) || s.range.end == offset)
            {
                self.hover.hide_epoch += 1;
                self.hover.pending = None;
                return;
            }
            self.hover_schedule_hide(window, cx);
        }
        let word = word_at(view.read(cx).editor(), offset).unwrap_or(offset..offset);
        if self.hover.pending.as_ref() == Some(&(id, view.entity_id(), word.clone())) {
            return;
        }
        self.hover.pending = Some((id, view.entity_id(), word));
        self.hover.epoch += 1;
        let epoch = self.hover.epoch;
        let delay = Duration::from_millis(settings.delay);
        let view_id = view.entity_id();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            update_workbench(&this, cx, move |wb, window, cx| {
                if wb.hover.epoch == epoch {
                    wb.hover.pending = None;
                    if let Some(view) = wb.doc(id).and_then(|d| d.view_by_id(view_id)).cloned() {
                        wb.hover_compute(id, view, offset, window, cx);
                    }
                }
            })
            .await;
        })
        .detach();
    }

    /// `editor.action.showHover`: at the cursor, now.
    pub fn show_hover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The Source Control input's own hover: its problem at the caret.
        if self.scm_input_focused(window, cx) {
            self.scm_input_show_hover(cx);
            return;
        }
        let Some(doc) = self.editor_command_target(window, cx) else {
            return;
        };
        let id = doc.id;
        let view = doc.cursor_view().clone();
        let head = view.read(cx).editor().selections().primary().head;
        self.hover_hide(cx);
        self.hover_compute(id, view, head, window, cx);
    }

    /// Ask for what to show at `offset` and show it when the answer comes.
    fn hover_compute(
        &mut self,
        id: DocId,
        view: Entity<EditorView>,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hover.epoch += 1;
        self.hover.task = None;
        let epoch = self.hover.epoch;
        let Some(doc) = self.doc(id).filter(|d| !d.loading) else {
            return;
        };
        let path = doc.path.clone();
        let (rope, version) = {
            let editor = view.read(cx).editor();
            (editor.rope().clone(), editor.version())
        };
        let position = nv_lsp::to_position(&rope, offset);
        // The decoration of a document link says how to follow it.
        let link = self.document_link_hover_text(id, offset, cx);
        let markers = self.hover_markers(path.as_deref(), position);
        let request = match (&path, self.server_for(id)) {
            (Some(path), Some(server)) if server.capabilities.hover_provider.is_some() => {
                Some(server.server.request::<HoverRequest>(HoverParams {
                    text_document_position_params: TextDocumentPositionParams {
                        text_document: TextDocumentIdentifier {
                            uri: nv_lsp::path_to_uri(path),
                        },
                        position,
                    },
                    work_done_progress_params: Default::default(),
                }))
            }
            _ => None,
        };
        let extensions = self.exthost_hovers(id, position, cx);
        let view_id = view.entity_id();
        self.hover.task = Some(cx.spawn_in(window, async move |this, cx| {
            let extensions = futures::future::OptionFuture::from(extensions);
            let server = futures::future::OptionFuture::from(request);
            let (server, extensions) = futures::future::join(server, extensions).await;
            let reply: Option<Hover> = match server {
                Some(r) => match r {
                    Ok(h) => h,
                    Err(err) => {
                        if !err.is_cancelled() {
                            tracing::warn!(%err, "hover failed");
                        }
                        None
                    }
                },
                None => None,
            };
            let mut replies: Vec<_> = extensions.unwrap_or_default();
            replies.splice(0..0, reply.map(|h| (h, LinkTrust::None)));
            update_workbench(&this, cx, move |wb, _, cx| {
                let Some(view) = wb.doc(id).and_then(|d| d.view_by_id(view_id)).cloned() else {
                    return;
                };
                if wb.hover.epoch != epoch || view.read(cx).editor().version() != version {
                    return;
                }
                wb.hover_show(id, view, offset, markers, link, replies, cx);
            })
            .await;
        }));
    }

    /// `MarkerHoverParticipant`: the problems of `path` whose range holds `position`, as
    /// hover rows.
    pub(crate) fn hover_markers(
        &self,
        path: Option<&std::path::Path>,
        position: nv_lsp::lsp::Position,
    ) -> Vec<HoverPart> {
        match (path, self.diagnostics()) {
            (Some(path), Some(store)) => store
                .markers(path)
                .into_iter()
                .filter(|m| m.range.start <= position && position <= m.range.end)
                .map(|m| HoverPart::Marker {
                    message: m.message.clone(),
                    details: match (&m.source, &m.code) {
                        (Some(s), Some(c)) => Some(format!("{s}({c})")),
                        (Some(s), None) => Some(s.clone()),
                        (None, Some(c)) => Some(format!("({c})")),
                        (None, None) => None,
                    },
                    related: m
                        .related
                        .iter()
                        .map(|r| {
                            let name = r
                                .path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            (
                                format!(
                                    "{name}({}, {}): ",
                                    r.range.start.line + 1,
                                    r.range.start.character + 1
                                ),
                                r.message.clone(),
                            )
                        })
                        .collect(),
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// A new wait for a hover to show: the number it is known by (any earlier wait, and a
    /// reply in flight, is forgotten).
    pub(crate) fn hover_new_wait(&mut self) -> u64 {
        self.hover.pending = None;
        self.hover.epoch += 1;
        self.hover.task = None;
        self.hover.epoch
    }

    /// Whether wait `epoch` is still the latest.
    pub(crate) fn hover_wait_is_current(&self, epoch: u64) -> bool {
        self.hover.epoch == epoch
    }

    /// Show text rows (markdown or plain text) at `offset`, after `markers` (the problems
    /// there): an inlay hint's tooltips, the git blame. Each row carries its own trust: its
    /// `command:` links work as `MarkdownString.isTrusted` says.
    pub(crate) fn hover_show_text(
        &mut self,
        id: DocId,
        view: Entity<EditorView>,
        offset: usize,
        markers: Vec<HoverPart>,
        rows: Vec<HoverRow>,
        cx: &mut Context<Self>,
    ) {
        let editor_style = view.read(cx).zoomed_style(cx);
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
        let mut parts = markers;
        for row in rows {
            let content = HoverContents::Markup(MarkupContent {
                kind: if row.markdown {
                    MarkupKind::Markdown
                } else {
                    MarkupKind::PlainText
                },
                value: row.text,
            });
            for blocks in nv_lsp::markdown::hover_contents(&content) {
                parts.push(HoverPart::Markdown(markdown_view::build_trusted(
                    &blocks,
                    &style,
                    &self.languages,
                    row.trust.clone(),
                )));
            }
        }
        if parts.is_empty() {
            return;
        }
        self.hover_show(id, view, offset, parts, None, Vec::new(), cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn hover_show(
        &mut self,
        id: DocId,
        view: Entity<EditorView>,
        offset: usize,
        markers: Vec<HoverPart>,
        link: Option<(String, Range<usize>)>,
        replies: Vec<(Hover, LinkTrust)>,
        cx: &mut Context<Self>,
    ) {
        let (rope, word, language, editor_style) = {
            let v = view.read(cx);
            let editor = v.editor();
            (
                editor.rope().clone(),
                word_at(editor, offset),
                editor.language().id,
                v.zoomed_style(cx),
            )
        };
        let settings = self.settings.for_language(language).editor.hover.clone();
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
        let mut parts = markers;
        let mut range = None;
        if let Some((text, link_range)) = link {
            let content = HoverContents::Markup(MarkupContent {
                kind: MarkupKind::PlainText,
                value: text,
            });
            for blocks in nv_lsp::markdown::hover_contents(&content) {
                parts.push(HoverPart::Markdown(markdown_view::build(
                    &blocks,
                    &style,
                    &self.languages,
                )));
            }
            range = Some(link_range);
        }
        let first = replies.iter().find_map(|(h, _)| h.range);
        range = first.map(|r| nv_lsp::to_byte_range(&rope, &r)).or(range);
        for (hover, trust) in replies {
            for blocks in nv_lsp::markdown::hover_contents(&hover.contents) {
                let text =
                    markdown_view::build_trusted(&blocks, &style, &self.languages, trust.clone());
                parts.push(HoverPart::Markdown(text));
            }
        }
        if parts.is_empty() {
            self.hover_hide(cx);
            return;
        }
        let range = range
            .filter(|r| r.start <= r.end && r.end <= rope.len_bytes())
            .or(word)
            .unwrap_or(offset..offset);
        let Some(line) = view.read(cx).line_box(range.start) else {
            return;
        };
        // `_updateMaxDimensions`.
        let max_height = (line.editor_height / 4.0).max(250.0);
        let max_width = (line.editor_width * 0.66).max(750.0);
        let workbench = cx.entity().downgrade();
        let widget = cx.new(|_| HoverWidget {
            parts,
            style,
            max_width,
            max_height,
            scroll: ScrollHandle::new(),
            workbench,
        });
        if let Some(old) = self.hover.shown.take()
            && old.view != view
        {
            old.view
                .update(cx, |v, cx| v.set_content_widget(HOVER_WIDGET, None, cx));
        }
        view.update(cx, |v, cx| {
            v.set_content_widget(
                HOVER_WIDGET,
                Some(ContentWidget {
                    view: widget.clone().into(),
                    offset: range.start,
                    placement: if settings.above {
                        Placement::Above
                    } else {
                        Placement::Below
                    },
                    width: max_width,
                    height: max_height,
                    measure: true,
                }),
                cx,
            )
        });
        self.hover.hide_epoch += 1;
        self.hover.over = false;
        self.hover.shown = Some(Shown {
            doc: id,
            view,
            range,
            widget,
        });
        cx.notify();
    }

    /// The pointer went onto the hover or off it.
    pub(crate) fn hover_widget_hovered(
        &mut self,
        over: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hover.over = over;
        if over {
            self.hover.hide_epoch += 1;
        } else {
            self.hover_schedule_hide(window, cx);
        }
    }

    /// Hide after `editor.hover.hidingDelay` unless the pointer comes back first; at once
    /// without `editor.hover.sticky`.
    fn hover_schedule_hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &self.hover.shown else { return };
        let language = s.view.read(cx).editor().language().id;
        let settings = self.settings.for_language(language).editor.hover.clone();
        if !settings.sticky {
            self.hover_hide(cx);
            return;
        }
        self.hover.hide_epoch += 1;
        let hide_epoch = self.hover.hide_epoch;
        let delay = Duration::from_millis(settings.hiding_delay);
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            update_workbench(&this, cx, move |wb, _, cx| {
                // A computation for where the pointer went goes on.
                if wb.hover.hide_epoch == hide_epoch && !wb.hover.over {
                    wb.hover_remove(cx);
                }
            })
            .await;
        })
        .detach();
    }

    /// Hide the hover and drop any computation.
    pub fn hover_hide(&mut self, cx: &mut Context<Self>) {
        self.hover.epoch += 1;
        self.hover.task = None;
        self.hover.pending = None;
        self.hover_remove(cx);
    }

    fn hover_remove(&mut self, cx: &mut Context<Self>) {
        self.hover.over = false;
        if let Some(s) = self.hover.shown.take() {
            s.view
                .update(cx, |v, cx| v.set_content_widget(HOVER_WIDGET, None, cx));
            cx.notify();
        }
    }
}

pub(crate) fn register_hover_commands(reg: &mut nv_command::Registry<crate::globals::AppHandler>) {
    reg.register(
        nv_command::CommandMeta {
            id: nv_command::CommandId("editor.action.showHover"),
            title: "Show or Focus Hover",
            category: None,
        },
        std::rc::Rc::new(|_, _window, cx| {
            Workbench::update_active(cx, |wb, window, cx| wb.show_hover(window, cx))
        }),
    )
    .expect("unique");
}
