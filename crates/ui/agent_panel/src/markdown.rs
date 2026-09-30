//! Agent markdown ([`nv_chat::markdown`] blocks) as VS Code's `.rendered-markdown`: 13 px
//! text on 1.5em lines, 16 px between paragraphs, semibold headings at 1.538 / 1.231 /
//! 1.077em, lists indented 24 px (28 px ordered), quotes with a 5 px bar, code blocks in the
//! editor font on the editor background, tables with `chat.requestBorder` rules.
use crate::{codicon, colors::ChatColors, input::FONT_FAMILY, metrics as m};
use gpui::{
    AnyElement, App, Div, ElementId, FontStyle, FontWeight, InteractiveText, IntoElement,
    ParentElement, SharedString, StrikethroughStyle, Styled, StyledText, TextRun, Window, div,
    font, prelude::*, px,
};
use nv_chat::markdown::{Block, ListItem, Span};
use std::rc::Rc;

/// What a click on a link does (the panel opens URLs and workspace files).
pub type LinkHandler = Rc<dyn Fn(&str, &mut Window, &mut App)>;

pub struct Markdown<'a> {
    pub colors: &'a ChatColors,
    pub on_link: LinkHandler,
    /// Element ids are `(id, n)` for the n-th text in this markdown.
    pub id: SharedString,
    next: usize,
}

impl<'a> Markdown<'a> {
    pub fn new(colors: &'a ChatColors, id: impl Into<SharedString>, on_link: LinkHandler) -> Self {
        Markdown {
            colors,
            on_link,
            id: id.into(),
            next: 0,
        }
    }

    /// `blocks` as a column, the last block without its bottom margin.
    pub fn render(&mut self, blocks: &[Block]) -> Div {
        let n = blocks.len();
        let mut col = div().w_full().flex().flex_col();
        for (i, b) in blocks.iter().enumerate() {
            col = col.child(self.block(b, i + 1 == n));
        }
        col
    }

    fn text_id(&mut self) -> ElementId {
        self.next += 1;
        ElementId::NamedInteger(self.id.clone(), self.next as u64)
    }

    /// Spans as one wrapped text: runs for bold/italic/strike/code, clickable links.
    pub fn spans(&mut self, spans: &[Span], color: gpui::Hsla, weight: FontWeight) -> AnyElement {
        let c = self.colors;
        let mut text = String::new();
        let mut runs = Vec::new();
        let mut links: Vec<(std::ops::Range<usize>, String)> = Vec::new();
        for s in spans {
            if s.text.is_empty() {
                continue;
            }
            let start = text.len();
            text.push_str(&s.text);
            let mut f = font(if s.code { m::CODE_FONT } else { FONT_FAMILY });
            f.weight = if s.bold { FontWeight::SEMIBOLD } else { weight };
            if s.italic {
                f.style = FontStyle::Italic;
            }
            let run_color = if s.link.is_some() {
                c.link
            } else if s.code {
                c.code_foreground
            } else {
                color
            };
            runs.push(TextRun {
                len: s.text.len(),
                font: f,
                color: run_color,
                background_color: s.code.then_some(c.code_background),
                underline: None,
                strikethrough: s.strike.then_some(StrikethroughStyle {
                    thickness: px(1.),
                    color: Some(run_color),
                }),
            });
            if let Some(url) = &s.link {
                links.push((start..text.len(), url.clone()));
            }
        }
        if text.is_empty() {
            return div().into_any_element();
        }
        let styled = StyledText::new(text).with_runs(runs);
        if links.is_empty() {
            return div().w_full().child(styled).into_any_element();
        }
        let on_link = self.on_link.clone();
        let (ranges, urls): (Vec<_>, Vec<_>) = links.into_iter().unzip();
        div()
            .w_full()
            .cursor_pointer()
            .child(InteractiveText::new(self.text_id(), styled).on_click(
                ranges,
                move |i, window, cx| {
                    if let Some(url) = urls.get(i) {
                        on_link(url, window, cx)
                    }
                },
            ))
            .into_any_element()
    }

    // Each kind of block renders in its own function, so the recursion through quotes and
    // lists (block -> quote/list -> render -> block) keeps small stack frames.
    fn block(&mut self, b: &Block, last: bool) -> AnyElement {
        let gap = if last { 0. } else { m::PARAGRAPH_GAP };
        match b {
            Block::Paragraph(spans) => self.paragraph(spans, gap),
            Block::Heading { level, spans } => self.heading(*level, spans, last),
            Block::Code { text, .. } => self.code_block(text, last),
            Block::List { start, items } => self.list(*start, items, gap),
            Block::Quote(blocks) => self.quote(blocks, gap),
            Block::Rule => self.rule(gap),
            Block::Table { header, rows } => self.table(header, rows, gap),
        }
    }

    #[inline(never)]
    fn paragraph(&mut self, spans: &[Span], gap: f32) -> AnyElement {
        let c = *self.colors;
        div()
            .w_full()
            .mb(px(gap))
            .child(self.spans(spans, c.foreground, FontWeight::NORMAL))
            .into_any_element()
    }

    #[inline(never)]
    fn heading(&mut self, level: u8, spans: &[Span], last: bool) -> AnyElement {
        let c = *self.colors;
        let em = match level {
            1 => 1.538,
            2 => 1.231,
            3 => 1.077,
            _ => 1.,
        };
        let size = m::FONT_SIZE * em;
        div()
            .w_full()
            .mt(px(size * 1.5))
            .mb(px(if last { 0. } else { size * 0.875 }))
            .text_size(px(size))
            .line_height(px(size * 1.5))
            .child(self.spans(spans, c.foreground, FontWeight::SEMIBOLD))
            .into_any_element()
    }

    #[inline(never)]
    fn code_block(&mut self, text: &str, last: bool) -> AnyElement {
        let c = *self.colors;
        let body = text.strip_suffix('\n').unwrap_or(text).to_string();
        let id = self.text_id();
        div()
            .debug_selector(|| "chat-code-block".into())
            .w_full()
            .my(px(if last { 0. } else { m::PARAGRAPH_GAP }))
            .border_1()
            .border_color(c.input_border)
            .rounded(px(m::RADIUS_SMALL))
            .bg(c.editor_background)
            .child(
                div()
                    .id(id)
                    .w_full()
                    .overflow_x_scroll()
                    .px(px(10.))
                    .py(px(8.))
                    .font_family(m::CODE_FONT)
                    .text_size(px(m::CODE_FONT_SIZE))
                    .line_height(px(m::CODE_LINE_HEIGHT))
                    .text_color(c.foreground)
                    .whitespace_nowrap()
                    .child(body),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn list(&mut self, start: Option<u64>, items: &[ListItem], gap: f32) -> AnyElement {
        let indent = if start.is_some() { 28. } else { 24. };
        let mut col = div().w_full().mb(px(gap)).flex().flex_col();
        for (i, item) in items.iter().enumerate() {
            let marker = self.marker(start, i, item);
            col = col.child(
                div()
                    .w_full()
                    .my(px(4.))
                    .flex()
                    .child(div().flex_none().w(px(indent)).child(marker))
                    .child(div().flex_1().min_w_0().child(self.render(&item.blocks))),
            );
        }
        col.into_any_element()
    }

    #[inline(never)]
    fn quote(&mut self, blocks: &[Block], gap: f32) -> AnyElement {
        let c = *self.colors;
        div()
            .w_full()
            .mb(px(gap))
            .pl(px(10.))
            .pr(px(16.))
            .border_l(px(5.))
            .border_color(c.quote_border)
            .rounded(px(m::RADIUS_XSMALL))
            .bg(c.quote_background)
            .child(self.render(blocks))
            .into_any_element()
    }

    fn rule(&self, gap: f32) -> AnyElement {
        let c = *self.colors;
        div()
            .w_full()
            .h(px(1.))
            .mb(px(gap))
            .bg(c.separator.opacity(0.33))
            .into_any_element()
    }

    #[inline(never)]
    fn table(&mut self, header: &[Vec<Span>], rows: &[Vec<Vec<Span>>], gap: f32) -> AnyElement {
        let c = *self.colors;
        let cols = header
            .len()
            .max(rows.iter().map(Vec::len).max().unwrap_or(0));
        let mut table = div()
            .w_full()
            .mb(px(gap))
            .border_1()
            .border_color(c.request_border)
            .rounded(px(m::BUBBLE_RADIUS))
            .overflow_hidden()
            .flex()
            .flex_col();
        let all = std::iter::once((header, true)).chain(rows.iter().map(|r| (r.as_slice(), false)));
        let count = rows.len() + 1;
        for (r, (cells, head)) in all.enumerate() {
            let mut row = div().w_full().flex();
            for i in 0..cols {
                let empty = Vec::new();
                let spans = cells.get(i).unwrap_or(&empty);
                let weight = if head {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                };
                row = row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px(px(6.))
                        .py(px(4.))
                        .border_color(c.request_border)
                        .when(i + 1 < cols, |d| d.border_r_1())
                        .when(r + 1 < count, |d| d.border_b_1())
                        .child(self.spans(spans, c.foreground, weight)),
                );
            }
            table = table.child(row);
        }
        table.into_any_element()
    }

    fn marker(&self, start: Option<u64>, i: usize, item: &ListItem) -> AnyElement {
        let c = self.colors;
        match (item.checked, start) {
            (Some(done), _) => codicon::glyph(
                if done {
                    codicon::CHECK
                } else {
                    codicon::CIRCLE_OUTLINE
                },
                px(m::ICON),
                c.foreground,
            )
            .mt(px(2.))
            .into_any_element(),
            (None, Some(n)) => div()
                .text_color(c.foreground)
                .child(format!("{}.", n + i as u64))
                .into_any_element(),
            (None, None) => div().text_color(c.foreground).child("•").into_any_element(),
        }
    }
}
