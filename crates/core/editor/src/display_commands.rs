//! Commands that change what the editor shows rather than its text: today the folding
//! commands (VS Code `editor.fold*`, `editor.unfold*`, `editor.gotoParentFold` and
//! friends); later display tasks append their rows to [`DISPLAY_COMMANDS`].
use crate::commands::{CommandKind, EditorCommand, cmd};
use crate::folding::{FoldKind, FoldRegion, FoldingModel, fold_language};
use crate::{Editor, EditorError};
use nv_command::Args;
use nv_text::{SelRange, Selections};
use regex::Regex;

type R = Result<(), EditorError>;

use CommandKind::Movement;

macro_rules! fold_level {
    ($name:ident, $level:expr) => {
        fn $name(ed: &mut Editor, args: &Args) -> R {
            fold_level(ed, args, $level)
        }
    };
}

fold_level!(fold_level_1, 1);
fold_level!(fold_level_2, 2);
fold_level!(fold_level_3, 3);
fold_level!(fold_level_4, 4);
fold_level!(fold_level_5, 5);
fold_level!(fold_level_6, 6);
fold_level!(fold_level_7, 7);

pub const DISPLAY_COMMANDS: &[EditorCommand] = &[
    cmd("editor.fold", "Fold", Movement, fold),
    cmd("editor.unfold", "Unfold", Movement, unfold),
    cmd("editor.toggleFold", "Toggle Fold", Movement, toggle_fold),
    cmd(
        "editor.toggleFoldRecursively",
        "Toggle Fold Recursively",
        Movement,
        toggle_fold_recursively,
    ),
    cmd(
        "editor.foldRecursively",
        "Fold Recursively",
        Movement,
        fold_recursively,
    ),
    cmd(
        "editor.unfoldRecursively",
        "Unfold Recursively",
        Movement,
        unfold_recursively,
    ),
    cmd("editor.foldAll", "Fold All", Movement, fold_all),
    cmd("editor.unfoldAll", "Unfold All", Movement, unfold_all),
    cmd("editor.foldLevel1", "Fold Level 1", Movement, fold_level_1),
    cmd("editor.foldLevel2", "Fold Level 2", Movement, fold_level_2),
    cmd("editor.foldLevel3", "Fold Level 3", Movement, fold_level_3),
    cmd("editor.foldLevel4", "Fold Level 4", Movement, fold_level_4),
    cmd("editor.foldLevel5", "Fold Level 5", Movement, fold_level_5),
    cmd("editor.foldLevel6", "Fold Level 6", Movement, fold_level_6),
    cmd("editor.foldLevel7", "Fold Level 7", Movement, fold_level_7),
    cmd(
        "editor.foldAllExcept",
        "Fold All Except Selected",
        Movement,
        fold_all_except,
    ),
    cmd(
        "editor.unfoldAllExcept",
        "Unfold All Except Selected",
        Movement,
        unfold_all_except,
    ),
    cmd(
        "editor.foldAllBlockComments",
        "Fold All Block Comments",
        Movement,
        fold_all_block_comments,
    ),
    cmd(
        "editor.foldAllMarkerRegions",
        "Fold All Regions",
        Movement,
        fold_all_marker_regions,
    ),
    cmd(
        "editor.unfoldAllMarkerRegions",
        "Unfold All Regions",
        Movement,
        unfold_all_marker_regions,
    ),
    cmd(
        "editor.gotoParentFold",
        "Go to Parent Fold",
        Movement,
        goto_parent_fold,
    ),
    cmd(
        "editor.gotoPreviousFold",
        "Go to Previous Folding Range",
        Movement,
        goto_previous_fold,
    ),
    cmd(
        "editor.gotoNextFold",
        "Go to Next Folding Range",
        Movement,
        goto_next_fold,
    ),
    cmd(
        "editor.createFoldingRangeFromSelection",
        "Create Folding Range from Selection",
        Movement,
        create_folding_range_from_selection,
    ),
    cmd(
        "editor.removeManualFoldingRanges",
        "Remove Manual Folding Ranges",
        Movement,
        remove_manual_folding_ranges,
    ),
    cmd(
        "editor.toggleImportFold",
        "Toggle Import Fold",
        Movement,
        toggle_import_fold,
    ),
    cmd(
        "editor.action.toggleWordWrap",
        "View: Toggle Word Wrap",
        Movement,
        toggle_word_wrap,
    ),
];

// ---- the helpers (`GIe`, `Dpt`, `sKi`, `GKo`, `qKo`, `aKi`, `Ojt`) -----------------------

/// The rows the selections start on (`getSelectedLines`).
fn selected_rows(ed: &Editor) -> Vec<u32> {
    let rope = ed.rope();
    ed.selections()
        .ranges()
        .iter()
        .map(|r| rope.byte_to_line(r.start()) as u32)
        .collect()
}

/// `getLineNumbers`: the `selectionLines` argument when there is one, else the selections.
fn line_numbers(ed: &Editor, args: &Args) -> Vec<u32> {
    args.get::<Vec<u32>>("selectionLines")
        .unwrap_or_else(|| selected_rows(ed))
}

/// `GIe`: set the state of the region at each line (or of every region without lines) and,
/// with `levels > 1`, of the regions inside it up to that level.
fn collapse_levels(m: &FoldingModel, collapse: bool, levels: u32, lines: &[u32]) -> Vec<usize> {
    let wrong = move |r: &FoldRegion, level: u32| r.collapsed != collapse && level < levels;
    if lines.is_empty() {
        return m.regions_inside(None, &wrong);
    }
    let mut out = Vec::new();
    for &line in lines {
        if let Some(i) = m.region_at_line(line) {
            if m.regions()[i].collapsed != collapse {
                out.push(i);
            }
            if levels > 1 {
                out.extend(m.regions_inside(Some(i), &wrong));
            }
        }
    }
    out
}

/// `Dpt`: flip the region at each line; with `levels > 1` the regions inside it that are not
/// in the region's new state follow.
fn toggle_levels(m: &FoldingModel, levels: u32, lines: &[u32]) -> Vec<usize> {
    let mut out = Vec::new();
    for &line in lines {
        if let Some(i) = m.region_at_line(line) {
            let state = !m.regions()[i].collapsed;
            out.push(i);
            if levels > 1 {
                out.extend(
                    m.regions_inside(Some(i), &|c, level| c.collapsed != state && level < levels),
                );
            }
        }
    }
    out
}

/// `sKi`: the regions around each line, up to `levels` of them counted from the innermost.
fn collapse_up(m: &FoldingModel, collapse: bool, levels: u32, lines: &[u32]) -> Vec<usize> {
    lines
        .iter()
        .flat_map(|&line| {
            m.all_regions_at_line(line, &|r, level| r.collapsed != collapse && level <= levels)
        })
        .collect()
}

/// `GKo`: the innermost region at each line that is not in the state yet.
fn innermost(m: &FoldingModel, collapse: bool, lines: &[u32]) -> Vec<usize> {
    lines
        .iter()
        .filter_map(|&line| {
            m.all_regions_at_line(line, &|r, _| r.collapsed != collapse)
                .first()
                .copied()
        })
        .collect()
}

/// `qKo`: every region at depth `level` that holds none of the lines.
fn at_level(m: &FoldingModel, level: u32, collapse: bool, lines: &[u32]) -> Vec<usize> {
    m.regions_inside(None, &|r, depth| {
        depth == level && r.collapsed != collapse && !lines.iter().any(|&l| r.contains_line(l))
    })
}

/// `aKi`: every region unrelated to the innermost region at each line.
fn all_except(m: &FoldingModel, collapse: bool, lines: &[u32]) -> Vec<usize> {
    let keep: Vec<&FoldRegion> = lines
        .iter()
        .filter_map(|&line| {
            m.all_regions_at_line(line, &|_, _| true)
                .first()
                .map(|&i| &m.regions()[i])
        })
        .collect();
    m.regions_inside(None, &|r, _| {
        keep.iter()
            .all(|k| !k.contained_by(r) && !r.contained_by(k))
            && r.collapsed != collapse
    })
}

/// `Ojt`: the regions whose first row matches `re` and are not in the state yet.
fn matching_start(ed: &Editor, re: &Regex, collapse: bool) -> Vec<usize> {
    let rope = ed.rope();
    ed.folding()
        .regions()
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, r)| r.collapsed != collapse && re.is_match(&rope.line_text(r.start as usize)))
        .map(|(i, _)| i)
        .collect()
}

/// `Fjt`: the regions of a kind that are not in the state yet.
fn of_kind(m: &FoldingModel, kind: FoldKind, collapse: bool) -> Vec<usize> {
    m.regions()
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, r)| r.collapsed != collapse && r.kind == Some(kind))
        .map(|(i, _)| i)
        .collect()
}

/// After a folding command: reveal the start of the primary selection in the centre
/// unless it is in view (`Wb.reveal`).
fn reveal(ed: &mut Editor) {
    let start = ed.selections().primary().start();
    ed.reveal_offset_center_if_outside(start);
}

/// Run `pick` on the model, toggle what it returns and reveal. Nothing happens with folding
/// off (the commands' `foldingEnabled` precondition).
fn act(ed: &mut Editor, pick: impl FnOnce(&Editor) -> Vec<usize>) -> R {
    if !ed.folding_enabled() {
        return Ok(());
    }
    let regions = pick(ed);
    ed.fold_toggle(&regions);
    reveal(ed);
    Ok(())
}

// ---- the commands ------------------------------------------------------------------------

fn fold(ed: &mut Editor, args: &Args) -> R {
    let lines = line_numbers(ed, args);
    let levels: Option<u32> = args.get("levels");
    let direction: Option<String> = args.get("direction");
    act(ed, |ed| match (levels, direction.as_deref()) {
        (None, None) => innermost(ed.folding(), true, &lines),
        (levels, Some("up")) => collapse_up(ed.folding(), true, levels.unwrap_or(1).max(1), &lines),
        (levels, _) => collapse_levels(ed.folding(), true, levels.unwrap_or(1).max(1), &lines),
    })
}

fn unfold(ed: &mut Editor, args: &Args) -> R {
    let lines = line_numbers(ed, args);
    let levels = args.get::<u32>("levels").unwrap_or(1).max(1);
    let up = args.get::<String>("direction").as_deref() == Some("up");
    act(ed, |ed| {
        if up {
            collapse_up(ed.folding(), false, levels, &lines)
        } else {
            collapse_levels(ed.folding(), false, levels, &lines)
        }
    })
}

fn toggle_fold(ed: &mut Editor, _: &Args) -> R {
    let lines = selected_rows(ed);
    act(ed, |ed| toggle_levels(ed.folding(), 1, &lines))
}

fn toggle_fold_recursively(ed: &mut Editor, _: &Args) -> R {
    let lines = selected_rows(ed);
    act(ed, |ed| toggle_levels(ed.folding(), u32::MAX, &lines))
}

fn fold_recursively(ed: &mut Editor, _: &Args) -> R {
    let lines = selected_rows(ed);
    act(ed, |ed| {
        collapse_levels(ed.folding(), true, u32::MAX, &lines)
    })
}

fn unfold_recursively(ed: &mut Editor, _: &Args) -> R {
    let lines = selected_rows(ed);
    act(ed, |ed| {
        collapse_levels(ed.folding(), false, u32::MAX, &lines)
    })
}

fn fold_all(ed: &mut Editor, _: &Args) -> R {
    act(ed, |ed| collapse_levels(ed.folding(), true, u32::MAX, &[]))
}

fn unfold_all(ed: &mut Editor, _: &Args) -> R {
    act(ed, |ed| collapse_levels(ed.folding(), false, u32::MAX, &[]))
}

fn toggle_word_wrap(ed: &mut Editor, _: &Args) -> R {
    ed.toggle_word_wrap();
    Ok(())
}

fn fold_level(ed: &mut Editor, args: &Args, level: u32) -> R {
    let lines = line_numbers(ed, args);
    act(ed, |ed| at_level(ed.folding(), level, true, &lines))
}

fn fold_all_except(ed: &mut Editor, args: &Args) -> R {
    let lines = line_numbers(ed, args);
    act(ed, |ed| all_except(ed.folding(), true, &lines))
}

fn unfold_all_except(ed: &mut Editor, args: &Args) -> R {
    let lines = line_numbers(ed, args);
    act(ed, |ed| all_except(ed.folding(), false, &lines))
}

fn fold_all_block_comments(ed: &mut Editor, _: &Args) -> R {
    act(ed, |ed| {
        if ed.folding().regions().iter().any(|r| r.kind.is_some()) {
            return of_kind(ed.folding(), FoldKind::Comment, true);
        }
        let Some(token) = fold_language(ed.language.id).block_comment_start else {
            return Vec::new();
        };
        match Regex::new(&format!(r"^\s*{}", regex::escape(token))) {
            Ok(re) => matching_start(ed, &re, true),
            Err(_) => Vec::new(),
        }
    })
}

fn marker_regions(ed: &mut Editor, collapse: bool) -> R {
    act(ed, |ed| {
        if ed.folding().regions().iter().any(|r| r.kind.is_some()) {
            return of_kind(ed.folding(), FoldKind::Region, collapse);
        }
        let Some((start, _)) = fold_language(ed.language.id).markers else {
            return Vec::new();
        };
        match Regex::new(start) {
            Ok(re) => matching_start(ed, &re, collapse),
            Err(_) => Vec::new(),
        }
    })
}

fn fold_all_marker_regions(ed: &mut Editor, _: &Args) -> R {
    marker_regions(ed, true)
}

fn unfold_all_marker_regions(ed: &mut Editor, _: &Args) -> R {
    marker_regions(ed, false)
}

/// Put the only cursor at the start of `row`.
fn go_to_row(ed: &mut Editor, row: u32) {
    let at = ed.rope().line_to_byte(row as usize);
    ed.set_selections(Selections::single(SelRange::cursor(at)));
    reveal(ed);
}

/// `$Ko`: from a region's first row to its parent's, from inside one to its first row.
fn parent_fold(m: &FoldingModel, row: u32) -> Option<u32> {
    let r = &m.regions()[m.region_at_line(row)?];
    if row == r.start {
        r.parent.map(|p| m.regions()[p].start)
    } else {
        Some(r.start)
    }
}

/// `jKo`: the previous sibling's first row from a region's first row, else the last region
/// that starts above the row.
fn previous_fold(m: &FoldingModel, row: u32) -> Option<u32> {
    let regions = m.regions();
    match m.region_at_line(row).filter(|&i| regions[i].start == row) {
        Some(mut i) => {
            let parent = regions[i].parent;
            // The bundle counts lines from 1, so a top-level region has no floor (`i = 0`
            // can never be reached); only a parent's first row stops the walk.
            let floor = parent.map(|p| regions[p].start);
            while i > 0 {
                i -= 1;
                if floor.is_some_and(|f| regions[i].start <= f) {
                    return None;
                }
                if regions[i].parent == parent {
                    return Some(regions[i].start);
                }
            }
            None
        }
        None => regions
            .iter()
            .rev()
            .find(|r| r.start < row)
            .map(|r| r.start),
    }
}

/// `QKo`: the next sibling's first row from a region's first row, else the first region
/// that starts below the row.
fn next_fold(m: &FoldingModel, row: u32) -> Option<u32> {
    let regions = m.regions();
    match m.region_at_line(row).filter(|&i| regions[i].start == row) {
        Some(mut i) => {
            let parent = regions[i].parent;
            let ceiling = match parent {
                Some(p) => regions[p].end,
                None => regions.last()?.end,
            };
            while i + 1 < regions.len() {
                i += 1;
                if regions[i].start >= ceiling {
                    return None;
                }
                if regions[i].parent == parent {
                    return Some(regions[i].start);
                }
            }
            None
        }
        None => regions.iter().find(|r| r.start > row).map(|r| r.start),
    }
}

fn goto_fold(ed: &mut Editor, find: fn(&FoldingModel, u32) -> Option<u32>) -> R {
    if !ed.folding_enabled() {
        return Ok(());
    }
    if let Some(row) = selected_rows(ed)
        .first()
        .and_then(|&r| find(ed.folding(), r))
    {
        go_to_row(ed, row);
    }
    Ok(())
}

fn goto_parent_fold(ed: &mut Editor, _: &Args) -> R {
    goto_fold(ed, parent_fold)
}

fn goto_previous_fold(ed: &mut Editor, _: &Args) -> R {
    goto_fold(ed, previous_fold)
}

fn goto_next_fold(ed: &mut Editor, _: &Args) -> R {
    goto_fold(ed, next_fold)
}

fn create_folding_range_from_selection(ed: &mut Editor, _: &Args) -> R {
    if !ed.folding_enabled() {
        return Ok(());
    }
    let rope = ed.rope().clone();
    let mut ranges = Vec::new();
    let mut cursor = None;
    for r in ed.selections().ranges() {
        let first = rope.byte_to_line(r.start()) as u32;
        let mut last = rope.byte_to_line(r.end()) as u32;
        if r.end() == rope.line_to_byte(last as usize) {
            // An end at column 1 leaves its row out.
            last = last.saturating_sub(1);
        }
        if last > first {
            ranges.push((first, last));
            cursor = Some(rope.line_to_byte(first as usize));
        }
    }
    let Some(cursor) = cursor else {
        return Ok(());
    };
    ed.fold_add_manuals(&ranges);
    ed.set_selections(Selections::single(SelRange::cursor(cursor)));
    reveal(ed);
    Ok(())
}

fn remove_manual_folding_ranges(ed: &mut Editor, _: &Args) -> R {
    if !ed.folding_enabled() {
        return Ok(());
    }
    let rope = ed.rope().clone();
    let selections: Vec<(u32, u32, bool)> = ed
        .selections()
        .ranges()
        .iter()
        .map(|r| {
            (
                rope.byte_to_line(r.start()) as u32,
                rope.byte_to_line(r.end()) as u32,
                r.is_empty(),
            )
        })
        .collect();
    ed.fold_remove_manual_at(&selections);
    Ok(())
}

fn toggle_import_fold(ed: &mut Editor, _: &Args) -> R {
    act(ed, |ed| {
        ed.folding()
            .regions()
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, r)| r.kind == Some(FoldKind::Imports))
            .map(|(i, _)| i)
            .collect()
    })
}
