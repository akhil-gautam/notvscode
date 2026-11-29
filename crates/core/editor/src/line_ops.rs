//! Line commands, ported from VS Code 1.143.0 `linesOperations` (offsets into the workbench
//! bundle, 1.141.0 in brackets where they differ):
//!
//! - `editor.action.joinLines` (`C7i`, WB 3102942): `executeEdits`.
//! - `editor.action.sortLinesAscending` / `Descending` (`m7i` / `g7i`, base `nXt` WB 3094849;
//!   command `N1e`, WB 3090732): `executeCommands`, one `N1e` per selection.
//! - `editor.action.reverseLines` (`v7i`, WB 3096102): `executeEdits`.
//! - `editor.action.removeDuplicateLines` (`f7i`, WB 3095197): `executeEdits`.
//! - `editor.action.duplicateSelection` (`u7i`, WB 3092928): `executeCommands`, a
//!   `CopyLinesCommand` (`JSt`) per cursor and an insert that selects its text (`Vjt`) per
//!   selection.
//!
//! Trim Trailing Whitespace is `indentation_actions::trim_trailing_whitespace`.
//!
//! `executeEdits` changes nothing when two edits overlap ([`multi_edit::overlapping`]);
//! `executeCommands` drops the later selection's command ([`multi_edit::execute_commands`]).
//! VS Code joins the lines with `"\n"` and the model turns that into the document's line
//! ending, so the edits here use `Editor::eol` (pre-audit T10-18). Columns of the selections
//! VS Code computes are UTF-16 columns, resolved in the new text and clamped like
//! `validatePosition`.
use crate::editing::own_undo_step;
use crate::lines::{utf16_len, utf16_to_byte_col};
use crate::multi_edit::{self, Op, Stick};
use crate::{Editor, EditorError};
use nv_command::Args;
use nv_text::{Rope, SelRange, Selections, UndoGroup};
use std::cmp::Ordering;
use std::collections::HashSet;
use std::ops::Range;

type R = Result<(), EditorError>;

/// A position as VS Code computes it: row and UTF-16 column, both 0-based; the column may be
/// negative or past the line end until it is resolved.
type Pos = (usize, isize);

/// A selection as VS Code computes it: anchor and head.
type Sel = (Pos, Pos);

fn pos_of(rope: &Rope, offset: usize) -> Pos {
    let row = rope.byte_to_line(offset);
    let start = rope.line_range(row).start;
    (row, utf16_len(&rope.slice(start..offset)) as isize)
}

fn sel_of(rope: &Rope, s: &SelRange) -> Sel {
    (pos_of(rope, s.anchor), pos_of(rope, s.head))
}

/// `validatePosition`: the row is clamped to the last row, the column to the row.
fn resolve(rope: &Rope, (row, col): Pos) -> usize {
    let row = row.min(rope.len_lines() - 1);
    let range = rope.line_range(row);
    let line = rope.line_text(row);
    range.start + utf16_to_byte_col(&line, col.max(0) as usize)
}

fn resolve_sel(rope: &Rope, (anchor, head): Sel) -> SelRange {
    SelRange::new(resolve(rope, anchor), resolve(rope, head))
}

/// `executeEdits(edits, cursorState)` with the cursor state given: nothing when two edits
/// overlap; otherwise the edits as one undo step (edits that leave their text as it is are
/// skipped) and the selections set, `sels[primary]` primary, even when nothing changed.
fn execute_edits(
    ed: &mut Editor,
    edits: Vec<(Range<usize>, String)>,
    sels: Vec<Sel>,
    primary: usize,
) -> R {
    let ranges: Vec<Range<usize>> = edits.iter().map(|(r, _)| r.clone()).collect();
    if multi_edit::overlapping(&ranges) {
        return Ok(());
    }
    let rope = ed.rope();
    let mut edits: Vec<(Range<usize>, String)> = edits
        .into_iter()
        .filter(|(r, t)| rope.slice(r.clone()) != t.as_str())
        .collect();
    edits.sort_by_key(|(r, _)| (r.start, r.end));
    let select = move |new: &Rope| {
        let ranges = sels.iter().map(|s| resolve_sel(new, *s)).collect();
        Selections::from_ranges(ranges, primary)
    };
    if edits.is_empty() {
        let selections = select(&rope);
        ed.set_selections(selections);
        return Ok(());
    }
    own_undo_step(ed, |ed| {
        ed.edit_then_select(&edits, UndoGroup::Break, |new, _| select(new))
    })
}

/// Row `row` without its line break (`getLineContent`).
fn line(rope: &Rope, row: usize) -> String {
    rope.line_text(row).into_owned()
}

/// The range of rows `start..=end` without the last row's line break.
fn rows_range(rope: &Rope, start: usize, end: usize) -> Range<usize> {
    rope.line_range(start).start..rope.line_range(end).end
}

/// VS Code's stand-in for a single single-line selection: the whole document.
fn stand_in(ed: &Editor, rope: &Rope) -> Option<SelRange> {
    let sels = ed.selections.ranges();
    (sels.len() == 1 && rope.byte_to_line(sels[0].start()) == rope.byte_to_line(sels[0].end()))
        .then(|| SelRange::new(0, rope.len_bytes()))
}

// ---- joinLines ---------------------------------------------------------------------------

/// JavaScript's `\s` (with `﻿` and `\xA0`, which it already holds): Unicode White_Space
/// and the line terminators, without U+0085.
fn js_space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

/// `editor.action.joinLines` (Ctrl+J). The selections, sorted, fold into groups: an empty one
/// gives way to a later one on its line (which then becomes the primary if it was) or joins a
/// later one on the next line; a non-empty one absorbs later ones starting on its last line.
/// Each group joins its lines (an empty or single-line group with the next line), dropping each
/// joined line's indentation and putting one space between, or none after an empty line or
/// trailing whitespace (collapsed to one space). The group whose range meets the old primary
/// gives the primary (pre-audit T10-05); on the last line a group replaces the line with
/// itself and moves an empty cursor to its end (T10-04).
pub(crate) fn join_lines(ed: &mut Editor, _: &Args) -> R {
    if ed.options.read_only {
        return Ok(());
    }
    let rope = ed.rope();
    let row = |o: usize| rope.byte_to_line(o);
    let sels: Vec<SelRange> = ed.selections.ranges().to_vec();
    let mut primary = *ed.selections.primary();
    let mut groups: Vec<SelRange> = Vec::new();
    let mut h = sels[0];
    for &g in &sels[1..] {
        let (h_end, g_start) = (row(h.end()), row(g.start()));
        if h.is_empty() {
            if h_end == g_start {
                if h == primary {
                    primary = g;
                }
                h = g;
            } else if g_start > h_end + 1 {
                groups.push(h);
                h = g;
            } else {
                h = SelRange::new(h.start(), g.end());
            }
        } else if g_start > h_end {
            groups.push(h);
            h = g;
        } else {
            h = SelRange::new(h.start(), g.end());
        }
    }
    groups.push(h);

    let lines = rope.len_lines();
    let mut edits = Vec::new();
    let mut others: Vec<Sel> = Vec::new();
    let mut first: Sel = sel_of(&rope, &primary);
    let mut p = 0;
    for f in &groups {
        let v = row(f.start());
        let end_row = row(f.end());
        let y = if f.is_empty() || v == end_row {
            if v + 1 < lines { v + 1 } else { v }
        } else {
            end_row
        };
        let mut k = line(&rope, v);
        // S: the UTF-16 length of what the last joined line added.
        let mut added = 0;
        for r in v + 1..=y {
            let n = line(&rope, r);
            match n.find(|c| c != ' ' && c != '\t') {
                Some(indent) => {
                    let mut space = !k.is_empty();
                    if space && (k.ends_with(' ') || k.ends_with('\t')) {
                        space = false;
                        let kept = k.trim_end_matches(js_space).len();
                        k.truncate(kept);
                        k.push(' ');
                    }
                    let z = &n[indent..];
                    if space {
                        k.push(' ');
                    }
                    k.push_str(z);
                    added = utf16_len(z) + usize::from(space);
                }
                None => added = 0,
            }
        }
        let t = rows_range(&rope, v, y);
        if !t.is_empty() {
            let k16 = utf16_len(&k) as isize;
            let (start, end) = (pos_of(&rope, f.start()), pos_of(&rope, f.end()));
            let r = if f.is_empty() {
                let at = (v - p, k16 - added as isize);
                (at, at)
            } else if v == end_row {
                ((start.0 - p, start.1), (end.0 - p, end.1))
            } else {
                // C = getLineLength(end) - endColumn: the end keeps its distance to the end.
                let after = utf16_len(&line(&rope, end_row)) as isize - end.1;
                ((start.0 - p, start.1), (v - p, k16 - after))
            };
            edits.push((t.clone(), k));
            // `Range.intersectRanges(T, primary) !== null`: touching counts.
            if t.start <= primary.end() && primary.start() <= t.end {
                first = r;
            } else {
                others.push(r);
            }
        }
        p += y - v;
    }
    let mut sels = vec![first];
    sels.extend(others);
    execute_edits(ed, edits, sels, 0)
}

// ---- sortLines -----------------------------------------------------------------------------

/// One collation element: primary (script group and letter), secondary (accent) and tertiary
/// (case) weights.
#[derive(Clone, Copy)]
struct Element {
    primary: u32,
    secondary: u8,
    tertiary: u8,
}

/// The order of the ASCII punctuation and symbols in the root collation.
const PUNCTUATION: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";

/// The whitespace in collation order; the other White_Space chars come after them.
const WHITESPACE: &str = "\t\n\u{b}\u{c}\r ";

const GROUP_SPACE: u32 = 1 << 24;
const GROUP_PUNCTUATION: u32 = 2 << 24;
const GROUP_DIGIT: u32 = 3 << 24;
const GROUP_LETTER: u32 = 4 << 24;
const GROUP_OTHER: u32 = 5 << 24;

/// The Latin-1 letters U+00E0..=U+00FF (lower case): base letters and accent.
/// Accents: 1 acute, 2 grave, 3 circumflex, 4 ring, 5 diaeresis, 6 tilde, 7 cedilla,
/// 8 stroke, 9 ligature or expansion.
const LATIN1: [(&str, u8); 32] = [
    ("a", 2),
    ("a", 1),
    ("a", 3),
    ("a", 6),
    ("a", 5),
    ("a", 4),
    ("ae", 9),
    ("c", 7),
    ("e", 2),
    ("e", 1),
    ("e", 3),
    ("e", 5),
    ("i", 2),
    ("i", 1),
    ("i", 3),
    ("i", 5),
    ("d", 8),
    ("n", 6),
    ("o", 2),
    ("o", 1),
    ("o", 3),
    ("o", 6),
    ("o", 5),
    ("", 0), // U+00F7 DIVISION SIGN is not a letter.
    ("o", 8),
    ("u", 2),
    ("u", 1),
    ("u", 3),
    ("u", 5),
    ("y", 1),
    ("th", 9),
    ("y", 5),
];

fn letter(base: char, secondary: u8, upper: bool) -> Element {
    Element {
        primary: GROUP_LETTER | (base as u32 - 'a' as u32),
        secondary,
        tertiary: u8::from(upper),
    }
}

/// Is `c` ignorable at every level (the C0 controls but TAB, LF, VT, FF and CR, DEL, the C1
/// controls but NEL, and SOFT HYPHEN; pre-audit T10-08)?
fn ignorable(c: char) -> bool {
    matches!(c, '\0'..='\u{8}' | '\u{e}'..='\u{1f}' | '\u{7f}'..='\u{84}' | '\u{86}'..='\u{9f}' | '\u{ad}')
}

fn elements(c: char, out: &mut Vec<Element>) {
    if ignorable(c) {
        return;
    }
    let u = c as u32;
    if c.is_ascii_alphabetic() {
        out.push(letter(c.to_ascii_lowercase(), 0, c.is_ascii_uppercase()));
        return;
    }
    if c.is_ascii_digit() {
        out.push(Element {
            primary: GROUP_DIGIT | (u - '0' as u32),
            secondary: 0,
            tertiary: 0,
        });
        return;
    }
    if let Some(i) = PUNCTUATION.find(c) {
        out.push(Element {
            primary: GROUP_PUNCTUATION | i as u32,
            secondary: 0,
            tertiary: 0,
        });
        return;
    }
    if let Some(i) = WHITESPACE.find(c) {
        out.push(Element {
            primary: GROUP_SPACE | i as u32,
            secondary: 0,
            tertiary: 0,
        });
        return;
    }
    if c.is_whitespace() {
        out.push(Element {
            primary: GROUP_SPACE | (WHITESPACE.len() as u32 + u),
            secondary: 0,
            tertiary: 0,
        });
        return;
    }
    let latin1 = match u {
        0xdf => Some(("ss", 9, false)),
        0xc0..=0xde if u != 0xd7 => Some((
            LATIN1[(u - 0xc0) as usize].0,
            LATIN1[(u - 0xc0) as usize].1,
            true,
        )),
        0xe0..=0xff if u != 0xf7 => Some((
            LATIN1[(u - 0xe0) as usize].0,
            LATIN1[(u - 0xe0) as usize].1,
            false,
        )),
        _ => None,
    };
    if let Some((base, accent, upper)) = latin1 {
        for (j, b) in base.chars().enumerate() {
            out.push(letter(b, if j == 0 { accent } else { 0 }, upper));
        }
        return;
    }
    let lower = c.to_lowercase().next().unwrap_or(c);
    out.push(Element {
        primary: GROUP_OTHER | lower as u32,
        secondary: 0,
        tertiary: u8::from(lower != c),
    });
}

/// A line's sort key: its primary, then secondary, then tertiary weights.
type Key = (Vec<u32>, Vec<u8>, Vec<u8>);

fn key(s: &str) -> Key {
    let mut els = Vec::new();
    for c in s.chars() {
        elements(c, &mut els);
    }
    (
        els.iter().map(|e| e.primary).collect(),
        els.iter().map(|e| e.secondary).collect(),
        els.iter().map(|e| e.tertiary).collect(),
    )
}

/// The order of `Intl.Collator()` (`zc.Collator()`, WB 507548: the display language,
/// sensitivity variant, not numeric) as far as a fixed table goes. Deviation (plan): the CLDR
/// root order, approximated: ignorable controls (pre-audit T10-08), whitespace, ASCII
/// punctuation and symbols, digits one by one, letters (case-insensitive first, then accents,
/// then lower case before upper case; Latin-1 letters fold to their base letters), then
/// everything else by its lower-case scalar. Language tailorings are not applied.
pub fn collate(a: &str, b: &str) -> Ordering {
    key(a).cmp(&key(b))
}

/// `N1e.getSortData`: the rows a selection sorts and their new text, or `None` when it cannot
/// run (`canRun`: fewer than two rows, or sorting changes nothing). A column-0 end drops its
/// row even for a single-line selection (pre-audit T10-07). Each key is built once (R5).
fn sorted_rows(
    rope: &Rope,
    sel: &SelRange,
    descending: bool,
    eol: &str,
) -> Option<(Range<usize>, String)> {
    let start = rope.byte_to_line(sel.start());
    let mut end = rope.byte_to_line(sel.end());
    if sel.end() == rope.line_range(end).start {
        end = end.checked_sub(1)?;
    }
    if start >= end {
        return None;
    }
    let before: Vec<String> = (start..=end).map(|r| line(rope, r)).collect();
    let mut keyed: Vec<(Key, usize)> = before.iter().map(|l| key(l)).zip(0..).collect();
    keyed.sort_by(|a, b| a.0.cmp(&b.0));
    let mut after: Vec<&str> = keyed.iter().map(|(_, j)| before[*j].as_str()).collect();
    if descending {
        after.reverse();
    }
    if after.iter().zip(&before).all(|(a, b)| *a == b.as_str()) {
        return None;
    }
    Some((rows_range(rope, start, end), after.join(eol)))
}

/// `nXt.run`: one sort command per selection (or for the whole document, standing in for a
/// single single-line selection); if any cannot run, nothing happens. Each selection is
/// tracked through the edit.
fn sort_lines(ed: &mut Editor, descending: bool) -> R {
    if ed.options.read_only {
        return Ok(());
    }
    let rope = ed.rope();
    let eol = ed.eol();
    let primary = ed.selections.primary_index();
    let sels: Vec<SelRange> = match stand_in(ed, &rope) {
        Some(all) => vec![all],
        None => ed.selections.ranges().to_vec(),
    };
    let mut ops = Vec::new();
    let mut commands = Vec::new();
    for (i, sel) in sels.iter().enumerate() {
        let Some((range, text)) = sorted_rows(&rope, sel, descending, eol) else {
            return Ok(());
        };
        let major = multi_edit::vs_index(i, primary.min(sels.len() - 1));
        ops.push(Op {
            major,
            minor: 0,
            range,
            text,
        });
        commands.push(Some(major));
    }
    multi_edit::execute_commands(ed, ops, &commands, |applied, i, _| {
        applied.track_selection(&sels[i])
    })
}

pub(crate) fn sort_lines_ascending(ed: &mut Editor, _: &Args) -> R {
    sort_lines(ed, false)
}

pub(crate) fn sort_lines_descending(ed: &mut Editor, _: &Args) -> R {
    sort_lines(ed, true)
}

// ---- reverseLines --------------------------------------------------------------------------

/// `editor.action.reverseLines`: each selection's rows (the whole document for a single
/// single-line selection) in reverse order; a column-0 end of a multi-line selection drops its
/// row (pre-audit T10-07), and so does an empty last row of the document. Every selection
/// moves to its mirrored rows and keeps its columns; the selections are set even when nothing
/// changes (T10-10).
///
/// Deviation: when the range is only the empty last row, VS Code's range turns around and
/// duplicates the row before it; here that selection's rows stay as they are.
pub(crate) fn reverse_lines(ed: &mut Editor, _: &Args) -> R {
    if ed.options.read_only {
        return Ok(());
    }
    let rope = ed.rope();
    let eol = ed.eol();
    let last = rope.len_lines() - 1;
    let primary = ed.selections.primary_index();
    let originals: Vec<SelRange> = ed.selections.ranges().to_vec();
    let whole = stand_in(ed, &rope);
    let mut edits = Vec::new();
    let mut sels = Vec::new();
    for u in &originals {
        let l = whole.unwrap_or(*u);
        let start = rope.byte_to_line(l.start());
        let mut end = rope.byte_to_line(l.end());
        if start < end && l.end() == rope.line_range(end).start {
            end -= 1;
        }
        let mut mirror: Option<(usize, usize)> = Some((start, end));
        if end == last && rope.line_range(end).is_empty() {
            mirror = (end > start).then(|| (start, end - 1));
        }
        if let Some((start, end)) = mirror {
            let text: Vec<String> = (start..=end).rev().map(|r| line(&rope, r)).collect();
            edits.push((rows_range(&rope, start, end), text.join(eol)));
        }
        let v = |row: usize| match mirror {
            Some((start, end)) if row <= end => end - row + start,
            _ => row,
        };
        let (anchor, head) = sel_of(&rope, u);
        let head = (v(head.0), head.1);
        sels.push(if u.is_empty() {
            (head, head)
        } else {
            ((v(anchor.0), anchor.1), head)
        });
    }
    execute_edits(ed, edits, sels, primary)
}

// ---- removeDuplicateLines ------------------------------------------------------------------

/// `editor.action.removeDuplicateLines`: within each selection's rows (end row included even
/// at column 0; the whole document for a single single-line selection), only the first of equal
/// rows stays. Each selection becomes its kept rows; the stand-in instead leaves the cursors to
/// their markers (AlwaysGrows; pre-audit T10-12). Nothing happens in an empty document.
///
/// Deviation: VS Code shifts each new selection by the rows removed before it in
/// `getSelections()` order (primary first); here in document order.
pub(crate) fn remove_duplicate_lines(ed: &mut Editor, _: &Args) -> R {
    if ed.options.read_only {
        return Ok(());
    }
    let rope = ed.rope();
    if rope.len_bytes() == 0 {
        return Ok(());
    }
    let eol = ed.eol();
    let primary = ed.selections.primary_index();
    let originals: Vec<SelRange> = ed.selections.ranges().to_vec();
    let whole = stand_in(ed, &rope);
    let sels: Vec<SelRange> = whole.map_or_else(|| originals.clone(), |w| vec![w]);
    let mut edits = Vec::new();
    let mut new_sels = Vec::new();
    let mut removed = 0;
    for l in &sels {
        let start = rope.byte_to_line(l.start());
        let end = rope.byte_to_line(l.end());
        let mut seen = HashSet::new();
        let mut kept: Vec<String> = Vec::new();
        for r in start..=end {
            let text = line(&rope, r);
            if seen.insert(text.clone()) {
                kept.push(text);
            }
        }
        let g = start - removed;
        let last = utf16_len(kept.last().map_or("", String::as_str)) as isize;
        new_sels.push(((g, 0), (g + kept.len() - 1, last)));
        removed += end - start + 1 - kept.len();
        edits.push((rows_range(&rope, start, end), kept.join(eol)));
    }
    if whole.is_none() {
        return execute_edits(ed, edits, new_sels, primary);
    }
    let ranges: Vec<Range<usize>> = edits.iter().map(|(r, _)| r.clone()).collect();
    if multi_edit::overlapping(&ranges) {
        return Ok(());
    }
    let edits: Vec<(Range<usize>, String)> = edits
        .into_iter()
        .filter(|(r, t)| rope.slice(r.clone()) != t.as_str())
        .collect();
    let spans: Vec<(Range<usize>, usize)> =
        edits.iter().map(|(r, t)| (r.clone(), t.len())).collect();
    own_undo_step(ed, |ed| {
        ed.edit_then_select(&edits, UndoGroup::Break, |_, _| {
            let ranges = originals
                .iter()
                .map(|s| multi_edit::track_with(&spans, s, Stick::AlwaysGrows))
                .collect();
            Selections::from_ranges(ranges, primary)
        })
    })
}

// ---- duplicateSelection --------------------------------------------------------------------

/// `editor.action.duplicateSelection`: a cursor copies its row above itself (`JSt`, copying
/// down: the row and a line break inserted at the row start; the cursor is tracked, and moves
/// to the next row start when the row is empty), with no grouping of cursors on one row
/// (pre-audit T10-13); a selection inserts its text after itself and selects the copy forward
/// (`Vjt`). Inserts at one point do not conflict.
pub(crate) fn duplicate_selection(ed: &mut Editor, _: &Args) -> R {
    if ed.options.read_only {
        return Ok(());
    }
    let rope = ed.rope();
    let eol = ed.eol();
    let primary = ed.selections.primary_index();
    let sels: Vec<SelRange> = ed.selections.ranges().to_vec();
    let mut ops = Vec::new();
    let mut commands = Vec::new();
    // Per selection: is it a cursor on an empty row (`_startLineNumberDelta`)?
    let mut empty_rows = Vec::new();
    for (i, s) in sels.iter().enumerate() {
        let major = multi_edit::vs_index(i, primary);
        let (range, text) = if s.is_empty() {
            let row = rope.byte_to_line(s.head);
            let text = line(&rope, row);
            empty_rows.push(text.is_empty());
            let at = rope.line_range(row).start;
            (at..at, text + eol)
        } else {
            empty_rows.push(false);
            (s.end()..s.end(), rope.slice(s.range()).into_owned())
        };
        ops.push(Op {
            major,
            minor: 0,
            range,
            text,
        });
        commands.push(Some(major));
    }
    multi_edit::execute_commands(ed, ops, &commands, |applied, i, major| {
        let s = &sels[i];
        if !s.is_empty() {
            let inverse = applied.inverse(applied.of(major)[0]);
            return SelRange::new(inverse.start, inverse.end);
        }
        let t = applied.track_selection(s);
        if !empty_rows[i] {
            return t;
        }
        let row = (applied.new.byte_to_line(t.head) + 1).min(applied.new.len_lines() - 1);
        SelRange::cursor(applied.new.line_range(row).start)
    })
}
