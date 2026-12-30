//! Auto-indentation ported from VS Code 1.143.0:
//! - `Fur` / `EWe` (`normalizeIndentation`): WB 485110 / 485322
//! - `MI.unshiftIndent` / `MI.shiftIndent`: WB 649862 / 649864 (`Jgt` 676181, `VWe` 676282)
//! - `f4t.getProcessedTokens`: WB 646279
//! - `v4t` (mixed-language line check): WB 648604
//! - `onEnter` (`_onEnterSupport`): WB 547240
//! - `_J` (`getEnterAction`): WB 648730
//! - `npr` (previous meaningful line), `WWe` (`getInheritIndentForLine`), `o3o`
//!   (`getIndentForEnter`): WB 655084 / 655364 / 657104
//! - `EJ._enter`, `lineInsertBefore`, `lineInsertAfter`, `lineBreakInsert`: WB 668141 / 669918 /
//!   670180 / 670425
use crate::editor::TokenKind;
use crate::indent_rules::{
    AutoIndent, DECREASE_MASK, INCREASE_MASK, INDENT_NEXTLINE_MASK, IndentAction, IndentBudget,
    IndentConfig, MAX_INDENT_LINE, MAX_INDENT_SCAN_LINES, MatchedEnterRule, UNINDENT_MASK,
    indent_config,
};
use crate::{Editor, EditorError};
use nv_text::{SelRange, UndoGroup};
use std::collections::HashMap;
use std::ops::Range;

/// Leading ASCII spaces and tabs (`Gl` in VS Code).
pub(crate) fn leading_ws(line: &str) -> &str {
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

/// Byte index of the first non-whitespace (`' '` / `'\t'`) char, or `None` if all whitespace
/// (`Eg` returning `-1` in VS Code).
pub(crate) fn first_non_ws(line: &str) -> Option<usize> {
    line.bytes().position(|b| b != b' ' && b != b'\t')
}

/// Visual column after `s`, expanding tabs to multiples of `tab_size` (`il.visibleColumnFromColumn`).
pub(crate) fn visible_column(s: &str, tab_size: usize) -> usize {
    let tab = tab_size.max(1);
    let mut col = 0;
    for c in s.chars() {
        if c == '\t' {
            col = col - col % tab + tab;
        } else {
            col += 1;
        }
    }
    col
}

/// VS Code `EWe` / `Fur` (WB 485322 / 485110): normalize leading whitespace using `indent_size`
/// (pre-audit T21-19: `normalizeIndentation` uses `indent_size`, not `tab_size`).
pub(crate) fn normalize_indentation(s: &str, indent_size: usize, insert_spaces: bool) -> String {
    let step = indent_size.max(1);
    let split = first_non_ws(s).unwrap_or(s.len());
    let (ws, rest) = s.split_at(split);
    let mut t = 0usize;
    for b in ws.bytes() {
        if b == b'\t' {
            t = t - t % step + step;
        } else {
            t += 1;
        }
    }
    let mut out = String::with_capacity(t + rest.len());
    if !insert_spaces {
        let tabs = t / step;
        t %= step;
        for _ in 0..tabs {
            out.push('\t');
        }
    }
    for _ in 0..t {
        out.push(' ');
    }
    out.push_str(rest);
    out
}

/// VS Code `MI.shiftIndent` / `Jgt` (WB 649864 / 676181): spaces use `indent_size`, tabs use
/// `tab_size` (pre-audit T21-19).
pub(crate) fn shift_indent(
    s: &str,
    tab_size: usize,
    indent_size: usize,
    insert_spaces: bool,
) -> String {
    let tab = tab_size.max(1);
    let step = indent_size.max(1);
    let r = visible_column(s, tab);
    if insert_spaces {
        let next = r - r % step + step;
        " ".repeat(next)
    } else {
        let tabs = (r - r % tab + tab) / tab;
        "\t".repeat(tabs)
    }
}

/// VS Code `MI.unshiftIndent` / `VWe` (WB 649862 / 676282): spaces use `indent_size`, tabs use
/// `tab_size` (pre-audit T21-19).
pub(crate) fn unshift_indent(
    s: &str,
    tab_size: usize,
    indent_size: usize,
    insert_spaces: bool,
) -> String {
    let tab = tab_size.max(1);
    let step = indent_size.max(1);
    let r = visible_column(s, tab);
    if r == 0 {
        return String::new();
    }
    if insert_spaces {
        let prev = (r - 1) / step * step;
        " ".repeat(prev)
    } else {
        let tabs = (r - 1) / tab;
        "\t".repeat(tabs)
    }
}

/// Per-command cache of bracket-stripped lines (`f4t.getProcessedTokens`, WB 646279).
/// Populated lazily using localized tree walks (`string_and_comment_ranges_in`, R4).
pub(crate) struct ProcessedLines {
    cache: HashMap<usize, String>,
    /// Optional virtual replacement for one row (`rpr` in VS Code `o3o`).
    override_row: Option<(usize, String)>,
}

impl ProcessedLines {
    pub(crate) fn new() -> Self {
        Self {
            cache: HashMap::new(),
            override_row: None,
        }
    }

    pub(crate) fn with_override(&mut self, row: usize, line: String) {
        self.override_row = Some((row, line));
    }

    pub(crate) fn clear_override(&mut self) {
        self.override_row = None;
    }

    /// Fast check whether row `row` is strictly empty (`""`), honoring `override_row` without
    /// allocating a `String`.
    pub(crate) fn is_empty_row(&self, rope: &nv_text::Rope, row: usize) -> bool {
        if let Some((r, ref s)) = self.override_row
            && r == row
        {
            return s.is_empty();
        }
        rope.line_range(row).is_empty()
    }

    /// The raw line content, honoring `override_row` if set.
    pub(crate) fn raw_line(&self, ed: &Editor, row: usize) -> String {
        if let Some((r, ref s)) = self.override_row
            && r == row
        {
            return s.clone();
        }
        ed.line_text(row)
    }

    /// The bracket-stripped line content for `row` (brackets inside strings/comments removed),
    /// cached lazily for the duration of this command.
    pub(crate) fn line(&mut self, ed: &mut Editor, row: usize) -> &str {
        if let Some((r, _)) = self.override_row
            && r == row
        {
            return &self.override_row.as_ref().unwrap().1;
        }
        self.cache.entry(row).or_insert_with(|| {
            let line_range = ed.line_range(row);
            processed_slice(ed, line_range)
        })
    }
}

/// Slice `byte_range` (within a single line) with every bracket token inside a string, comment,
/// or regex stripped (`f4t.getProcessedTokens`, WB 646279).
pub(crate) fn processed_slice(ed: &mut Editor, byte_range: Range<usize>) -> String {
    if byte_range.is_empty() {
        return String::new();
    }
    let raw = ed.rope().slice(byte_range.clone()).into_owned();
    if raw.len() > MAX_INDENT_LINE {
        return raw;
    }
    let brackets = ed.language().brackets.brackets;
    if brackets.is_empty()
        || !brackets
            .iter()
            .any(|&(o, c)| raw.contains(o) || raw.contains(c))
    {
        return raw;
    }
    let literals = ed.string_and_comment_ranges_in(byte_range.clone());
    if literals.is_empty() {
        return raw;
    }
    let mut out = String::with_capacity(raw.len());
    let mut cursor = 0usize;
    for lit in literals {
        let s = lit.start.saturating_sub(byte_range.start).min(raw.len());
        let e = lit.end.saturating_sub(byte_range.start).min(raw.len());
        if e <= cursor || s >= raw.len() {
            continue;
        }
        let s = s.max(cursor);
        if s > cursor {
            out.push_str(&raw[cursor..s]);
        }
        strip_brackets(&raw[s..e], brackets, &mut out);
        cursor = e;
    }
    if cursor < raw.len() {
        out.push_str(&raw[cursor..]);
    }
    out
}

/// Append `text` to `out` with every bracket opener/closer in `brackets` removed (longest match
/// first, matching `bracketsNew.getBracketRegExp({global: true})`).
fn strip_brackets(text: &str, brackets: &[(&str, &str)], out: &mut String) {
    let mut i = 0;
    let bytes = text.as_bytes();
    while i < bytes.len() {
        let mut matched = 0usize;
        for &(open, close) in brackets {
            if open.len() > matched && text[i..].starts_with(open) {
                matched = open.len();
            }
            if close.len() > matched && text[i..].starts_with(close) {
                matched = close.len();
            }
        }
        if matched > 0 {
            i += matched;
        } else {
            let ch = text[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
}

fn is_js_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// VS Code `_createOpenBracketRegExp` (WB 547240): `(\b if word-start) + open + \s*$`.
fn matches_open_bracket(before: &str, open: &str) -> bool {
    if open.is_empty() {
        return false;
    }
    let trimmed = before.trim_end_matches(char::is_whitespace);
    let Some(prefix) = trimmed.strip_suffix(open) else {
        return false;
    };
    if open.chars().next().is_some_and(is_js_word_char) {
        prefix
            .chars()
            .next_back()
            .is_none_or(|c| !is_js_word_char(c))
    } else {
        true
    }
}

/// VS Code `_createCloseBracketRegExp` (WB 547240): `^\s* + close + (\b if word-end)`.
fn matches_close_bracket(after: &str, close: &str) -> bool {
    if close.is_empty() {
        return false;
    }
    let trimmed = after.trim_start_matches(char::is_whitespace);
    let Some(suffix) = trimmed.strip_prefix(close) else {
        return false;
    };
    if close.chars().next_back().is_some_and(is_js_word_char) {
        suffix.chars().next().is_none_or(|c| !is_js_word_char(c))
    } else {
        true
    }
}

/// VS Code `OnEnterSupport.onEnter` (WB 547240).
pub(crate) fn on_enter(
    auto_indent: AutoIndent,
    cfg: &IndentConfig,
    brackets: &[(&str, &str)],
    previous_line: &str,
    before: &str,
    after: &str,
    budget: &mut IndentBudget,
) -> Option<MatchedEnterRule> {
    let level = auto_indent.level();
    if level >= 3
        && let Some(action) = cfg.match_on_enter(previous_line, before, after, budget)
    {
        return Some(action);
    }
    if level >= 2 && !before.is_empty() && !after.is_empty() {
        for &(open, close) in brackets {
            if matches_open_bracket(before, open) && matches_close_bracket(after, close) {
                return Some(MatchedEnterRule {
                    indent: IndentAction::IndentOutdent,
                    append_text: None,
                    remove_text: 0,
                });
            }
        }
    }
    if level >= 2 && !before.is_empty() {
        for &(open, _) in brackets {
            if matches_open_bracket(before, open) {
                return Some(MatchedEnterRule {
                    indent: IndentAction::Indent,
                    append_text: None,
                    remove_text: 0,
                });
            }
        }
    }
    None
}

/// Result of `_J` (`getEnterAction`, WB 648730).
pub(crate) struct EnterAction {
    pub indent: IndentAction,
    pub append_text: String,
    pub indentation: String,
}

/// VS Code `v4t` (WB 648604, pre-audit T23-16): true when the cursor's language run on
/// `row` starts after column 0 and differs from column 0's language.
fn is_mixed_language_line(ed: &mut Editor, row: usize, offset: usize) -> bool {
    if !ed.has_injections() {
        return false;
    }
    let line_range = ed.line_range(row);
    if offset <= line_range.start {
        return false;
    }
    let probe = if offset == line_range.end && line_range.end > line_range.start {
        offset - 1
    } else {
        offset
    };
    ed.language_id_at(probe) != ed.language_id_at(line_range.start)
}

/// VS Code `_J` (`getEnterAction`, WB 648730).
pub(crate) fn enter_action(
    ed: &mut Editor,
    sel: SelRange,
    processed: &mut ProcessedLines,
    budget: &mut IndentBudget,
) -> Option<EnterAction> {
    let start_row = ed.row_of(sel.start());
    let end_row = ed.row_of(sel.end());
    let start_line_start = ed.line_start(start_row);
    let end_line_end = ed.line_range(end_row).end;

    // T23-18: `enter_action` uses the language at the selection start.
    let scoped = ed.language_info_at(sel.start());
    let lang_id = scoped.id;
    let brackets = scoped.brackets.brackets;
    let cfg = indent_config(lang_id);
    cfg.ensure_compiled();

    let prev = if start_row > 0 {
        processed.line(ed, start_row - 1).to_string()
    } else {
        String::new()
    };
    let before = processed_slice(ed, start_line_start..sel.start());
    let after = processed_slice(ed, sel.end()..end_line_end);

    let action = on_enter(
        ed.options.auto_indent,
        cfg,
        brackets,
        &prev,
        &before,
        &after,
        budget,
    )?;

    let mut append = action.append_text.unwrap_or("").to_string();
    if !append.is_empty() {
        if action.indent == IndentAction::Indent {
            append.insert(0, '\t');
        }
    } else if matches!(
        action.indent,
        IndentAction::Indent | IndentAction::IndentOutdent
    ) {
        append.push('\t');
    }

    // `m4t` (`getIndentationAtPosition`, WB 631212): leading ws of start line truncated to col.
    let start_line = ed.line_text(start_row);
    let col = sel.start() - start_line_start;
    let ws = leading_ws(&start_line);
    let mut indentation = ws[..ws.len().min(col)].to_string();
    if action.remove_text > 0 {
        let keep = indentation.len().saturating_sub(action.remove_text);
        indentation.truncate(keep);
    }

    Some(EnterAction {
        indent: action.indent,
        append_text: append,
        indentation,
    })
}

/// Result of `WWe` (`getInheritIndentForLine`, WB 655364).
#[derive(Clone, Debug)]
pub(crate) struct InheritIndent {
    pub indentation: String,
    pub action: Option<IndentAction>,
    pub line: Option<usize>,
}

enum PrecedingLine {
    /// Every line above `target_row` was strictly empty (`""`).
    AllEmpty,
    /// Found a meaningful line at this row.
    Row(usize),
    /// Walked off the top (after at least one whitespace/ignored line) or hit a scan/budget cap.
    None,
}

/// Scan backwards through `rope` strictly before `end_row` in 8 KiB chunks to find the last
/// row containing a non-whitespace (`' '`/`'\t'`) byte, skipping arbitrary runs of empty or
/// whitespace-only lines in microseconds instead of calling `line_range` per line (T21-13).
/// Returns `(Some(row), _)` when found, or `(None, all_strictly_empty)` when reaching row 0.
fn prev_non_ws_row(rope: &nv_text::Rope, end_row: usize) -> (Option<usize>, bool) {
    if end_row == 0 {
        return (None, true);
    }
    const WINDOW: usize = 8192;
    let mut end = if end_row < rope.len_lines() {
        rope.line_to_byte(end_row)
    } else {
        rope.len_bytes()
    };
    let mut saw_space_or_tab = false;
    while end > 0 {
        let start = end.saturating_sub(WINDOW);
        let chunks: Vec<&[u8]> = rope.byte_chunks(start..end).collect();
        let mut cursor = end;
        for chunk in chunks.into_iter().rev() {
            cursor -= chunk.len();
            for (i, &b) in chunk.iter().enumerate().rev() {
                match b {
                    b'\n' | b'\r' => {}
                    b' ' | b'\t' => saw_space_or_tab = true,
                    _ => return (Some(rope.offset_to_point(cursor + i).row), false),
                }
            }
        }
        end = start;
    }
    (None, !saw_space_or_tab)
}

/// VS Code `npr` (`getPrecedingValidLine`, WB 655084) combined with `WWe`'s all-empty check
/// (pre-audit T21-13, T21-14).
fn preceding_valid_line(
    ed: &mut Editor,
    target_row: usize,
    cfg: &IndentConfig,
    processed: &mut ProcessedLines,
    budget: &mut IndentBudget,
) -> PrecedingLine {
    if target_row == 0 {
        return PrecedingLine::AllEmpty;
    }
    let mut all_empty = true;
    let mut last_skipped: Option<usize> = None;
    let mut non_empty_scanned = 0usize;
    let rope = ed.rope();

    // T23-15: `npr` (WB 655084) stops at the first line whose column-0 language differs from
    // `target_row`'s column-0 language (returning `last_skipped`, or None if none skipped).
    if ed.has_injections() {
        let clamped_target = target_row.min((ed.line_count() as usize).saturating_sub(1));
        let target_lang = ed.language_id_at(ed.line_start(clamped_target));
        for i in (0..target_row).rev() {
            let row_lang = ed.language_id_at(ed.line_start(i));
            if row_lang != target_lang {
                return match last_skipped {
                    Some(r) => PrecedingLine::Row(r),
                    None => PrecedingLine::None,
                };
            }
            if processed.is_empty_row(&rope, i) {
                last_skipped = Some(i);
                continue;
            }
            all_empty = false;
            let raw = processed.raw_line(ed, i);
            if first_non_ws(&raw).is_none() {
                last_skipped = Some(i);
                continue;
            }
            non_empty_scanned += 1;
            if non_empty_scanned > MAX_INDENT_SCAN_LINES || budget.was_exhausted() {
                return PrecedingLine::None;
            }
            let line = processed.line(ed, i).to_string();
            if cfg.should_ignore(&line, budget) {
                last_skipped = Some(i);
                continue;
            }
            return PrecedingLine::Row(i);
        }
        return if all_empty {
            PrecedingLine::AllEmpty
        } else {
            PrecedingLine::None
        };
    }

    let mut cur_end = target_row;

    // Handle `override_row` individually if it lies below `cur_end`.
    if let Some((ov_row, _)) = processed.override_row
        && ov_row < cur_end
    {
        for i in (ov_row..cur_end).rev() {
            if processed.is_empty_row(&rope, i) {
                last_skipped = Some(i);
                continue;
            }
            all_empty = false;
            let raw = processed.raw_line(ed, i);
            if first_non_ws(&raw).is_none() {
                last_skipped = Some(i);
                continue;
            }
            non_empty_scanned += 1;
            if non_empty_scanned > MAX_INDENT_SCAN_LINES || budget.was_exhausted() {
                return PrecedingLine::None;
            }
            let line = processed.line(ed, i).to_string();
            if cfg.should_ignore(&line, budget) {
                last_skipped = Some(i);
                continue;
            }
            return PrecedingLine::Row(i);
        }
        cur_end = ov_row;
    }

    while cur_end > 0 {
        let (found, window_all_empty) = prev_non_ws_row(&rope, cur_end);
        let Some(i) = found else {
            if all_empty && window_all_empty {
                return PrecedingLine::AllEmpty;
            }
            let _ = last_skipped;
            return PrecedingLine::None;
        };
        all_empty = false;
        non_empty_scanned += 1;
        if non_empty_scanned > MAX_INDENT_SCAN_LINES || budget.was_exhausted() {
            return PrecedingLine::None;
        }
        let line = processed.line(ed, i).to_string();
        if cfg.should_ignore(&line, budget) {
            last_skipped = Some(i);
            cur_end = i;
            continue;
        }
        return PrecedingLine::Row(i);
    }

    let _ = last_skipped;
    if all_empty {
        PrecedingLine::AllEmpty
    } else {
        PrecedingLine::None
    }
}

/// VS Code `WWe` (`getInheritIndentForLine`, WB 655364).
/// `target_row` is 0-based (corresponds to `lineNumber - 1` in VS Code).
pub(crate) fn inherit_indent(
    ed: &mut Editor,
    target_row: usize,
    honor_indent_of_previous_line: bool,
    processed: &mut ProcessedLines,
    budget: &mut IndentBudget,
) -> Option<InheritIndent> {
    if ed.options.auto_indent.level() < 4 {
        return None;
    }
    // Always uses the document language's indentation rules (WB 655364, T23-15).
    let cfg = indent_config(ed.language().id);
    if !cfg.has_patterns() {
        return None;
    }
    let a = match preceding_valid_line(ed, target_row, cfg, processed, budget) {
        PrecedingLine::AllEmpty => {
            return Some(InheritIndent {
                indentation: String::new(),
                action: None,
                line: None,
            });
        }
        PrecedingLine::None => return None,
        PrecedingLine::Row(r) => r,
    };
    let line_a = processed.line(ed, a).to_string();
    let raw_a = processed.raw_line(ed, a);
    let indent_a = leading_ws(&raw_a).to_string();

    if cfg.should_increase(&line_a, budget) || cfg.should_indent_next_line(&line_a, budget) {
        return Some(InheritIndent {
            indentation: indent_a,
            action: Some(IndentAction::Indent),
            line: Some(a),
        });
    }
    if cfg.should_decrease(&line_a, budget) {
        return Some(InheritIndent {
            indentation: indent_a,
            action: None,
            line: Some(a),
        });
    }
    if a == 0 {
        return Some(InheritIndent {
            indentation: indent_a,
            action: None,
            line: Some(0),
        });
    }

    let c = a - 1;
    let line_c = processed.line(ed, c).to_string();
    let meta_c = cfg.metadata_with_budget(&line_c, budget);
    if (meta_c & (INCREASE_MASK | DECREASE_MASK)) == 0 && (meta_c & INDENT_NEXTLINE_MASK) != 0 {
        let mut chain_start = 0usize;
        let mut scanned = 0usize;
        for p in (0..c).rev() {
            scanned += 1;
            if scanned > MAX_INDENT_SCAN_LINES || budget.was_exhausted() {
                chain_start = p + 1;
                break;
            }
            let lp = processed.line(ed, p).to_string();
            if !cfg.should_indent_next_line(&lp, budget) {
                chain_start = p + 1;
                break;
            }
        }
        let raw_cs = processed.raw_line(ed, chain_start);
        return Some(InheritIndent {
            indentation: leading_ws(&raw_cs).to_string(),
            action: None,
            line: Some(chain_start),
        });
    }

    if honor_indent_of_previous_line {
        return Some(InheritIndent {
            indentation: indent_a,
            action: None,
            line: Some(a),
        });
    }

    // `!honor_indent_of_previous_line`: scan upward for increase / indentNextLine / decrease,
    // falling back to row 0 (pre-audit T21-15).
    let mut scanned = 0usize;
    for u in (0..=a).rev() {
        scanned += 1;
        if scanned > MAX_INDENT_SCAN_LINES || budget.was_exhausted() {
            break;
        }
        let lu = processed.line(ed, u).to_string();
        if cfg.should_increase(&lu, budget) {
            let raw_u = processed.raw_line(ed, u);
            return Some(InheritIndent {
                indentation: leading_ws(&raw_u).to_string(),
                action: Some(IndentAction::Indent),
                line: Some(u),
            });
        }
        if cfg.should_indent_next_line(&lu, budget) {
            // Bundle `hAe` inner loop re-checks `u` (`for(let m=u-1;m>0;m--)
            // if(!r.shouldIndentNextLine(u))`), which is true here, so it never breaks and
            // `p` stays 0: line 1 (`p + 1` 1-based, row 0 here) with its indentation (T21-15).
            let raw_0 = processed.raw_line(ed, 0);
            return Some(InheritIndent {
                indentation: leading_ws(&raw_0).to_string(),
                action: None,
                line: Some(0),
            });
        }
        if cfg.should_decrease(&lu, budget) {
            let raw_u = processed.raw_line(ed, u);
            return Some(InheritIndent {
                indentation: leading_ws(&raw_u).to_string(),
                action: None,
                line: Some(u),
            });
        }
    }
    let raw_0 = processed.raw_line(ed, 0);
    Some(InheritIndent {
        indentation: leading_ws(&raw_0).to_string(),
        action: None,
        line: Some(0),
    })
}

/// VS Code `o3o` (`getIndentForEnter`, WB 657104). Returns the `afterEnter` indentation string.
fn indent_for_enter(
    ed: &mut Editor,
    sel: SelRange,
    processed: &mut ProcessedLines,
    budget: &mut IndentBudget,
) -> Option<String> {
    if ed.options.auto_indent.level() < 4 {
        return None;
    }
    // T23-18: rule gate uses the language at the selection start.
    let scoped_lang = ed.language_id_at(sel.start());
    let cfg = indent_config(scoped_lang);
    if !cfg.has_patterns() {
        return None;
    }
    cfg.ensure_compiled();

    let start_row = ed.row_of(sel.start());
    let end_row = ed.row_of(sel.end());
    let start_line_start = ed.line_start(start_row);
    let end_line_end = ed.line_range(end_row).end;

    // T23-16: mixed-language line (`v4t`) keeps the line's own indentation for both lines.
    if is_mixed_language_line(ed, start_row, sel.start()) {
        let cur = ed.line_text(start_row);
        return Some(leading_ws(&cur).to_string());
    }

    let before = processed_slice(ed, start_line_start..sel.start());
    let after = processed_slice(ed, sel.end()..end_line_end);
    let before_indent = leading_ws(&before).to_string();

    processed.with_override(start_row, before);
    let inherited = inherit_indent(ed, start_row + 1, true, processed, budget);
    processed.clear_override();

    let tab_size = ed.options.tab_size as usize;
    let indent_size = ed.indent_size() as usize;
    let insert_spaces = ed.options.insert_spaces;

    let Some(b) = inherited else {
        return Some(before_indent);
    };
    let mut after_enter = b.indentation;
    if b.action == Some(IndentAction::Indent) {
        after_enter = shift_indent(&after_enter, tab_size, indent_size, insert_spaces);
    }
    if cfg.should_decrease(&after, budget) {
        after_enter = unshift_indent(&after_enter, tab_size, indent_size, insert_spaces);
    }
    Some(after_enter)
}

/// One Enter edit (replacement range, inserted text, caret offset within inserted text).
pub(crate) struct EnterEdit {
    pub range: Range<usize>,
    pub text: String,
    pub caret_offset: usize,
}

/// VS Code `EJ._enter` (WB 668141) for a single selection.
pub(crate) fn enter_edit(
    ed: &mut Editor,
    sel: SelRange,
    keep_position: bool,
    processed: &mut ProcessedLines,
    budget: &mut IndentBudget,
) -> EnterEdit {
    let eol = ed.eol();
    let tab_size = ed.options.tab_size as usize;
    let indent_size = ed.indent_size() as usize;
    let insert_spaces = ed.options.insert_spaces;
    let auto_indent = ed.options.auto_indent;

    if auto_indent == AutoIndent::None {
        let text = eol.to_string();
        let caret_offset = if keep_position { 0 } else { text.len() };
        return EnterEdit {
            range: sel.range(),
            text,
            caret_offset,
        };
    }

    let start_row = ed.row_of(sel.start());
    let start_line_start = ed.line_start(start_row);
    let start_line = ed.line_text(start_row);
    let start_col = sel.start() - start_line_start;
    let ws = leading_ws(&start_line);
    let current_indent = &ws[..ws.len().min(start_col)];

    // Cheap-to-tokenize guard (T21-12) or `autoIndent: keep`.
    if start_line.len() > MAX_INDENT_LINE || auto_indent == AutoIndent::Keep {
        let norm = normalize_indentation(current_indent, indent_size, insert_spaces);
        let text = format!("{eol}{norm}");
        let caret_offset = if keep_position { 0 } else { text.len() };
        return EnterEdit {
            range: sel.range(),
            text,
            caret_offset,
        };
    }

    if let Some(act) = enter_action(ed, sel, processed, budget) {
        match act.indent {
            IndentAction::None | IndentAction::Indent => {
                let combined = format!("{}{}", act.indentation, act.append_text);
                let norm = normalize_indentation(&combined, indent_size, insert_spaces);
                let text = format!("{eol}{norm}");
                let caret_offset = if keep_position { 0 } else { text.len() };
                return EnterEdit {
                    range: sel.range(),
                    text,
                    caret_offset,
                };
            }
            IndentAction::IndentOutdent => {
                let close_indent =
                    normalize_indentation(&act.indentation, indent_size, insert_spaces);
                let combined = format!("{}{}", act.indentation, act.append_text);
                let mid_indent = normalize_indentation(&combined, indent_size, insert_spaces);
                let first = format!("{eol}{mid_indent}");
                let caret_offset = if keep_position { 0 } else { first.len() };
                let text = format!("{first}{eol}{close_indent}");
                return EnterEdit {
                    range: sel.range(),
                    text,
                    caret_offset,
                };
            }
            IndentAction::Outdent => {
                let unshifted =
                    unshift_indent(&act.indentation, tab_size, indent_size, insert_spaces);
                let combined = format!("{unshifted}{}", act.append_text);
                let norm = normalize_indentation(&combined, indent_size, insert_spaces);
                let text = format!("{eol}{norm}");
                let caret_offset = if keep_position { 0 } else { text.len() };
                return EnterEdit {
                    range: sel.range(),
                    text,
                    caret_offset,
                };
            }
        }
    }

    if auto_indent.level() >= 4
        && let Some(after_enter) = indent_for_enter(ed, sel, processed, budget)
    {
        let end_row = ed.row_of(sel.end());
        let end_line_range = ed.line_range(end_row);
        let end_line = ed.line_text(end_row);
        let end_col = sel.end() - end_line_range.start;
        let first_non = first_non_ws(&end_line);

        let range_end = match first_non {
            Some(h) => sel.end().max(end_line_range.start + h),
            // Pre-audit T21-18: whitespace-only end row consumes to its line end.
            None => end_line_range.end,
        };
        let norm = normalize_indentation(&after_enter, indent_size, insert_spaces);
        let text = format!("{eol}{norm}");
        let caret_offset = if keep_position {
            0
        } else {
            let mut g = 0isize;
            if let Some(h) = first_non
                && end_col <= h
            {
                let mut vis = visible_column(&end_line[..end_col], tab_size);
                // Pre-audit T21-17: tab mode measures the caret in indent_size units.
                if !insert_spaces {
                    vis = vis.div_ceil(indent_size.max(1));
                }
                g = (vis as isize - norm.len() as isize).min(0);
            }
            ((text.len() as isize) + g).max(eol.len() as isize) as usize
        };
        return EnterEdit {
            range: sel.start()..range_end,
            text,
            caret_offset,
        };
    }

    let norm = normalize_indentation(current_indent, indent_size, insert_spaces);
    let text = format!("{eol}{norm}");
    let caret_offset = if keep_position { 0 } else { text.len() };
    EnterEdit {
        range: sel.range(),
        text,
        caret_offset,
    }
}

/// Build Enter edits for all selections, sharing one [`ProcessedLines`] cache and one
/// [`IndentBudget`] across the entire command (R4, R5).
pub(crate) fn enter_edits(
    ed: &mut Editor,
    keep_position: bool,
) -> (Vec<(Range<usize>, String)>, Vec<usize>) {
    // Compile patterns before starting the command budget so one-time compilation never eats it.
    indent_config(ed.language().id).ensure_compiled();
    let mut processed = ProcessedLines::new();
    let mut budget = IndentBudget::new();
    let sels: Vec<SelRange> = ed.selections.ranges().to_vec();
    let mut edits = Vec::with_capacity(sels.len());
    let mut offsets = Vec::with_capacity(sels.len());
    for sel in sels {
        let e = enter_edit(ed, sel, keep_position, &mut processed, &mut budget);
        edits.push((e.range, e.text));
        offsets.push(e.caret_offset);
    }
    // Two cursors inside the same line's leading whitespace could both extend past the
    // second cursor; clamp so edits remain strictly non-overlapping.
    for i in 0..edits.len().saturating_sub(1) {
        let next_start = edits[i + 1].0.start;
        if edits[i].0.end > next_start {
            edits[i].0.end = next_start;
        }
    }
    (edits, offsets)
}

/// Build edits for `editor.action.insertLineAfter` (WB `lineInsertAfter` 670180).
pub(crate) fn insert_line_after_edits(
    ed: &mut Editor,
    rows: &[usize],
) -> (Vec<(Range<usize>, String)>, Vec<usize>) {
    indent_config(ed.language().id).ensure_compiled();
    let mut processed = ProcessedLines::new();
    let mut budget = IndentBudget::new();
    let mut edits = Vec::with_capacity(rows.len());
    let mut offsets = Vec::with_capacity(rows.len());
    for &row in rows {
        let at = ed.line_range(row).end;
        let e = enter_edit(ed, SelRange::cursor(at), false, &mut processed, &mut budget);
        edits.push((e.range, e.text));
        offsets.push(e.caret_offset);
    }
    (edits, offsets)
}

pub(crate) type EditList = Vec<(Range<usize>, String)>;

/// Build edits for `editor.action.insertLineBefore` (WB `lineInsertBefore` 669918, T21-21).
pub(crate) fn insert_line_before_edits(
    ed: &mut Editor,
    rows: &[usize],
) -> (EditList, Vec<usize>, bool) {
    indent_config(ed.language().id).ensure_compiled();
    let mut processed = ProcessedLines::new();
    let mut budget = IndentBudget::new();
    let eol = ed.eol();
    let mut edits = Vec::with_capacity(rows.len());
    let mut offsets = Vec::with_capacity(rows.len());
    let mut any_auto_ws = false;
    for &row in rows {
        if row == 0 {
            edits.push((0..0, eol.to_string()));
            offsets.push(0);
        } else {
            let at = ed.line_range(row - 1).end;
            let e = enter_edit(ed, SelRange::cursor(at), false, &mut processed, &mut budget);
            edits.push((e.range, e.text));
            offsets.push(e.caret_offset);
            any_auto_ws = true;
        }
    }
    (edits, offsets, any_auto_ws)
}

// ---- Task 22: auto-indent on type (`w4t`/`n3o`), electric chars (`_4t`), paste (`UCe`) ----

/// VS Code `n3o` (`getIndentActionForType`, WB 657688).
fn indent_for_type(
    ed: &mut Editor,
    sel: SelRange,
    typed: &str,
    processed: &mut ProcessedLines,
    budget: &mut IndentBudget,
) -> Option<String> {
    if ed.options.auto_indent.level() < 4 {
        return None;
    }
    let start_row = ed.row_of(sel.start());
    // T23-16: mixed-language line (`v4t`) returns None.
    if is_mixed_language_line(ed, start_row, sel.start()) {
        return None;
    }
    let scoped = ed.language_info_at(sel.start());
    let cfg = indent_config(scoped.id);
    if !cfg.has_patterns() {
        return None;
    }
    cfg.ensure_compiled();
    let end_row = ed.row_of(sel.end());
    let start_line_start = ed.line_start(start_row);
    let end_line_end = ed.line_range(end_row).end;

    let before = processed_slice(ed, start_line_start..sel.start());
    let after = processed_slice(ed, sel.end()..end_line_end);
    let f = format!("{before}{after}");
    let v = format!("{before}{typed}{after}");

    let tab_size = ed.options.tab_size as usize;
    let indent_size = ed.indent_size() as usize;
    let insert_spaces = ed.options.insert_spaces;

    if !cfg.should_decrease(&f, budget) && cfg.should_decrease(&v, budget) {
        let s = inherit_indent(ed, start_row, false, processed, budget)?;
        let mut y = s.indentation;
        if s.action != Some(IndentAction::Indent) {
            y = unshift_indent(&y, tab_size, indent_size, insert_spaces);
        }
        return Some(y);
    }

    if sel.is_empty() && start_row > 0 {
        let prev = ed.line_text(start_row - 1);
        if cfg.should_indent_next_line(&prev, budget) && cfg.should_increase(&v, budget) {
            let w = inherit_indent(ed, start_row, false, processed, budget)?.indentation;
            let cur_line = ed.line_text(start_row);
            let k = leading_ws(&cur_line);
            let r_eq = shift_indent(&w, tab_size, indent_size, insert_spaces) == k;
            let n_blank = first_non_ws(&f).is_none();
            let opens_pair = scoped
                .brackets
                .auto_closing_pairs
                .iter()
                .any(|p| p.open.ends_with(typed));
            if r_eq && n_blank && opens_pair {
                return Some(w);
            }
        }
    }
    None
}

/// VS Code `w4t.getEdits` (WB 659688): auto-indent on typed characters (e.g. `}`, `{` after
/// single-statement `if`). Combines with `auto_closing_pair` when both fire (`z2i`).
pub(crate) fn try_type_indent(ed: &mut Editor, text: &str) -> Result<bool, EditorError> {
    if ed.options.auto_indent.level() < 4 {
        return Ok(false);
    }
    let sels: Vec<SelRange> = ed.selections.ranges().to_vec();
    for sel in &sels {
        if ed.line_range(ed.row_of(sel.end())).len() > MAX_INDENT_LINE {
            return Ok(false);
        }
    }
    // Check that two cursors do not share the same start line (rewriting from col 0 twice
    // would produce overlapping ranges).
    for w in sels.windows(2) {
        if ed.row_of(w[0].end()) >= ed.row_of(w[1].start()) {
            return Ok(false);
        }
    }

    indent_config(ed.language().id).ensure_compiled();
    let mut processed = ProcessedLines::new();
    let mut budget = IndentBudget::new();
    let indent_size = ed.indent_size() as usize;
    let insert_spaces = ed.options.insert_spaces;

    let mut targets: Vec<(SelRange, String)> = Vec::with_capacity(sels.len());
    for sel in sels {
        let Some(indent) = indent_for_type(ed, sel, text, &mut processed, &mut budget) else {
            return Ok(false);
        };
        let start_row = ed.row_of(sel.start());
        let start_line_start = ed.line_start(start_row);
        let start_line = ed.line_text(start_row);
        let col = sel.start() - start_line_start;
        let ws = leading_ws(&start_line);
        let cur = &ws[..ws.len().min(col)];
        let norm_cur = normalize_indentation(cur, indent_size, insert_spaces);
        let norm_target = normalize_indentation(&indent, indent_size, insert_spaces);
        if norm_target == norm_cur {
            return Ok(false);
        }
        targets.push((sel, norm_target));
    }

    // If typing a single char that also triggers an auto-closing pair (e.g. `if (a)\n    |` + `{`),
    // combine the re-indent and auto-close into one edit (`w4t._getIndentationAndAutoClosingPairEdits`).
    let single_char = {
        let mut cs = text.chars();
        match (cs.next(), cs.next()) {
            (Some(c), None) => Some(c),
            _ => None,
        }
    };
    let ac_pair = single_char
        .filter(|_| ed.options.auto_closing_brackets)
        .and_then(|c| crate::editing::auto_closing_pair(ed, c))
        .filter(|p| p.open.len() == text.len());

    let mut edits = Vec::with_capacity(targets.len());
    let mut offsets = Vec::with_capacity(targets.len());
    for (sel, norm_target) in targets {
        let start_row = ed.row_of(sel.start());
        let start_line_start = ed.line_start(start_row);
        let start_line = ed.line_text(start_row);
        let col = sel.start() - start_line_start;
        let mut out = norm_target;
        if let Some(first_non) = first_non_ws(&start_line)
            && first_non < col
        {
            out.push_str(&start_line[first_non..col]);
        }
        out.push_str(text);
        let caret = out.len();
        if let Some(pair) = ac_pair {
            out.push_str(pair.close);
        }
        edits.push((start_line_start..sel.end(), out));
        offsets.push(caret);
    }

    ed.buf_mut().break_undo_group();
    let primary = ed.selections.primary_index();
    ed.edit_placing_auto_whitespace(&edits, &offsets, primary, UndoGroup::Typing)?;
    if let Some(pair) = ac_pair
        && pair.close.chars().count() == 1
    {
        let heads: Vec<usize> = ed.selections.ranges().iter().map(|r| r.head).collect();
        ed.autoclosed.extend(heads);
        ed.autoclosed.sort_unstable();
        ed.autoclosed.dedup();
    }
    Ok(true)
}

/// Maximum number of lines scanned upward by `findMatchingBracketUp` (WB 666980: `500`).
const MAX_ELECTRIC_SCAN_LINES: usize = 500;

/// VS Code `_4t._typeInterceptorElectricChar` (WB 666666) + `Jjt.onElectricCharacter` (WB 545040)
/// + `findMatchingBracketUp` (WB 667281).
pub(crate) fn try_electric_char(ed: &mut Editor, c: char) -> Result<bool, EditorError> {
    if ed.selections.len() != 1 {
        return Ok(false);
    }
    let sel = *ed.selections.primary();
    if !sel.is_empty() {
        return Ok(false);
    }
    let row = ed.row_of(sel.head);
    let line_range = ed.line_range(row);
    if line_range.len() > MAX_INDENT_LINE {
        return Ok(false);
    }

    // Trigger set comes from the document language's brackets (WB `e.electricChars`, T23-17).
    let doc_brackets = ed.language().brackets.brackets;
    if !doc_brackets.iter().any(|&(_, close)| close.ends_with(c)) {
        return Ok(false);
    }

    // Pre-audit T22-04: skip when the token AT the cursor (or last token at line end) is a
    // comment, string, or regex.
    if ed.token_kind_at(sel.head) != TokenKind::Other {
        return Ok(false);
    }

    let line = ed.line_text(row);
    let col = sel.head - line_range.start;
    let before_plus = format!("{}{c}", &line[..col]);

    // T23-17: `onElectricCharacter` (matching closer & alignment) uses the scoped language
    // at the cursor, gated above by the document language's trigger set.
    let scoped_brackets = ed.language_info_at(sel.head).brackets.brackets;
    // Find the longest closer ending `before_plus` (that is not also an opener) with only
    // whitespace before it on this line (`Jjt.onElectricCharacter`).
    let mut matched: Option<(&str, &str)> = None;
    for &(open, close) in scoped_brackets {
        if before_plus.ends_with(close)
            && !scoped_brackets.iter().any(|&(o, _)| o == close)
            && matched.is_none_or(|(_, best)| close.len() > best.len())
        {
            let prefix = &before_plus[..before_plus.len() - close.len()];
            if first_non_ws(prefix).is_none() {
                matched = Some((open, close));
            }
        }
    }
    let Some((open, close)) = matched else {
        return Ok(false);
    };

    // Search upward up to 500 lines for the matching opener (ignoring strings/comments via
    // localized `string_and_comment_ranges_in`, R4).
    let Some(open_row) = find_matching_opener_up(ed, row, open, close) else {
        return Ok(false);
    };
    if open_row == row {
        return Ok(false);
    }

    let open_line = ed.line_text(open_row);
    let target = normalize_indentation(
        leading_ws(&open_line),
        ed.indent_size() as usize,
        ed.options.insert_spaces,
    );
    let first_non = first_non_ws(&line).unwrap_or(col);
    let mid = if first_non < col {
        &line[first_non..col]
    } else {
        ""
    };
    let text = format!("{target}{mid}{c}");
    let offset = text.len();
    ed.edit_placing(
        &[(line_range.start..sel.head, text)],
        &[offset],
        0,
        UndoGroup::Typing,
    )?;
    // WB 667200: `shouldPushStackElementBefore: false, shouldPushStackElementAfter: true`.
    ed.buf_mut().break_undo_group();
    Ok(true)
}

/// Scan lines strictly above `from_row` (up to [`MAX_ELECTRIC_SCAN_LINES`]) for the matching
/// `open` of `close`, ignoring occurrences inside strings, comments, or regexes.
fn find_matching_opener_up(
    ed: &mut Editor,
    from_row: usize,
    open: &str,
    close: &str,
) -> Option<usize> {
    if from_row == 0 {
        return None;
    }
    let min_row = from_row.saturating_sub(MAX_ELECTRIC_SCAN_LINES);
    let mut depth = 0usize;
    for r in (min_row..from_row).rev() {
        let lr = ed.line_range(r);
        if lr.is_empty() || lr.len() > MAX_INDENT_LINE {
            continue;
        }
        let raw = ed.rope().slice(lr.clone()).into_owned();
        let literals = ed.string_and_comment_ranges_in(lr.clone());
        let in_literal = |local_pos: usize| -> bool {
            let abs = lr.start + local_pos;
            literals.iter().any(|lit| lit.start <= abs && abs < lit.end)
        };
        // Collect non-literal occurrences of `open` and `close` left-to-right, then walk
        // right-to-left so matching pairs cancel cleanly.
        let mut events: Vec<bool> = Vec::new(); // true = open, false = close
        let mut i = 0;
        let bytes = raw.as_bytes();
        while i < bytes.len() {
            if in_literal(i) {
                i += raw[i..].chars().next().map_or(1, char::len_utf8);
                continue;
            }
            if raw[i..].starts_with(open) {
                events.push(true);
                i += open.len();
            } else if raw[i..].starts_with(close) {
                events.push(false);
                i += close.len();
            } else {
                i += raw[i..].chars().next().map_or(1, char::len_utf8);
            }
        }
        for is_open in events.into_iter().rev() {
            if is_open {
                if depth == 0 {
                    return Some(r);
                }
                depth -= 1;
            } else {
                depth += 1;
            }
        }
    }
    None
}

/// VS Code `UCe` (`getGoodIndentForLine`, WB 656250), using document language (pre-audit T22-09).
fn good_indent_for_line(
    ed: &mut Editor,
    row: usize,
    processed: &mut ProcessedLines,
    budget: &mut IndentBudget,
) -> Option<String> {
    if ed.options.auto_indent.level() < 4 {
        return None;
    }
    let cfg = indent_config(ed.language().id);
    if !cfg.has_patterns() {
        return None;
    }
    let brackets = ed.language().brackets.brackets;
    let tab_size = ed.options.tab_size as usize;
    let indent_size = ed.indent_size() as usize;
    let insert_spaces = ed.options.insert_spaces;

    let l = inherit_indent(ed, row, true, processed, budget)?;
    let row_processed = processed.line(ed, row).to_string();
    if let Some(u) = l.line {
        let mut all_blank_between = true;
        for h in u..row.saturating_sub(1) {
            if first_non_ws(&processed.raw_line(ed, h)).is_some() {
                all_blank_between = false;
                break;
            }
        }
        if all_blank_between {
            let line_u = processed.raw_line(ed, u);
            if let Some(act) = on_enter(
                ed.options.auto_indent,
                cfg,
                brackets,
                "",
                &line_u,
                "",
                budget,
            ) {
                let mut g = leading_ws(&line_u).to_string();
                if act.remove_text > 0 {
                    g.truncate(g.len().saturating_sub(act.remove_text));
                }
                match act.indent {
                    IndentAction::Indent | IndentAction::IndentOutdent => {
                        g = shift_indent(&g, tab_size, indent_size, insert_spaces);
                    }
                    IndentAction::Outdent => {
                        g = unshift_indent(&g, tab_size, indent_size, insert_spaces);
                    }
                    IndentAction::None => {}
                }
                if cfg.should_decrease(&row_processed, budget) {
                    g = unshift_indent(&g, tab_size, indent_size, insert_spaces);
                }
                if let Some(app) = act.append_text {
                    g.push_str(app);
                }
                return Some(leading_ws(&g).to_string());
            }
        }
    }

    if cfg.should_decrease(&row_processed, budget) {
        if l.action == Some(IndentAction::Indent) {
            Some(l.indentation)
        } else {
            Some(unshift_indent(
                &l.indentation,
                tab_size,
                indent_size,
                insert_spaces,
            ))
        }
    } else if l.action == Some(IndentAction::Indent) {
        Some(shift_indent(
            &l.indentation,
            tab_size,
            indent_size,
            insert_spaces,
        ))
    } else {
        Some(l.indentation)
    }
}

/// VS Code `lR` (WB 3084736): indentation width counting `\t` as `tab_size` and other chars as 1.
fn paste_indent_width(ws: &str, tab_size: usize) -> usize {
    ws.chars()
        .map(|c| if c == '\t' { tab_size } else { 1 })
        .sum()
}

/// VS Code `Xxe` (WB 3084824): format `spaces` columns as tabs+spaces or spaces.
fn paste_format_indent(spaces: usize, tab_size: usize, insert_spaces: bool) -> String {
    if insert_spaces {
        " ".repeat(spaces)
    } else {
        let tab = tab_size.max(1);
        format!("{}{}", "\t".repeat(spaces / tab), " ".repeat(spaces % tab))
    }
}

/// VS Code `AutoIndentOnPaste.trigger` (WB 3561400): re-indent a single-cursor paste in its own
/// undo step when `editor.autoIndentOnPaste` is true and `editor.autoIndent` is `"full"`
/// (independent of `editor.formatOnPaste`, T21-04; always uses document language, T22-09).
pub(crate) fn paste_reindent(ed: &mut Editor, range: Range<usize>) -> Result<(), EditorError> {
    if !ed.options.auto_indent_on_paste
        || ed.options.auto_indent.level() < 4
        || ed.selections.len() != 1
        || range.is_empty()
    {
        return Ok(());
    }
    // Skip if pasted range contains only whitespace (`rangeContainsOnlyWhitespaceCharacters`).
    if ed
        .rope()
        .slice(range.clone())
        .chars()
        .all(char::is_whitespace)
    {
        return Ok(());
    }
    // Skip when `!autoIndentOnPasteWithinString` and start or end sits in a string (`vwr`, WB 3563605).
    if !ed.options.auto_indent_on_paste_within_string
        && (ed.token_kind_at(range.start) == TokenKind::String
            || ed.token_kind_at(range.end) == TokenKind::String)
    {
        return Ok(());
    }
    let start_row = ed.row_of(range.start);
    let end_row = ed.row_of(range.end);
    if ed.line_range(start_row).len() > MAX_INDENT_LINE {
        return Ok(());
    }
    let cfg = indent_config(ed.language().id);
    if !cfg.has_patterns() {
        return Ok(());
    }
    cfg.ensure_compiled();

    let tab_size = ed.options.tab_size as usize;
    let insert_spaces = ed.options.insert_spaces;
    let mut processed = ProcessedLines::new();
    let mut budget = IndentBudget::new();
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();

    let mut h = ed.line_text(start_row);
    let start_col = range.start - ed.line_start(start_row);
    if first_non_ws(&h[..start_col]).is_none()
        && let Some(f) = good_indent_for_line(ed, start_row, &mut processed, &mut budget)
    {
        let v = leading_ws(&h);
        let b = paste_indent_width(&f, tab_size);
        let s = paste_indent_width(v, tab_size);
        if b != s {
            let y = paste_format_indent(b, tab_size, insert_spaces);
            let ls = ed.line_start(start_row);
            edits.push((ls..ls + v.len(), y.clone()));
            h = format!("{y}{}", &h[v.len()..]);
        } else {
            let meta = cfg.metadata_with_budget(&h, &mut budget);
            if meta == 0 || meta == UNINDENT_MASK {
                return Ok(());
            }
        }
    }

    let mut p = start_row;
    while p < end_row {
        if first_non_ws(&ed.line_text(p + 1)).is_none() {
            p += 1;
            continue;
        }
        break;
    }

    if p != end_row {
        processed.with_override(start_row, h);
        let good = good_indent_for_line(ed, p + 1, &mut processed, &mut budget);
        processed.clear_override();
        if let Some(v) = good {
            let b = paste_indent_width(&v, tab_size);
            let s = paste_indent_width(leading_ws(&ed.line_text(p + 1)), tab_size);
            if b != s {
                let diff = b as isize - s as isize;
                for w in p + 1..=end_row {
                    let line_w = ed.line_text(w);
                    let k = leading_ws(&line_w);
                    let target_w =
                        (paste_indent_width(k, tab_size) as isize + diff).max(0) as usize;
                    let n_str = paste_format_indent(target_w, tab_size, insert_spaces);
                    if n_str != k {
                        let ls = ed.line_start(w);
                        edits.push((ls..ls + k.len(), n_str));
                    }
                }
            }
        }
    }

    if !edits.is_empty() {
        ed.buf_mut().break_undo_group();
        let delta: isize = edits
            .iter()
            .map(|(r, t)| t.len() as isize - r.len() as isize)
            .sum();
        ed.edit(&edits, UndoGroup::Break)?;
        ed.buf_mut().break_undo_group();
        if let Some(pasted) = &mut ed.pasted {
            pasted.end = (pasted.end as isize + delta).max(pasted.start as isize) as usize;
        }
    }
    Ok(())
}

#[cfg(test)]
mod processed_slice_tests {
    use super::processed_slice;
    use crate::EditorOptions;
    use crate::testing::editor_with;

    #[test]
    fn brackets_inside_a_string_are_stripped_even_when_slice_starts_or_ends_inside_it() {
        let src = "let s = \"[a](b)\" + (1);\n";
        let mut ed = editor_with(&format!("{src}|"), Some("rust"), EditorOptions::default());
        let q0 = src.find('"').unwrap();
        let line_end = src.len() - 1;
        // Starts mid-string: string brackets stripped, code `(1)` after string kept.
        let out = processed_slice(&mut ed, q0 + 1..line_end);
        assert!(out.contains("(1)"), "{out}");
        assert!(
            !out[..out.find('"').unwrap()].contains(['(', '[', ']', ')']),
            "{out}"
        );
        // Ends mid-string right after `(` inside string: that `(` is stripped.
        let paren = src.find('(').unwrap();
        let out = processed_slice(&mut ed, 0..paren + 1);
        assert!(!out.contains('('), "{out}");
    }
}
