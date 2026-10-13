//! What the editor highlights around the selections: the matching-bracket pair
//! (`editor.matchBrackets`, VS Code's bracket controller `a5`) and the other occurrences of
//! the selected text (`editor.selectionHighlight`, its `mae` / `n2i` / `P5t`).
use crate::{Editor, search, words};
use nv_settings::{MatchBrackets, SelectedTextMatchMode};
use nv_text::Selections;
use std::{
    hash::{Hash, Hasher},
    ops::Range,
    rc::Rc,
};

/// `_recomputeBrackets`: more cursors than this highlight nothing.
pub const MAX_BRACKET_CURSORS: usize = 100;

/// The most pairs `bracket_ranges` walks out through.
const MAX_BRACKET_RANGES: usize = 256;
/// `$3n`: the most occurrences of the selected text that are highlighted.
pub const SELECTION_HIGHLIGHT_LIMIT: usize = 999;
/// `_updateBracketsSoon`, ms. The editor caches the lookup, so the view needs no timer.
pub const BRACKET_DELAY_MS: u64 = 50;
/// `mae.updateSoon`, ms: how long after a content change the occurrences are searched again.
pub const SELECTION_HIGHLIGHT_DELAY_MS: u64 = 300;

/// The most bytes the pair searches of one call read in all, whatever the cursor count.
const BRACKET_CALL_BUDGET: usize = 1 << 20;

/// A bracket pair to highlight, buffer bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BracketHighlight {
    pub open: Range<usize>,
    pub close: Range<usize>,
    /// A pair `matchBracket` found also gets an overview ruler mark; an enclosing one does not.
    pub overview: bool,
}

/// `editor.selectionHighlight`, `selectionHighlightMaxLength`, `selectionHighlightMultiline`
/// and `selectedTextMatchMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectionHighlightOptions {
    pub enabled: bool,
    pub max_length: u32,
    pub multiline: bool,
    pub match_mode: SelectedTextMatchMode,
}

/// What the cached lists were made for.
#[derive(Clone, Debug, PartialEq, Eq)]
struct BracketKey {
    version: u64,
    selections: u64,
    mode: MatchBrackets,
    focused: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SelectionKey {
    version: u64,
    selections: u64,
    opts: SelectionHighlightOptions,
    text_focused: bool,
    /// The find widget's state, which can supply the text.
    find: u64,
}

/// The last answers of [`Editor::bracket_highlights`] and [`Editor::selection_highlights`].
#[derive(Default)]
pub(crate) struct HighlightCache {
    brackets: Option<(BracketKey, Rc<[BracketHighlight]>)>,
    selection: Option<(SelectionKey, Rc<[Range<usize>]>)>,
}

/// A hash of the selections: the cache key, without a copy per frame.
fn selections_hash(s: &Selections) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.primary_index().hash(&mut h);
    for r in s.ranges() {
        (r.anchor, r.head).hash(&mut h);
    }
    h.finish()
}

impl Editor {
    /// `a5._recomputeBrackets`: the pairs to highlight for the empty selections, sorted by
    /// position, one entry per pair. `widget_focused` is `hasWidgetFocus()` (the editor or its
    /// find widget). Cached per (version, selections, mode, focus).
    pub fn bracket_highlights(
        &mut self,
        mode: MatchBrackets,
        widget_focused: bool,
    ) -> Vec<BracketHighlight> {
        self.bracket_highlights_shared(mode, widget_focused)
            .to_vec()
    }

    /// [`Editor::bracket_highlights`] without a copy of the cached list.
    pub fn bracket_highlights_shared(
        &mut self,
        mode: MatchBrackets,
        widget_focused: bool,
    ) -> Rc<[BracketHighlight]> {
        if mode == MatchBrackets::Never
            || !widget_focused
            || self.selections.len() > MAX_BRACKET_CURSORS
        {
            return Rc::from([]);
        }
        let key = BracketKey {
            version: self.version(),
            selections: selections_hash(&self.selections),
            mode,
            focused: widget_focused,
        };
        if let Some((k, list)) = &self.highlight_cache.brackets
            && *k == key
        {
            return list.clone();
        }
        let list: Rc<[BracketHighlight]> = self.compute_bracket_highlights(mode).into();
        self.highlight_cache.brackets = Some((key, list.clone()));
        list
    }

    /// `TBe`, the bracket selection-range provider: for each pair around `pos`, innermost
    /// first, the range inside it and the range with it, the latter followed by
    /// `_addBracketLeading`'s variants that take in the line the bracket opens on.
    pub fn bracket_ranges(&mut self, pos: usize) -> Vec<Range<usize>> {
        let rope = self.rope();
        let config = self.language.brackets;
        let mut out: Vec<Range<usize>> = Vec::new();
        let mut at = pos;
        // Each step starts at the opener, so a pair is never found twice.
        for _ in 0..MAX_BRACKET_RANGES {
            let Some((open, close)) = crate::brackets::enclosing_pair(
                &mut self.brackets,
                &rope,
                self.syntax.borrow_mut().as_mut(),
                config,
                at,
            ) else {
                break;
            };
            out.push(open.end..close.start);
            let outer = open.start..close.end;
            out.push(outer.clone());
            let (first, last) = (rope.byte_to_line(outer.start), rope.byte_to_line(outer.end));
            if first != last {
                let col = |row: usize, byte: usize| {
                    rope.line_text(row)[..byte - rope.line_range(row).start]
                        .chars()
                        .count()
                };
                let indent = |row: usize| {
                    let t = rope.line_text(row);
                    (!t.trim().is_empty()).then(|| t.len() - t.trim_start().len())
                };
                let start = rope.line_range(first).start;
                if let Some(n) = indent(first)
                    && start + n != outer.start
                {
                    out.push(start + n..outer.end);
                    out.push(start..outer.end);
                }
                if let Some(prev) = first.checked_sub(1)
                    && let Some(n) = indent(prev)
                {
                    let t = rope.line_text(prev);
                    let line = rope.line_range(prev).start;
                    let a = col(prev, line + n);
                    let last_ws = t.trim_end().chars().count();
                    if a == col(first, outer.start) && a != last_ws {
                        out.push(line + n..outer.end);
                        out.push(line..outer.end);
                    }
                }
            }
            if open.start == 0 {
                break;
            }
            at = open.start;
        }
        out
    }

    fn compute_bracket_highlights(&mut self, mode: MatchBrackets) -> Vec<BracketHighlight> {
        let rope = self.rope();
        let config = self.language.brackets;
        let mut heads: Vec<usize> = self
            .selections
            .ranges()
            .iter()
            .filter(|r| r.is_empty())
            .map(|r| r.head)
            .collect();
        heads.sort_unstable();
        heads.dedup();
        let work_before = self.brackets.scanned;
        let mut out: Vec<BracketHighlight> = Vec::new();
        for head in heads {
            if self.brackets.scanned - work_before > BRACKET_CALL_BUDGET {
                break;
            }
            let found = crate::brackets::match_pair(
                &mut self.brackets,
                &rope,
                self.syntax.borrow_mut().as_mut(),
                config,
                head,
            );
            let (pair, overview) = match found {
                Some(pair) => (Some(pair), true),
                None if mode == MatchBrackets::Always => (
                    crate::brackets::enclosing_pair(
                        &mut self.brackets,
                        &rope,
                        self.syntax.borrow_mut().as_mut(),
                        config,
                        head,
                    ),
                    false,
                ),
                None => (None, false),
            };
            let Some((open, close)) = pair else { continue };
            match out.iter_mut().find(|h| h.open == open) {
                Some(existing) => existing.overview |= overview,
                None => out.push(BracketHighlight {
                    open,
                    close,
                    overview,
                }),
            }
        }
        out.sort_by_key(|h| h.open.start);
        out
    }

    /// `mae._createState` and `_setState`: the ranges to highlight, sorted, at most 999.
    pub fn selection_highlights(
        &mut self,
        opts: &SelectionHighlightOptions,
        text_focused: bool,
    ) -> Vec<Range<usize>> {
        self.selection_highlights_shared(opts, text_focused)
            .to_vec()
    }

    /// [`Editor::selection_highlights`] without a copy of the cached list.
    pub fn selection_highlights_shared(
        &mut self,
        opts: &SelectionHighlightOptions,
        text_focused: bool,
    ) -> Rc<[Range<usize>]> {
        // `isTooLargeForTokenization`: no occurrence search over a huge text.
        if !opts.enabled || self.large_file {
            return Rc::from([]);
        }
        let key = SelectionKey {
            version: self.version(),
            selections: selections_hash(&self.selections),
            opts: *opts,
            text_focused,
            find: {
                let f = &self.find.state;
                let mut h = std::collections::hash_map::DefaultHasher::new();
                (f.revealed, f.is_regex, f.whole_word, f.match_case).hash(&mut h);
                f.search.hash(&mut h);
                h.finish()
            },
        };
        if let Some((k, list)) = &self.highlight_cache.selection
            && *k == key
        {
            return list.clone();
        }
        let list: Rc<[Range<usize>]> = self.compute_selection_highlights(opts, text_focused).into();
        self.highlight_cache.selection = Some((key, list.clone()));
        list
    }

    fn compute_selection_highlights(
        &mut self,
        opts: &SelectionHighlightOptions,
        text_focused: bool,
    ) -> Vec<Range<usize>> {
        let rope = self.rope();
        let primary = *self.selections.primary();
        if !opts.multiline && rope.byte_to_line(primary.start()) != rope.byte_to_line(primary.end())
        {
            return Vec::new();
        }
        let find = &self.find.state;
        let (text, match_case, whole_word) =
            if !text_focused && find.revealed && !find.search.is_empty() {
                // The find widget already highlights its own string, except for a regular
                // expression, which it matches differently from the literal text.
                if !find.is_regex {
                    return Vec::new();
                }
                (find.search.clone(), find.match_case, find.whole_word)
            } else {
                if self.selections.len() == 1 && primary.is_empty() {
                    // The word at the cursor is the document highlight's job.
                    return Vec::new();
                }
                let (match_case, whole_word) = match opts.match_mode {
                    SelectedTextMatchMode::FindOptions => (find.match_case, find.whole_word),
                    SelectedTextMatchMode::CaseSensitive => (true, false),
                    SelectedTextMatchMode::CaseInsensitive => (false, false),
                };
                // A UTF-16 unit is at most three bytes, so a selection over three times the
                // limit in bytes is too long whatever it holds: decided before it is copied.
                if opts.max_length > 0 && primary.range().len() > 3 * opts.max_length as usize {
                    return Vec::new();
                }
                let text = selection_text(&rope.slice(primary.range()));
                if self.selections.len() > 1 {
                    let fold = |s: &str| {
                        if match_case {
                            s.to_string()
                        } else {
                            s.to_lowercase()
                        }
                    };
                    let want = fold(&text);
                    let primary_ix = self.selections.primary_index();
                    let same = self.selections.ranges().iter().enumerate().all(|(i, r)| {
                        i == primary_ix
                            || (!r.is_empty()
                                && fold(&selection_text(&rope.slice(r.range()))) == want)
                    });
                    if !same {
                        return Vec::new();
                    }
                }
                (text, match_case, whole_word)
            };
        if text.is_empty() || text.bytes().all(|b| b == b' ' || b == b'\t') {
            return Vec::new();
        }
        if opts.max_length > 0 && text.encode_utf16().count() > opts.max_length as usize {
            return Vec::new();
        }
        let seps = self.options.word_separators.clone();
        let found = search::find(
            &rope,
            0..rope.len_bytes(),
            &text,
            match_case,
            SELECTION_HIGHLIGHT_LIMIT,
            |m| !whole_word || is_whole_word(&rope, &m, &seps),
        );
        // A match that starts where a selection does, or overlaps a non-empty one, is the
        // selection itself (touching is not overlapping).
        let sels = self.selections.ranges();
        found
            .into_iter()
            .filter(|m| {
                let first = sels.partition_point(|s| s.end() < m.start);
                !sels[first..]
                    .iter()
                    .take_while(|s| s.start() <= m.end)
                    .any(|s| {
                        s.start() == m.start
                            || (!s.is_empty() && s.start() < m.end && m.start < s.end())
                    })
            })
            .collect()
    }
}

/// The search text of a selection: `\r\n` reads as `\n`.
fn selection_text(text: &str) -> String {
    if text.contains('\r') {
        text.replace("\r\n", "\n")
    } else {
        text.to_string()
    }
}

/// No word character right outside `m` (VS Code's `isValidMatch`).
fn is_whole_word(rope: &nv_text::Rope, m: &Range<usize>, seps: &str) -> bool {
    let before = rope
        .slice(m.start.saturating_sub(4)..m.start)
        .chars()
        .next_back();
    let after = rope
        .slice(m.end..(m.end + 4).min(rope.len_bytes()))
        .chars()
        .next();
    let edge = |c: Option<char>| {
        // A line break is a line edge.
        c.is_none_or(|c| {
            matches!(c, '\n' | '\r') || words::classify(c, seps) != words::CharClass::Regular
        })
    };
    edge(before) && edge(after)
}
