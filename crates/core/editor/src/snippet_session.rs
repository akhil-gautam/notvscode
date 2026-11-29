//! Snippet mode (VS Code `SnippetSession`): a snippet inserted at each cursor, its
//! placeholders tracked through edits. The first placeholder (every copy of its index, so
//! mirrors are extra cursors) is selected; Tab and Shift+Tab move between indexes, applying
//! a transform to the placeholders left; reaching `$0`, Escape, or a selection outside the
//! placeholders ends it.
use crate::snippet::{MAX_TEXT_BYTES, Marker, Snippet, TextStart, Transform};
use crate::{Editor, EditorError};
use nv_command::Args;
use nv_text::{Assoc, ChangeSet, SelRange, Selections, UndoGroup};
use std::ops::Range;

#[derive(Clone, Debug)]
struct Tabstop {
    index: u32,
    range: Range<usize>,
    /// The text it was inserted with was not empty (an emptied one is skipped over).
    authored: bool,
    parent: Option<usize>,
    transform: Option<Transform>,
    choice: Option<Vec<String>>,
    /// Active placeholders grow when typing at their edges; the others never do.
    active: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct SnippetSession {
    tabstops: Vec<Tabstop>,
    /// Tabstop indexes (into `tabstops`) by placeholder index, ascending, `$0` last.
    groups: Vec<Vec<usize>>,
    current: Option<usize>,
    /// The first insertion line's indentation (transformed lines are indented with it).
    indentation: String,
}

/// A placeholder to paint (`snippet-placeholder`, `finish-snippet-placeholder`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnippetPlaceholder {
    pub range: Range<usize>,
    pub is_final: bool,
}

impl Editor {
    /// `SnippetController2.insert`: replace each of `ranges` (one per cursor, sorted, not
    /// overlapping) with `template`, indented like its line, variables resolved by the
    /// editor (selection, line and word ones) and else by `resolve` (file, clipboard), as one
    /// undo step; with placeholders, snippet mode starts at the first. A snippet in progress
    /// ends.
    pub fn insert_snippet(
        &mut self,
        template: &str,
        ranges: &[Range<usize>],
        resolve: &dyn Fn(&str) -> Option<String>,
    ) -> Result<(), EditorError> {
        self.insert_snippet_in(template, ranges, resolve, true)
    }

    /// [`Editor::insert_snippet`] without undo stops around it (`undoStopBefore: false,
    /// undoStopAfter: false`): it joins the undo step the caller opened with
    /// [`Editor::push_undo_stop`] and the edits since.
    pub fn insert_snippet_joined(
        &mut self,
        template: &str,
        ranges: &[Range<usize>],
        resolve: &dyn Fn(&str) -> Option<String>,
    ) -> Result<(), EditorError> {
        self.insert_snippet_in(template, ranges, resolve, false)
    }

    fn insert_snippet_in(
        &mut self,
        template: &str,
        ranges: &[Range<usize>],
        resolve: &dyn Fn(&str) -> Option<String>,
        stops: bool,
    ) -> Result<(), EditorError> {
        if self.options.read_only || ranges.is_empty() {
            return Ok(());
        }
        self.snippet = None;
        let selections: Vec<Range<usize>> =
            self.selections.ranges().iter().map(|r| r.range()).collect();
        let mut edits: Vec<(Range<usize>, String)> = Vec::new();
        let mut tabstops: Vec<Tabstop> = Vec::new();
        let mut indentation = None;
        let mut delta: isize = 0;
        for (i, range) in ranges.iter().enumerate() {
            let range = self.clip_range(range.clone());
            let mut snippet = Snippet::parse(template, true);
            let row = self.row_of(range.start);
            let line = self.line_text(row);
            let before = &line[..(range.start - self.line_start(row)).min(line.len())];
            let lead: String = before
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            let eol = self.eol();
            snippet.map_text(&mut |text, start| {
                let mut lines: Vec<String> = split_lines(text).map(str::to_string).collect();
                for (n, l) in lines.iter_mut().enumerate() {
                    if n == 0 && start == TextStart::SnippetStart {
                        *l = self.normalize_indentation(l);
                    } else if n > 0 || start == TextStart::LineStart {
                        *l = self.normalize_indentation(&format!("{lead}{l}"));
                    }
                }
                lines.join(eol)
            });
            let selection = selections
                .get(i)
                .cloned()
                .filter(|_| selections.len() == ranges.len())
                .unwrap_or(range.clone());
            snippet.resolve_variables(&|name| {
                self.selection_variable(name, &selection, i)
                    .or_else(|| resolve(name))
            });
            let mut text = snippet.text();
            // Indentation and values both grew it: past the cap it goes in as typed.
            if text.len() > MAX_TEXT_BYTES {
                snippet = Snippet {
                    children: vec![Marker::Text(template.to_string())],
                };
                text = template.to_string();
            }
            let at = (range.start as isize + delta) as usize;
            let base = tabstops.len();
            for s in snippet.spans() {
                tabstops.push(Tabstop {
                    index: s.index,
                    authored: !s.range.is_empty(),
                    range: at + s.range.start..at + s.range.end,
                    parent: s.parent.map(|p| base + p),
                    transform: s.transform,
                    choice: s.choice,
                    active: false,
                });
            }
            indentation.get_or_insert(lead);
            delta += text.len() as isize - range.len() as isize;
            edits.push((range, text));
        }
        let ends: Vec<usize> = {
            let mut d: isize = 0;
            edits
                .iter()
                .map(|(r, t)| {
                    let end = (r.start as isize + d) as usize + t.len();
                    d += t.len() as isize - r.len() as isize;
                    end
                })
                .collect()
        };
        if stops {
            self.buf_mut().break_undo_group();
        }
        let group = if stops {
            UndoGroup::Break
        } else {
            UndoGroup::Join
        };
        self.edit_then_select(&edits, group, |_, _| {
            Selections::from_ranges(ends.iter().map(|&e| SelRange::cursor(e)).collect(), 0)
        })?;
        if stops {
            self.buf_mut().break_undo_group();
        }
        if tabstops.is_empty() {
            return Ok(());
        }
        let mut order: Vec<u32> = tabstops.iter().map(|t| t.index).collect();
        order.sort_by_key(|&i| (i == 0, i));
        order.dedup();
        let groups = order
            .iter()
            .map(|&index| {
                (0..tabstops.len())
                    .filter(|&t| tabstops[t].index == index)
                    .collect()
            })
            .collect();
        self.snippet = Some(SnippetSession {
            tabstops,
            groups,
            current: None,
            indentation: indentation.unwrap_or_default(),
        });
        self.snippet_move(Some(true))?;
        Ok(())
    }

    /// `jumpToNextSnippetPlaceholder` (Tab in snippet mode).
    pub fn snippet_next(&mut self) -> Result<(), EditorError> {
        self.check_snippet();
        self.snippet_move(Some(true))
    }

    /// `jumpToPrevSnippetPlaceholder` (Shift+Tab in snippet mode).
    pub fn snippet_prev(&mut self) -> Result<(), EditorError> {
        self.check_snippet();
        self.snippet_move(Some(false))
    }

    /// `leaveSnippet` (Escape): snippet mode ends with the primary selection alone.
    pub fn leave_snippet(&mut self) {
        if self.snippet.take().is_some() {
            self.buf_mut().break_undo_group();
            self.selections = self.selections.retain_primary_only();
        }
    }

    /// `inSnippetMode`.
    pub fn in_snippet_mode(&self) -> bool {
        self.snippet.as_ref().is_some_and(|s| self.within(s))
    }

    /// `hasPrevTabstop` (`hasNextTabstop` is snippet mode itself: at the last placeholder
    /// it has ended).
    pub fn has_prev_tabstop(&self) -> bool {
        self.in_snippet_mode() && self.snippet.as_ref().and_then(|s| s.current) > Some(0)
    }

    /// Every placeholder while in snippet mode.
    pub fn snippet_placeholders(&self) -> Vec<SnippetPlaceholder> {
        let Some(s) = self.snippet.as_ref().filter(|s| self.within(s)) else {
            return Vec::new();
        };
        s.tabstops
            .iter()
            .map(|t| SnippetPlaceholder {
                range: t.range.clone(),
                is_final: t.index == 0,
            })
            .collect()
    }

    /// The options of the current placeholder when it is a choice, and its range.
    pub fn snippet_choice(&self) -> Option<(Vec<String>, Range<usize>)> {
        let s = self.snippet.as_ref().filter(|s| self.within(s))?;
        let group = s.groups.get(s.current?)?;
        let t = &s.tabstops[*group.first()?];
        Some((t.choice.clone()?, t.range.clone()))
    }

    /// `_move(fwd)`: transform the placeholders being left, then select the next (or
    /// previous) index's; one whose text was deleted is skipped. At the last index,
    /// snippet mode ends.
    fn snippet_move(&mut self, fwd: Option<bool>) -> Result<(), EditorError> {
        // One step per placeholder skipped: thousands of collapsed ones must not nest.
        while self.snippet_step(fwd)? {}
        Ok(())
    }

    /// One move of [`Self::snippet_move`]; whether the placeholder it reached is to be
    /// skipped, so the next step follows.
    fn snippet_step(&mut self, fwd: Option<bool>) -> Result<bool, EditorError> {
        let Some(mut s) = self.snippet.take() else {
            return Ok(false);
        };
        if let (Some(_), Some(cur)) = (fwd, s.current) {
            let mut edits: Vec<(Range<usize>, String)> = s.groups[cur]
                .iter()
                .filter_map(|&t| {
                    let t = &s.tabstops[t];
                    let tr = t.transform.as_ref()?;
                    let value = self.rope().slice(t.range.clone()).into_owned();
                    let lines: Vec<String> = split_lines(&tr.resolve(&value))
                        .enumerate()
                        .map(|(n, l)| match n {
                            0 => l.to_string(),
                            _ => self.normalize_indentation(&format!("{}{l}", s.indentation)),
                        })
                        .collect();
                    Some((t.range.clone(), lines.join(self.eol())))
                })
                .collect();
            if !edits.is_empty() {
                edits.sort_by_key(|(r, _)| r.start);
                self.snippet = Some(s);
                self.edit(&edits, UndoGroup::Auto)?;
                s = self
                    .snippet
                    .take()
                    .expect("the session is kept through its edit");
            }
        }
        let last = s.groups.len() - 1;
        let (next, mut could_skip) = match (fwd, s.current) {
            (Some(true), None) => (0, true),
            (Some(true), Some(c)) if c < last => (c + 1, true),
            (Some(false), Some(c)) if c > 0 => (c - 1, true),
            (_, c) => (c.unwrap_or(0), false),
        };
        s.current = Some(next);
        let mut active = vec![false; s.tabstops.len()];
        let mut ranges = Vec::new();
        for &t in &s.groups[next] {
            ranges.push(s.tabstops[t].range.clone());
            could_skip = could_skip && collapsed(&s, t);
            let mut at = Some(t);
            while let Some(i) = at {
                active[i] = true;
                at = s.tabstops[i].parent;
            }
        }
        for (t, a) in s.tabstops.iter_mut().zip(active) {
            t.active = a;
        }
        ranges.sort_by_key(|r| r.start);
        self.buf_mut().break_undo_group();
        self.selections = Selections::from_ranges(
            ranges
                .iter()
                .map(|r| SelRange::new(r.start, r.end))
                .collect(),
            0,
        );
        let at_last = next == last;
        self.snippet = Some(s);
        if could_skip && !at_last {
            return Ok(true);
        }
        if at_last {
            self.snippet = None;
        }
        Ok(false)
    }

    /// End snippet mode when a selection left the placeholders.
    pub(crate) fn check_snippet(&mut self) {
        if self.snippet.as_ref().is_some_and(|s| !self.within(s)) {
            self.snippet = None;
        }
    }

    /// `isSelectionWithinPlaceholders`: for some index (not `$0`), as many placeholders as
    /// selections, each containing one, in order.
    fn within(&self, s: &SnippetSession) -> bool {
        let mut sels: Vec<Range<usize>> =
            self.selections.ranges().iter().map(|r| r.range()).collect();
        sels.sort_by_key(|r| (r.start, r.end));
        s.groups.iter().any(|g| {
            let mut ranges: Vec<&Range<usize>> = g
                .iter()
                .map(|&t| &s.tabstops[t])
                .filter(|t| t.index != 0)
                .map(|t| &t.range)
                .collect();
            ranges.sort_by_key(|r| (r.start, r.end));
            !ranges.is_empty()
                && ranges.len() == sels.len()
                && ranges
                    .iter()
                    .zip(&sels)
                    .all(|(r, s)| r.start <= s.start && s.end <= r.end)
        })
    }

    /// Placeholders follow an edit: active ones take text typed at their edges.
    pub(crate) fn map_snippet(&mut self, cs: &ChangeSet) {
        let Some(s) = &mut self.snippet else { return };
        for t in &mut s.tabstops {
            let (a, b) = if t.active {
                (Assoc::Before, Assoc::After)
            } else {
                (Assoc::After, Assoc::Before)
            };
            let start = cs.map(t.range.start, a);
            let end = cs.map(t.range.end, b).max(start);
            t.range = start..end;
        }
    }

    /// `SelectionBasedVariableResolver`, `CommentBasedVariableResolver`: the variables the
    /// editor knows for insertion `i` at `selection`.
    fn selection_variable(&self, name: &str, selection: &Range<usize>, i: usize) -> Option<String> {
        let row = self.row_of(selection.start);
        let head_row = self.row_of(selection.end);
        match name {
            "SELECTION" | "TM_SELECTED_TEXT" => {
                let text = self.rope().slice(selection.clone()).into_owned();
                (!text.is_empty()).then_some(text)
            }
            "TM_CURRENT_LINE" => Some(self.line_text(row)),
            "TM_CURRENT_WORD" => {
                let start = self.line_start(row);
                let line = self.line_text(row);
                crate::words::word_at(
                    &line,
                    selection.start - start,
                    &self.options.word_separators,
                )
                .map(|w| line[w].to_string())
            }
            "TM_LINE_INDEX" => Some(head_row.to_string()),
            "TM_LINE_NUMBER" => Some((head_row + 1).to_string()),
            "CURSOR_INDEX" => Some(i.to_string()),
            "CURSOR_NUMBER" => Some((i + 1).to_string()),
            "LINE_COMMENT" => self.language().line_comment.map(str::to_string),
            // `CommentBasedVariableResolver`.
            "BLOCK_COMMENT_START" => self.language().block_comment.map(|(s, _)| s.to_string()),
            "BLOCK_COMMENT_END" => self.language().block_comment.map(|(_, e)| e.to_string()),
            _ => None,
        }
    }

    /// `normalizeIndentation`: `text`'s leading whitespace as the editor indents (spaces,
    /// or tabs then spaces).
    fn normalize_indentation(&self, text: &str) -> String {
        let ws = text.len() - text.trim_start_matches([' ', '\t']).len();
        let tab = self.options.tab_size as usize;
        let mut width = 0;
        for c in text[..ws].chars() {
            width = if c == '\t' {
                (width / tab + 1) * tab
            } else {
                width + 1
            };
        }
        let lead = if self.options.insert_spaces {
            " ".repeat(width)
        } else {
            format!("{}{}", "\t".repeat(width / tab), " ".repeat(width % tab))
        };
        format!("{lead}{}", &text[ws..])
    }
}

/// `_hasPlaceholderBeenCollapsed`: it, or a placeholder it is in, was authored with text
/// and is empty now.
fn collapsed(s: &SnippetSession, t: usize) -> bool {
    let mut at = Some(t);
    while let Some(i) = at {
        let t = &s.tabstops[i];
        if t.range.is_empty() && t.authored {
            return true;
        }
        at = t.parent;
    }
    false
}

/// `text` split at `\r\n`, `\r` and `\n`.
fn split_lines(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(text);
    std::iter::from_fn(move || {
        let r = rest?;
        match r.find(['\r', '\n']) {
            Some(i) => {
                let skip = if r[i..].starts_with("\r\n") { 2 } else { 1 };
                rest = Some(&r[i + skip..]);
                Some(&r[..i])
            }
            None => {
                rest = None;
                Some(r)
            }
        }
    })
}

/// The command table's `jumpToNextSnippetPlaceholder`.
pub(crate) fn next_placeholder(ed: &mut Editor, _: &Args) -> Result<(), EditorError> {
    ed.snippet_next()
}

/// The command table's `jumpToPrevSnippetPlaceholder`.
pub(crate) fn prev_placeholder(ed: &mut Editor, _: &Args) -> Result<(), EditorError> {
    ed.snippet_prev()
}

/// The command table's `leaveSnippet`.
pub(crate) fn leave(ed: &mut Editor, _: &Args) -> Result<(), EditorError> {
    ed.leave_snippet();
    Ok(())
}
