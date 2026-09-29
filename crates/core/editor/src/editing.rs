//! Typing (with VS Code auto-closing, overtype and auto-surround), newline with auto-indent,
//! deletion, and `tab`.
use crate::{
    Editor, EditorError, lines,
    movement::{next_grapheme, prev_grapheme},
    words,
};
use nv_command::Args;
use nv_text::{SelRange, Selections, UndoGroup};
use std::ops::Range;

type R = Result<(), EditorError>;

const PAIRS: &[(char, char)] = &[('(', ')'), ('[', ']'), ('{', '}'), ('"', '"'), ('\'', '\'')];
/// VS Code's default `autoCloseBefore`: auto-close only when the next char is one of these
/// (or the line ends).
const AUTO_CLOSE_BEFORE: &str = ";:.,=}])> \n\t";

fn closer_for(open: char) -> Option<char> {
    PAIRS.iter().find(|(o, _)| *o == open).map(|(_, c)| *c)
}
fn is_quote(c: char) -> bool {
    c == '"' || c == '\''
}
fn is_closer(c: char) -> bool {
    PAIRS.iter().any(|(_, cl)| *cl == c)
}

/// `type` with `{"text": "…"}`.
pub fn type_command(ed: &mut Editor, args: &Args) -> R {
    let text: String = args.get("text").ok_or(EditorError::BadArgs {
        command: "type",
        reason: "expected {\"text\": string}",
    })?;
    type_text(ed, &text)
}

pub(crate) fn type_text(ed: &mut Editor, text: &str) -> R {
    if text.is_empty() {
        return Ok(());
    }
    if matches!(text, "\n" | "\r\n" | "\r") {
        return newline(ed);
    }
    let mut chars = text.chars();
    let single = match (chars.next(), chars.next()) {
        (Some(c), None) => Some(c),
        _ => None,
    };
    if let Some(c) = single
        && ed.options.auto_closing_brackets
    {
        if is_closer(c) && overtype(ed, c) {
            return Ok(());
        }
        if closer_for(c).is_some() {
            return type_pair(ed, c);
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
    let lens: Vec<(usize, usize)> = edits.iter().map(|(r, _)| (r.start, r.len())).collect();
    ed.edit_then_select(&edits, group, |_, mapped| {
        let mut delta: isize = 0;
        let ranges = lens
            .iter()
            .map(|(start, len)| {
                let at = (*start as isize + delta) as usize + text.len();
                delta += text.len() as isize - *len as isize;
                SelRange::cursor(at)
            })
            .collect();
        Selections::from_ranges(ranges, mapped.primary_index())
    })
}

/// Typing a closer right before an auto-inserted identical closer steps over it, when every
/// cursor qualifies (VS Code `autoClosingOvertype: auto`).
fn overtype(ed: &mut Editor, c: char) -> bool {
    let ok = ed.selections.ranges().iter().all(|r| {
        r.is_empty() && ed.char_after(r.head) == Some(c) && ed.autoclosed.contains(&r.head)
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
    true
}

/// Opening bracket or quote: surround a selection, auto-close at a cursor when the next
/// char allows it (quotes also need a non-word char before), else insert it plainly.
fn type_pair(ed: &mut Editor, open: char) -> R {
    let close = closer_for(open).expect("caller checked");
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    // (new selection relative to edit start, whether a closer was auto-inserted)
    let mut plan: Vec<(SelRange, usize, bool)> = Vec::new();
    for r in ed.selections.ranges() {
        if !r.is_empty() {
            let inner = ed.rope().slice(r.range()).into_owned();
            let len = inner.len();
            edits.push((r.range(), format!("{open}{inner}{close}")));
            let sel = if r.is_reversed() {
                SelRange::new(1 + len, 1)
            } else {
                SelRange::new(1, 1 + len)
            };
            plan.push((sel, r.range().len(), false));
            continue;
        }
        let next_ok = ed
            .char_after(r.head)
            .is_none_or(|n| AUTO_CLOSE_BEFORE.contains(n));
        let prev_ok = !is_quote(open)
            || ed
                .char_before(r.head)
                .is_none_or(|p| !(p.is_alphanumeric() || p == '_' || p == open));
        if next_ok && prev_ok {
            edits.push((r.range(), format!("{open}{close}")));
            plan.push((SelRange::cursor(1), 0, true));
        } else {
            edits.push((r.range(), open.to_string()));
            plan.push((SelRange::cursor(1), 0, false));
        }
    }
    let starts: Vec<usize> = edits.iter().map(|(r, _)| r.start).collect();
    let inserted: Vec<usize> = edits.iter().map(|(_, t)| t.len()).collect();
    let mut closers = Vec::new();
    ed.edit_then_select(&edits, UndoGroup::Typing, |_, mapped| {
        let mut delta: isize = 0;
        let mut ranges = Vec::new();
        for (i, (sel, removed, auto)) in plan.iter().enumerate() {
            let base = (starts[i] as isize + delta) as usize;
            ranges.push(SelRange::new(base + sel.anchor, base + sel.head));
            if *auto {
                closers.push(base + 1);
            }
            delta += inserted[i] as isize - *removed as isize;
        }
        Selections::from_ranges(ranges, mapped.primary_index())
    })?;
    ed.autoclosed.extend(closers);
    ed.autoclosed.sort_unstable();
    Ok(())
}

/// Enter: line break plus the current line's indentation; one more level after an opening
/// bracket, and between `{|}` the closer moves to its own line.
pub fn newline(ed: &mut Editor) -> R {
    let eol = ed.eol();
    let unit = ed.indent_unit();
    let mut edits = Vec::new();
    let mut cursor_in_text = Vec::new();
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
            ed.char_after(r.end())
        } else {
            None
        };
        let opens = before.is_some_and(|b| matches!(b, '(' | '[' | '{'));
        let text = if opens && after.is_some_and(|a| closer_for(before.unwrap()) == Some(a)) {
            let first = format!("{eol}{indent}{unit}");
            cursor_in_text.push(first.len());
            format!("{first}{eol}{indent}")
        } else if opens {
            let t = format!("{eol}{indent}{unit}");
            cursor_in_text.push(t.len());
            t
        } else {
            let t = format!("{eol}{indent}");
            cursor_in_text.push(t.len());
            t
        };
        edits.push((r.range(), text));
    }
    let meta: Vec<(usize, usize, usize)> = edits
        .iter()
        .zip(&cursor_in_text)
        .map(|((r, t), c)| (r.start, r.len(), t.len() - c))
        .collect();
    ed.edit_then_select(&edits, UndoGroup::Typing, |_, mapped| {
        let mut delta: isize = 0;
        let ranges = edits
            .iter()
            .zip(&meta)
            .map(|((_, t), (start, removed, tail))| {
                let at = (*start as isize + delta) as usize + t.len() - tail;
                delta += t.len() as isize - *removed as isize;
                SelRange::cursor(at)
            })
            .collect();
        Selections::from_ranges(ranges, mapped.primary_index())
    })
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
        // Auto-closed pair: `(|)` deletes both.
        if let (Some(p), Some(n)) = (ed.char_before(o), ed.char_after(o))
            && closer_for(p) == Some(n)
            && ed.autoclosed.contains(&o)
        {
            return o - p.len_utf8()..o + n.len_utf8();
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

pub fn delete_word_left(ed: &mut Editor, _: &Args) -> R {
    let ranges = deletion(ed, |ed, o| {
        let row = ed.row_of(o);
        let start = ed.line_start(row);
        if o == start {
            return prev_grapheme(ed, o)..o;
        }
        let line = ed.line_text(row);
        let seps = ed.options.word_separators.as_str();
        start + words::delete_word_left_target(&line, o - start, seps)..o
    });
    delete_ranges(ed, ranges, UndoGroup::Deleting)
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
    delete_ranges(ed, ranges, UndoGroup::Deleting)
}

/// Cmd+Backspace: delete to the line start; at a line start, join with the previous line.
pub fn delete_all_left(ed: &mut Editor, _: &Args) -> R {
    let ranges = deletion(ed, |ed, o| {
        let start = ed.line_start(ed.row_of(o));
        if o == start {
            prev_grapheme(ed, o)..o
        } else {
            start..o
        }
    });
    delete_ranges(ed, ranges, UndoGroup::Break)
}

/// Tab: a selection spanning lines (or a whole line) indents those lines; otherwise each
/// selection is replaced by indentation to the next tab stop (spaces) or a tab char.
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
        return lines::indent_lines(ed, args);
    }
    let tab = ed.options.tab_size;
    let spaces = ed.options.insert_spaces;
    let edits: Vec<(Range<usize>, String)> = ed
        .selections
        .ranges()
        .iter()
        .map(|r| {
            let text = if spaces {
                let col = ed.display_point(r.start()).column;
                " ".repeat((tab - col % tab) as usize)
            } else {
                "\t".to_string()
            };
            (r.range(), text)
        })
        .collect();
    let spans: Vec<(usize, usize, usize)> = edits
        .iter()
        .map(|(r, t)| (r.start, r.len(), t.len()))
        .collect();
    ed.edit_then_select(&edits, UndoGroup::Typing, |_, mapped| {
        let mut delta: isize = 0;
        let ranges = spans
            .iter()
            .map(|(start, removed, added)| {
                let at = (*start as isize + delta) as usize + added;
                delta += *added as isize - *removed as isize;
                SelRange::cursor(at)
            })
            .collect();
        Selections::from_ranges(ranges, mapped.primary_index())
    })
}
