//! Select all, Cmd+D, add cursor above/below, Escape.
use crate::{Editor, EditorError, editor::FindSession, words};
use nv_command::Args;
use nv_display::DisplayPoint;
use nv_text::{Bias, SelRange, Selections};

type R = Result<(), EditorError>;

pub fn select_all(ed: &mut Editor, _: &Args) -> R {
    ed.selections = Selections::single(SelRange::new(0, ed.rope().len_bytes()));
    Ok(())
}

/// Cmd+D. With an empty primary selection and no session: expand every empty selection to
/// the word under it and start a whole-word, case-sensitive session. Otherwise add the next
/// occurrence of the primary selection's text after the primary (wrapping, skipping ranges
/// already selected) as the new primary. A session started from a user selection matches
/// case-insensitively and not whole-word (VS Code's find-widget defaults).
pub fn add_selection_to_next_find_match(ed: &mut Editor, _: &Args) -> R {
    let seps = ed.options.word_separators.clone();
    if ed.find_session.is_none() && ed.selections.primary().is_empty() {
        let ranges: Vec<SelRange> = ed
            .selections
            .ranges()
            .iter()
            .map(|r| {
                if !r.is_empty() {
                    return *r;
                }
                let row = ed.row_of(r.head);
                let start = ed.line_start(row);
                match words::word_at(&ed.line_text(row), r.head - start, &seps) {
                    Some(w) => SelRange::new(start + w.start, start + w.end),
                    None => *r,
                }
            })
            .collect();
        let primary = ed.selections.primary_index();
        let next = Selections::from_ranges(ranges, primary);
        if !next.primary().is_empty() {
            ed.find_session = Some(FindSession {
                whole_word: true,
                match_case: true,
            });
        }
        ed.selections = next;
        return Ok(());
    }
    let session = ed.find_session.clone().unwrap_or(FindSession {
        whole_word: false,
        match_case: false,
    });
    ed.find_session = Some(session.clone());
    let primary = *ed.selections.primary();
    if primary.is_empty() {
        return Ok(());
    }
    let text = ed.text();
    let needle = &text[primary.range()];
    let pattern = format!(
        "{}{}",
        if session.match_case { "" } else { "(?i)" },
        regex::escape(needle)
    );
    let re = regex::Regex::new(&pattern).expect("escaped pattern is valid");
    let taken: Vec<std::ops::Range<usize>> =
        ed.selections.ranges().iter().map(|r| r.range()).collect();
    let matches: Vec<std::ops::Range<usize>> = re
        .find_iter(&text)
        .map(|m| m.range())
        .filter(|m| !session.whole_word || words::is_whole_word(&text, m.clone(), &seps))
        .filter(|m| !taken.contains(m))
        .collect();
    let next = matches
        .iter()
        .find(|m| m.start >= primary.end())
        .or_else(|| matches.first());
    if let Some(m) = next {
        ed.selections.push(SelRange::new(m.start, m.end));
    }
    Ok(())
}

/// Alt+Cmd+Up/Down: a cursor on the adjacent row at each head's visual column (kept as the
/// goal); the cursor added from the primary becomes primary.
fn insert_cursor(ed: &mut Editor, down: bool) -> R {
    let last_row = ed.display_map.row_count(ed.rope()).saturating_sub(1) as i64;
    let mut ranges: Vec<SelRange> = ed.selections.ranges().to_vec();
    let mut primary = ed.selections.primary_index();
    for (i, r) in ed.selections.ranges().iter().enumerate() {
        let p = ed.display_point(r.head);
        let goal = r.goal_x.unwrap_or(p.column as f32);
        let row = p.row as i64 + if down { 1 } else { -1 };
        if !(0..=last_row).contains(&row) {
            continue;
        }
        let at = ed.offset_at(
            DisplayPoint::new(row as u32, goal.round() as u32),
            Bias::Left,
        );
        ranges.push(SelRange::cursor(at).with_goal_x(Some(goal)));
        if i == ed.selections.primary_index() {
            primary = ranges.len() - 1;
        }
    }
    ed.selections = Selections::from_ranges(ranges, primary);
    Ok(())
}

pub fn insert_cursor_above(ed: &mut Editor, _: &Args) -> R {
    insert_cursor(ed, false)
}
pub fn insert_cursor_below(ed: &mut Editor, _: &Args) -> R {
    insert_cursor(ed, true)
}

/// Escape with a selection: collapse every selection to its head, keeping all cursors.
pub fn cancel_selection(ed: &mut Editor, _: &Args) -> R {
    let ranges = ed
        .selections
        .ranges()
        .iter()
        .map(|r| SelRange::cursor(r.head))
        .collect();
    ed.selections = Selections::from_ranges(ranges, ed.selections.primary_index());
    Ok(())
}

/// Escape without a selection: keep only the primary cursor.
pub fn remove_secondary_cursors(ed: &mut Editor, _: &Args) -> R {
    ed.selections = ed.selections.retain_primary_only();
    Ok(())
}
