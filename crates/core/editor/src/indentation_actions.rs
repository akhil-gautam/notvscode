//! The indentation commands of the status bar's Select Indentation picker: converting the
//! leading whitespace of lines between spaces and tabs, re-indenting lines, and the commands
//! that run them (`editor.action.indentationToSpaces`, `indentationToTabs`, `reindentlines`,
//! `reindentselectedlines`, `detectIndentation`).
use crate::{Editor, EditorError, TextEdit, guess_indentation};
use nv_command::Args;
use nv_text::{Rope, UndoGroup};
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

/// The edits that make every line's leading whitespace spaces (or tabs and the spaces that
/// do not fill one), by columns at `tab_size`. Whitespace after text is left alone, so
/// alignment inside a line survives.
pub fn convert_indentation(rope: &Rope, to_spaces: bool, tab_size: u32) -> Vec<TextEdit> {
    let mut edits = Vec::new();
    for row in 0..rope.len_lines() {
        let line = rope.line_text(row);
        let ws = leading_ws(&line);
        if ws.is_empty() {
            continue;
        }
        let new = indent_of(width_of(ws, tab_size), tab_size, to_spaces);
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

/// Every line.
pub(crate) fn reindent_all(ed: &mut Editor, _: &Args) -> R {
    let rows = ed.rope().len_lines() as u32;
    reindent(ed, 0..rows)
}

/// The lines the selections touch.
pub(crate) fn reindent_selected(ed: &mut Editor, _: &Args) -> R {
    let mut edits = Vec::new();
    let rope = ed.rope();
    let mut rows: Vec<Range<u32>> = Vec::new();
    for r in ed.selections.ranges() {
        let first = ed.row_of(r.start());
        let mut last = ed.row_of(r.end());
        if last > first && r.end() == ed.line_start(last) {
            last -= 1;
        }
        match rows.last_mut() {
            Some(prev) if first as u32 <= prev.end => prev.end = prev.end.max(last as u32 + 1),
            _ => rows.push(first as u32..last as u32 + 1),
        }
    }
    for range in rows {
        edits.extend(reindent_lines(
            &rope,
            range,
            ed.options.tab_size,
            ed.options.insert_spaces,
        ));
    }
    ed.apply_indentation_edits(edits)
}

fn reindent(ed: &mut Editor, rows: Range<u32>) -> R {
    let edits = reindent_lines(
        &ed.rope(),
        rows,
        ed.options.tab_size,
        ed.options.insert_spaces,
    );
    ed.apply_indentation_edits(edits)
}

/// The tab size and spaces of the text's own indentation, the editor's being the defaults.
pub(crate) fn detect(ed: &mut Editor, _: &Args) -> R {
    let guess = guess_indentation(&ed.rope(), ed.options.tab_size, ed.options.insert_spaces);
    ed.set_indentation(guess.insert_spaces, Some(guess.tab_size));
    Ok(())
}

/// `editor.action.trimTrailingWhitespace`: the spaces and tabs at the end of every line go.
pub(crate) fn trim_trailing_whitespace(ed: &mut Editor, _: &Args) -> R {
    let rope = ed.rope();
    let mut edits = Vec::new();
    for row in 0..rope.len_lines() {
        let line = rope.line_text(row);
        let kept = line.trim_end_matches([' ', '\t']).len();
        if kept < line.len() {
            let start = rope.line_range(row).start;
            edits.push((start + kept..start + line.len(), String::new()));
        }
    }
    ed.edit(&edits, UndoGroup::Break)
}
