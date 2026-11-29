//! Line and block comments: ports of VS Code 1.143.0's `LineCommentCommand` (WB `C1e`,
//! 1.141.0 `rBe`; types 0 toggle, 1 add, 2 remove) with its block-comment fallback, and
//! `BlockCommentCommand` (WB `BZ`, 1.141.0 `zX`). The action (`TSt`, 1.141.0 `hmt`) runs one
//! command per selection through `executeCommands`, so overlapping operations drop the later
//! selection ([`crate::multi_edit::drop_losers`]); each command tracks its own selection.
use crate::editing::own_undo_step;
use crate::multi_edit::{self, Op, Stick};
use crate::{Editor, EditorError};
use nv_command::Args;
use nv_text::{Rope, SelRange, Selections, UndoGroup};
use std::ops::Range;

type R = Result<(), EditorError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Toggle,
    Add,
    Remove,
}

pub fn toggle_line_comment(ed: &mut Editor, _: &Args) -> R {
    line_comments(ed, Kind::Toggle)
}
pub fn add_line_comment(ed: &mut Editor, _: &Args) -> R {
    line_comments(ed, Kind::Add)
}
pub fn remove_line_comment(ed: &mut Editor, _: &Args) -> R {
    line_comments(ed, Kind::Remove)
}

/// `BZ._haystackHasNeedleAtOffset`: `needle` at byte `offset` of `line`, ASCII letters
/// compared without case.
pub(crate) fn haystack_has_needle_at(line: &str, needle: &str, offset: usize) -> bool {
    let (h, n) = (line.as_bytes(), needle.as_bytes());
    if offset + n.len() > h.len() {
        return false;
    }
    h[offset..offset + n.len()]
        .iter()
        .zip(n)
        .all(|(a, c)| a.eq_ignore_ascii_case(c))
}

/// `firstNonWhitespaceIndex` (`Eg`): only space and tab are whitespace.
fn first_non_ws(line: &str) -> Option<usize> {
    line.bytes().position(|b| b != b' ' && b != b'\t')
}

/// JS `lastIndexOf(needle, from)`: the last match starting at or before `from`.
fn last_index_of(hay: &str, needle: &str, from: isize) -> Option<usize> {
    let from = from.max(0) as usize;
    let (h, n) = (hay.as_bytes(), needle.as_bytes());
    if n.len() > h.len() {
        return None;
    }
    let last = from.min(h.len() - n.len());
    (0..=last).rev().find(|&i| &h[i..i + n.len()] == n)
}

/// JS `indexOf(needle, from)`: the first match starting at or after `from`.
fn index_of(hay: &str, needle: &str, from: isize) -> Option<usize> {
    let from = from.max(0) as usize;
    let (h, n) = (hay.as_bytes(), needle.as_bytes());
    if from > h.len() || n.len() > h.len() {
        return None;
    }
    (from..=h.len() - n.len()).find(|&i| &h[i..i + n.len()] == n)
}

/// How a command sets its selection afterwards (`computeCursorState`).
#[derive(Clone, Debug)]
enum Cursor {
    /// `LineCommentCommand`: the selection tracked through the edits, its end put back at the
    /// start of the next line (`_moveEndPositionDown`), both columns moved by `delta`.
    Tracked {
        sel: SelRange,
        move_end_down: bool,
        delta: usize,
    },
    /// `BlockCommentCommand`: from the inverse operations; `used_end` is the end token's
    /// length when an empty selection was commented (the cursor lands between the spaces).
    Inverse {
        sel: SelRange,
        used_end: Option<usize>,
    },
}

struct Cmd {
    ops: Vec<(Range<usize>, String)>,
    cursor: Cursor,
}

/// One line of `_analyzeLines`.
#[derive(Clone, Copy, Debug)]
struct Line {
    ignore: bool,
    offset: usize,
    len: usize,
}

fn line_comments(ed: &mut Editor, kind: Kind) -> R {
    let lang = *ed.language();
    let insert_space = ed.options.comments_insert_space;
    let ignore_empty = ed.options.comments_ignore_empty_lines;
    let indent = ed.indent_size() as usize;
    let ranges = ed.selections.ranges().to_vec();
    // `TSt.run`: a selection starting on the line the previous one ends on leaves that line
    // to it. (Deviation: VS Code gives the line to the selection with the lower index and
    // compares every selection with the last winner only; here the earlier selection in the
    // document owns it, see the report.)
    let mut cmds = Vec::with_capacity(ranges.len());
    for (i, r) in ranges.iter().enumerate() {
        let ignore_first = i > 0 && ed.row_of(ranges[i - 1].end()) == ed.row_of(r.start());
        cmds.push(line_comment_cmd(
            ed,
            *r,
            kind,
            ignore_first,
            lang.line_comment,
            lang.block_comment,
            (insert_space, ignore_empty, indent),
        ));
    }
    apply(ed, cmds)
}

/// `LineCommentCommand.getEditOperations` for one selection.
fn line_comment_cmd(
    ed: &Editor,
    sel: SelRange,
    kind: Kind,
    ignore_first: bool,
    token: Option<&'static str>,
    block: Option<(&'static str, &'static str)>,
    (insert_space, ignore_empty, indent): (bool, bool, usize),
) -> Cmd {
    let (s_row, e_row) = (ed.row_of(sel.start()), ed.row_of(sel.end()));
    let plain = |sel| Cmd {
        ops: Vec::new(),
        cursor: Cursor::Tracked {
            sel,
            move_end_down: false,
            delta: 0,
        },
    };
    // A one-line selection whose line belongs to the previous selection: VS Code emits a
    // no-op edit (the line break replaced by itself).
    if s_row == e_row && ignore_first {
        return plain(sel);
    }
    // `_moveEndPositionDown`: a selection ending at column 1 of a later line stops at the end
    // of the line before.
    let mut t = sel;
    let move_end_down = s_row < e_row && sel.end() == ed.line_start(e_row);
    if move_end_down {
        let end = ed.line_range(e_row - 1).end;
        t = if sel.is_reversed() {
            SelRange::new(end, sel.start())
        } else {
            SelRange::new(sel.start(), end)
        };
    }
    let Some(token) = token else {
        let (ops, added) = block.map_or((Vec::new(), false), |(start, end)| {
            block_fallback_ops(ed, &t, start, end, insert_space)
        });
        // `_executeBlockComment`: an added `start  end` puts the cursor after `start `.
        let delta = if added && ops.len() == 1 {
            block.map_or(0, |(s, _)| s.len() + 1)
        } else {
            0
        };
        return Cmd {
            ops,
            cursor: Cursor::Tracked {
                sel: t,
                move_end_down,
                delta,
            },
        };
    };
    let (start_row, end_row) = (ed.row_of(t.start()), ed.row_of(t.end()));
    let texts: Vec<String> = (start_row..=end_row).map(|r| ed.line_text(r)).collect();
    let (remove, lines) = analyze(
        &texts,
        kind,
        token,
        insert_space,
        ignore_empty,
        ignore_first,
    );
    let mut ops = Vec::new();
    if remove {
        for (row, (l, text)) in (start_row..).zip(lines.iter().zip(&texts)) {
            if !l.ignore {
                let at = ed.line_start(row);
                let s = l.offset.min(text.len());
                let e = (l.offset + l.len).min(text.len());
                ops.push((at + s..at + e, String::new()));
            }
        }
    } else {
        let lines = normalize_insertion_point(&texts, lines, indent);
        let text = if insert_space {
            format!("{token} ")
        } else {
            token.to_string()
        };
        for (row, l) in (start_row..).zip(&lines) {
            if !l.ignore {
                let at = ed.line_start(row) + l.offset;
                ops.push((at..at, text.clone()));
            }
        }
    }
    // `_executeLineComments`: an insert exactly at the head, at the end of its line, moves
    // the cursor after it (`_deltaColumn`).
    let head = t.head;
    let at_end = head == ed.line_range(ed.row_of(head)).end;
    let delta = ops
        .iter()
        .find(|(r, _)| r.is_empty() && r.start == head && at_end)
        .map_or(0, |(_, t)| t.len());
    Cmd {
        ops,
        cursor: Cursor::Tracked {
            sel: t,
            move_end_down,
            delta,
        },
    }
}

/// `_analyzeLines`: whether to remove, and per line whether it is ignored, the token's offset
/// and the length to remove (the token plus a following space with `insertSpace`).
fn analyze(
    texts: &[String],
    kind: Kind,
    token: &str,
    insert_space: bool,
    ignore_empty: bool,
    ignore_first: bool,
) -> (bool, Vec<Line>) {
    let mut all_empty = true;
    let mut remove = kind != Kind::Add;
    let mut lines = Vec::with_capacity(texts.len());
    for (i, text) in texts.iter().enumerate() {
        let mut l = Line {
            ignore: false,
            offset: 0,
            len: token.len(),
        };
        if i == 0 && ignore_first {
            l.ignore = true;
            lines.push(l);
            continue;
        }
        let Some(w) = first_non_ws(text) else {
            l.ignore = ignore_empty;
            l.offset = text.len();
            lines.push(l);
            continue;
        };
        all_empty = false;
        l.offset = w;
        if remove && !haystack_has_needle_at(text, token, w) {
            match kind {
                Kind::Toggle => remove = false,
                Kind::Add => {}
                Kind::Remove => l.ignore = true,
            }
        }
        if remove && insert_space && text.as_bytes().get(w + l.len) == Some(&b' ') {
            l.len += 1;
        }
        lines.push(l);
    }
    if kind == Kind::Toggle && all_empty {
        remove = false;
        for l in &mut lines {
            l.ignore = false;
        }
    }
    (remove, lines)
}

/// `_normalizeInsertionPoint`: every inserted token goes to the smallest visible column of
/// the lines, rounded down to a multiple of the indent size (WB `this._indentSize`, used for
/// the tab advance too).
fn normalize_insertion_point(texts: &[String], mut lines: Vec<Line>, indent: usize) -> Vec<Line> {
    let next = |col: usize, tab: bool| {
        if tab {
            col + (indent - col % indent)
        } else {
            col + 1
        }
    };
    let mut min = usize::MAX;
    for (l, text) in lines.iter().zip(texts) {
        if l.ignore {
            continue;
        }
        let bytes = text.as_bytes();
        let mut col = 0;
        for &b in &bytes[..l.offset] {
            if col >= min {
                break;
            }
            col = next(col, b == b'\t');
        }
        min = min.min(col);
    }
    if min == usize::MAX {
        return lines;
    }
    let min = min / indent * indent;
    for (l, text) in lines.iter_mut().zip(texts) {
        if l.ignore {
            continue;
        }
        let bytes = text.as_bytes();
        let (mut col, mut r) = (0, 0);
        while col < min && r < l.offset {
            col = next(col, bytes[r] == b'\t');
            r += 1;
        }
        l.offset = if col > min { r - 1 } else { r };
    }
    lines
}

/// `_attemptRemoveBlockComment` then the add of `_executeBlockComment` (Cmd+/ in a language
/// with only a block comment). `t` is the selection after `_moveEndPositionDown`. Columns
/// are bytes here, VS Code's are UTF-16 units; the tokens are ASCII, so the searches agree.
fn block_fallback_ops(
    ed: &Editor,
    t: &SelRange,
    start: &str,
    end: &str,
    insert_space: bool,
) -> (Vec<(Range<usize>, String)>, bool) {
    let (mut n, mut r) = (ed.row_of(t.start()), ed.row_of(t.end()));
    let s_col = t.start() - ed.line_start(n);
    let e_col = t.end() - ed.line_start(r);
    let line = |row: usize| ed.line_text(row);
    let first_col = first_non_ws(&line(n)).map_or(0, |w| w + 1);
    let a = end.len() + first_col.max(s_col + 1);
    let mut c = last_index_of(&line(n), start, a as isize - 1);
    let mut l = index_of(&line(r), end, e_col as isize - start.len() as isize);
    if let (Some(ci), None) = (c, l) {
        l = index_of(&line(n), end, (ci + start.len()) as isize);
        r = n;
    }
    if let (None, Some(li)) = (c, l) {
        c = last_index_of(&line(r), start, li as isize);
        n = r;
    }
    if t.is_empty() && (c.is_none() || l.is_none()) {
        c = index_of(&line(n), start, 0);
        if let Some(ci) = c {
            l = index_of(&line(n), end, (ci + start.len()) as isize);
        }
    }
    let (mut st, mut en) = (start.to_string(), end.to_string());
    if let Some(ci) = c
        && line(n).as_bytes().get(ci + start.len()) == Some(&b' ')
    {
        st.push(' ');
    }
    if let Some(li) = l
        && li > 0
        && line(r).as_bytes().get(li - 1) == Some(&b' ')
    {
        en.insert(0, ' ');
        l = Some(li - 1);
    }
    if let (Some(ci), Some(li)) = (c, l) {
        let inner_start = ed.line_start(n) + ci + st.len();
        let inner_end = ed.line_start(r) + li;
        return (
            remove_block_ops(inner_start, inner_end, st.len(), en.len()),
            false,
        );
    }
    let row = ed.row_of(t.start());
    let text = line(row);
    if t.is_empty() {
        let at = ed.line_start(row) + first_non_ws(&text).unwrap_or(text.len());
        let end_at = ed.line_start(row) + text.len();
        (add_block_ops(at..end_at, start, end, insert_space), true)
    } else {
        // `getLineFirstNonWhitespaceColumn` is 0 on a blank line, which validates to 1.
        let at = ed.line_start(row) + first_non_ws(&text).unwrap_or(0);
        let end_at = ed.line_range(ed.row_of(t.end())).end;
        (add_block_ops(at..end_at, start, end, insert_space), true)
    }
}

/// `_createRemoveBlockCommentOperations`: `inner` is the text between the tokens (and the
/// spaces removed with them).
fn remove_block_ops(
    inner_start: usize,
    inner_end: usize,
    start_len: usize,
    end_len: usize,
) -> Vec<(Range<usize>, String)> {
    if inner_start >= inner_end {
        vec![(
            inner_start - start_len..inner_start + end_len,
            String::new(),
        )]
    } else {
        vec![
            (inner_start - start_len..inner_start, String::new()),
            (inner_end..inner_end + end_len, String::new()),
        ]
    }
}

/// `_createAddBlockCommentOperations`: an empty range gets `start + "  " + end` (two spaces
/// whatever `insertSpace` says); otherwise the tokens go around it.
fn add_block_ops(
    range: Range<usize>,
    start: &str,
    end: &str,
    insert_space: bool,
) -> Vec<(Range<usize>, String)> {
    let sp = if insert_space { " " } else { "" };
    if range.is_empty() {
        vec![(range, format!("{start}  {end}"))]
    } else {
        vec![
            (range.start..range.start, format!("{start}{sp}")),
            (range.end..range.end, format!("{sp}{end}")),
        ]
    }
}

/// `editor.action.blockComment`: one `BlockCommentCommand` per selection.
pub fn toggle_block_comment(ed: &mut Editor, _: &Args) -> R {
    let Some((start, end)) = ed.language().block_comment else {
        return Ok(());
    };
    let insert_space = ed.options.comments_insert_space;
    let ranges = ed.selections.ranges().to_vec();
    let cmds = ranges
        .iter()
        .map(|sel| {
            let ops = block_comment_ops(ed, sel, start, end, insert_space);
            let used_end = (ops.len() == 1 && !ops[0].1.is_empty()).then_some(end.len());
            Cmd {
                ops,
                cursor: Cursor::Inverse {
                    sel: *sel,
                    used_end,
                },
            }
        })
        .collect();
    apply(ed, cmds)
}

/// `BZ._createOperationsForBlockComment`.
fn block_comment_ops(
    ed: &Editor,
    sel: &SelRange,
    start: &str,
    end: &str,
    insert_space: bool,
) -> Vec<(Range<usize>, String)> {
    let (a, l) = (ed.row_of(sel.start()), ed.row_of(sel.end()));
    let (p, h) = (ed.line_text(a), ed.line_text(l));
    let c = sel.start() - ed.line_start(a) + 1;
    let u = sel.end() - ed.line_start(l) + 1;
    let mut g = last_index_of(&p, start, (c - 1 + start.len()) as isize);
    let mut f = index_of(&h, end, u as isize - 1 - end.len() as isize);
    if let (Some(gi), Some(fi)) = (g, f) {
        let after = gi + start.len();
        let cancels = if a == l {
            // JS `substring` swaps reversed bounds.
            let (x, y) = (after.min(fi), after.max(fi));
            p[x..y].contains(end)
        } else {
            p[after.min(p.len())..].contains(end) || h[..fi].contains(end)
        };
        if cancels {
            g = None;
            f = None;
        }
    }
    if let (Some(gi), Some(fi)) = (g, f) {
        let (mut st, mut en, mut fi) = (start.to_string(), end.to_string(), fi);
        if insert_space && gi + start.len() < p.len() && p.as_bytes()[gi + start.len()] == b' ' {
            st.push(' ');
        }
        if insert_space && fi > 0 && h.as_bytes()[fi - 1] == b' ' {
            en.insert(0, ' ');
            fi -= 1;
        }
        let inner_start = ed.line_start(a) + gi + st.len();
        let inner_end = ed.line_start(l) + fi;
        // A reversed inner range (tokens overlapping) is treated as empty, as a `Range`
        // normalizes it.
        return remove_block_ops(
            inner_start.min(inner_end.max(inner_start)),
            inner_end.max(inner_start),
            st.len(),
            en.len(),
        );
    }
    add_block_ops(sel.range(), start, end, insert_space)
}

/// `executeCommands` for the per-selection commands, then each command's
/// `computeCursorState`; one undo step (`pushUndoStop` before and after).
fn apply(ed: &mut Editor, cmds: Vec<Cmd>) -> R {
    let primary = ed.selections.primary_index();
    let mut ops = Vec::new();
    for (i, cmd) in cmds.iter().enumerate() {
        for (minor, (range, text)) in cmd.ops.iter().enumerate() {
            ops.push(Op {
                major: multi_edit::vs_index(i, primary),
                minor,
                range: range.clone(),
                text: text.clone(),
            });
        }
    }
    // The model validates every range (clamped to the text, on char boundaries).
    let rope = ed.rope();
    for op in &mut ops {
        let len = rope.len_bytes();
        let s = rope.clip(op.range.start.min(len), nv_text::Bias::Left);
        let e = rope
            .clip(op.range.end.min(len), nv_text::Bias::Right)
            .max(s);
        op.range = s..e;
    }
    let Some((kept, losers)) = multi_edit::drop_losers(ops) else {
        return Ok(());
    };
    if kept.is_empty() {
        return Ok(());
    }
    let spans = multi_edit::spans(&kept);
    let starts = multi_edit::new_starts(&kept);
    let old = ed.rope();
    let edits = multi_edit::edits(&kept);
    own_undo_step(ed, |ed| {
        ed.edit_then_select(&edits, UndoGroup::Break, |rope, _| {
            let mut ranges = Vec::new();
            let mut new_primary = 0;
            for (i, cmd) in cmds.iter().enumerate() {
                let major = multi_edit::vs_index(i, primary);
                if losers.contains(&major) {
                    continue;
                }
                if i == primary {
                    new_primary = ranges.len();
                }
                let mine: Vec<usize> = (0..kept.len())
                    .filter(|&k| kept[k].major == major)
                    .collect();
                ranges.push(cursor_after(
                    &old,
                    rope,
                    &spans,
                    &kept,
                    &starts,
                    &mine,
                    &cmd.cursor,
                ));
            }
            Selections::from_ranges(ranges, new_primary)
        })
    })
}

/// One command's `computeCursorState`.
fn cursor_after(
    old: &Rope,
    new: &Rope,
    spans: &[(Range<usize>, usize)],
    kept: &[Op],
    starts: &[usize],
    mine: &[usize],
    cursor: &Cursor,
) -> SelRange {
    match cursor {
        Cursor::Tracked {
            sel,
            move_end_down,
            delta,
        } => {
            let at_end = sel.head == old.line_range(old.byte_to_line(sel.head)).end;
            let stick = multi_edit::selection_stick(sel.is_empty(), at_end);
            let r = multi_edit::track(spans, sel.start(), sel.end(), stick);
            let (mut s, mut e) = (r.start, r.end);
            if *move_end_down {
                let row = new.byte_to_line(e) + 1;
                e = if row < new.len_lines() {
                    new.line_to_byte(row)
                } else {
                    new.len_bytes()
                };
            }
            let shift = |o: usize| {
                let end = new.line_range(new.byte_to_line(o)).end;
                new.clip((o + delta).min(end.max(o)), nv_text::Bias::Left)
            };
            if *delta > 0 {
                s = shift(s);
                e = shift(e);
            }
            if sel.is_reversed() {
                SelRange::new(e, s)
            } else {
                SelRange::new(s, e)
            }
        }
        Cursor::Inverse { sel, used_end } => {
            // The inverse of an insert covers the inserted text; of a delete, the empty point.
            let inv = |k: usize| starts[k]..starts[k] + kept[k].text.len();
            match mine {
                [a, b, ..] => SelRange::new(inv(*a).end, inv(*b).start),
                [a] => {
                    let back = used_end.map_or(0, |n| n + 1);
                    SelRange::cursor(inv(*a).end.saturating_sub(back))
                }
                // No operation of its own: VS Code keeps the selection as it was.
                [] => {
                    let r = multi_edit::track(spans, sel.start(), sel.end(), Stick::NeverGrows);
                    if sel.is_reversed() {
                        SelRange::new(r.end, r.start)
                    } else {
                        SelRange::new(r.start, r.end)
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_needle_compare_ignores_ascii_case() {
        assert!(haystack_has_needle_at("REM x", "rem", 0));
        assert!(!haystack_has_needle_at("remx", "rem", 3));
        assert!(!haystack_has_needle_at("a", "rem", 0));
    }

    #[test]
    fn js_searches_clamp_like_the_bundle() {
        assert_eq!(last_index_of("a/*b/*", "/*", 3), Some(1));
        assert_eq!(last_index_of("a/*", "/*", -4), None);
        assert_eq!(index_of("/* */", "*/", -2), Some(3));
        assert_eq!(index_of("ab", "*/", 9), None);
    }
}
