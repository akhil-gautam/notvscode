//! Typing (with VS Code's language-defined auto-closing, overtype and auto-surround),
//! newline with auto-indent, deletion, and `tab`.
use crate::{
    Editor, EditorError,
    language_config::AutoClosingPair,
    lines,
    movement::{next_grapheme, prev_grapheme},
    words::{self, CharClass},
};
use nv_command::Args;
use nv_text::{SelRange, Selections, UndoGroup};
use std::ops::Range;

type R = Result<(), EditorError>;

/// VS Code `isQuote`: pairs opened by these use the quote `autoCloseBefore` set.
fn is_quote(c: char) -> bool {
    matches!(c, '"' | '\'' | '`')
}

/// The brackets Enter indents after (and splits when the closer follows).
fn bracket_close(open: char) -> Option<char> {
    match open {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        _ => None,
    }
}

/// `type` with `{"text": "…"}`.
pub fn type_command(ed: &mut Editor, args: &Args) -> R {
    let text: String = args.get("text").ok_or(EditorError::BadArgs {
        command: "type",
        reason: "expected {\"text\": string}",
    })?;
    type_text(ed, &text)
}

/// VS Code's typing interceptors in order: overtype, auto-close, surround, plain typing.
pub(crate) fn type_text(ed: &mut Editor, text: &str) -> R {
    if text.is_empty() {
        return Ok(());
    }
    if matches!(text, "\n" | "\r\n" | "\r") {
        return newline(ed);
    }
    let mut chars = text.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if ed.options.auto_closing_brackets {
            if overtype(ed, c) {
                return Ok(());
            }
            if let Some(pair) = auto_closing_pair(ed, c) {
                return auto_close(ed, c, pair);
            }
        }
        if surround(ed, c)? {
            return Ok(());
        }
    }
    replace_selections(ed, text, UndoGroup::Typing)
}

/// Replace every selection with `text`; each cursor lands after its insertion.
pub(crate) fn replace_selections(ed: &mut Editor, text: &str, group: UndoGroup) -> R {
    let edits: Vec<(Range<usize>, String)> = ed
        .selections
        .ranges()
        .iter()
        .map(|r| (r.range(), text.to_string()))
        .collect();
    let offsets = vec![text.len(); edits.len()];
    ed.edit_placing(&edits, &offsets, ed.selections.primary_index(), group)
}

/// Typing a closer right before an auto-inserted identical closer steps over it, when every
/// cursor qualifies (VS Code `autoClosingOvertype: auto`; never after a backslash for quotes).
/// Redo restores the stepped-over cursors.
fn overtype(ed: &mut Editor, c: char) -> bool {
    if !ed.language().brackets.is_single_char_close(c) {
        return false;
    }
    let ok = ed.selections.ranges().iter().all(|r| {
        r.is_empty()
            && ed.char_after(r.head) == Some(c)
            && ed.autoclosed.contains(&r.head)
            && !(is_quote(c) && ed.char_before(r.head) == Some('\\'))
    });
    if !ok {
        return false;
    }
    let ranges = ed
        .selections
        .ranges()
        .iter()
        .map(|r| SelRange::cursor(r.head + c.len_utf8()))
        .collect();
    let heads: Vec<usize> = ed.selections.ranges().iter().map(|r| r.head).collect();
    ed.autoclosed.retain(|p| !heads.contains(p));
    ed.selections = Selections::from_ranges(ranges, ed.selections.primary_index());
    ed.buf_mut().amend_selections_after(ed.selections.clone());
    true
}

/// The text of the cursor's line from `head` on, at most `max` bytes (plus a char).
fn text_after(ed: &Editor, head: usize, max: usize) -> String {
    let end = ed
        .line_range(ed.row_of(head))
        .end
        .min(head.saturating_add(max));
    ed.rope().slice(head..end).into_owned()
}

/// VS Code `_isBeforeClosingBrace`: the text after the cursor starts with a closer that does
/// not also open a pair.
fn is_before_closing_brace(ed: &Editor, head: usize) -> bool {
    let after = text_after(ed, head, 8);
    let pairs = ed.language().brackets.auto_closing_pairs;
    let Some(first) = after.chars().next() else {
        return false;
    };
    let opens = pairs
        .iter()
        .any(|p| p.open.starts_with(first) && after.starts_with(p.open));
    let closes = pairs
        .iter()
        .any(|p| p.close.starts_with(first) && after.starts_with(p.close));
    !opens && closes
}

/// VS Code `getAutoClosingPairClose`: the language pair whose `open` ends with the typed char
/// and is completed at every cursor (the longest), if every cursor may auto-close it: all
/// selections empty; the next char is a closer or in `autoCloseBefore`; a one-char quote
/// pair not right after a word char; the cursor not in a string or comment the pair's
/// `notIn` excludes.
fn auto_closing_pair(ed: &mut Editor, c: char) -> Option<AutoClosingPair> {
    let brackets = ed.language().brackets;
    let heads: Vec<usize> = ed.selections.ranges().iter().map(|r| r.head).collect();
    if ed.selections.ranges().iter().any(|r| !r.is_empty()) {
        return None;
    }
    let completes = |ed: &Editor, p: &AutoClosingPair| {
        let prefix = &p.open[..p.open.len() - c.len_utf8()];
        heads.iter().all(|&h| {
            let start = ed
                .line_start(ed.row_of(h))
                .max(h.saturating_sub(prefix.len()));
            ed.rope().slice(start..h).ends_with(prefix)
        })
    };
    let mut pair: Option<AutoClosingPair> = None;
    for p in brackets.auto_closing_pairs {
        if p.open.ends_with(c)
            && pair.is_none_or(|best| p.open.len() > best.open.len())
            && completes(ed, p)
        {
            pair = Some(*p);
        }
    }
    let pair = pair?;
    let before_set = brackets.auto_close_before(is_quote(c));
    let seps = ed.options.word_separators.clone();
    let mut unmatched: Option<Option<usize>> = None;
    for &h in &heads {
        if let Some(next) = ed.char_after(h)
            && !is_before_closing_brace(ed, h)
            && !before_set.contains(next)
        {
            return None;
        }
        if pair.open.chars().count() == 1
            && matches!(c, '"' | '\'')
            && ed
                .char_before(h)
                .is_some_and(|p| words::classify(p, &seps) == CharClass::Regular)
        {
            return None;
        }
        // VS Code: `hasUnmatchedClosingBracketAfter(position, pair.open)` for bracket pairs;
        // one scan answers it for every cursor.
        if brackets.is_bracket_open(pair.open)
            && unmatched
                .get_or_insert_with(|| last_unmatched_closer(ed, pair.open))
                .is_some_and(|closer| closer >= h)
        {
            return None;
        }
        if pair.not_in_string || pair.not_in_comment {
            let ctx = ed.token_context(h);
            if (pair.not_in_string && ctx.in_string) || (pair.not_in_comment && ctx.in_comment) {
                return None;
            }
        }
    }
    Some(pair)
}

/// VS Code builds the bracket pair tree only when `canBuildAST`: `getValueLength()<=5e6`
/// (UTF-16 units).
const MAX_BRACKET_TREE_LEN: usize = 5_000_000;

/// VS Code's bracket pair tree query, for every cursor at once: after parsing the whole text
/// with the language's `brackets` (outside strings and comments), the offset of the last
/// closer that `open` would close left unmatched (a cursor at or before it does not
/// auto-close). A closer matching an enclosing opener closes it (and the openers inside it
/// stay unclosed); any other closer is unmatched. `None` when there is no such closer, or
/// when VS Code would not ask: no accurate tokens, or a text too long for the tree.
fn last_unmatched_closer(ed: &mut Editor, open: &str) -> Option<usize> {
    let brackets = ed.language().brackets.brackets;
    let &(_, target) = brackets.iter().find(|(o, _)| *o == open)?;
    if ed.rope().len_utf16() > MAX_BRACKET_TREE_LEN || !ed.has_accurate_tokens() {
        return None;
    }
    ed.bracket_scans += 1;
    let skipped = ed.string_and_comment_ranges();
    let rope = ed.rope();
    let mut stack: Vec<&str> = Vec::new();
    let mut last = None;
    // The text between strings and comments, byte by byte (every bracket is ASCII).
    let mut start = 0;
    let end = rope.len_bytes()..rope.len_bytes();
    for skip in skipped.iter().chain([&end]) {
        let gap = start..skip.start.max(start);
        start = start.max(skip.end);
        let mut next = gap.start;
        let mut pos = gap.start;
        for chunk in rope.byte_chunks(gap.clone()) {
            for (k, &b) in chunk.iter().enumerate() {
                let i = pos + k;
                if i < next {
                    continue;
                }
                // The longest opener or closer here (`${` before `{`).
                let token = brackets
                    .iter()
                    .flat_map(|(o, c)| [(*o, true), (*c, false)])
                    .filter(|(t, _)| {
                        t.as_bytes()[0] == b
                            && i + t.len() <= gap.end
                            && rope.slice(i..i + t.len()) == *t
                    })
                    .max_by_key(|(t, _)| t.len());
                match token {
                    Some((t, true)) => {
                        let close = brackets.iter().find(|(o, _)| *o == t).map(|(_, c)| *c);
                        stack.extend(close);
                        next = i + t.len();
                    }
                    Some((t, false)) => {
                        match stack.iter().rposition(|c| *c == t) {
                            Some(ix) => stack.truncate(ix),
                            None if t == target => last = Some(i),
                            None => {}
                        }
                        next = i + t.len();
                    }
                    None => {}
                }
            }
            pos += chunk.len();
        }
    }
    last
}

/// Insert the typed char and the pair's closer at every cursor, the cursor between them.
/// VS Code `_runAutoClosingOpenCharType` pushes an undo stop before it (not after).
fn auto_close(ed: &mut Editor, c: char, pair: AutoClosingPair) -> R {
    ed.buf_mut().break_undo_group();
    let edits: Vec<(Range<usize>, String)> = ed
        .selections
        .ranges()
        .iter()
        .map(|r| (r.range(), format!("{c}{}", pair.close)))
        .collect();
    let offsets = vec![c.len_utf8(); edits.len()];
    ed.edit_placing(
        &edits,
        &offsets,
        ed.selections.primary_index(),
        UndoGroup::Typing,
    )?;
    if pair.close.chars().count() == 1 {
        let heads: Vec<usize> = ed.selections.ranges().iter().map(|r| r.head).collect();
        ed.autoclosed.extend(heads);
        ed.autoclosed.sort_unstable();
        ed.autoclosed.dedup();
    }
    Ok(())
}

/// VS Code `_isSurroundSelectionType` / `_runSurroundSelectionType`: a surrounding-pair
/// opener typed over non-empty selections wraps each of them, unless one holds only
/// whitespace or is a single quote char and a quote was typed.
fn surround(ed: &mut Editor, open: char) -> Result<bool, EditorError> {
    let Some(close) = ed.language().brackets.surround_close(open) else {
        return Ok(false);
    };
    let rope = ed.rope();
    for r in ed.selections.ranges() {
        if r.is_empty() {
            return Ok(false);
        }
        let inner = rope.slice(r.range());
        if inner.chars().all(|c| matches!(c, ' ' | '\t' | '\r' | '\n')) {
            return Ok(false);
        }
        if is_quote(open) && inner.chars().count() == 1 && inner.chars().all(is_quote) {
            return Ok(false);
        }
    }
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let mut spans: Vec<(usize, usize, bool)> = Vec::new();
    for r in ed.selections.ranges() {
        let inner = ed.rope().slice(r.range()).into_owned();
        spans.push((r.start(), inner.len(), r.is_reversed()));
        edits.push((r.range(), format!("{open}{inner}{close}")));
    }
    let (o, cl) = (open.len_utf8(), close.len_utf8());
    let primary = ed.selections.primary_index();
    ed.edit_then_select(&edits, UndoGroup::Typing, |_, _| {
        let mut delta = 0;
        let ranges = spans
            .iter()
            .map(|&(start, len, reversed)| {
                let from = start + delta + o;
                delta += o + cl;
                if reversed {
                    SelRange::new(from + len, from)
                } else {
                    SelRange::new(from, from + len)
                }
            })
            .collect();
        Selections::from_ranges(ranges, primary)
    })?;
    Ok(true)
}

/// Enter: line break plus the current line's indentation; one more level after an opening
/// bracket, and when its closer follows (after spaces or tabs, VS Code's `^\s*}`) the closer
/// moves to its own line.
pub fn newline(ed: &mut Editor) -> R {
    let (edits, offsets) = newline_edits(ed);
    ed.edit_placing(
        &edits,
        &offsets,
        ed.selections.primary_index(),
        UndoGroup::Typing,
    )
}

/// Enter's edit for every selection (VS Code `_enter`), with how far into its text each
/// cursor lands. `lineBreakInsert` applies the same edits with the cursors kept in place.
pub(crate) fn newline_edits(ed: &Editor) -> (Vec<(Range<usize>, String)>, Vec<usize>) {
    let eol = ed.eol();
    let unit = ed.indent_unit();
    let mut edits = Vec::new();
    let mut offsets = Vec::new();
    for r in ed.selections.ranges() {
        let row = ed.row_of(r.start());
        let line = ed.line_text(row);
        let col = r.start() - ed.line_start(row);
        let ws = line.len() - line.trim_start_matches([' ', '\t']).len();
        let indent = &line[..ws.min(col)];
        let before = line[..col]
            .trim_end_matches([' ', '\t'])
            .chars()
            .next_back();
        let after = if ed.row_of(r.end()) == row {
            text_after(ed, r.end(), usize::MAX)
                .trim_start_matches([' ', '\t'])
                .chars()
                .next()
        } else {
            None
        };
        let close = before.and_then(bracket_close);
        let first = if close.is_some() {
            format!("{eol}{indent}{unit}")
        } else {
            format!("{eol}{indent}")
        };
        offsets.push(first.len());
        let text = if close.is_some() && close == after {
            format!("{first}{eol}{indent}")
        } else {
            first
        };
        edits.push((r.range(), text));
    }
    (edits, offsets)
}

/// Sort and merge overlapping delete ranges, drop empty ones, then delete them.
fn delete_ranges(ed: &mut Editor, mut ranges: Vec<Range<usize>>, group: UndoGroup) -> R {
    ranges.retain(|r| !r.is_empty());
    ranges.sort_by_key(|r| (r.start, r.end));
    let mut merged: Vec<Range<usize>> = Vec::new();
    for r in ranges {
        match merged.last_mut() {
            Some(last) if r.start < last.end => last.end = last.end.max(r.end),
            _ => merged.push(r),
        }
    }
    let edits: Vec<(Range<usize>, String)> =
        merged.into_iter().map(|r| (r, String::new())).collect();
    ed.edit(&edits, group)
}

/// Per selection: its range when non-empty, else `f(cursor)`.
fn deletion(ed: &Editor, f: impl Fn(&Editor, usize) -> Range<usize>) -> Vec<Range<usize>> {
    ed.selections
        .ranges()
        .iter()
        .map(|r| {
            if r.is_empty() {
                f(ed, r.head)
            } else {
                r.range()
            }
        })
        .collect()
}

pub fn delete_left(ed: &mut Editor, _: &Args) -> R {
    let ranges = deletion(ed, |ed, o| {
        if let Some(pair) = autoclosed_pair_at(ed, o) {
            return pair;
        }
        let row = ed.row_of(o);
        let start = ed.line_start(row);
        let before = ed.rope().slice(start..o).into_owned();
        let tab = ed.options.tab_size as usize;
        // VS Code `useTabStops`: in leading spaces, delete back to the previous tab stop.
        if !before.is_empty() && before.bytes().all(|b| b == b' ') {
            let n = (before.len() - 1) % tab + 1;
            return o - n..o;
        }
        prev_grapheme(ed, o)..o
    });
    delete_ranges(ed, ranges, UndoGroup::Deleting)
}

pub fn delete_right(ed: &mut Editor, _: &Args) -> R {
    let ranges = deletion(ed, |ed, o| o..next_grapheme(ed, o));
    delete_ranges(ed, ranges, UndoGroup::Deleting)
}

/// VS Code `isAutoClosingPairDelete` at a cursor: between an auto-closed pair `(|)` both chars
/// go (`autoClosingDelete: auto`). `deleteLeft` and `deleteWordLeft` check it first.
pub(crate) fn autoclosed_pair_at(ed: &Editor, o: usize) -> Option<Range<usize>> {
    let (p, n) = (ed.char_before(o)?, ed.char_after(o)?);
    (ed.language().brackets.single_char_pair(p, n) && ed.autoclosed.contains(&o))
        .then(|| o - p.len_utf8()..o + n.len_utf8())
}

/// `deleteWordLeft`; an auto-closed pair around the cursor goes first (WB 513904, pre-audit
/// T9-08).
pub fn delete_word_left(ed: &mut Editor, _: &Args) -> R {
    let ranges = deletion(ed, |ed, o| {
        if let Some(pair) = autoclosed_pair_at(ed, o) {
            return pair;
        }
        let row = ed.row_of(o);
        let start = ed.line_start(row);
        if o == start {
            return prev_grapheme(ed, o)..o;
        }
        let line = ed.line_text(row);
        let seps = ed.options.word_separators.as_str();
        start + words::delete_word_left_target(&line, o - start, seps)..o
    });
    own_undo_step(ed, |ed| delete_ranges(ed, ranges, UndoGroup::Break))
}

/// VS Code's `pushUndoStop(); executeCommands(…); pushUndoStop()`.
pub(crate) fn own_undo_step(ed: &mut Editor, f: impl FnOnce(&mut Editor) -> R) -> R {
    ed.buf_mut().break_undo_group();
    let result = f(ed);
    ed.buf_mut().break_undo_group();
    result
}

pub fn delete_word_right(ed: &mut Editor, _: &Args) -> R {
    let ranges = deletion(ed, |ed, o| {
        let row = ed.row_of(o);
        let range = ed.line_range(row);
        if o >= range.end {
            return o..next_grapheme(ed, o);
        }
        let line = ed.line_text(row);
        let seps = ed.options.word_separators.as_str();
        o..range.start + words::delete_word_right_target(&line, o - range.start, seps)
    });
    own_undo_step(ed, |ed| delete_ranges(ed, ranges, UndoGroup::Break))
}

/// Cmd+Backspace: delete to the line start; at a line start, join with the previous line; a
/// selection is deleted from the start of its first line (VS Code `_getRangesToDelete`).
pub fn delete_all_left(ed: &mut Editor, _: &Args) -> R {
    let ranges: Vec<Range<usize>> = ed
        .selections
        .ranges()
        .iter()
        .map(|r| {
            let start = ed.line_start(ed.row_of(r.start()));
            if !r.is_empty() {
                start..r.end()
            } else if r.head == start {
                prev_grapheme(ed, r.head)..r.head
            } else {
                start..r.head
            }
        })
        .collect();
    own_undo_step(ed, |ed| delete_ranges(ed, ranges, UndoGroup::Break))
}

/// Tab: a selection spanning lines (or a whole line) indents those lines; otherwise each
/// selection is replaced by indentation to the next tab stop (spaces) or a tab char. Its own
/// undo step, as VS Code's `tab` command.
pub fn tab(ed: &mut Editor, args: &Args) -> R {
    let multi_line = ed.selections.ranges().iter().any(|r| {
        let (a, b) = (ed.row_of(r.start()), ed.row_of(r.end()));
        let whole_line = !r.is_empty()
            && r.start() == ed.line_start(a)
            && r.end() == ed.line_range(a).end
            && !ed.line_range(a).is_empty();
        a != b || whole_line
    });
    if multi_line {
        return own_undo_step(ed, |ed| lines::indent_lines(ed, args));
    }
    let tab = ed.indent_size();
    let spaces = ed.options.insert_spaces;
    let edits: Vec<(Range<usize>, String)> = ed
        .selections
        .ranges()
        .iter()
        .map(|r| {
            let text = if spaces {
                let col = ed.buffer_cell_column(r.start());
                " ".repeat((tab - col % tab) as usize)
            } else {
                "\t".to_string()
            };
            (r.range(), text)
        })
        .collect();
    let offsets: Vec<usize> = edits.iter().map(|(_, t)| t.len()).collect();
    let primary = ed.selections.primary_index();
    own_undo_step(ed, |ed| {
        ed.edit_placing(&edits, &offsets, primary, UndoGroup::Break)
    })
}
