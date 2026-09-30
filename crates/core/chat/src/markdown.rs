//! Agent replies as CommonMark (plus GitHub tables, strikethrough and task lists), parsed into
//! blocks for rendering. Partial markdown (a reply still streaming) parses too: an unclosed
//! code fence is a code block running to the end. Quotes and lists nest at most
//! [`MAX_DEPTH`] deep; deeper ones are flattened into the innermost, so no reply (or saved
//! thread) can nest deep enough to overflow the stack of whatever walks the blocks.
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

/// How many quotes and lists deep [`parse`]'s blocks may go.
pub const MAX_DEPTH: usize = 16;

/// A run of text with one style.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    /// Inline `code`.
    pub code: bool,
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListItem {
    /// `Some` for a task list item (`- [x]`).
    pub checked: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Paragraph(Vec<Span>),
    Heading {
        level: u8,
        spans: Vec<Span>,
    },
    Code {
        lang: Option<String>,
        text: String,
    },
    List {
        /// The first number of an ordered list.
        start: Option<u64>,
        items: Vec<ListItem>,
    },
    Quote(Vec<Block>),
    Rule,
    Table {
        header: Vec<Vec<Span>>,
        rows: Vec<Vec<Vec<Span>>>,
    },
}

/// The plain text of `spans`.
pub fn plain(spans: &[Span]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect()
}

#[derive(Default, Clone)]
struct Style {
    bold: usize,
    italic: usize,
    strike: usize,
    link: Vec<String>,
}

/// A container being filled: the blocks inside it so far.
enum Frame {
    Root(Vec<Block>),
    Quote(Vec<Block>),
    List {
        start: Option<u64>,
        items: Vec<ListItem>,
    },
    Item {
        checked: Option<bool>,
        blocks: Vec<Block>,
    },
}

impl Frame {
    fn blocks(&mut self) -> Option<&mut Vec<Block>> {
        match self {
            Frame::Root(b) | Frame::Quote(b) | Frame::Item { blocks: b, .. } => Some(b),
            Frame::List { .. } => None,
        }
    }
}

struct Builder {
    frames: Vec<Frame>,
    style: Style,
    /// Spans of the paragraph, heading or table cell being read.
    spans: Option<Vec<Span>>,
    heading: Option<u8>,
    code: Option<(Option<String>, String)>,
    table: Option<TableBuild>,
    /// Quotes, lists and items open beyond [`MAX_DEPTH`]: their content goes to the
    /// innermost frame kept.
    flattened: usize,
}

#[derive(Default)]
struct TableBuild {
    header: Vec<Vec<Span>>,
    rows: Vec<Vec<Vec<Span>>>,
    /// The cells of the row being read.
    row: Vec<Vec<Span>>,
}

impl Builder {
    /// A quote, list or item starts; `false` if it is flattened away.
    fn open_container(&mut self) -> bool {
        let depth = self
            .frames
            .iter()
            .filter(|f| matches!(f, Frame::Quote(_) | Frame::List { .. }))
            .count();
        if self.flattened > 0 || depth >= MAX_DEPTH {
            self.flattened += 1;
            return false;
        }
        true
    }

    /// A quote, list or item ends; `false` if it was flattened away.
    fn close_container(&mut self) -> bool {
        if self.flattened > 0 {
            self.flattened -= 1;
            self.flush_loose();
            return false;
        }
        true
    }

    fn push_block(&mut self, block: Block) {
        // Loose text inside a list item arrives without a paragraph; a list frame on top means
        // an item is missing, which pulldown-cmark never produces.
        if let Some(blocks) = self.frames.last_mut().and_then(Frame::blocks) {
            blocks.push(block);
        }
    }

    fn text(&mut self, text: &str, code: bool) {
        if let Some((_, buf)) = &mut self.code {
            buf.push_str(text);
            return;
        }
        let span = Span {
            text: text.to_string(),
            bold: self.style.bold > 0,
            italic: self.style.italic > 0,
            strike: self.style.strike > 0,
            code,
            link: self.style.link.last().cloned(),
        };
        let spans = self.spans.get_or_insert_with(Vec::new);
        match spans.last_mut() {
            Some(last)
                if (last.bold, last.italic, last.strike, last.code, &last.link)
                    == (span.bold, span.italic, span.strike, span.code, &span.link) =>
            {
                last.text.push_str(&span.text)
            }
            _ => spans.push(span),
        }
    }

    /// Text outside a paragraph (a tight list item's) becomes one.
    fn flush_loose(&mut self) {
        if self.heading.is_none()
            && self.table.is_none()
            && let Some(spans) = self.spans.take()
            && !spans.is_empty()
        {
            self.push_block(Block::Paragraph(spans));
        }
    }
}

pub fn parse(text: &str) -> Vec<Block> {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut b = Builder {
        frames: vec![Frame::Root(Vec::new())],
        style: Style::default(),
        spans: None,
        heading: None,
        code: None,
        table: None,
        flattened: 0,
    };
    for event in Parser::new_ext(text, options) {
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {
                    b.flush_loose();
                    b.spans = Some(Vec::new());
                }
                Tag::Heading { level, .. } => {
                    b.flush_loose();
                    b.heading = Some(match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        HeadingLevel::H3 => 3,
                        HeadingLevel::H4 => 4,
                        HeadingLevel::H5 => 5,
                        HeadingLevel::H6 => 6,
                    });
                    b.spans = Some(Vec::new());
                }
                Tag::CodeBlock(kind) => {
                    b.flush_loose();
                    let lang = match kind {
                        CodeBlockKind::Fenced(l) if !l.trim().is_empty() => {
                            l.split_whitespace().next().map(str::to_string)
                        }
                        _ => None,
                    };
                    b.code = Some((lang, String::new()));
                }
                Tag::BlockQuote(_) => {
                    b.flush_loose();
                    if b.open_container() {
                        b.frames.push(Frame::Quote(Vec::new()));
                    }
                }
                Tag::List(start) => {
                    b.flush_loose();
                    if b.open_container() {
                        b.frames.push(Frame::List {
                            start,
                            items: Vec::new(),
                        });
                    }
                }
                Tag::Item => {
                    // An item's list is open (never flattened alone), so only an item inside
                    // a flattened container is flattened.
                    if b.flattened > 0 {
                        b.flush_loose();
                        b.flattened += 1;
                    } else {
                        b.frames.push(Frame::Item {
                            checked: None,
                            blocks: Vec::new(),
                        });
                    }
                }
                Tag::Table(_) => {
                    b.flush_loose();
                    b.table = Some(TableBuild::default());
                }
                Tag::TableHead | Tag::TableRow => {
                    if let Some(t) = &mut b.table {
                        t.row.clear();
                    }
                }
                Tag::TableCell => b.spans = Some(Vec::new()),
                Tag::Emphasis => b.style.italic += 1,
                Tag::Strong => b.style.bold += 1,
                Tag::Strikethrough => b.style.strike += 1,
                Tag::Link { dest_url, .. } => b.style.link.push(dest_url.to_string()),
                _ => {}
            },
            Event::End(end) => match end {
                TagEnd::Paragraph => {
                    let spans = b.spans.take().unwrap_or_default();
                    b.push_block(Block::Paragraph(spans));
                }
                TagEnd::Heading(_) => {
                    let spans = b.spans.take().unwrap_or_default();
                    let level = b.heading.take().unwrap_or(1);
                    b.push_block(Block::Heading { level, spans });
                }
                TagEnd::CodeBlock => {
                    if let Some((lang, text)) = b.code.take() {
                        b.push_block(Block::Code { lang, text });
                    }
                }
                TagEnd::BlockQuote(_) => {
                    b.flush_loose();
                    if b.close_container()
                        && let Some(Frame::Quote(blocks)) = b.frames.pop()
                    {
                        b.push_block(Block::Quote(blocks));
                    }
                }
                TagEnd::Item => {
                    b.flush_loose();
                    if b.close_container()
                        && let Some(Frame::Item { checked, blocks }) = b.frames.pop()
                        && let Some(Frame::List { items, .. }) = b.frames.last_mut()
                    {
                        items.push(ListItem { checked, blocks });
                    }
                }
                TagEnd::List(_) => {
                    if b.close_container()
                        && let Some(Frame::List { start, items }) = b.frames.pop()
                    {
                        b.push_block(Block::List { start, items });
                    }
                }
                TagEnd::TableCell => {
                    let spans = b.spans.take().unwrap_or_default();
                    if let Some(t) = &mut b.table {
                        t.row.push(spans);
                    }
                }
                TagEnd::TableHead => {
                    if let Some(t) = &mut b.table {
                        t.header = std::mem::take(&mut t.row);
                    }
                }
                TagEnd::TableRow => {
                    if let Some(t) = &mut b.table {
                        let row = std::mem::take(&mut t.row);
                        t.rows.push(row);
                    }
                }
                TagEnd::Table => {
                    if let Some(t) = b.table.take() {
                        b.push_block(Block::Table {
                            header: t.header,
                            rows: t.rows,
                        });
                    }
                }
                TagEnd::Emphasis => b.style.italic = b.style.italic.saturating_sub(1),
                TagEnd::Strong => b.style.bold = b.style.bold.saturating_sub(1),
                TagEnd::Strikethrough => b.style.strike = b.style.strike.saturating_sub(1),
                TagEnd::Link => {
                    b.style.link.pop();
                }
                _ => {}
            },
            Event::Text(t) => b.text(&t, false),
            Event::Code(t) => b.text(&t, true),
            Event::Html(t) | Event::InlineHtml(t) => b.text(&t, false),
            Event::SoftBreak => b.text(" ", false),
            Event::HardBreak => b.text("\n", false),
            Event::Rule => {
                b.flush_loose();
                b.push_block(Block::Rule);
            }
            Event::TaskListMarker(done) => {
                if b.flattened > 0 {
                    // The item was flattened into an enclosing one: its box stays with its
                    // own text, as the source wrote it.
                    b.text(if done { "[x] " } else { "[ ] " }, false);
                } else if let Some(Frame::Item { checked, .. }) = b.frames.last_mut() {
                    *checked = Some(done);
                }
            }
            _ => {}
        }
    }
    // A reply cut off mid-stream: close what is open.
    if let Some((lang, text)) = b.code.take() {
        b.push_block(Block::Code { lang, text });
    }
    b.flush_loose();
    while b.frames.len() > 1 {
        match b.frames.pop() {
            Some(Frame::Quote(blocks)) => b.push_block(Block::Quote(blocks)),
            Some(Frame::Item { checked, blocks }) => {
                if let Some(Frame::List { items, .. }) = b.frames.last_mut() {
                    items.push(ListItem { checked, blocks });
                }
            }
            Some(Frame::List { start, items }) => b.push_block(Block::List { start, items }),
            _ => {}
        }
    }
    match b.frames.pop() {
        Some(Frame::Root(blocks)) => blocks,
        _ => Vec::new(),
    }
}
