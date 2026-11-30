//! The indentation commands of the status bar's Select Indentation picker: converting the
//! leading whitespace of lines between spaces and tabs, re-indenting lines, and the commands
//! that run them (`editor.action.indentationToSpaces`, `indentationToTabs`, `reindentlines`,
//! `reindentselectedlines`, `detectIndentation`).
use crate::editing::own_undo_step;
use crate::save_actions::{self, SaveContext, SaveReason};
use crate::{Editor, EditorError, TextEdit, guess_indentation, multi_edit};
use nv_command::Args;
use nv_text::{Point, Rope, Selections, UndoGroup};
use std::ops::Range;

type R = Result<(), EditorError>;

/// The visual width of `ws` (spaces and tabs) with tab stops every `tab_size` columns.
fn width_of(ws: &str, tab_size: u32) -> usize {
    let tab = tab_size.max(1) as usize;
    ws.bytes().fold(0, |w, c| {
        if c == b'\t' {
            (w / tab + 1) * tab
        } else {
            w + 1
        }
    })
}

/// `width` columns as spaces, or as tabs and the spaces left over.
fn indent_of(width: usize, tab_size: u32, insert_spaces: bool) -> String {
    if insert_spaces {
        " ".repeat(width)
    } else {
        let tab = tab_size.max(1) as usize;
        format!("{}{}", "\t".repeat(width / tab), " ".repeat(width % tab))
    }
}

/// The leading spaces and tabs of `line`.
fn leading_ws(line: &str) -> &str {
    let end = line
        .bytes()
        .position(|c| c != b' ' && c != b'\t')
        .unwrap_or(line.len());
    &line[..end]
}

/// The edits of VS Code's Convert Indentation to Spaces / Tabs (`s5o`): in each line's
/// leading whitespace (the whole of a whitespace-only line) every tab becomes `tab_size`
/// spaces, or every run of `tab_size` spaces becomes a tab, left to right. The text is
/// replaced, not re-measured by tab stops, so mixed indentation converts as VS Code does.
/// Whitespace after text is left alone, so alignment inside a line survives.
pub fn convert_indentation(rope: &Rope, to_spaces: bool, tab_size: u32) -> Vec<TextEdit> {
    let run = " ".repeat(tab_size as usize);
    let mut edits = Vec::new();
    for row in 0..rope.len_lines() {
        let line = rope.line_text(row);
        let ws = leading_ws(&line);
        if ws.is_empty() {
            continue;
        }
        let new = if to_spaces {
            ws.replace('\t', &run)
        } else if run.is_empty() {
            ws.to_string()
        } else {
            ws.replace(&run, "\t")
        };
        if new != ws {
            let start = rope.line_range(row).start;
            edits.push(TextEdit {
                range: start..start + ws.len(),
                new_text: new,
            });
        }
    }
    edits
}

/// The edits that give each non-blank line of `lines` the indentation of the closest
/// non-blank line above it (as already re-indented), written as spaces or tabs per
/// `insert_spaces`. The first line of the text has none. Blank lines are left alone.
pub fn reindent_lines(
    rope: &Rope,
    lines: Range<u32>,
    tab_size: u32,
    insert_spaces: bool,
) -> Vec<TextEdit> {
    let mut edits = Vec::new();
    let first = lines.start as usize;
    let last = (lines.end as usize).min(rope.len_lines());
    // The indentation, in columns, of the closest non-blank line above `first`.
    let width = (0..first.min(rope.len_lines()))
        .rev()
        .map(|r| rope.line_text(r))
        .find(|l| !l.trim().is_empty())
        .map_or(0, |l| width_of(leading_ws(&l), tab_size));
    for row in first..last {
        let line = rope.line_text(row);
        if line.trim().is_empty() {
            continue;
        }
        let ws = leading_ws(&line);
        let new = indent_of(width, tab_size, insert_spaces);
        if new != ws {
            let start = rope.line_range(row).start;
            edits.push(TextEdit {
                range: start..start + ws.len(),
                new_text: new,
            });
        }
        // The next line follows this one's new indentation (`width` is already it).
    }
    edits
}

impl Editor {
    /// Choose how this editor indents (the status bar's Indent Using Spaces / Tabs and Change
    /// Tab Display Size): the text is not touched.
    pub fn set_indentation(&mut self, insert_spaces: bool, tab_size: Option<u32>) {
        self.options.insert_spaces = insert_spaces;
        if let Some(size) = tab_size {
            self.set_tab_size(size);
            // The columns one indent moves by follow the tab size again.
            self.options.indent_size = None;
        }
    }

    /// Change the columns a tab shows as (Change Tab Display Size), keeping what one indent
    /// moves by: the status bar then reads `Spaces: 4 (Tab Size: 8)`.
    pub fn set_tab_display_size(&mut self, tab_size: u32) {
        let indent = self.options.indent_size.unwrap_or(self.options.tab_size);
        self.set_tab_size(tab_size);
        self.options.indent_size = (indent != self.options.tab_size).then_some(indent);
    }

    fn apply_indentation_edits(&mut self, edits: Vec<TextEdit>) -> R {
        let edits: Vec<(Range<usize>, String)> =
            edits.into_iter().map(|e| (e.range, e.new_text)).collect();
        self.edit(&edits, UndoGroup::Break)
    }

    /// Make every end of line `ending`, as one undo step (VS Code `pushEOL`); typing, pasting and
    /// saving use it from now on. Read-only editors ignore it.
    pub fn set_line_ending(&mut self, ending: nv_text::LineEnding) -> R {
        if self.options.read_only {
            return Ok(());
        }
        self.catch_up();
        self.push_undo_stop();
        let (_, mapped) = self.buf_mut().set_line_ending(ending, &self.selections)?;
        self.selections = crate::editor::clip_selections(&self.rope(), &mapped);
        self.sync_changes();
        self.push_undo_stop();
        Ok(())
    }
}

pub(crate) fn indentation_to_spaces(ed: &mut Editor, _: &Args) -> R {
    convert(ed, true)
}

pub(crate) fn indentation_to_tabs(ed: &mut Editor, _: &Args) -> R {
    convert(ed, false)
}

fn convert(ed: &mut Editor, to_spaces: bool) -> R {
    if ed.options.read_only {
        return Ok(());
    }
    let edits = convert_indentation(&ed.rope(), to_spaces, ed.options.tab_size);
    ed.apply_indentation_edits(edits)?;
    ed.options.insert_spaces = to_spaces;
    Ok(())
}

/// `editor.action.reindentlines`: WB `d4i` (`getReindentEditOperations`) returns no edits when
/// the language has no indentation rules, and no language here has any yet, so this changes
/// nothing. [`reindent_lines`] is the copy-the-line-above building block for when they exist.
pub(crate) fn reindent_all(_: &mut Editor, _: &Args) -> R {
    Ok(())
}

/// `editor.action.reindentselectedlines`: as [`reindent_all`], for the selected lines.
pub(crate) fn reindent_selected(_: &mut Editor, _: &Args) -> R {
    Ok(())
}

/// The tab size and spaces of the text's own indentation, the editor's being the defaults.
pub(crate) fn detect(ed: &mut Editor, _: &Args) -> R {
    let guess = guess_indentation(&ed.rope(), ed.options.tab_size, ed.options.insert_spaces);
    ed.set_indentation(guess.insert_spaces, Some(guess.tab_size));
    Ok(())
}

/// `editor.action.trimTrailingWhitespace` (`tyt.run`, WB 3097313; command `tXt`, WB 3082110):
/// the save participant's trim ([`save_actions::trim_trailing_whitespace`], pre-audit T10-15)
/// over the whole text. The cursor lines keep their whitespace only when the args say
/// `"reason": "auto-save"` (T10-14). The edit is one `executeCommands` command that tracks
/// only the primary selection, so the other selections go. Whitespace that ends a line inside
/// a string or regex token stays unless `trim_in_regex_and_strings` (T10-16, T10-17).
pub(crate) fn trim_trailing_whitespace(ed: &mut Editor, args: &Args) -> R {
    if ed.options.read_only {
        return Ok(());
    }
    let rope = ed.rope();
    let auto = args.get::<String>("reason").as_deref() == Some("auto-save");
    let cursors: Vec<Point> = if auto {
        ed.selections
            .ranges()
            .iter()
            .map(|s| rope.offset_to_point(s.head))
            .collect()
    } else {
        Vec::new()
    };
    let strings = ed.string_or_regex_ranges();
    let in_strings = |row: usize, col: usize| {
        let at = rope.line_range(row).start + col;
        strings.iter().any(|r| r.start <= at && at < r.end)
    };
    let ctx = SaveContext {
        reason: if auto {
            SaveReason::AutoAfterDelay
        } else {
            SaveReason::Explicit
        },
        cursors: &cursors,
        snippet_rows: None,
        eol: ed.eol(),
        in_string_or_regex: &in_strings,
    };
    let edits: Vec<(Range<usize>, String)> =
        save_actions::trim_trailing_whitespace(&rope, &ctx, ed.options.trim_in_regex_and_strings)
            .into_iter()
            .map(|e| (e.range, e.new_text))
            .collect();
    // A command with no operations changes nothing, the selections included.
    if edits.is_empty() {
        return Ok(());
    }
    let primary = *ed.selections.primary();
    own_undo_step(ed, |ed| {
        ed.edit_then_select(&edits, UndoGroup::Break, |new, _| {
            let tracker = multi_edit::Tracker::new(
                &rope,
                new,
                edits.iter().map(|(r, t)| (r.clone(), t.as_str())),
            );
            Selections::single(tracker.track_selection(&primary))
        })
    })
}
