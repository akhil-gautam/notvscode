//! Links in terminal output, as VS Code's terminal link providers find them: URLs
//! (`TerminalUriLinkDetector`), paths with an optional line and column
//! (`TerminalLocalLinkDetector`, `terminalLinkParsing.ts`), and OSC 8 hyperlinks. A path is
//! a link only if it exists.
use crate::{Terminal, interact::CellPoint};
use alacritty_terminal::{
    grid::Dimensions,
    index::{Column, Line},
    term::cell::Flags,
};
use regex::Regex;
use std::{
    ops::Range,
    path::{Path, PathBuf},
    sync::LazyLock,
};

/// A link found in a line of text, before it is checked against the file system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkText {
    Url(String),
    Path {
        path: String,
        line: Option<u32>,
        col: Option<u32>,
    },
}

/// A link candidate at `range` (character indices) of a line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectedLink {
    pub range: Range<usize>,
    pub text: LinkText,
}

/// What activating a link does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkTarget {
    Url(String),
    File {
        path: PathBuf,
        line: Option<u32>,
        col: Option<u32>,
    },
    Folder(PathBuf),
}

impl LinkTarget {
    /// The hover label (VS Code `terminalLinkHandler`): the action, then the modifier.
    pub fn label(&self, workspace: Option<&Path>) -> String {
        let action = match self {
            LinkTarget::Url(_) => "Follow link",
            LinkTarget::File { .. } => "Open file in editor",
            LinkTarget::Folder(p) if workspace.is_some_and(|w| p.starts_with(w)) => {
                "Focus folder in explorer"
            }
            LinkTarget::Folder(_) => "Open folder in new window",
        };
        format!("{action} (cmd + click)")
    }
}

const SCHEMES: [&str; 9] = [
    "https://",
    "http://",
    "file://",
    "ftp://",
    "vscode://",
    "vscode-insiders://",
    "git://",
    "ssh://",
    "mailto:",
];

/// Characters that end a URL or a path token.
fn is_delimiter(c: char) -> bool {
    c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '`' | '|')
}

fn trim_trailing(chars: &[char], start: usize, mut end: usize) -> usize {
    while end > start && matches!(chars[end - 1], '.' | ',' | ';' | ':' | '!' | '?') {
        end -= 1;
    }
    end
}

/// The scheme `chars[i..]` starts with, ignoring case.
fn scheme_at(chars: &[char], i: usize) -> Option<&'static str> {
    SCHEMES.into_iter().find(|s| {
        s.len() <= chars.len() - i
            && s.chars()
                .zip(&chars[i..])
                .all(|(a, b)| b.to_ascii_lowercase() == a)
    })
}

/// URLs, left to right in one pass; a scheme inside a URL found already starts nothing.
fn find_urls(chars: &[char]) -> Vec<DetectedLink> {
    let mut out: Vec<DetectedLink> = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let Some(scheme) = scheme_at(chars, start) else {
            start += 1;
            continue;
        };
        // Part of a longer word (`xhttps://`).
        if start > 0 && chars[start - 1].is_alphanumeric() {
            start += 1;
            continue;
        }
        let mut end = start + scheme.len();
        let mut depth = [0i32; 3];
        while end < chars.len() && !is_delimiter(chars[end]) {
            let slot = match chars[end] {
                '(' | ')' => 0,
                '[' | ']' => 1,
                '{' | '}' => 2,
                _ => usize::MAX,
            };
            if slot != usize::MAX {
                if matches!(chars[end], '(' | '[' | '{') {
                    depth[slot] += 1;
                } else if depth[slot] == 0 {
                    break;
                } else {
                    depth[slot] -= 1;
                }
            }
            end += 1;
        }
        let end = trim_trailing(chars, start, end);
        if end > start + scheme.len() {
            out.push(DetectedLink {
                range: start..end,
                text: LinkText::Url(chars[start..end].iter().collect()),
            });
            start = end;
        } else {
            start += scheme.len();
        }
    }
    out
}

/// `path` + a line/column suffix, the forms `terminalLinkParsing.ts` recognises that fit in
/// one token: `:L`, `:L:C`, `:L.C`, `(L)`, `(L,C)`, `(L, C)`, `[L]`, `[L,C]`, `:line L`.
static SUFFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?P<path>.+?)(?::(?P<l1>\d+)(?:[:.](?P<c1>\d+))?|\((?P<l2>\d+)(?:, ?(?P<c2>\d+))?\)|\[(?P<l3>\d+)(?:, ?(?P<c3>\d+))?\]|:line (?P<l4>\d+))?:?$",
    )
    .expect("valid regex")
});

/// `"path", line L[, col[umn] C]` (Python, and others): the quoted path, then this.
static QUOTED_SUFFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^"?,? (?:on )?line (?P<l>\d+)(?:, col(?:umn)? (?P<c>\d+))?"#)
        .expect("valid regex")
});

fn looks_like_path(p: &str) -> bool {
    !p.is_empty()
        && !p.contains("://")
        && !p
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == ':')
        && (p.contains('/') || p.starts_with('~') || has_extension(p))
}

fn has_extension(p: &str) -> bool {
    match p.rsplit_once('.') {
        Some((stem, ext)) => {
            !stem.is_empty()
                && !ext.is_empty()
                && ext.len() <= 10
                && ext.chars().all(|c| c.is_ascii_alphanumeric())
                && ext.chars().any(|c| c.is_ascii_alphabetic())
        }
        None => false,
    }
}

/// The space in `(12, 5)` or `:line 7`: part of a suffix, not the end of the token.
fn suffix_space(chars: &[char], i: usize) -> bool {
    if chars[i] != ' ' || i == 0 {
        return false;
    }
    let next_is_digit = chars.get(i + 1).is_some_and(char::is_ascii_digit);
    if i >= 5 && chars[i - 5..i].iter().collect::<String>() == ":line" {
        return next_is_digit;
    }
    if chars[i - 1] != ',' {
        return false;
    }
    let before = chars[..i - 1]
        .iter()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .count();
    let open = i - 1 - before;
    let after = chars[i + 1..]
        .iter()
        .take_while(|c| c.is_ascii_digit())
        .count();
    before > 0
        && open > 0
        && chars[open - 1] == '('
        && after > 0
        && chars.get(i + 1 + after) == Some(&')')
}

/// Paths outside `urls` (sorted, not overlapping), left to right in one pass.
fn find_paths(chars: &[char], urls: &[DetectedLink]) -> Vec<DetectedLink> {
    let mut out = Vec::new();
    let mut i = 0;
    let mut next_url = 0;
    while i < chars.len() {
        while urls.get(next_url).is_some_and(|u| u.range.end <= i) {
            next_url += 1;
        }
        if is_delimiter(chars[i]) || urls.get(next_url).is_some_and(|u| u.range.contains(&i)) {
            i += 1;
            continue;
        }
        let quoted = i > 0 && chars[i - 1] == '"';
        let mut end = i;
        while end < chars.len() && (!is_delimiter(chars[end]) || suffix_space(chars, end)) {
            end += 1;
        }
        // A token like `(src/a.rs:3)`: drop the opening bracket, and a closing one without
        // its opener (not a `(L,C)` or `[L]` suffix).
        let mut start = i;
        while start < end && matches!(chars[start], '(' | '[' | '{') {
            start += 1;
        }
        let token_end = trim_trailing(chars, start, end);
        let owned: String = chars[start..token_end].iter().collect();
        let mut token = owned.as_str();
        for (open, close) in [('(', ')'), ('[', ']'), ('{', '}')] {
            if let Some(t) = token.strip_suffix(close).filter(|t| !t.contains(open)) {
                token = t;
            }
        }
        if let Some(caps) = SUFFIX.captures(token) {
            let path = caps["path"].to_string();
            let num = |names: &[&str]| {
                names
                    .iter()
                    .find_map(|n| caps.name(n))
                    .and_then(|m| m.as_str().parse().ok())
            };
            let mut line = num(&["l1", "l2", "l3", "l4"]);
            let mut col = num(&["c1", "c2", "c3"]);
            let mut link_end = start + token.chars().count();
            if quoted && line.is_none() && end < chars.len() {
                // The suffix is short: look at a bounded slice, not the rest of the line.
                let rest: String = chars[end..(end + 64).min(chars.len())].iter().collect();
                if let Some(q) = QUOTED_SUFFIX.captures(&rest) {
                    line = q["l"].parse().ok();
                    col = q.name("c").and_then(|m| m.as_str().parse().ok());
                    link_end = end + q[0].chars().count();
                }
            }
            if looks_like_path(&path) {
                out.push(DetectedLink {
                    range: start..link_end.max(start + path.chars().count()),
                    text: LinkText::Path { path, line, col },
                });
            }
        }
        i = end.max(i + 1);
    }
    out
}

/// Every link candidate in `line`, left to right.
pub fn detect_links(line: &str) -> Vec<DetectedLink> {
    let chars: Vec<char> = line.chars().collect();
    let urls = find_urls(&chars);
    let mut all = find_paths(&chars, &urls);
    all.extend(urls);
    all.sort_by_key(|l| l.range.start);
    all
}

/// Check a candidate against the file system: a path is tried as written (relative to
/// `cwd`, `~` from `home`) and then without a `a/` or `b/` diff prefix.
pub fn resolve(text: &LinkText, cwd: Option<&Path>, home: Option<&Path>) -> Option<LinkTarget> {
    let (path, line, col) = match text {
        LinkText::Url(url) => match url.strip_prefix("file://") {
            // `file://host/path`: the host (empty, or `localhost`) is not part of the path.
            Some(p) => (percent_decode(&p[p.find('/')?..])?, None, None),
            None => return Some(LinkTarget::Url(url.clone())),
        },
        LinkText::Path { path, line, col } => (path.clone(), *line, *col),
    };
    let absolute = |p: &str| -> Option<PathBuf> {
        if let Some(rest) = p.strip_prefix("~/") {
            return Some(home?.join(rest));
        }
        let p = Path::new(p);
        if p.is_absolute() {
            Some(p.to_path_buf())
        } else {
            Some(cwd?.join(p))
        }
    };
    let mut candidates = vec![path.clone()];
    for prefix in ["a/", "b/"] {
        if let Some(rest) = path.strip_prefix(prefix) {
            candidates.push(rest.to_string());
        }
    }
    for c in candidates {
        let Some(p) = absolute(&c) else { continue };
        match std::fs::metadata(&p) {
            Ok(m) if m.is_dir() => return Some(LinkTarget::Folder(p)),
            Ok(_) => return Some(LinkTarget::File { path: p, line, col }),
            Err(_) => {}
        }
    }
    None
}

/// A URI path with its `%XX` escapes decoded; `None` for a malformed escape.
fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Some(String::from_utf8_lossy(&out).into_owned())
}

/// How far a wrapped line is followed each way from the pointer, in characters: VS Code's
/// link detection looks only at the text around it (`MaxLineLength` 2000), so a huge
/// wrapped line costs no more than a short one.
const LINK_CONTEXT: usize = 2048;

/// A link under the pointer: where to underline it and what it opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalLink {
    /// Viewport `(row, columns)` spans (a wrapped link has several).
    pub spans: Vec<(usize, Range<usize>)>,
    pub target: LinkTarget,
}

impl Terminal {
    /// The link at `p`, if any: an OSC 8 hyperlink, else a detected URL or existing path in
    /// the (wrapped) line under the pointer.
    pub fn link_at(
        &self,
        p: CellPoint,
        cwd: Option<&Path>,
        home: Option<&Path>,
    ) -> Option<TerminalLink> {
        let (chars, cells, pointer, uris, rows) = self.with_term(|term| {
            let grid = term.grid();
            let offset = grid.display_offset() as i32;
            let rows = term.screen_lines();
            let cols = term.columns();
            if p.row >= rows || p.col >= cols {
                return None;
            }
            let top = -(grid.history_size() as i32);
            let bottom = rows as i32 - 1;
            let wraps = |line: i32| {
                grid[Line(line)][Column(cols - 1)]
                    .flags
                    .contains(Flags::WRAPLINE)
            };
            let at = Line(p.row as i32 - offset);
            let reach = (LINK_CONTEXT / cols.max(1) + 1) as i32;
            let mut first = at.0;
            while first > top && first > at.0 - reach && wraps(first - 1) {
                first -= 1;
            }
            let mut last = at.0;
            while last < bottom && last < at.0 + reach && wraps(last) {
                last += 1;
            }
            let mut chars = Vec::new();
            let mut cells = Vec::new();
            let mut uris = Vec::new();
            let mut pointer = None;
            for line in first..=last {
                for col in 0..cols {
                    let cell = &grid[Line(line)][Column(col)];
                    if cell
                        .flags
                        .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                    {
                        if line == at.0 && col == p.col {
                            // A spacer after a wide character stands for it; one at the end
                            // of a row, for the wide character that wrapped onto the next.
                            let leading = cell.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER);
                            pointer = Some(if leading {
                                chars.len()
                            } else {
                                chars.len().saturating_sub(1)
                            });
                        }
                        continue;
                    }
                    if line == at.0 && col == p.col {
                        pointer = Some(chars.len());
                    }
                    chars.push(cell.c);
                    uris.push(cell.hyperlink().map(|h| h.uri().to_string()));
                    let width = if cell.flags.contains(Flags::WIDE_CHAR) {
                        2
                    } else {
                        1
                    };
                    cells.push((line + offset, col, width));
                }
            }
            let pointer = pointer.filter(|&i| i < chars.len())?;
            Some((chars, cells, pointer, uris, rows))
        })?;
        let span_of = |range: Range<usize>| {
            let mut spans: Vec<(usize, Range<usize>)> = Vec::new();
            for &(row, col, width) in &cells[range] {
                // Rows above or below the view are not painted.
                if row < 0 || row as usize >= rows {
                    continue;
                }
                let row = row as usize;
                match spans.last_mut() {
                    Some((r, cols)) if *r == row && cols.end == col => cols.end = col + width,
                    _ => spans.push((row, col..col + width)),
                }
            }
            spans
        };
        if let Some(uri) = &uris[pointer] {
            // The run of cells around the pointer with the same hyperlink.
            let same = |i: usize| uris[i].as_ref() == Some(uri);
            let mut start = pointer;
            while start > 0 && same(start - 1) {
                start -= 1;
            }
            let mut end = pointer + 1;
            while end < uris.len() && same(end) {
                end += 1;
            }
            let target = resolve(&LinkText::Url(uri.clone()), cwd, home)?;
            return Some(TerminalLink {
                spans: span_of(start..end),
                target,
            });
        }
        let line: String = chars.iter().collect();
        let link = detect_links(&line)
            .into_iter()
            .find(|l| l.range.contains(&pointer))?;
        let target = resolve(&link.text, cwd, home)?;
        Some(TerminalLink {
            spans: span_of(link.range),
            target,
        })
    }
}
