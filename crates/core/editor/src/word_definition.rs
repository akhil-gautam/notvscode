//! A language's word definition (`wordPattern` in its `language-configuration.json`, else
//! VS Code's `DEFAULT_WORD_REGEXP`) and the word at a position under it (VS Code
//! `getWordAtText`, behind `model.getWordAtPosition`: word highlight, the suggest and
//! snippet word, smart select, hover and Go to Definition). Commands that follow the
//! `editor.wordSeparators` setting instead (Cmd+D, word moves) use [`crate::words`].
//!
//! Patterns are JavaScript regular expressions; each is translated once, on first use for
//! its language, and run by `nv_regex` (CSS's look-ahead goes to the backtracker).
use nv_regex::{Budget, SearchRegex};
use std::{ops::Range, sync::OnceLock, time::Duration};

/// VS Code `USUAL_WORD_SEPARATORS`, from which `DEFAULT_WORD_REGEXP` is built (WB
/// `GG`/`Mur`): every separator escaped, then `\s`.
pub const DEFAULT_WORD_PATTERN: &str =
    r#"(-?\d*\.\d\w*)|([^\`\~\!\@\#\$\%\^\&\*\(\)\-\=\+\[\{\]\}\\\|\;\:\'\"\,\.\<\>\/\?\s]+)"#;

/// `getWordAtText`'s default config (WB `y5o`): a line longer than `maxLen` UTF-16 units is
/// cut to `maxLen` units around the position; the search widens by `windowSize` units per
/// step and stops after `timeBudget` ms.
const MAX_LEN: usize = 1000;
const WINDOW_SIZE: usize = 15;
const TIME_BUDGET: Duration = Duration::from_millis(150);

struct WordDef {
    ids: &'static [&'static str],
    source: &'static str,
    regex: OnceLock<Option<SearchRegex>>,
}

const fn def(ids: &'static [&'static str], source: &'static str) -> WordDef {
    WordDef {
        ids,
        source,
        regex: OnceLock::new(),
    }
}

/// `wordPattern` of the bundle's language configurations, verbatim (JS syntax).
static WORD_DEFS: [WordDef; 7] = [
    def(&[], DEFAULT_WORD_PATTERN),
    // extensions/typescript-basics/language-configuration.json and
    // extensions/javascript/javascript-language-configuration.json (`$` and `#` are word
    // characters).
    def(
        &[
            "typescript",
            "typescriptreact",
            "javascript",
            "javascriptreact",
        ],
        r#"(-?\d*\.\d\w*)|([^\`\@\~\!\%\^\&\*\(\)\-\=\+\[\{\]\}\\\|\;\:\'\"\,\.\<\>/\?\s]+)"#,
    ),
    // extensions/markdown-basics/language-configuration.json (flags "ug").
    def(
        &["markdown"],
        r"(\p{Alphabetic}|\p{Number}|\p{Nonspacing_Mark})(((\p{Alphabetic}|\p{Number}|\p{Nonspacing_Mark})|[_])?(\p{Alphabetic}|\p{Number}|\p{Nonspacing_Mark}))*",
    ),
    // extensions/html/language-configuration.json (`#`, `%`, `-` and `?` are word chars).
    def(
        &["html"],
        r#"(-?\d*\.\d\w*)|([^\`\~\!\@\$\^\&\*\(\)\=\+\[\{\]\}\\\|\;\:\'\"\,\.\<\>\/\s]+)"#,
    ),
    // extensions/css/language-configuration.json: `#fff`, `.5em`, `margin-top`, `.class`,
    // `@media` and a `:hover` before a `{` or `,` are single words.
    def(
        &["css"],
        r"(#?-?\d*\.\d\w*%?)|(::?[\w-]*(?=[^,{;]*[,{]))|(([@#.!])?[\w-?]+%?|[@#!.])",
    ),
    // extensions/xml/xml.language-configuration.json: `-` and `_` are word chars, `:` is not.
    def(
        &["xml"],
        r#"(-?\d*\.\d\w*)|([^\`\~\!\@\#\$\%\^\&\*\(\)\=\+\[\{\]\}\\\|\;\:\'\"\,\.\<\>\/\?\s]+)"#,
    ),
    // extensions/cpp/language-configuration.json (`c` and `cpp`): the default with `$` a
    // word character.
    def(
        &["c", "cpp"],
        r#"(-?\d*\.\d\w*)|([^\`\~\!\@\#\%\^\&\*\(\)\-\=\+\[\{\]\}\\\|\;\:\'\"\,\.\<\>\/\?\s]+)"#,
    ),
];

/// The JS source of the word definition of `language_id`.
pub fn word_pattern(language_id: &str) -> &'static str {
    word_def(language_id).source
}

fn word_def(language_id: &str) -> &'static WordDef {
    WORD_DEFS
        .iter()
        .find(|d| d.ids.contains(&language_id))
        .unwrap_or(&WORD_DEFS[0])
}

/// The compiled pattern; `None` only if a table entry does not compile, which
/// `every_pattern_in_the_table_compiles` rules out.
fn compiled(def: &'static WordDef) -> Option<&'static SearchRegex> {
    def.regex
        .get_or_init(|| SearchRegex::new(&js_to_rust(def.source), false).ok())
        .as_ref()
}

/// Rewrites a JS regex for `regex`/`fancy-regex`: `\w` and `\d` are ASCII in JS (Unicode
/// in Rust); an escaped punctuation character that is not a Rust metacharacter is written
/// bare (`\<` and `\>` are word boundaries in Rust); a `-` next to a class escape and a `[`
/// inside a class are literal in JS and escaped here.
fn js_to_rust(src: &str) -> String {
    let mut out = String::with_capacity(src.len() + 32);
    let mut chars = src.chars().peekable();
    let mut in_class = false;
    let mut after_class_escape = false;
    while let Some(c) = chars.next() {
        let was_after = std::mem::take(&mut after_class_escape);
        match c {
            '\\' => {
                let Some(e) = chars.next() else {
                    out.push_str(r"\\");
                    break;
                };
                match (e, in_class) {
                    ('w', true) => {
                        out.push_str("0-9A-Za-z_");
                        after_class_escape = true;
                    }
                    ('w', false) => out.push_str("[0-9A-Za-z_]"),
                    ('d', true) => {
                        out.push_str("0-9");
                        after_class_escape = true;
                    }
                    ('d', false) => out.push_str("[0-9]"),
                    ('s' | 'S' | 'W' | 'D', true) => {
                        out.push('\\');
                        out.push(e);
                        after_class_escape = true;
                    }
                    (e, _) if e.is_ascii_punctuation() => {
                        out.push_str(&regex_escape(e));
                    }
                    (e, _) => {
                        out.push('\\');
                        out.push(e);
                    }
                }
            }
            '[' if in_class => out.push_str(r"\["),
            '[' => {
                in_class = true;
                out.push('[');
                if chars.peek() == Some(&'^') {
                    out.push('^');
                    chars.next();
                }
                // A `]` first in a JS class closes it (an empty class); Rust would read it
                // as a literal. None of the table's patterns has one.
            }
            ']' if in_class => {
                in_class = false;
                out.push(']');
            }
            '-' if in_class && (was_after || next_is_class_escape(&mut chars)) => {
                out.push_str(r"\-");
            }
            '&' | '~' if in_class => out.push_str(&regex_escape(c)),
            c => out.push(c),
        }
    }
    out
}

fn next_is_class_escape(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> bool {
    let mut look = chars.clone();
    look.next() == Some('\\') && matches!(look.next(), Some('w' | 'd' | 's' | 'W' | 'D' | 'S'))
}

/// `c` as a literal in `regex` syntax: escaped only when it is a metacharacter.
fn regex_escape(c: char) -> String {
    let mut buf = [0u8; 4];
    regex::escape(c.encode_utf8(&mut buf))
}

/// The word of `language_id`'s word definition that contains byte offset `col` of `line` or
/// touches it (VS Code `getWordAtText`: a match whose start is at or before the position and
/// whose end is at or after it), as a byte range of `line`. A line longer than 1000 UTF-16
/// units is searched in the 1000 units around the position, so a longer word is cut to them.
pub fn word_at(line: &str, col: usize, language_id: &str) -> Option<Range<usize>> {
    let re = compiled(word_def(language_id))?;
    let col = floor_char_boundary(line, col.min(line.len()));
    let (from, to) = window(line, col);
    let text = &line[from..to];
    let pos = col - from;
    let mut budget = Budget::new(TIME_BUDGET);
    let mut found: Option<Range<usize>> = None;
    let mut prev_start: Option<usize> = None;
    for step in 1.. {
        if budget.is_exhausted() {
            break;
        }
        // `pos - windowSize * step`, in UTF-16 units back from the position.
        let back = units_back(text, pos, WINDOW_SIZE * step);
        let m = scan(re, text, back.start, pos, prev_start, &mut budget);
        if m.is_none() && found.is_some() {
            break;
        }
        found = m;
        if back.reached_start {
            break;
        }
        prev_start = Some(back.start);
    }
    found.map(|r| from + r.start..from + r.end)
}

/// VS Code `Aur`: the first match from `start` that covers `pos`; none once a match starts
/// after the previous step's start (that part was searched already).
fn scan(
    re: &SearchRegex,
    text: &str,
    start: usize,
    pos: usize,
    prev_start: Option<usize>,
    budget: &mut Budget,
) -> Option<Range<usize>> {
    let mut at = start;
    while at <= text.len() {
        let m = re.find_at(text, at, budget)?;
        if m.start <= pos && m.end >= pos {
            return Some(m);
        }
        if prev_start.is_some_and(|p| p > 0 && m.start > p) {
            return None;
        }
        // An empty match would not advance (JS `lastIndex` stays put); step past it.
        at = if m.end > m.start {
            m.end
        } else {
            next_char_boundary(text, m.end)
        };
        if m.end == text.len() && m.is_empty() {
            break;
        }
    }
    None
}

struct Back {
    start: usize,
    reached_start: bool,
}

/// The byte offset `units` UTF-16 units before `pos` (clamped to 0).
fn units_back(text: &str, pos: usize, units: usize) -> Back {
    let mut left = units;
    let mut start = pos;
    for c in text[..pos].chars().rev() {
        let w = c.len_utf16();
        if left < w {
            return Back {
                start,
                reached_start: false,
            };
        }
        left -= w;
        start -= c.len_utf8();
        if left == 0 {
            return Back {
                start,
                reached_start: start == 0,
            };
        }
    }
    Back {
        start: 0,
        reached_start: true,
    }
}

/// The part of `line` VS Code searches: all of it up to `MAX_LEN` UTF-16 units, else
/// `[column - 500, column + 500)` with VS Code's one-based column (clamped to the line).
fn window(line: &str, col: usize) -> (usize, usize) {
    let len16: usize = line.chars().map(char::len_utf16).sum();
    if len16 <= MAX_LEN {
        return (0, line.len());
    }
    let col16: usize = line[..col].chars().map(char::len_utf16).sum();
    let start16 = (col16 + 1).saturating_sub(MAX_LEN / 2);
    let end16 = col16 + 1 + MAX_LEN / 2;
    let (mut from, mut to, mut u) = (0, line.len(), 0);
    let mut from_set = start16 == 0;
    for (i, c) in line.char_indices() {
        if !from_set && u >= start16 {
            from = i;
            from_set = true;
        }
        if u >= end16 {
            to = i;
            break;
        }
        u += c.len_utf16();
    }
    (from, to.max(col))
}

fn floor_char_boundary(s: &str, mut i: usize) -> usize {
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn next_char_boundary(s: &str, i: usize) -> usize {
    s[i..]
        .chars()
        .next()
        .map_or(s.len() + 1, |c| i + c.len_utf8())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pattern_in_the_table_compiles() {
        for d in &WORD_DEFS {
            assert!(
                SearchRegex::new(&js_to_rust(d.source), false).is_ok(),
                "{}: {}",
                d.source,
                js_to_rust(d.source)
            );
        }
    }

    #[test]
    fn class_escapes_and_punctuation_are_rewritten_for_rust() {
        assert_eq!(js_to_rust(r"[\w-?]+"), r"[0-9A-Za-z_\-?]+");
        assert_eq!(js_to_rust(r"\<\>\-\["), r"<>\-\[");
        assert_eq!(
            js_to_rust(r"(-?\d*\.\d\w*)"),
            r"(-?[0-9]*\.[0-9][0-9A-Za-z_]*)"
        );
    }
}
