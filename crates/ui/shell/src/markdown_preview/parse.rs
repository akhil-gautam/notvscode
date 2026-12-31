//! A Markdown file as blocks to draw: CommonMark with GitHub's tables, strikethrough and task
//! lists, front matter, bare links, and the HTML that README files use (images, line breaks,
//! headings, emphasis, links). Other tags are dropped and their text kept; scripts and styles
//! go with their content. Nothing of the HTML is run.
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::collections::HashMap;

/// How many quotes and lists deep the blocks go; what is deeper joins the innermost, so no
/// file can overflow the stack of what walks them.
pub const MAX_DEPTH: usize = 16;

/// `markdown.preview.frontMatter`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FrontMatter {
    Hide,
    CodeBlock,
    #[default]
    Table,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseOptions {
    /// A line break in a paragraph is one in the preview.
    pub breaks: bool,
    /// Bare URLs are links.
    pub linkify: bool,
    pub front_matter: FrontMatter,
}

impl Default for ParseOptions {
    fn default() -> Self {
        ParseOptions {
            breaks: false,
            linkify: true,
            front_matter: FrontMatter::Table,
        }
    }
}

/// Text of one style.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub src: String,
    pub alt: String,
    /// The `width` and `height` of an `<img>`, in pixels.
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Text(Run),
    Image(Image),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// `Some` for a task (`- [x]`).
    pub checked: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Paragraph(Vec<Piece>),
    Heading {
        level: u8,
        pieces: Vec<Piece>,
        /// What `#slug` links to.
        slug: String,
    },
    Code {
        lang: Option<String>,
        text: String,
    },
    List {
        /// The first number of a numbered list.
        start: Option<u64>,
        items: Vec<Item>,
        /// Blank lines stand between the items.
        loose: bool,
    },
    Quote(Vec<Block>),
    Rule,
    Table {
        align: Vec<Align>,
        header: Vec<Vec<Piece>>,
        rows: Vec<Vec<Vec<Piece>>>,
    },
    /// The keys and values at the top of the file.
    FrontMatter(Vec<(String, String)>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Parsed {
    pub blocks: Vec<Block>,
    /// The line of the file each block starts on, from 0.
    pub lines: Vec<u32>,
}

impl Parsed {
    /// The block that line `line` of the file is in, and how far into it (0 to 1).
    pub fn at_line(&self, line: u32) -> (usize, f32) {
        let ix = self.lines.partition_point(|l| *l <= line).saturating_sub(1);
        let (Some(start), next) = (self.lines.get(ix), self.lines.get(ix + 1)) else {
            return (0, 0.);
        };
        let into = match next {
            Some(next) if next > start && line > *start => {
                (line - start) as f32 / (next - start) as f32
            }
            _ => 0.,
        };
        (ix, into)
    }

    /// The block of the heading `slug`.
    pub fn heading(&self, slug: &str) -> Option<usize> {
        self.blocks
            .iter()
            .position(|b| matches!(b, Block::Heading { slug: s, .. } if s == slug))
    }
}

/// The text of `pieces`.
pub fn plain(pieces: &[Piece]) -> String {
    pieces
        .iter()
        .map(|p| match p {
            Piece::Text(r) => r.text.as_str(),
            Piece::Image(i) => i.alt.as_str(),
        })
        .collect()
}

/// GitHub's name for a heading: lower case, spaces as `-`, no punctuation.
pub fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.trim().chars() {
        if c.is_alphanumeric() || c == '-' || c == '_' {
            out.extend(c.to_lowercase());
        } else if c.is_whitespace() {
            out.push('-');
        }
    }
    out
}

enum Frame {
    Root,
    Quote(Vec<Block>),
    List {
        start: Option<u64>,
        items: Vec<Item>,
        loose: bool,
    },
    Item {
        checked: Option<bool>,
        blocks: Vec<Block>,
    },
}

#[derive(Default)]
struct Styles {
    bold: usize,
    italic: usize,
    strike: usize,
    code: usize,
    links: Vec<String>,
}

#[derive(Default)]
struct TableBuild {
    align: Vec<Align>,
    header: Vec<Vec<Piece>>,
    rows: Vec<Vec<Vec<Piece>>>,
    row: Vec<Vec<Piece>>,
}

struct Builder<'a> {
    options: ParseOptions,
    source: &'a str,
    out: Parsed,
    frames: Vec<Frame>,
    /// Containers open past [`MAX_DEPTH`].
    flattened: usize,
    styles: Styles,
    /// Styles the HTML opened: they end with their block, closed or not.
    html: Styles,
    /// The element whose text is dropped (`script`, `style`).
    skip: Option<String>,
    pieces: Vec<Piece>,
    heading: Option<u8>,
    code: Option<(Option<String>, String)>,
    image: Option<Image>,
    meta: Option<String>,
    table: Option<TableBuild>,
    slugs: HashMap<String, usize>,
    /// Where the top-level element being read starts, and the line that was counted up to.
    top: usize,
    counted: (usize, u32),
}

impl Builder<'_> {
    fn top_line(&mut self) -> u32 {
        let (at, line) = self.counted;
        if self.top > at {
            let more = self.source.as_bytes()[at..self.top]
                .iter()
                .filter(|b| **b == b'\n')
                .count();
            self.counted = (self.top, line + more as u32);
        }
        self.counted.1
    }

    fn push(&mut self, block: Block) {
        match self.frames.last_mut() {
            Some(Frame::Quote(blocks) | Frame::Item { blocks, .. }) => blocks.push(block),
            Some(Frame::Root) => {
                let line = self.top_line();
                self.out.blocks.push(block);
                self.out.lines.push(line);
            }
            Some(Frame::List { .. }) | None => {}
        }
    }

    /// End the paragraph or heading being read.
    fn flush(&mut self) {
        self.html = Styles::default();
        // A cell keeps its text until the cell ends.
        if self.table.is_some() {
            return;
        }
        let heading = self.heading.take();
        let mut pieces = std::mem::take(&mut self.pieces);
        trim(&mut pieces);
        if self.options.linkify {
            pieces = linkify(pieces);
        }
        match heading {
            Some(level) => {
                let base = slug(&plain(&pieces));
                let seen = self.slugs.entry(base.clone()).or_default();
                let slug = match *seen {
                    0 => base,
                    n => format!("{base}-{n}"),
                };
                *seen += 1;
                self.push(Block::Heading {
                    level,
                    pieces,
                    slug,
                });
            }
            None if !pieces.is_empty() => self.push(Block::Paragraph(pieces)),
            None => {}
        }
    }

    fn text(&mut self, text: &str, code: bool) {
        if self.skip.is_some() {
            return;
        }
        if let Some(buf) = &mut self.meta {
            return buf.push_str(text);
        }
        if let Some((_, buf)) = &mut self.code {
            return buf.push_str(text);
        }
        if let Some(image) = &mut self.image {
            return image.alt.push_str(text);
        }
        let (s, h) = (&self.styles, &self.html);
        let run = Run {
            text: text.to_string(),
            bold: s.bold + h.bold > 0,
            italic: s.italic + h.italic > 0,
            strike: s.strike + h.strike > 0,
            code: code || h.code > 0,
            link: h.links.last().or(s.links.last()).cloned(),
        };
        if let Some(Piece::Text(last)) = self.pieces.last_mut()
            && (last.bold, last.italic, last.strike, last.code, &last.link)
                == (run.bold, run.italic, run.strike, run.code, &run.link)
        {
            last.text.push_str(&run.text);
        } else {
            self.pieces.push(Piece::Text(run));
        }
    }

    fn add_image(&mut self, mut image: Image) {
        image.link = self.html.links.last().or(self.styles.links.last()).cloned();
        self.pieces.push(Piece::Image(image));
    }

    /// A quote or list starts; `false` when it is too deep to be one.
    fn enter(&mut self) -> bool {
        let depth = self
            .frames
            .iter()
            .filter(|f| matches!(f, Frame::Quote(_) | Frame::List { .. }))
            .count();
        if self.flattened > 0 || depth >= MAX_DEPTH {
            self.flattened += 1;
        }
        self.flattened == 0
    }

    /// A quote, list or item ends; `false` when it was too deep to be one.
    fn leave(&mut self) -> bool {
        let real = self.flattened == 0;
        self.flattened = self.flattened.saturating_sub(1);
        real
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph | Tag::HtmlBlock => self.flush(),
            Tag::Heading { level, .. } => {
                self.flush();
                self.heading = Some(level as u8);
            }
            Tag::CodeBlock(kind) => {
                self.flush();
                let lang = match kind {
                    CodeBlockKind::Fenced(l) if !l.trim().is_empty() => Some(l.trim().to_string()),
                    _ => None,
                };
                self.code = Some((lang, String::new()));
            }
            Tag::BlockQuote(_) => {
                self.flush();
                if self.enter() {
                    self.frames.push(Frame::Quote(Vec::new()));
                }
            }
            Tag::List(start) => {
                self.flush();
                if self.enter() {
                    self.frames.push(Frame::List {
                        start,
                        items: Vec::new(),
                        loose: false,
                    });
                }
            }
            Tag::Item => {
                self.flush();
                if self.flattened > 0 {
                    self.flattened += 1;
                } else {
                    self.frames.push(Frame::Item {
                        checked: None,
                        blocks: Vec::new(),
                    });
                }
            }
            Tag::Table(align) => {
                self.flush();
                self.table = Some(TableBuild {
                    align: align
                        .into_iter()
                        .map(|a| match a {
                            Alignment::Center => Align::Center,
                            Alignment::Right => Align::Right,
                            Alignment::Left | Alignment::None => Align::Left,
                        })
                        .collect(),
                    ..TableBuild::default()
                });
            }
            Tag::Emphasis => self.styles.italic += 1,
            Tag::Strong => self.styles.bold += 1,
            Tag::Strikethrough => self.styles.strike += 1,
            Tag::Link { dest_url, .. } => self.styles.links.push(dest_url.to_string()),
            Tag::Image { dest_url, .. } => {
                self.image = Some(Image {
                    src: dest_url.to_string(),
                    alt: String::new(),
                    width: None,
                    height: None,
                    link: None,
                });
            }
            Tag::MetadataBlock(_) => self.meta = Some(String::new()),
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::HtmlBlock => {
                // The parser makes paragraphs only of the items of a loose list.
                if tag == TagEnd::Paragraph
                    && self.flattened == 0
                    && let [.., Frame::List { loose, .. }, Frame::Item { .. }] =
                        self.frames.as_mut_slice()
                {
                    *loose = true;
                }
                self.flush();
                self.skip = None;
            }
            TagEnd::CodeBlock => {
                if let Some((lang, text)) = self.code.take() {
                    self.push(Block::Code { lang, text });
                }
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                if self.leave()
                    && let Some(Frame::Quote(blocks)) = self.frames.pop()
                {
                    self.push(Block::Quote(blocks));
                }
            }
            TagEnd::Item => {
                self.flush();
                if self.leave()
                    && let Some(Frame::Item { checked, blocks }) = self.frames.pop()
                    && let Some(Frame::List { items, .. }) = self.frames.last_mut()
                {
                    items.push(Item { checked, blocks });
                }
            }
            TagEnd::List(_) => {
                if self.leave()
                    && let Some(Frame::List {
                        start,
                        items,
                        loose,
                    }) = self.frames.pop()
                {
                    self.push(Block::List {
                        start,
                        items,
                        loose,
                    });
                }
            }
            TagEnd::TableCell => {
                self.html = Styles::default();
                let mut cell = std::mem::take(&mut self.pieces);
                trim(&mut cell);
                if self.options.linkify {
                    cell = linkify(cell);
                }
                if let Some(t) = &mut self.table {
                    t.row.push(cell);
                }
            }
            TagEnd::TableHead => {
                if let Some(t) = &mut self.table {
                    t.header = std::mem::take(&mut t.row);
                }
            }
            TagEnd::TableRow => {
                if let Some(t) = &mut self.table {
                    let row = std::mem::take(&mut t.row);
                    t.rows.push(row);
                }
            }
            TagEnd::Table => {
                if let Some(t) = self.table.take() {
                    self.push(Block::Table {
                        align: t.align,
                        header: t.header,
                        rows: t.rows,
                    });
                }
            }
            TagEnd::Emphasis => self.styles.italic = self.styles.italic.saturating_sub(1),
            TagEnd::Strong => self.styles.bold = self.styles.bold.saturating_sub(1),
            TagEnd::Strikethrough => self.styles.strike = self.styles.strike.saturating_sub(1),
            TagEnd::Link => {
                self.styles.links.pop();
            }
            TagEnd::Image => {
                if let Some(image) = self.image.take() {
                    self.add_image(image);
                }
            }
            TagEnd::MetadataBlock(_) => {
                if let Some(text) = self.meta.take() {
                    self.front_matter(text);
                }
            }
            _ => {}
        }
    }

    fn front_matter(&mut self, text: String) {
        let code = |text| Block::Code {
            lang: Some("yaml".into()),
            text,
        };
        match self.options.front_matter {
            FrontMatter::Hide => {}
            FrontMatter::CodeBlock => self.push(code(text)),
            FrontMatter::Table => {
                // Plain `key: value` lines; anything deeper is shown as it is written.
                let rows: Option<Vec<_>> = text
                    .lines()
                    .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
                    .map(|l| {
                        let (key, value) = l.split_once(':')?;
                        let nested = l.starts_with([' ', '\t', '-']) || value.trim().is_empty();
                        (!nested).then(|| {
                            let value = value.trim().trim_matches(['"', '\'']);
                            (key.trim().to_string(), value.to_string())
                        })
                    })
                    .collect();
                match rows {
                    Some(rows) if rows.is_empty() => {}
                    Some(rows) => self.push(Block::FrontMatter(rows)),
                    None => self.push(code(text)),
                }
            }
        }
    }

    /// HTML as it was written: tags take effect, text is text.
    fn html(&mut self, mut rest: &str) {
        while !rest.is_empty() {
            if let Some(after) = rest.strip_prefix("<!--") {
                rest = after.split_once("-->").map_or("", |(_, r)| r);
                continue;
            }
            if let Some((tag, after)) = html_tag(rest) {
                self.tag(tag);
                rest = after;
                continue;
            }
            // Up to the next `<`, itself included when it opens no tag.
            let end = rest
                .char_indices()
                .skip(1)
                .find(|(_, c)| *c == '<')
                .map_or(rest.len(), |(i, _)| i);
            let text = collapse(&unescape(&rest[..end]));
            let at_start = self.pieces.is_empty();
            let text = if at_start { text.trim_start() } else { &text };
            if !text.is_empty() {
                self.text(text, false);
            }
            rest = &rest[end..];
        }
    }

    fn tag(&mut self, tag: HtmlTag) {
        let name = tag.name.as_str();
        if let Some(skipped) = &self.skip {
            if tag.close && skipped == name {
                self.skip = None;
            }
            return;
        }
        let count = |n: &mut usize| {
            *n = if tag.close {
                n.saturating_sub(1)
            } else {
                *n + 1
            }
        };
        match name {
            "script" | "style" if !tag.close => self.skip = Some(name.to_string()),
            "b" | "strong" | "th" | "summary" => count(&mut self.html.bold),
            "i" | "em" => count(&mut self.html.italic),
            "s" | "del" | "strike" => count(&mut self.html.strike),
            "code" | "kbd" | "samp" | "tt" => count(&mut self.html.code),
            "a" if tag.close => {
                self.html.links.pop();
            }
            "a" => {
                if let Some(href) = tag.get("href") {
                    self.html.links.push(href);
                }
            }
            "br" => self.text("\n", false),
            "img" => {
                if let Some(src) = tag.get("src") {
                    let size = |k| {
                        let v = tag.get(k)?;
                        v.trim_end_matches("px").parse::<f32>().ok()
                    };
                    self.add_image(Image {
                        src,
                        alt: tag.get("alt").unwrap_or_default(),
                        width: size("width"),
                        height: size("height"),
                        link: None,
                    });
                }
            }
            _ => {}
        }
        // Block elements, which cannot be inside a cell of a Markdown table.
        if self.table.is_some() {
            return;
        }
        match name {
            "hr" => {
                self.flush();
                self.push(Block::Rule);
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush();
                if !tag.close {
                    self.heading = Some(name.as_bytes()[1] - b'0');
                }
            }
            "li" => {
                self.flush();
                if !tag.close {
                    self.text("• ", false);
                }
            }
            "td" | "th" if tag.close => self.text(" ", false),
            "p" | "div" | "center" | "section" | "article" | "header" | "footer" | "details"
            | "summary" | "blockquote" | "ul" | "ol" | "table" | "thead" | "tbody" | "tr"
            | "pre" => {
                let bold = self.html.bold;
                self.flush();
                if name == "summary" {
                    self.html.bold = bold;
                }
            }
            _ => {}
        }
    }
}

/// Drop the space around a block's text.
fn trim(pieces: &mut Vec<Piece>) {
    if let Some(Piece::Text(first)) = pieces.first_mut() {
        first.text = first.text.trim_start().to_string();
    }
    if let Some(Piece::Text(last)) = pieces.last_mut() {
        last.text = last.text.trim_end().to_string();
    }
    pieces.retain(|p| !matches!(p, Piece::Text(r) if r.text.is_empty()));
}

/// Runs of white space as one space, as HTML shows them.
fn collapse(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if !c.is_ascii_whitespace() {
            out.push(c);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out
}

fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let known = rest
            .find(';')
            .filter(|end| *end <= 10)
            .and_then(|end| Some((entity(&rest[1..end])?, end)));
        match known {
            Some((c, end)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "mdash" => '—',
        "ndash" => '–',
        "hellip" => '…',
        "middot" => '·',
        "bull" => '•',
        "rarr" => '→',
        "larr" => '←',
        _ => {
            let n = name.strip_prefix('#')?;
            let code = match n.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => n.parse().ok()?,
            };
            char::from_u32(code).filter(|c| !c.is_control())?
        }
    })
}

struct HtmlTag {
    name: String,
    close: bool,
    attributes: Vec<(String, String)>,
}

impl HtmlTag {
    fn get(&self, key: &str) -> Option<String> {
        let (_, v) = self.attributes.iter().find(|(k, _)| k == key)?;
        Some(v.clone())
    }
}

/// The tag `text` starts with, and what follows it.
fn html_tag(text: &str) -> Option<(HtmlTag, &str)> {
    let inner = text.strip_prefix('<')?;
    // A doctype or a processing instruction says nothing here.
    if inner.starts_with(['!', '?']) {
        let end = inner.find('>')?;
        let tag = HtmlTag {
            name: String::new(),
            close: false,
            attributes: Vec::new(),
        };
        return Some((tag, &inner[end + 1..]));
    }
    let (close, inner) = match inner.strip_prefix('/') {
        Some(rest) => (true, rest),
        None => (false, inner),
    };
    if !inner.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    // The `>` that ends it is outside quotes.
    let mut quote = None;
    let end = inner.char_indices().find_map(|(i, c)| {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => return Some(i),
            _ => {}
        }
        None
    })?;
    let body = inner[..end].trim_end_matches('/');
    let name_end = body
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .unwrap_or(body.len());
    let tag = HtmlTag {
        name: body[..name_end].to_ascii_lowercase(),
        close,
        attributes: attributes(&body[name_end..]),
    };
    Some((tag, &inner[end + 1..]))
}

fn attributes(mut rest: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/' || c == '=');
        if rest.is_empty() {
            return out;
        }
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '=')
            .unwrap_or(rest.len());
        let key = rest[..end].to_ascii_lowercase();
        rest = rest[end..].trim_start();
        let Some(value) = rest.strip_prefix('=').map(str::trim_start) else {
            out.push((key, String::new()));
            continue;
        };
        let (value, after) = match value.chars().next() {
            Some(q @ ('"' | '\'')) => value[1..].split_once(q).unwrap_or((&value[1..], "")),
            _ => {
                let end = value.find(char::is_whitespace).unwrap_or(value.len());
                value.split_at(end)
            }
        };
        out.push((key, unescape(value)));
        rest = after;
    }
}

/// Bare `http://` and `https://` addresses as links.
fn linkify(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut out = Vec::with_capacity(pieces.len());
    for piece in pieces {
        let run = match piece {
            Piece::Text(run) if run.link.is_none() && !run.code => run,
            other => {
                out.push(other);
                continue;
            }
        };
        let mut from = 0;
        for (range, url) in urls(&run.text) {
            let part = |text: &str, link| {
                Piece::Text(Run {
                    text: text.to_string(),
                    link,
                    ..run.clone()
                })
            };
            if range.start > from {
                out.push(part(&run.text[from..range.start], None));
            }
            from = range.end;
            out.push(part(url, Some(url.to_string())));
        }
        if from < run.text.len() {
            out.push(Piece::Text(Run {
                text: run.text[from..].to_string(),
                ..run
            }));
        }
    }
    out
}

fn urls(text: &str) -> Vec<(std::ops::Range<usize>, &str)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find("http").map(|i| i + from) {
        let rest = &text[at..];
        let scheme = ["https://", "http://"]
            .into_iter()
            .find(|s| rest.starts_with(s));
        let inside_word = text[..at].ends_with(|c: char| c.is_alphanumeric());
        let Some(scheme) = scheme.filter(|_| !inside_word) else {
            from = at + 4;
            continue;
        };
        let end = rest
            .find(|c: char| c.is_whitespace() || "<>\"`".contains(c))
            .unwrap_or(rest.len());
        let mut url = &rest[..end];
        // Punctuation after an address belongs to the sentence, and so does a `)` that the
        // address did not open.
        while let Some(last) = url.chars().last() {
            let unopened = last == ')' && url.matches('(').count() < url.matches(')').count();
            if ".,;:!?'*_]".contains(last) || unopened {
                url = &url[..url.len() - last.len_utf8()];
            } else {
                break;
            }
        }
        if url.len() > scheme.len() {
            out.push((at..at + url.len(), url));
        }
        from = at + url.len().max(4);
    }
    out
}

pub fn parse(source: &str, options: ParseOptions) -> Parsed {
    let extensions = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    let mut b = Builder {
        options,
        source,
        out: Parsed::default(),
        frames: vec![Frame::Root],
        flattened: 0,
        styles: Styles::default(),
        html: Styles::default(),
        skip: None,
        pieces: Vec::new(),
        heading: None,
        code: None,
        image: None,
        meta: None,
        table: None,
        slugs: HashMap::new(),
        top: 0,
        counted: (0, 0),
    };
    let mut depth = 0usize;
    // The lines of one HTML block arrive apart, and a tag can span them.
    let mut html = String::new();
    for (event, range) in Parser::new_ext(source, extensions).into_offset_iter() {
        if depth == 0 {
            b.top = range.start;
        }
        match event {
            Event::Start(tag) => {
                depth += 1;
                b.start(tag);
            }
            Event::End(tag) => {
                depth = depth.saturating_sub(1);
                if tag == TagEnd::HtmlBlock {
                    b.html(&std::mem::take(&mut html));
                }
                b.end(tag);
            }
            Event::Text(t) => b.text(&t, false),
            Event::Code(t) => b.text(&t, true),
            Event::Html(t) => html.push_str(&t),
            Event::InlineHtml(t) => b.html(&t),
            Event::SoftBreak if options.breaks => b.text("\n", false),
            Event::SoftBreak => b.text(" ", false),
            Event::HardBreak => b.text("\n", false),
            Event::Rule => {
                b.flush();
                b.push(Block::Rule);
            }
            Event::TaskListMarker(done) => match b.frames.last_mut() {
                Some(Frame::Item { checked, .. }) if b.flattened == 0 => *checked = Some(done),
                _ => b.text(if done { "[x] " } else { "[ ] " }, false),
            },
            _ => {}
        }
    }
    b.out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks(text: &str) -> Vec<Block> {
        parse(text, ParseOptions::default()).blocks
    }

    fn text(b: &Block) -> String {
        match b {
            Block::Paragraph(p) | Block::Heading { pieces: p, .. } => plain(p),
            other => panic!("not text: {other:?}"),
        }
    }

    fn runs(b: &Block) -> Vec<Run> {
        let Block::Paragraph(p) = b else {
            panic!("not a paragraph: {b:?}")
        };
        p.iter()
            .filter_map(|p| match p {
                Piece::Text(r) => Some(r.clone()),
                Piece::Image(_) => None,
            })
            .collect()
    }

    #[test]
    fn blocks_know_the_line_they_start_on() {
        let source = "# One\n\ntext\nmore\n\n- a\n- b\n\n```rs\nfn x() {}\n```\n";
        let p = parse(source, ParseOptions::default());
        assert_eq!(p.lines, [0, 2, 5, 8]);
        assert_eq!(p.at_line(0), (0, 0.));
        assert_eq!(p.at_line(2), (1, 0.));
        assert_eq!(p.at_line(5), (2, 0.));
        let (block, into) = p.at_line(6);
        assert!(block == 2 && into > 0.3 && into < 0.4);
        assert_eq!(p.at_line(500), (3, 0.));
        assert_eq!(Parsed::default().at_line(3), (0, 0.));
    }

    #[test]
    fn headings_get_githubs_names() {
        let p = parse(
            "# Hello, World!\n\n## Set-up `x_y`\n\n## Hello World\n",
            ParseOptions::default(),
        );
        assert_eq!(p.heading("hello-world"), Some(0));
        assert_eq!(p.heading("set-up-x_y"), Some(1));
        assert_eq!(p.heading("hello-world-1"), Some(2));
        assert_eq!(p.heading("nope"), None);
    }

    #[test]
    fn lists_tasks_quotes_and_tables() {
        let b =
            blocks("3. a\n4. b\n   - [x] c\n\n> q\n>\n> r\n\n| h | i |\n|:-:|--:|\n| 1 | *2* |\n");
        let Block::List { start, items, .. } = &b[0] else {
            panic!("{b:?}")
        };
        assert_eq!((*start, items.len()), (Some(3), 2));
        let Block::List { items, .. } = &items[1].blocks[1] else {
            panic!("{items:?}")
        };
        assert_eq!(items[0].checked, Some(true));
        assert!(matches!(&b[1], Block::Quote(q) if q.len() == 2));
        let Block::Table {
            align,
            header,
            rows,
        } = &b[2]
        else {
            panic!("{b:?}")
        };
        assert_eq!(align, &[Align::Center, Align::Right]);
        assert_eq!(
            (plain(&header[0]), plain(&rows[0][1])),
            ("h".into(), "2".into())
        );
    }

    #[test]
    fn a_readmes_html_is_understood_and_never_shown_as_tags() {
        let b = blocks(
            "<h1 align=\"center\">\n  <img src=\"pics/a.png\"\n   width=\"120\" alt=\"Logo\"><br>\n  My &amp; App\n</h1>\n\n<!-- hidden\nnote -->\n<script>alert(1)</script>\n\nPress <kbd>Esc</kbd> or <b>quit</b> <unknown>now</unknown>\n",
        );
        assert_eq!(b.len(), 2, "{b:?}");
        let Block::Heading { level, pieces, .. } = &b[0] else {
            panic!("{b:?}")
        };
        assert_eq!(*level, 1);
        let Piece::Image(image) = &pieces[0] else {
            panic!("{pieces:?}")
        };
        assert_eq!(
            (image.src.as_str(), image.width),
            ("pics/a.png", Some(120.))
        );
        assert!(plain(pieces).ends_with("My & App"));
        assert_eq!(text(&b[1]), "Press Esc or quit now");
        let r = runs(&b[1]);
        assert!(r[1].code && r[3].bold && !r[4].bold);
    }

    #[test]
    fn bare_addresses_are_links_without_the_sentences_punctuation() {
        let b = blocks("See https://a.dev/x_(y)?q=1_2, (or http://b.dev). `https://c.dev` http\n");
        let links: Vec<_> = runs(&b[0]).into_iter().filter_map(|r| r.link).collect();
        assert_eq!(links, ["https://a.dev/x_(y)?q=1_2", "http://b.dev"]);
        assert_eq!(
            text(&b[0]),
            "See https://a.dev/x_(y)?q=1_2, (or http://b.dev). https://c.dev http"
        );
        let off = ParseOptions {
            linkify: false,
            ..Default::default()
        };
        let p = parse("https://a.dev\n", off);
        assert!(runs(&p.blocks[0])[0].link.is_none());
    }

    #[test]
    fn a_linked_image_keeps_its_link() {
        let b = blocks("[![build](b.svg)](https://ci.dev) text\n");
        let Block::Paragraph(p) = &b[0] else {
            panic!("{b:?}")
        };
        let Piece::Image(i) = &p[0] else {
            panic!("{p:?}")
        };
        assert_eq!(
            (i.alt.as_str(), i.link.as_deref()),
            ("build", Some("https://ci.dev"))
        );
    }

    #[test]
    fn front_matter_follows_its_setting() {
        let source = "---\ntitle: \"A: b\"\ndraft: true\n---\n\n# Hi\n";
        let with = |front_matter| {
            let options = ParseOptions {
                front_matter,
                ..Default::default()
            };
            parse(source, options).blocks
        };
        assert_eq!(
            with(FrontMatter::Table)[0],
            Block::FrontMatter(vec![
                ("title".into(), "A: b".into()),
                ("draft".into(), "true".into())
            ])
        );
        assert!(matches!(
            &with(FrontMatter::CodeBlock)[0],
            Block::Code { .. }
        ));
        assert_eq!(with(FrontMatter::Hide).len(), 1);
        // Nested values are shown as they are written.
        assert!(matches!(
            &blocks("---\ntags:\n  - a\n---\n")[0],
            Block::Code { .. }
        ));
    }

    #[test]
    fn line_breaks_follow_their_setting() {
        assert_eq!(text(&blocks("a\nb\n")[0]), "a b");
        assert_eq!(text(&blocks("a  \nb\n")[0]), "a\nb");
        let breaks = ParseOptions {
            breaks: true,
            ..Default::default()
        };
        assert_eq!(text(&parse("a\nb\n", breaks).blocks[0]), "a\nb");
    }

    #[test]
    fn hostile_files_neither_overflow_nor_panic() {
        fn depth(b: &[Block]) -> usize {
            b.iter()
                .map(|b| match b {
                    Block::Quote(q) => 1 + depth(q),
                    Block::List { items, .. } => {
                        1 + items.iter().map(|i| depth(&i.blocks)).max().unwrap_or(0)
                    }
                    _ => 0,
                })
                .max()
                .unwrap_or(0)
        }
        let quotes = blocks(&format!("{}deep\n", "> ".repeat(5000)));
        assert!(depth(&quotes) <= MAX_DEPTH);
        let lists: String = (0..200)
            .map(|i| format!("{}- x\n", "  ".repeat(i)))
            .collect();
        assert!(depth(&blocks(&lists)) <= MAX_DEPTH);
        for odd in [
            "<",
            "<é",
            "é<é>é&é;",
            "&#x110000;&#0;",
            "<a href='",
            "<img src=>\n",
            "</b></b></a>",
            "<p>é&",
            "<!--",
            "<!doctype",
            "|a|\n|-|\n|<h1>x|",
            "[x](",
            "---\n",
            "\u{0}",
            "<p\n>é",
        ] {
            blocks(odd);
            blocks(&format!("x {odd} y"));
            blocks(&format!("<div>{odd}</div>\n\n{odd}"));
        }
    }
}
