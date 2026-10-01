//! The Markdown that hovers and suggestion details show (VS Code renders it with `marked`),
//! a subset: paragraphs, ATX headings, fenced code blocks, bullet and numbered lists, block
//! quotes and thematic breaks; inline code, strong and emphasis, links, backslash escapes
//! and hard line breaks. HTML is shown as text. Anything else is text too, so no input
//! fails to render.
use lsp_types::{HoverContents, MarkedString, MarkupContent, MarkupKind};

/// The most characters of Markdown rendered; the rest is dropped.
pub const MAX_MARKDOWN_CHARS: usize = 100_000;
/// How deep quotes, lists and emphasis or links nest; deeper is text. The parser recurses
/// once per level, and a hover is server text.
const MAX_DEPTH: usize = 16;
/// How far a link's destination or an autolink is looked for.
const MAX_SCAN: usize = 1000;

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Paragraph(Vec<Inline>),
    /// Level 1 to 6.
    Heading(u8, Vec<Inline>),
    /// A fenced block, with the language after the fence.
    Code {
        language: Option<String>,
        text: String,
    },
    /// Items of blocks; `start` for a numbered list.
    List {
        start: Option<u64>,
        items: Vec<Vec<Block>>,
    },
    Quote(Vec<Block>),
    Rule,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Inline {
    Text(String),
    Code(String),
    Strong(Vec<Inline>),
    Emphasis(Vec<Inline>),
    Link {
        text: Vec<Inline>,
        target: String,
    },
    /// A hard line break (two trailing spaces or a backslash before the newline).
    Break,
}

/// `text` cut to [`MAX_MARKDOWN_CHARS`] chars.
fn cap(text: &str) -> &str {
    match text.char_indices().nth(MAX_MARKDOWN_CHARS) {
        Some((end, _)) => &text[..end],
        None => text,
    }
}

/// Plain text (`MarkupKind::PlainText`) as blocks: a paragraph per paragraph, the line
/// breaks kept (`MarkdownString.appendText` escapes and keeps them).
pub fn plain(text: &str) -> Vec<Block> {
    cap(text)
        .split("\n\n")
        .filter(|p| !p.trim().is_empty())
        .map(|p| {
            let mut inlines = Vec::new();
            for (i, line) in p.lines().enumerate() {
                if i > 0 {
                    inlines.push(Inline::Break);
                }
                inlines.push(Inline::Text(line.to_string()));
            }
            Block::Paragraph(inlines)
        })
        .collect()
}

/// A `MarkupContent` as blocks.
pub fn markup(content: &MarkupContent) -> Vec<Block> {
    match content.kind {
        MarkupKind::Markdown => parse(&content.value),
        MarkupKind::PlainText => plain(&content.value),
    }
}

/// A hover's contents, one entry per part VS Code renders apart (the language client's
/// `asHoverContent`): a `MarkedString` with a language is a code block. Empty parts are
/// left out.
pub fn hover_contents(contents: &HoverContents) -> Vec<Vec<Block>> {
    let marked = |m: &MarkedString| match m {
        MarkedString::String(s) => parse(s),
        MarkedString::LanguageString(l) => vec![Block::Code {
            language: Some(l.language.clone()),
            text: cap(&l.value).to_string(),
        }],
    };
    let parts = match contents {
        HoverContents::Scalar(m) => vec![marked(m)],
        HoverContents::Array(ms) => ms.iter().map(marked).collect(),
        HoverContents::Markup(m) => vec![markup(m)],
    };
    parts.into_iter().filter(|p| !p.is_empty()).collect()
}

/// Parse `text` into blocks.
pub fn parse(text: &str) -> Vec<Block> {
    let text = cap(text);
    let lines: Vec<&str> = text.lines().collect();
    parse_lines(&lines, 0)
}

fn indent(line: &str) -> usize {
    line.chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum()
}

fn fence(line: &str) -> Option<(char, usize, &str)> {
    let t = line.trim_start();
    if indent(line) > 3 {
        return None;
    }
    let c = t.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let n = t.chars().take_while(|x| *x == c).count();
    let info = t[n..].trim();
    (n >= 3 && !(c == '`' && info.contains('`'))).then_some((c, n, info))
}

fn is_rule(line: &str) -> bool {
    let t: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    indent(line) <= 3 && t.len() >= 3 && ['-', '*', '_'].iter().any(|m| t.chars().all(|c| c == *m))
}

fn heading(line: &str) -> Option<(u8, &str)> {
    if indent(line) > 3 {
        return None;
    }
    let t = line.trim_start();
    let n = t.chars().take_while(|c| *c == '#').count();
    let rest = &t[n..];
    if !(1..=6).contains(&n) || !(rest.is_empty() || rest.starts_with([' ', '\t'])) {
        return None;
    }
    let rest = rest.trim();
    // A closing run of `#`s goes.
    let rest = rest.trim_end_matches('#');
    let rest = if rest.ends_with([' ', '\t']) || rest.is_empty() {
        rest.trim_end()
    } else {
        t[n..].trim()
    };
    Some((n as u8, rest))
}

/// A list item marker: the list's number (for `1.`/`1)`), and the item's content column.
fn list_marker(line: &str) -> Option<(Option<u64>, usize)> {
    let lead = indent(line);
    if lead > 3 {
        return None;
    }
    let t = line.trim_start();
    let skipped = line.len() - t.len();
    let (number, width) = if t.starts_with(['-', '*', '+']) {
        (None, 1)
    } else {
        let digits = t.chars().take_while(char::is_ascii_digit).count();
        if digits == 0 || digits > 9 || !t[digits..].starts_with(['.', ')']) {
            return None;
        }
        (t[..digits].parse().ok(), digits + 1)
    };
    let after = &t[width..];
    if !(after.is_empty() || after.starts_with([' ', '\t'])) {
        return None;
    }
    let spaces = after.chars().take_while(|c| *c == ' ').count().clamp(1, 4);
    let spaces = if after.trim().is_empty() { 1 } else { spaces };
    Some((number, skipped + width + spaces))
}

fn parse_lines(lines: &[&str], depth: usize) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut i = 0;
    let mut para: Vec<&str> = Vec::new();
    let flush = |para: &mut Vec<&str>, blocks: &mut Vec<Block>| {
        if !para.is_empty() {
            blocks.push(Block::Paragraph(inlines(&para.join("\n"))));
            para.clear();
        }
    };
    while i < lines.len() {
        let line = lines[i];
        if line.trim().is_empty() {
            flush(&mut para, &mut blocks);
            i += 1;
            continue;
        }
        if let Some((c, n, info)) = fence(line) {
            flush(&mut para, &mut blocks);
            let lead = indent(line);
            let mut body = Vec::new();
            i += 1;
            while i < lines.len() {
                if let Some((c2, n2, rest)) = fence(lines[i])
                    && c2 == c
                    && n2 >= n
                    && rest.is_empty()
                {
                    i += 1;
                    break;
                }
                // Up to the fence's own indentation is taken off each line.
                let l = lines[i];
                let strip = indent(l).min(lead);
                body.push(l.chars().skip(strip).collect::<String>());
                i += 1;
            }
            let language = info.split_whitespace().next().map(str::to_string);
            blocks.push(Block::Code {
                language,
                text: body.join("\n"),
            });
            continue;
        }
        if is_rule(line) {
            // `text\n---` is a setext heading in CommonMark; VS Code's hovers rely on the
            // rule, so a rule it is.
            flush(&mut para, &mut blocks);
            blocks.push(Block::Rule);
            i += 1;
            continue;
        }
        if let Some((level, text)) = heading(line) {
            flush(&mut para, &mut blocks);
            blocks.push(Block::Heading(level, inlines(text)));
            i += 1;
            continue;
        }
        if depth < MAX_DEPTH && line.trim_start().starts_with('>') && indent(line) <= 3 {
            flush(&mut para, &mut blocks);
            let mut quoted = Vec::new();
            while i < lines.len() && lines[i].trim_start().starts_with('>') {
                let t = lines[i].trim_start()[1..].to_string();
                quoted.push(t.strip_prefix(' ').map(str::to_string).unwrap_or(t));
                i += 1;
            }
            let refs: Vec<&str> = quoted.iter().map(String::as_str).collect();
            blocks.push(Block::Quote(parse_lines(&refs, depth + 1)));
            continue;
        }
        if let Some((start, _)) = list_marker(line)
            .filter(|_| depth < MAX_DEPTH)
            // A numbered list interrupts a paragraph only from 1.
            && (para.is_empty() || start.is_none_or(|n| n == 1))
        {
            flush(&mut para, &mut blocks);
            let ordered = start.is_some();
            let mut items: Vec<Vec<Block>> = Vec::new();
            while i < lines.len() {
                let Some((n, content)) = list_marker(lines[i]) else {
                    break;
                };
                if n.is_some() != ordered {
                    break;
                }
                let mut item: Vec<String> = vec![lines[i].get(content..).unwrap_or("").to_string()];
                i += 1;
                // Its continuation: indented lines, blank lines followed by indented ones,
                // and lazy paragraph lines.
                while i < lines.len() {
                    let l = lines[i];
                    if l.trim().is_empty() {
                        let next = lines.get(i + 1);
                        if next.is_some_and(|n| !n.trim().is_empty() && indent(n) >= content) {
                            item.push(String::new());
                            i += 1;
                            continue;
                        }
                        break;
                    }
                    if indent(l) >= content {
                        item.push(l.chars().skip(content).collect());
                    } else if list_marker(l).is_none()
                        && fence(l).is_none()
                        && !is_rule(l)
                        && heading(l).is_none()
                        && !l.trim_start().starts_with('>')
                        && item.last().is_some_and(|x| !x.trim().is_empty())
                    {
                        item.push(l.trim_start().to_string());
                    } else {
                        break;
                    }
                    i += 1;
                }
                let refs: Vec<&str> = item.iter().map(String::as_str).collect();
                items.push(parse_lines(&refs, depth + 1));
                // A blank line between items keeps the list going.
                if i < lines.len()
                    && lines[i].trim().is_empty()
                    && lines
                        .get(i + 1)
                        .and_then(|n| list_marker(n))
                        .is_some_and(|(n, _)| n.is_some() == ordered)
                {
                    i += 1;
                }
            }
            blocks.push(Block::List { start, items });
            continue;
        }
        para.push(line);
        i += 1;
    }
    flush(&mut para, &mut blocks);
    blocks
}

/// Inline Markdown in `text` (a paragraph's lines joined by `\n`).
pub fn inlines(text: &str) -> Vec<Inline> {
    let chars: Vec<char> = text.chars().take(MAX_MARKDOWN_CHARS).collect();
    let mut out = Vec::new();
    parse_inlines(&chars, &mut out, 0);
    merge_text(out)
}

fn push_text(out: &mut Vec<Inline>, s: &str) {
    if let Some(Inline::Text(t)) = out.last_mut() {
        t.push_str(s);
    } else if !s.is_empty() {
        out.push(Inline::Text(s.to_string()));
    }
}

fn merge_text(v: Vec<Inline>) -> Vec<Inline> {
    let mut out = Vec::new();
    for i in v {
        match i {
            Inline::Text(t) => push_text(&mut out, &t),
            other => out.push(other),
        }
    }
    out
}

/// The index of the closing run of `n` `delim`s from `from`, not inside a code span.
fn closing(chars: &[char], from: usize, delim: char, n: usize) -> Option<usize> {
    let mut i = from;
    while i + n <= chars.len() {
        match chars[i] {
            '\\' => i += 2,
            '`' => {
                let run = chars[i..].iter().take_while(|c| **c == '`').count();
                i += run;
                if let Some(end) = code_end(chars, i, run) {
                    i = end + run;
                }
            }
            c if c == delim => {
                let run = chars[i..].iter().take_while(|x| **x == delim).count();
                // Not after whitespace (a right-flanking run).
                // And `_` is not one when a word goes on after it (`snake_case`).
                let in_word = delim == '_' && chars.get(i + n).is_some_and(|x| x.is_alphanumeric());
                if run >= n && i > from && !chars[i - 1].is_whitespace() && !in_word {
                    return Some(i);
                }
                i += run;
            }
            _ => i += 1,
        }
    }
    None
}

/// Where a code span opened by `run` backticks ends: the next run of exactly that many.
fn code_end(chars: &[char], from: usize, run: usize) -> Option<usize> {
    let mut i = from;
    while i < chars.len() {
        if chars[i] == '`' {
            let n = chars[i..].iter().take_while(|c| **c == '`').count();
            if n == run {
                return Some(i);
            }
            i += n;
        } else {
            i += 1;
        }
    }
    None
}

/// For each `[`, the `]` that closes it (`link`'s depth counting, escapes skipped), found in
/// one pass so that unmatched brackets cost nothing more.
fn bracket_matches(chars: &[char]) -> Vec<Option<usize>> {
    let mut matches = vec![None; chars.len()];
    let mut open = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 1,
            '[' => open.push(i),
            ']' => {
                if let Some(o) = open.pop() {
                    matches[o] = Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    matches
}

fn parse_inlines(chars: &[char], out: &mut Vec<Inline>, depth: usize) {
    let mut i = 0;
    let s = |a: usize, b: usize| chars[a..b].iter().collect::<String>();
    // Computed when the first `[` needs them.
    let mut brackets: Option<Vec<Option<usize>>> = None;
    // The delimiters for which no closer exists from this position on.
    let mut no_closer: Vec<(char, usize, usize)> = Vec::new();
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\\' if i + 1 < chars.len() => {
                let next = chars[i + 1];
                if next == '\n' {
                    out.push(Inline::Break);
                } else if next.is_ascii_punctuation() {
                    push_text(out, &next.to_string());
                } else {
                    push_text(out, "\\");
                    i += 1;
                    continue;
                }
                i += 2;
            }
            '\n' => {
                // Two trailing spaces make a hard break; else a soft one (a space).
                let hard = matches!(out.last(), Some(Inline::Text(t)) if t.ends_with("  "));
                if let Some(Inline::Text(t)) = out.last_mut() {
                    let trimmed = t.trim_end_matches(' ').len();
                    t.truncate(trimmed);
                }
                if hard {
                    out.push(Inline::Break);
                } else {
                    push_text(out, " ");
                }
                i += 1;
                while i < chars.len() && chars[i] == ' ' {
                    i += 1;
                }
            }
            '`' => {
                let run = chars[i..].iter().take_while(|c| **c == '`').count();
                match code_end(chars, i + run, run) {
                    Some(end) => {
                        let code = s(i + run, end).replace('\n', " ");
                        // One space each side is stripped when both are there.
                        let code = if code.len() >= 2
                            && code.starts_with(' ')
                            && code.ends_with(' ')
                            && !code.trim().is_empty()
                        {
                            code[1..code.len() - 1].to_string()
                        } else {
                            code
                        };
                        out.push(Inline::Code(code));
                        i = end + run;
                    }
                    None => {
                        push_text(out, &s(i, i + run));
                        i += run;
                    }
                }
            }
            '*' | '_' => {
                let run = chars[i..].iter().take_while(|x| **x == c).count();
                let opens = chars.get(i + run).is_some_and(|n| !n.is_whitespace())
                    // `_` inside a word is text (`snake_case`).
                    && !(c == '_' && i > 0 && chars[i - 1].is_alphanumeric());
                let n = if run >= 2 { 2 } else { 1 };
                let known_none = no_closer
                    .iter()
                    .any(|&(d, k, from)| d == c && k == n && from <= i + n);
                let found = if opens && depth < MAX_DEPTH && !known_none {
                    let found = closing(chars, i + n, c, n);
                    if found.is_none() {
                        no_closer.push((c, n, i + n));
                    }
                    found
                } else {
                    None
                };
                if opens && let Some(end) = found {
                    let mut inner = Vec::new();
                    parse_inlines(&chars[i + n..end], &mut inner, depth + 1);
                    let inner = merge_text(inner);
                    out.push(if n == 2 {
                        Inline::Strong(inner)
                    } else {
                        Inline::Emphasis(inner)
                    });
                    i = end + n;
                } else {
                    push_text(out, &s(i, i + run));
                    i += run;
                }
            }
            '[' => {
                let matches = brackets.get_or_insert_with(|| bracket_matches(chars));
                let found = if depth < MAX_DEPTH {
                    link(chars, i, matches[i])
                } else {
                    None
                };
                if let Some((text_end, target, end)) = found {
                    let mut inner = Vec::new();
                    parse_inlines(&chars[i + 1..text_end], &mut inner, depth + 1);
                    out.push(Inline::Link {
                        text: merge_text(inner),
                        target,
                    });
                    i = end;
                } else {
                    push_text(out, "[");
                    i += 1;
                }
            }
            '<' => {
                // An autolink `<https://…>`.
                let end = chars[i + 1..]
                    .iter()
                    .take(MAX_SCAN)
                    .position(|c| *c == '>' || c.is_whitespace());
                match end.map(|e| i + 1 + e) {
                    Some(e) if chars[e] == '>' && s(i + 1, e).contains("://") => {
                        let url = s(i + 1, e);
                        out.push(Inline::Link {
                            text: vec![Inline::Text(url.clone())],
                            target: url,
                        });
                        i = e + 1;
                    }
                    _ => {
                        push_text(out, "<");
                        i += 1;
                    }
                }
            }
            _ => {
                push_text(out, &c.to_string());
                i += 1;
            }
        }
    }
}

/// `[text](target "title")` at `open`, whose `]` is `text_end` (see [`bracket_matches`]):
/// where the text ends, the target, and where it all ends. A destination longer than
/// [`MAX_SCAN`] is not looked for.
fn link(chars: &[char], open: usize, text_end: Option<usize>) -> Option<(usize, String, usize)> {
    let _ = open;
    let text_end = text_end?;
    if chars.get(text_end + 1) != Some(&'(') {
        return None;
    }
    let mut j = text_end + 2;
    let mut parens = 0;
    let start = j;
    while j < chars.len() && j - start < MAX_SCAN {
        match chars[j] {
            '(' => parens += 1,
            ')' if parens == 0 => break,
            ')' => parens -= 1,
            _ => {}
        }
        j += 1;
    }
    if j >= chars.len() || j - start >= MAX_SCAN {
        return None;
    }
    let inside: String = chars[start..j].iter().collect();
    let target = inside
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_start_matches('<')
        .trim_end_matches('>')
        .to_string();
    Some((text_end, target, j + 1))
}
