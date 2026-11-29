//! Select all, Cmd+D and Select All Occurrences, add cursor above/below, Escape.
use crate::{Editor, EditorError, editor::FindSession, movement, search, words};
use nv_command::Args;
use nv_text::{SelRange, Selections};
use std::ops::Range;

type R = Result<(), EditorError>;

/// VS Code's `findMatches` limit.
const MATCH_LIMIT: usize = 1 << 30;

pub fn select_all(ed: &mut Editor, _: &Args) -> R {
    ed.selections = Selections::single(SelRange::new(0, ed.rope().len_bytes()));
    Ok(())
}

/// The word at `offset` (VS Code `getConfiguredWordAtPosition`).
pub(crate) fn word_at(ed: &Editor, offset: usize) -> Option<Range<usize>> {
    let row = ed.row_of(offset);
    let start = ed.line_start(row);
    let seps = &ed.options.word_separators;
    words::word_at(&ed.line_text(row), offset - start, seps).map(|w| start + w.start..start + w.end)
}

/// VS Code `MultiCursorSession.create`: a single empty selection searches its word whole-word
/// and case-sensitively, and that word is the first match; otherwise the primary selection's
/// text is searched with the find widget's options (off: we have no find widget yet).
pub(crate) fn begin_session(ed: &mut Editor) -> bool {
    if ed.find_session.is_some() {
        return true;
    }
    let single_empty = ed.selections.len() == 1 && ed.selections.primary().is_empty();
    let primary = *ed.selections.primary();
    let (search, current_match) = if primary.is_empty() {
        let Some(word) = word_at(ed, primary.head) else {
            return false;
        };
        (ed.rope().slice(word.clone()).into_owned(), Some(word))
    } else {
        (ed.rope().slice(primary.range()).into_owned(), None)
    };
    ed.find_session = Some(FindSession {
        search,
        whole_word: single_empty,
        match_case: single_empty,
        current_match,
        last: last_selection(&ed.selections),
    });
    true
}

/// VS Code searches after its last selection, the one added last. Our selections are kept
/// in document order, so outside a session that is the last one that is not the primary.
pub(crate) fn last_selection(selections: &Selections) -> Range<usize> {
    let primary = selections.primary_index();
    selections
        .ranges()
        .iter()
        .enumerate()
        .rev()
        .find(|(i, _)| *i != primary || selections.len() == 1)
        .map(|(_, r)| r.range())
        .unwrap_or(0..0)
}

/// VS Code `isValidMatch` with the word separators: no word char right outside the match.
pub(crate) fn is_whole_word(ed: &Editor, m: &Range<usize>) -> bool {
    let seps = &ed.options.word_separators;
    let edge =
        |c: Option<char>| c.is_none_or(|c| words::classify(c, seps) != words::CharClass::Regular);
    edge(ed.char_before(m.start)) && edge(ed.char_after(m.end))
}

pub(crate) fn find(ed: &Editor, range: Range<usize>, limit: usize) -> Vec<Range<usize>> {
    let Some(session) = &ed.find_session else {
        return Vec::new();
    };
    search::find(
        &ed.rope(),
        range,
        &session.search,
        session.match_case,
        limit,
        |m| !session.whole_word || is_whole_word(ed, &m),
    )
}

/// Cmd+D (VS Code `MultiCursorController.addSelectionToNextFindMatch`). Without a session,
/// several selections that do not all hold the same text are each expanded to their word and
/// nothing is added. Otherwise the session's next match after its last one (wrapping) is
/// added; the primary stays where it is. A match that is already selected changes nothing.
pub fn add_selection_to_next_find_match(ed: &mut Editor, _: &Args) -> R {
    if ed.find_session.is_none() && ed.selections.len() > 1 && !same_text(ed) {
        let ranges = ed
            .selections
            .ranges()
            .iter()
            .map(|r| match word_at(ed, r.head).filter(|_| r.is_empty()) {
                Some(w) => SelRange::new(w.start, w.end),
                None => *r,
            })
            .collect();
        ed.selections = Selections::from_ranges(ranges, ed.selections.primary_index());
        return Ok(());
    }
    if !begin_session(ed) {
        return Ok(());
    }
    let next = match ed
        .find_session
        .as_mut()
        .and_then(|s| s.current_match.take())
    {
        Some(m) => Some(m),
        None => {
            let from = ed.find_session.as_ref().map_or(0, |s| s.last.end);
            let len = ed.rope().len_bytes();
            find(ed, from..len, 1)
                .pop()
                .or_else(|| find(ed, 0..len, 1).pop())
        }
    };
    let Some(m) = next else {
        return Ok(());
    };
    let mut ranges = ed.selections.ranges().to_vec();
    ranges.push(SelRange::new(m.start, m.end));
    ed.selections = Selections::from_ranges(ranges, ed.selections.primary_index());
    if let Some(s) = &mut ed.find_session {
        s.last = m;
    }
    Ok(())
}

/// VS Code `ZHo`: the first selection's text equals every other selection's (case-insensitive,
/// as the find widget's default), and no other selection is empty.
pub(crate) fn same_text(ed: &Editor) -> bool {
    let text = |r: &SelRange| ed.rope().slice(r.range()).to_lowercase();
    let ranges = ed.selections.ranges();
    let primary = ed.selections.primary();
    let first = text(primary);
    ranges
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != ed.selections.primary_index())
        .all(|(_, r)| !r.is_empty() && text(r) == first)
}

/// Shift+Cmd+L / Cmd+F2 (VS Code `MultiCursorController.selectAll`): select every match of
/// the session; the one touching the primary selection stays primary.
fn select_all_matches(ed: &mut Editor) -> R {
    if !begin_session(ed) {
        return Ok(());
    }
    let matches = find(ed, 0..ed.rope().len_bytes(), MATCH_LIMIT);
    if matches.is_empty() {
        return Ok(());
    }
    let p = ed.selections.primary().range();
    let primary = matches
        .iter()
        .position(|m| m.start <= p.end && p.start <= m.end)
        .unwrap_or(0);
    let ranges = matches
        .into_iter()
        .map(|m| SelRange::new(m.start, m.end))
        .collect();
    ed.selections = Selections::from_ranges(ranges, primary);
    Ok(())
}

pub fn select_highlights(ed: &mut Editor, _: &Args) -> R {
    select_all_matches(ed)
}

/// `editor.action.changeAll`: Select All Occurrences with the `writable` precondition.
pub fn change_all(ed: &mut Editor, _: &Args) -> R {
    if ed.options.read_only {
        return Ok(());
    }
    select_all_matches(ed)
}

/// Alt+Cmd+Up/Down: a cursor on the adjacent row at each head's visual column (kept as the
/// goal, nearest boundary). The primary stays put (VS Code `addCursorDown` emits every
/// original state first); read-only editors ignore it, as VS Code does.
fn insert_cursor(ed: &mut Editor, down: bool) -> R {
    if ed.options.read_only {
        return Ok(());
    }
    let last_row = ed.display_map.row_count(&ed.rope()).saturating_sub(1) as i64;
    let mut ranges: Vec<SelRange> = ed.selections.ranges().to_vec();
    for r in ed.selections.ranges() {
        let p = ed.display_point_with(r.head, r.affinity);
        let goal = r.goal_x.unwrap_or(p.column as f32);
        let row = p.row as i64 + if down { 1 } else { -1 };
        if !(0..=last_row).contains(&row) {
            continue;
        }
        let (at, affinity) = movement::nearest_offset(ed, row as u32, goal);
        ranges.push(SelRange {
            affinity,
            ..SelRange::cursor(at).with_goal_x(Some(goal))
        });
    }
    ed.selections = Selections::from_ranges(ranges, ed.selections.primary_index());
    Ok(())
}

pub fn insert_cursor_above(ed: &mut Editor, _: &Args) -> R {
    insert_cursor(ed, false)
}
pub fn insert_cursor_below(ed: &mut Editor, _: &Args) -> R {
    insert_cursor(ed, true)
}

/// Escape with a selection: only the primary cursor is kept, collapsed to its head (VS Code
/// `cancelSelection` sets the cursor states to the cancelled primary alone).
pub fn cancel_selection(ed: &mut Editor, _: &Args) -> R {
    ed.selections = Selections::single(SelRange::cursor(ed.selections.primary().head));
    Ok(())
}

/// Escape without a selection: keep only the primary cursor.
pub fn remove_secondary_cursors(ed: &mut Editor, _: &Args) -> R {
    ed.selections = ed.selections.retain_primary_only();
    Ok(())
}
