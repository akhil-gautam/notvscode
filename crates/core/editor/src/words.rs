//! VS Code word rules (`wordOperations.ts`): chars are whitespace (space and tab only, as in
//! `WordCharacterClassifier`), separators (`editor.wordSeparators`) or regular; a word is a
//! maximal run of one non-whitespace class.
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CharClass {
    Whitespace,
    Separator,
    Regular,
}

fn is_space(c: char) -> bool {
    c == ' ' || c == '\t'
}

pub fn classify(c: char, separators: &str) -> CharClass {
    if is_space(c) {
        CharClass::Whitespace
    } else if separators.contains(c) {
        CharClass::Separator
    } else {
        CharClass::Regular
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    /// Byte columns within the line.
    pub start: usize,
    pub end: usize,
    pub class: CharClass,
    pub chars: usize,
}

pub fn tokens(line: &str, separators: &str) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::new();
    for (i, c) in line.char_indices() {
        let class = classify(c, separators);
        if class == CharClass::Whitespace {
            continue;
        }
        match out.last_mut() {
            Some(t) if t.class == class && t.end == i => {
                t.end = i + c.len_utf8();
                t.chars += 1;
            }
            _ => out.push(Token {
                start: i,
                end: i + c.len_utf8(),
                class,
                chars: 1,
            }),
        }
    }
    out
}

fn class_at(line: &str, col: usize, separators: &str) -> Option<CharClass> {
    line.get(col..)?
        .chars()
        .next()
        .map(|c| classify(c, separators))
}

fn class_before(line: &str, col: usize, separators: &str) -> Option<CharClass> {
    line.get(..col)?
        .chars()
        .next_back()
        .map(|c| classify(c, separators))
}

/// A one-char separator token whose neighbour in the direction of travel is a regular char
/// (VS Code's `nextCharClass === Regular`): the char after it moving right, the char before
/// it moving left. Word moves step over it (`.` in `a.b`).
fn is_skippable(line: &str, t: &Token, separators: &str, left: bool) -> bool {
    let next = if left {
        class_before(line, t.start, separators)
    } else {
        class_at(line, t.end, separators)
    };
    t.class == CharClass::Separator && t.chars == 1 && next == Some(CharClass::Regular)
}

/// `cursorWordLeft` target within the line (0 when there is no word before `col`). VS Code's
/// WordStartFast skips a one-char separator only with a single cursor (`!hasMulticursor`).
pub fn word_start_left(line: &str, col: usize, separators: &str, multi_cursor: bool) -> usize {
    let toks = tokens(line, separators);
    let prev = |c: usize| toks.iter().rev().find(|t| t.start < c);
    let mut t = prev(col);
    if let Some(tok) = t
        && !multi_cursor
        && is_skippable(line, tok, separators, true)
    {
        t = prev(tok.start);
    }
    t.map(|t| t.start).unwrap_or(0)
}

/// `cursorWordEndRight` target within the line (line end when there is no word after `col`).
pub fn word_end_right(line: &str, col: usize, separators: &str) -> usize {
    let toks = tokens(line, separators);
    let next = |c: usize| toks.iter().find(|t| t.end > c);
    let mut t = next(col);
    if let Some(tok) = t
        && is_skippable(line, tok, separators, false)
    {
        t = next(tok.end);
    }
    t.map(|t| t.end).unwrap_or(line.len())
}

fn whitespace_run_before(line: &str, col: usize) -> usize {
    line[..col]
        .chars()
        .rev()
        .take_while(|&c| is_space(c))
        .map(char::len_utf8)
        .sum()
}

fn whitespace_run_after(line: &str, col: usize) -> usize {
    line[col..]
        .chars()
        .take_while(|&c| is_space(c))
        .map(char::len_utf8)
        .sum()
}

/// `cursorWordEndLeft` (`moveWordLeft` type 2, WordEnd) target within the line: the end of the
/// previous word, skipping the word the cursor is in or right after (0 when there is none).
pub fn word_end_left(line: &str, col: usize, separators: &str) -> usize {
    let toks = tokens(line, separators);
    let prev = |c: usize| toks.iter().rev().find(|t| t.start < c);
    let mut t = prev(col);
    if let Some(tok) = t
        && col <= tok.end
    {
        t = prev(tok.start);
    }
    t.map(|t| t.end).unwrap_or(0)
}

/// `_deleteWordLeftWhitespace`: two or more whitespace chars before the cursor delete just the
/// whitespace.
fn whitespace_delete_left(line: &str, col: usize) -> Option<usize> {
    let ws = whitespace_run_before(line, col);
    (line[col - ws..col].chars().count() >= 2).then_some(col - ws)
}

/// `deleteWordLeft` start column: the whitespace rule, otherwise back to the start of the
/// previous word.
pub fn delete_word_left_target(line: &str, col: usize, separators: &str) -> usize {
    whitespace_delete_left(line, col)
        .unwrap_or_else(|| word_start_left(line, col, separators, true))
}

/// `deleteWordLeft` type 2 (WordEnd) start column: the whitespace rule, otherwise back to the
/// end of the previous word ([`word_end_left`]).
pub fn delete_word_end_left_target(line: &str, col: usize, separators: &str) -> usize {
    whitespace_delete_left(line, col).unwrap_or_else(|| word_end_left(line, col, separators))
}

/// `deleteWordRight` end column: whitespace after the cursor (one char is enough, unlike the
/// left side: `_deleteWordRightWhitespace` fires when `i < n`, WB 517586) deletes just the
/// whitespace; otherwise delete to the end of the next word.
pub fn delete_word_right_target(line: &str, col: usize, separators: &str) -> usize {
    let ws = whitespace_run_after(line, col);
    if ws > 0 {
        return col + ws;
    }
    tokens(line, separators)
        .iter()
        .find(|t| t.end > col)
        .map(|t| t.end)
        .unwrap_or(line.len())
}

/// The regular word containing `col`, or ending exactly at `col` (VS Code
/// `getWordAtPosition`). Used by Cmd+D.
pub fn word_at(line: &str, col: usize, separators: &str) -> Option<Range<usize>> {
    let toks = tokens(line, separators);
    toks.iter()
        .find(|t| t.class == CharClass::Regular && t.start <= col && col < t.end)
        .or_else(|| {
            toks.iter()
                .find(|t| t.class == CharClass::Regular && t.end == col)
        })
        .map(|t| t.start..t.end)
}

/// What a double-click selects: the token or whitespace run under `col`, preferring the
/// word on the left when `col` is its end.
pub fn unit_at(line: &str, col: usize, separators: &str) -> Range<usize> {
    if let Some(w) = word_at(line, col, separators) {
        return w;
    }
    let toks = tokens(line, separators);
    if let Some(t) = toks.iter().find(|t| t.start <= col && col < t.end) {
        return t.start..t.end;
    }
    let ws_before = whitespace_run_before(line, col);
    let ws_after = whitespace_run_after(line, col);
    if ws_before + ws_after > 0 {
        return col - ws_before..col + ws_after;
    }
    col..col
}

/// Is `range` a whole word: bounded by line edges, whitespace or separators?
pub fn is_whole_word(text: &str, range: Range<usize>, separators: &str) -> bool {
    let before = text[..range.start].chars().next_back();
    let after = text[range.end..].chars().next();
    let edge = |c: Option<char>| c.is_none_or(|c| classify(c, separators) != CharClass::Regular);
    edge(before) && edge(after)
}
