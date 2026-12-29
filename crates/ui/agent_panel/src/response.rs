//! A response as VS Code's chat list draws it: the agent's markdown, and between the text its
//! thinking and tool calls gathered into collapsible "Working" sections (the thinking content
//! part): a chevron and the section's title, then one row per step, with a tool's terminal
//! output or text in a code block under it.
use crate::{
    codicon,
    markdown::{LinkHandler, Markdown},
    metrics as m,
    panel::AgentPanel,
};
use gpui::{
    AnyElement, App, Context, ElementId, FontWeight, IntoElement, ParentElement, SharedString,
    Styled, Window, div, prelude::*, px,
};
use nv_acp::schema::v1::TerminalId;
use nv_chat::{
    markdown::{self, Block},
    transcript::{self, Response, ResponseBlock, Step, Working},
};
use nv_threads::{ToolCall, ToolContent, ToolStatus};
use std::rc::Rc;

/// The last lines of a tool's output a card shows.
const OUTPUT_LINES: usize = 12;

fn tail(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.trim_end_matches('\n').lines().collect();
    let start = all.len().saturating_sub(lines);
    let kept = all[start..].join("\n");
    if start > 0 {
        format!("… (showing last {lines} of {} lines)\n{kept}", all.len())
    } else {
        kept
    }
}

fn diff_block_text(path: &std::path::Path, old_text: &Option<String>, new_text: &str) -> String {
    format!(
        "{}\n{}",
        nv_display::visible_controls(&path.display().to_string(), false),
        nv_agent_host::diff_preview(old_text.as_deref(), new_text)
    )
}

impl AgentPanel {
    /// Parsed markdown for block `key`, re-parsed only when its text grew.
    fn blocks(&self, key: (usize, usize), text: &str) -> Rc<Vec<Block>> {
        let mut cache = self.markdown_cache.borrow_mut();
        match cache.get(&key) {
            Some((len, blocks)) if *len == text.len() => blocks.clone(),
            _ => {
                let blocks = Rc::new(markdown::parse(text));
                cache.insert(key, (text.len(), blocks.clone()));
                blocks
            }
        }
    }

    pub(crate) fn link_handler(&self, cx: &mut Context<Self>) -> LinkHandler {
        let this = cx.entity().downgrade();
        Rc::new(move |url: &str, window: &mut Window, cx: &mut App| {
            let url = url.to_string();
            let _ = this.update(cx, |panel, cx| panel.open_link(&url, window, cx));
        })
    }

    pub(crate) fn render_response(
        &self,
        entry: usize,
        response: &Response<'_>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = self.colors;
        let on_link = self.link_handler(cx);
        let mut body = div()
            .debug_selector(|| "chat-response".into())
            .w_full()
            .px(px(m::ITEM_PADDING_X))
            .py(px(m::ITEM_PADDING_Y))
            .flex()
            .flex_col()
            .text_color(c.foreground);
        let n = response.blocks.len();
        for (i, block) in response.blocks.iter().enumerate() {
            let last = i + 1 == n;
            body = body.child(match block {
                ResponseBlock::Markdown(text) => {
                    let blocks = self.blocks((entry, i), text);
                    Markdown::new(&c, format!("md-{entry}-{i}"), on_link.clone())
                        .render(&blocks)
                        .when(!last, |d| d.mb(px(m::PARAGRAPH_GAP)))
                        .into_any_element()
                }
                ResponseBlock::Working(w) => self
                    .render_working((entry, i), w, cx)
                    .when(!last, |d| d.mb(px(8.)))
                    .into_any_element(),
            });
        }
        if response.stop.is_none()
            && let Some(session) = self.session()
        {
            for (i, prompt) in session.permissions().iter().enumerate() {
                body = body.child(self.render_confirmation(i, prompt, cx));
            }
        }
        if response.blocks.is_empty() && response.stop.is_none() {
            // `chat.thinking.*` before anything arrived.
            body = body.child(self.working_header(None, "Working", false, true));
        }
        if let Some(text) = response.stop.and_then(transcript::stop_notice) {
            let error = matches!(response.stop, Some(nv_threads::Stop::Error { .. }));
            body = body.child(
                div()
                    .debug_selector(|| "chat-stop-notice".into())
                    .mt(px(if n > 0 { 8. } else { 0. }))
                    .flex()
                    .gap(px(6.))
                    .text_color(if error { c.foreground } else { c.description })
                    .when(error, |d| {
                        d.child(codicon::glyph(codicon::ERROR, px(m::ICON), c.error).mt(px(2.)))
                    })
                    .child(div().flex_1().min_w_0().child(text)),
            );
        }
        body.into_any_element()
    }

    fn working_header(
        &self,
        key: Option<(usize, usize)>,
        title: &str,
        expanded: bool,
        active: bool,
    ) -> gpui::Stateful<gpui::Div> {
        let c = self.colors;
        let id: ElementId = match key {
            Some((e, b)) => ElementId::NamedInteger(format!("working-{e}").into(), b as u64),
            None => "working-pending".into(),
        };
        div()
            .id(id)
            .debug_selector(|| "chat-working-header".into())
            .flex()
            .items_center()
            .gap(px(4.))
            .py(px(2.))
            .pr(px(6.))
            .rounded(px(m::RADIUS_SMALL))
            .cursor_pointer()
            .text_color(c.description)
            .hover(move |s| s.text_color(c.foreground))
            .child(codicon::glyph(
                if active {
                    codicon::LOADING
                } else if expanded {
                    codicon::CHEVRON_DOWN
                } else {
                    codicon::CHEVRON_RIGHT
                },
                px(m::COMPACT_ICON),
                c.description,
            ))
            .child(SharedString::from(title.to_string()))
    }

    fn render_working(
        &self,
        key: (usize, usize),
        w: &Working<'_>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let c = self.colors;
        // Open while the agent works in it; folded once it moved on, like VS Code.
        let expanded = self.expanded.get(&key).copied().unwrap_or(w.active);
        let header = self
            .working_header(Some(key), &w.title(), expanded, w.active)
            .on_click(cx.listener(move |this, _, _, cx| {
                let open = this.expanded.get(&key).copied();
                let active = this.is_working_active(key);
                this.expanded.insert(key, !open.unwrap_or(active));
                cx.notify();
            }));
        let mut section = div()
            .debug_selector(|| "chat-working".into())
            .w_full()
            .flex()
            .flex_col()
            .child(header);
        if expanded {
            let mut steps = div()
                .debug_selector(|| "chat-working-steps".into())
                .ml(px(5.))
                .pl(px(12.))
                .border_l_1()
                .border_color(c.request_border)
                .flex()
                .flex_col();
            for (i, step) in w.steps.iter().enumerate() {
                steps = steps.child(match step {
                    Step::Thought(text) => div()
                        .py(px(4.))
                        .text_size(px(m::LABEL_FONT_SIZE))
                        .line_height(px(m::LABEL_FONT_SIZE * 1.5))
                        .text_color(c.description)
                        .child(SharedString::from(text.trim().to_string()))
                        .into_any_element(),
                    Step::Tool(call) => self.render_tool(key, i, call, cx),
                });
            }
            section = section.child(steps);
        }
        section
    }

    /// Whether the working section at `key` is still active in the current thread.
    fn is_working_active(&self, key: (usize, usize)) -> bool {
        let items = transcript::items(self.thread());
        match items.get(key.0) {
            Some(transcript::Item::Response(r)) => {
                matches!(r.blocks.get(key.1), Some(ResponseBlock::Working(w)) if w.active)
            }
            _ => false,
        }
    }

    fn render_tool(
        &self,
        key: (usize, usize),
        step: usize,
        call: &ToolCall,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = self.colors;
        let asking = self
            .session()
            .is_some_and(|s| s.permissions().iter().any(|p| p.tool_call_id == call.id));
        let (glyph, color) = match call.status {
            ToolStatus::Failed => (codicon::ERROR, c.error),
            ToolStatus::Completed => (codicon::CHECK, c.description),
            ToolStatus::InProgress => (codicon::LOADING, c.description),
            ToolStatus::Pending => (
                codicon::by_name(transcript::tool_icon(call.kind)).unwrap_or(codicon::TOOLS),
                c.description,
            ),
        };
        let location = call.locations.first().cloned();
        let row_id =
            ElementId::NamedInteger(format!("tool-{}-{}", key.0, key.1).into(), step as u64);
        let mut row = div().w_full().flex().flex_col().py(px(3.)).child(
            div()
                .id(row_id)
                .debug_selector(|| "chat-tool".into())
                .flex()
                .items_start()
                .gap(px(6.))
                .text_size(px(m::LABEL_FONT_SIZE))
                .line_height(px(18.))
                .text_color(if asking { c.foreground } else { c.description })
                .child(codicon::glyph(glyph, px(m::COMPACT_ICON), color).mt(px(3.)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .when(asking, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .child(SharedString::from(call.title.clone())),
                )
                .when_some(location, |d, loc| {
                    d.cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_location(&loc.path, loc.line, window, cx)
                        }))
                }),
        );
        for (ci, content) in call.content.iter().enumerate() {
            let text = match content {
                ToolContent::Text { text } => Some(tail(text, OUTPUT_LINES)),
                ToolContent::Diff {
                    path,
                    old_text,
                    new_text,
                } => {
                    let text = diff_block_text(path, old_text, new_text);
                    let selector = "chat-tool-diff";
                    row = row.child(
                        div()
                            .id(ElementId::Name(
                                format!("tool-diff-{}-{}-{ci}", key.0, key.1).into(),
                            ))
                            .debug_selector(move || selector.into())
                            .mt(px(4.))
                            .ml(px(18.))
                            .border_1()
                            .border_color(c.input_border)
                            .rounded(px(m::RADIUS_SMALL))
                            .bg(c.editor_background)
                            .px(px(8.))
                            .py(px(6.))
                            .font_family(m::CODE_FONT)
                            .text_size(px(m::CODE_FONT_SIZE - 1.))
                            .line_height(px(m::CODE_LINE_HEIGHT - 2.))
                            .text_color(c.foreground)
                            .max_h(px(200.))
                            .min_w_0()
                            .overflow_y_scroll()
                            .child(SharedString::from(text)),
                    );
                    continue;
                }
                ToolContent::Terminal { id } => self.session().and_then(|s| {
                    s.terminals()
                        .snapshot(&TerminalId::new(id.as_str()))
                        .map(|t| {
                            let mut out =
                                format!("$ {}\n{}", t.command, tail(&t.output, OUTPUT_LINES));
                            if let Some(exit) = t.exit.and_then(|e| e.exit_code).filter(|c| *c != 0)
                            {
                                out.push_str(&format!("\n[exit {exit}]"));
                            }
                            out
                        })
                }),
            };
            if let Some(text) = text.filter(|t| !t.trim().is_empty()) {
                row = row.child(
                    div()
                        .debug_selector(|| "chat-tool-output".into())
                        .mt(px(4.))
                        .ml(px(18.))
                        .border_1()
                        .border_color(c.input_border)
                        .rounded(px(m::RADIUS_SMALL))
                        .bg(c.editor_background)
                        .px(px(8.))
                        .py(px(6.))
                        .font_family(m::CODE_FONT)
                        .text_size(px(m::CODE_FONT_SIZE - 1.))
                        .line_height(px(m::CODE_LINE_HEIGHT - 2.))
                        .text_color(c.foreground)
                        .overflow_hidden()
                        .child(text),
                );
            }
        }
        row.into_any_element()
    }

    /// The diff text drawn by `render_tool` for tool calls with diff content.
    pub fn tool_diff_texts(&self) -> Vec<String> {
        let mut out = Vec::new();
        for entry in &self.thread().entries {
            if let nv_threads::Entry::Agent { parts, .. } = entry {
                for part in parts {
                    if let nv_threads::Part::Tool(call) = part {
                        for c in &call.content {
                            if let ToolContent::Diff {
                                path,
                                old_text,
                                new_text,
                            } = c
                            {
                                out.push(diff_block_text(path, old_text, new_text));
                            }
                        }
                    }
                }
            }
        }
        out
    }
}
