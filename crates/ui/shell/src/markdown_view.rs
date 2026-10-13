//! Markdown blocks ([`nv_lsp::markdown`]) as elements, styled as VS Code's hover styles
//! them (`hover.css` over Chromium's defaults): the editor's font size and line height, 8px
//! between paragraphs, code blocks and lists; an `hr` is Chromium's 2px gray rule, 8px under
//! the block before it and 4px over the next, spanning the padding; a block quote is
//! indented 40px each side; code is in the editor's font, fenced code highlighted by its
//! language when that is one we parse, inline code on `textCodeBlock.background`; links are
//! `textLink.foreground`, and http(s) and mailto ones open on click.
use gpui::{
    AnyElement, App, Font, FontStyle, FontWeight, Hsla, InteractiveText, SharedString, StyledText,
    TextRun, Window, div, font, prelude::*, px,
};
use nv_editor_view::TokenPaint;
use nv_lsp::markdown::{Block, Inline};
use nv_syntax::{LanguageRegistry, SyntaxState};
use std::ops::Range;

/// What rendered Markdown looks like.
#[derive(Clone, Debug)]
pub struct MarkdownStyle {
    pub ui_font: SharedString,
    pub code_font: SharedString,
    pub font_size: f32,
    pub line_height: f32,
    pub foreground: Hsla,
    pub link: Hsla,
    pub code_background: Hsla,
    /// The editor's token colours, indexed by `HighlightId`.
    pub tokens: Vec<TokenPaint>,
}

/// A block laid out as text runs, ready to draw.
#[derive(Clone, Debug)]
pub enum Node {
    Text {
        text: SharedString,
        runs: Vec<TextRun>,
        links: Vec<(Range<usize>, String)>,
        /// A heading's level.
        heading: Option<u8>,
    },
    Code {
        text: SharedString,
        runs: Vec<TextRun>,
    },
    List {
        start: Option<u64>,
        items: Vec<Vec<Node>>,
    },
    Quote(Vec<Node>),
    Rule,
}

/// Lay out `blocks`; fenced code is highlighted by `languages`.
pub fn build(blocks: &[Block], style: &MarkdownStyle, languages: &LanguageRegistry) -> Vec<Node> {
    blocks
        .iter()
        .map(|b| match b {
            Block::Paragraph(inlines) => text_node(inlines, None, style),
            Block::Heading(level, inlines) => text_node(inlines, Some(*level), style),
            Block::Code { language, text } => {
                code_node(language.as_deref(), text, style, languages)
            }
            Block::List { start, items } => Node::List {
                start: *start,
                items: items
                    .iter()
                    .map(|item| build(item, style, languages))
                    .collect(),
            },
            Block::Quote(blocks) => Node::Quote(build(blocks, style, languages)),
            Block::Rule => Node::Rule,
        })
        .collect()
}

#[derive(Clone, Copy, Default)]
struct Emphasis {
    strong: bool,
    italic: bool,
    code: bool,
    link: bool,
}

fn text_node(inlines: &[Inline], heading: Option<u8>, style: &MarkdownStyle) -> Node {
    let mut text = String::new();
    let mut runs = Vec::new();
    let mut links = Vec::new();
    let base = Emphasis {
        strong: heading.is_some(),
        ..Emphasis::default()
    };
    push_inlines(inlines, base, style, &mut text, &mut runs, &mut links);
    Node::Text {
        text: text.into(),
        runs,
        links,
        heading,
    }
}

fn push_inlines(
    inlines: &[Inline],
    em: Emphasis,
    style: &MarkdownStyle,
    text: &mut String,
    runs: &mut Vec<TextRun>,
    links: &mut Vec<(Range<usize>, String)>,
) {
    let push = |s: &str, em: Emphasis, text: &mut String, runs: &mut Vec<TextRun>| {
        if s.is_empty() {
            return;
        }
        text.push_str(s);
        runs.push(TextRun {
            len: s.len(),
            font: run_font(style, em),
            color: if em.link {
                style.link
            } else {
                style.foreground
            },
            background_color: em.code.then_some(style.code_background),
            underline: None,
            strikethrough: None,
        });
    };
    for inline in inlines {
        match inline {
            Inline::Text(s) => push(s, em, text, runs),
            Inline::Code(s) => push(s, Emphasis { code: true, ..em }, text, runs),
            Inline::Break => push("\n", em, text, runs),
            Inline::Strong(inner) => push_inlines(
                inner,
                Emphasis { strong: true, ..em },
                style,
                text,
                runs,
                links,
            ),
            Inline::Emphasis(inner) => push_inlines(
                inner,
                Emphasis { italic: true, ..em },
                style,
                text,
                runs,
                links,
            ),
            Inline::Link {
                text: inner,
                target,
            } => {
                let start = text.len();
                push_inlines(
                    inner,
                    Emphasis { link: true, ..em },
                    style,
                    text,
                    runs,
                    links,
                );
                if text.len() > start {
                    links.push((start..text.len(), target.clone()));
                }
            }
        }
    }
}

fn run_font(style: &MarkdownStyle, em: Emphasis) -> Font {
    let mut f = font(if em.code {
        style.code_font.clone()
    } else {
        style.ui_font.clone()
    });
    if em.strong {
        f.weight = FontWeight::BOLD;
    }
    if em.italic {
        f.style = FontStyle::Italic;
    }
    f
}

fn code_node(
    language: Option<&str>,
    text: &str,
    style: &MarkdownStyle,
    languages: &LanguageRegistry,
) -> Node {
    let plain = |len: usize, paint: Option<&TokenPaint>| {
        let mut f = font(style.code_font.clone());
        if paint.is_some_and(|p| p.bold) {
            f.weight = FontWeight::BOLD;
        }
        if paint.is_some_and(|p| p.italic) {
            f.style = FontStyle::Italic;
        }
        TextRun {
            len,
            font: f,
            color: paint.and_then(|p| p.color).unwrap_or(style.foreground),
            background_color: None,
            underline: None,
            strikethrough: None,
        }
    };
    let mut runs = Vec::new();
    if let Some(lang) = language.and_then(|l| languages.by_id(l)) {
        let mut syntax = SyntaxState::new(lang, &nv_text::Rope::from_str(text));
        let mut at = 0;
        for (range, id) in syntax.highlights(0..text.len()) {
            // Captures come in order and do not overlap; anything else is left plain.
            if range.start < at || range.end > text.len() || range.is_empty() {
                continue;
            }
            if range.start > at {
                runs.push(plain(range.start - at, None));
            }
            runs.push(plain(range.len(), style.tokens.get(id.0 as usize)));
            at = range.end;
        }
        if at < text.len() {
            runs.push(plain(text.len() - at, None));
        }
    } else if !text.is_empty() {
        runs.push(plain(text.len(), None));
    }
    Node::Code {
        text: text.to_string().into(),
        runs,
    }
}

/// `nodes` as elements; `id` keeps each link's element id apart.
pub fn render(nodes: &[Node], style: &MarkdownStyle, id: &str) -> AnyElement {
    let mut col = div().flex().flex_col();
    let mut previous: Option<&Node> = None;
    for (ix, node) in nodes.iter().enumerate() {
        // Block margins, collapsed: 8px, and 4px after a rule.
        let gap = match (previous, node) {
            (None, _) => 0.0,
            (Some(Node::Rule), _) => 4.0,
            _ => 8.0,
        };
        let child = render_node(node, style, &format!("{id}.{ix}"));
        col = col.child(div().mt(px(gap)).child(child));
        previous = Some(node);
    }
    col.into_any_element()
}

fn render_node(node: &Node, style: &MarkdownStyle, id: &str) -> AnyElement {
    match node {
        Node::Text {
            text,
            runs,
            links,
            heading,
        } => {
            // Browser heading sizes; `line-height: 1.1`.
            let (size, line_height) = match heading {
                Some(level) => {
                    let em = match level {
                        1 => 2.0,
                        2 => 1.5,
                        3 => 1.17,
                        4 => 1.0,
                        5 => 0.83,
                        _ => 0.67,
                    };
                    (style.font_size * em, style.font_size * em * 1.1)
                }
                None => (style.font_size, style.line_height),
            };
            let styled = StyledText::new(text.clone()).with_runs(runs.clone());
            let body: AnyElement = if links.is_empty() {
                styled.into_any_element()
            } else {
                let ranges = links.iter().map(|(r, _)| r.clone()).collect();
                let targets: Vec<String> = links.iter().map(|(_, t)| t.clone()).collect();
                InteractiveText::new(SharedString::from(id.to_string()), styled)
                    .on_click(ranges, move |ix, window: &mut Window, cx: &mut App| {
                        if let Some(t) = targets.get(ix) {
                            open_link(t, window, cx);
                        }
                    })
                    .into_any_element()
            };
            div()
                .text_size(px(size))
                .line_height(px(line_height))
                .child(body)
                .into_any_element()
        }
        Node::Code { text, runs } => div()
            .font_family(style.code_font.clone())
            .child(StyledText::new(text.clone()).with_runs(runs.clone()))
            .into_any_element(),
        Node::List { start, items } => {
            let mut col = div().flex().flex_col();
            for (ix, item) in items.iter().enumerate() {
                let marker = match start {
                    Some(n) => format!("{}.", n.saturating_add(ix as u64)),
                    None => "•".to_string(),
                };
                col = col.child(
                    div()
                        .flex()
                        .child(
                            div()
                                .flex_none()
                                .w(px(20.0))
                                .pr(px(6.0))
                                .flex()
                                .justify_end()
                                .child(marker),
                        )
                        .child(div().flex_1().min_w_0().child(render(
                            item,
                            style,
                            &format!("{id}.{ix}"),
                        ))),
                );
            }
            col.into_any_element()
        }
        Node::Quote(nodes) => div()
            .mx(px(40.0))
            .child(render(nodes, style, id))
            .into_any_element(),
        // `height: 1px` with `box-sizing: border-box` leaves the 1px top and bottom borders.
        Node::Rule => div()
            .mx(px(-8.0))
            .h(px(2.0))
            .bg(gpui::rgb(0x808080))
            .into_any_element(),
    }
}

/// A `command:` link runs a command of the active document's workbench (a server's too);
/// only web and mail links leave the app (the same rule as the chat's links).
fn open_link(target: &str, window: &mut Window, cx: &mut App) {
    if target.starts_with("command:") {
        if let Some(Some(wb)) = window.root::<crate::workbench::Workbench>() {
            let target = target.to_string();
            wb.update(cx, |wb, cx| wb.run_command_link(&target, window, cx));
        }
        return;
    }
    nv_agent_panel::open_web_link(target, cx);
}
