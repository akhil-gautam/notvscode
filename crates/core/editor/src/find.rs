//! In-editor find and replace: VS Code's `FindReplaceState`, `FindModel` and
//! `ReplacePattern` over the editor. The view renders the widget from [`FindState`] and
//! [`MatchInfo`] and paints [`Editor::find_matches`]; every action is a registered command.
//! Regexes use `regex`, and `fancy-regex` for the look-around and backreferences JS has
//! (see `nv_regex`).
use crate::{
    Editor, EditorError,
    words::{self, CharClass},
};
use nv_command::Args;
pub use nv_regex::is_multiline_regex_source;
use nv_regex::{Budget, SearchRegex, Segment};
pub use nv_regex::{MAX_BACKTRACKING_LINE, TOO_EXPENSIVE, long_lines_message};
use nv_text::{Assoc, Bias, SelRange, Selections, UndoGroup};
use std::{ops::Range, sync::Arc, time::Duration};

type R = Result<(), EditorError>;

/// VS Code highlights (and counts) at most this many matches; the count then reads "19999+".
pub const MATCHES_LIMIT: usize = 19_999;
/// A selection this long or longer does not seed the find input.
const SEED_MAX_LEN: usize = 524_288;

pub const NO_RESULTS: &str = "No results";
/// Tooltip of the count once [`MATCHES_LIMIT`] is reached (`{0}` is the limit).
pub const MATCHES_COUNT_LIMIT_TITLE: &str =
    "Only the first {0} results are highlighted, but all find operations work on the entire text.";

/// Which widget input the view should focus after a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FindFocus {
    FindInput,
    ReplaceInput,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FindState {
    pub search: String,
    pub replace: String,
    pub is_regex: bool,
    pub whole_word: bool,
    pub match_case: bool,
    pub preserve_case: bool,
    /// The widget is open.
    pub revealed: bool,
    /// The replace row is expanded.
    pub replace_revealed: bool,
    /// "Find in Selection": the selections it was turned on with (byte ranges).
    pub scope: Option<Vec<Range<usize>>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchInfo {
    /// 1-based index of the match the selection is on; 0 when it is before every match ("?").
    pub position: usize,
    /// Matches found, at most [`MATCHES_LIMIT`].
    pub count: usize,
    /// The regex does not compile, or the search gave up ([`TOO_EXPENSIVE`]); the find
    /// input shows it as an error.
    pub error: Option<String>,
    /// Lines too long for the backtracking engine, not searched
    /// ([`MAX_BACKTRACKING_LINE`]); the find input says so ([`long_lines_message`]).
    pub long_lines_skipped: usize,
}

impl MatchInfo {
    /// The widget's count: "No results", "? of 5", "2 of 5", "1 of 19999+".
    pub fn label(&self) -> String {
        if self.count == 0 {
            return NO_RESULTS.to_string();
        }
        let mut count = self.count.to_string();
        if self.limit_hit() {
            count.push('+');
        }
        let position = match self.position {
            0 => "?".to_string(),
            n => n.to_string(),
        };
        format!("{position} of {count}")
    }

    pub fn limit_hit(&self) -> bool {
        self.count >= MATCHES_LIMIT
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CacheKey {
    version: u64,
    search: String,
    is_regex: bool,
    whole_word: bool,
    match_case: bool,
    scope: Option<Vec<Range<usize>>>,
    word_separators: String,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct FindModel {
    pub state: FindState,
    /// Where find-as-you-type searches from (VS Code `FindDecorations` start position).
    pub start: usize,
    pub focus_request: Option<FindFocus>,
    key: Option<CacheKey>,
    matches: Arc<[Range<usize>]>,
    matches_gen: u64,
    error: Option<String>,
    long_lines: usize,
}

/// Command ids handled here; `Editor::run` does not move the find start position for them.
pub const FIND_COMMANDS: &[&str] = &[
    "actions.find",
    "actions.findWithSelection",
    "editor.action.startFindReplaceAction",
    "editor.action.nextMatchFindAction",
    "editor.action.previousMatchFindAction",
    "editor.action.nextSelectionMatchFindAction",
    "editor.action.previousSelectionMatchFindAction",
    "editor.action.selectAllMatches",
    "editor.action.replaceOne",
    "editor.action.replaceAll",
    "closeFindWidget",
    "toggleFindCaseSensitive",
    "toggleFindWholeWord",
    "toggleFindRegex",
    "toggleFindInSelection",
    "togglePreserveCase",
];

// ---- query ------------------------------------------------------------------------------

/// VS Code `strings.escapeRegExpCharacters`.
pub fn escape_regexp_characters(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if "\\{}*+?|^$.[]()".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// VS Code `SearchParams.parseSearchRequest`: `None` for an empty search string.
fn compile(state: &FindState) -> Result<Option<SearchRegex>, String> {
    if state.search.is_empty() {
        return Ok(None);
    }
    let source = if state.is_regex {
        state.search.clone()
    } else {
        regex::escape(&state.search)
    };
    SearchRegex::new(&source, !state.match_case).map(Some)
}

/// VS Code `isValidMatch` for "Match Whole Word": each end touches the haystack edge, a
/// non-word char, or the match itself starts/ends with a non-word char.
fn is_valid_match(hay: &str, m: &Range<usize>, seps: &str) -> bool {
    // A line break is a boundary too (VS Code `leftIsWordBounday` / `rightIsWordBounday`).
    let regular =
        |c: char| c != '\n' && c != '\r' && words::classify(c, seps) == CharClass::Regular;
    let inner = &hay[m.clone()];
    let left = m.start == 0
        || hay[..m.start]
            .chars()
            .next_back()
            .is_none_or(|c| !regular(c))
        || inner.chars().next().is_some_and(|c| !regular(c));
    let right = m.end == hay.len()
        || hay[m.end..].chars().next().is_none_or(|c| !regular(c))
        || inner.chars().next_back().is_some_and(|c| !regular(c));
    left && right
}

/// The ranges searched: the (line-extended) scope, or the whole text.
fn haystacks(text: &str, scope: Option<&[Range<usize>]>) -> Vec<Range<usize>> {
    match scope {
        None => std::iter::once(0..text.len()).collect(),
        Some(s) => s
            .iter()
            .filter(|r| {
                r.start <= r.end
                    && r.end <= text.len()
                    && text.is_char_boundary(r.start)
                    && text.is_char_boundary(r.end)
            })
            .cloned()
            .collect(),
    }
}

struct Query<'a> {
    re: SearchRegex,
    whole_word: bool,
    seps: &'a str,
    /// Search the text as a whole (with LF line breaks) instead of line by line.
    multiline: bool,
    /// A literal search without line breaks: matches never touch a line break, so the
    /// haystacks are searched whole (the same matches as line by line, faster).
    single_line_literal: bool,
}

fn segments<'t>(
    text: &'t str,
    q: &Query,
    h: Range<usize>,
) -> Box<dyn Iterator<Item = Segment<'t>> + 't> {
    if q.single_line_literal {
        return Box::new(std::iter::once(Segment::borrowed(text, h)));
    }
    nv_regex::segments(text, h, q.multiline)
}

/// A match with its capture groups.
type GroupMatch = (Range<usize>, Vec<Option<String>>);

/// Time one search (every line of it) may spend in the backtracking engine before it
/// stops with [`TOO_EXPENSIVE`]; it runs on the UI thread.
const FIND_BUDGET: Duration = Duration::from_millis(500);

/// Every match (at most `limit`, counting rejected whole-word candidates like VS Code's
/// loop), with its groups when `with_groups`, and the lines skipped as too long for the
/// backtracking engine. [`TOO_EXPENSIVE`] when that engine used up the search's budget.
fn search(
    text: &str,
    q: &Query,
    scope: Option<&[Range<usize>]>,
    limit: usize,
    with_groups: bool,
) -> Result<(Vec<GroupMatch>, usize), String> {
    let mut out = Vec::new();
    let mut budget = Budget::new(FIND_BUDGET);
    for h in haystacks(text, scope) {
        for seg in segments(text, q, h) {
            let hay = seg.text();
            let mut push = |r: Range<usize>, groups: Vec<Option<String>>| {
                if out.len() >= limit {
                    return false;
                }
                if !q.whole_word || is_valid_match(hay, &r, q.seps) {
                    out.push((seg.original(r.start)..seg.original(r.end), groups));
                }
                true
            };
            let more = if with_groups {
                q.re.captures_iter(hay, &mut budget)
                    .all(|caps| push(caps.range(), caps.strings()))
            } else {
                q.re.find_iter(hay, &mut budget)
                    .all(|r| push(r, Vec::new()))
            };
            if budget.is_exhausted() {
                return Err(TOO_EXPENSIVE.to_string());
            }
            if !more {
                return Ok((out, budget.long_lines_skipped()));
            }
        }
    }
    Ok((out, budget.long_lines_skipped()))
}

/// The matches, and the lines skipped for their length.
fn find_all(
    text: &str,
    q: &Query,
    scope: Option<&[Range<usize>]>,
    limit: usize,
) -> Result<(Vec<Range<usize>>, usize), String> {
    let (found, skipped) = search(text, q, scope, limit, false)?;
    Ok((found.into_iter().map(|(r, _)| r).collect(), skipped))
}

/// Matches with their capture groups (`None` for a group that did not take part).
fn find_all_captures(
    text: &str,
    q: &Query,
    scope: Option<&[Range<usize>]>,
) -> Result<Vec<GroupMatch>, String> {
    search(text, q, scope, usize::MAX, true).map(|(found, _)| found)
}

/// First match starting at or after `pos`, wrapping to the first (`matchAfterPosition`).
fn match_after(matches: &[Range<usize>], pos: usize) -> Option<Range<usize>> {
    matches
        .iter()
        .find(|m| m.start >= pos)
        .or(matches.first())
        .cloned()
}

/// Last match ending at or before `pos`, wrapping to the last (`matchBeforePosition`).
fn match_before(matches: &[Range<usize>], pos: usize) -> Option<Range<usize>> {
    matches
        .iter()
        .rev()
        .find(|m| m.end <= pos)
        .or(matches.last())
        .cloned()
}

// ---- replace pattern --------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
enum Piece {
    Static(String),
    Group { index: usize, case_ops: Vec<char> },
}

/// VS Code `ReplacePattern`: `$0`/`$&` the match, `$1`–`$99` groups, `$$`, `\n`, `\t`, `\\`,
/// and the case operators `\u \l \U \L` before a group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplacePattern {
    pieces: Vec<Piece>,
}

impl ReplacePattern {
    pub fn literal(value: &str) -> Self {
        Self {
            pieces: vec![Piece::Static(value.to_string())],
        }
    }

    /// VS Code `parseReplaceString`.
    pub fn parse(source: &str) -> Self {
        let chars: Vec<char> = source.chars().collect();
        let mut p = Parser {
            chars: &chars,
            last: 0,
            pieces: Vec::new(),
            current: String::new(),
        };
        let mut case_ops: Vec<char> = Vec::new();
        let len = chars.len();
        let mut t = 0;
        while t < len {
            let c = chars[t];
            if c == '\\' {
                t += 1;
                if t >= len {
                    break;
                }
                let r = chars[t];
                match r {
                    '\\' => {
                        p.emit_unchanged(t - 1);
                        p.emit_static("\\", t + 1);
                    }
                    'n' => {
                        p.emit_unchanged(t - 1);
                        p.emit_static("\n", t + 1);
                    }
                    't' => {
                        p.emit_unchanged(t - 1);
                        p.emit_static("\t", t + 1);
                    }
                    'u' | 'U' | 'l' | 'L' => {
                        p.emit_unchanged(t - 1);
                        p.emit_static("", t + 1);
                        case_ops.push(r);
                    }
                    _ => {}
                }
                t += 1;
                continue;
            }
            if c == '$' {
                t += 1;
                if t >= len {
                    break;
                }
                let r = chars[t];
                if r == '$' {
                    p.emit_unchanged(t - 1);
                    p.emit_static("$", t + 1);
                } else if r == '0' || r == '&' {
                    p.emit_unchanged(t - 1);
                    p.emit_group(0, t + 1, std::mem::take(&mut case_ops));
                } else if let Some(d) = r.to_digit(10).filter(|d| *d >= 1) {
                    let mut index = d as usize;
                    match chars.get(t + 1).and_then(|c| c.to_digit(10)) {
                        Some(d2) => {
                            t += 1;
                            index = index * 10 + d2 as usize;
                            p.emit_unchanged(t - 2);
                        }
                        None => p.emit_unchanged(t - 1),
                    }
                    p.emit_group(index, t + 1, std::mem::take(&mut case_ops));
                }
            }
            t += 1;
        }
        p.emit_unchanged(len);
        if !p.current.is_empty() {
            p.pieces.push(Piece::Static(std::mem::take(&mut p.current)));
        }
        Self { pieces: p.pieces }
    }

    /// Whether building needs the match's groups (not a single static string).
    pub fn has_replacement_patterns(&self) -> bool {
        !matches!(self.pieces.as_slice(), [] | [Piece::Static(_)])
    }

    /// `groups[0]` is the whole match. `preserve_case` only applies to a static pattern.
    pub fn build(&self, groups: &[Option<String>], preserve_case: bool) -> String {
        match self.pieces.as_slice() {
            [] => String::new(),
            [Piece::Static(value)] => {
                if preserve_case {
                    case_preserved(groups, value)
                } else {
                    value.clone()
                }
            }
            pieces => {
                let mut out = String::new();
                for piece in pieces {
                    match piece {
                        Piece::Static(s) => out.push_str(s),
                        Piece::Group { index, case_ops } => {
                            out.push_str(&apply_case_ops(&substitute(*index, groups), case_ops))
                        }
                    }
                }
                out
            }
        }
    }
}

struct Parser<'a> {
    chars: &'a [char],
    last: usize,
    pieces: Vec<Piece>,
    current: String,
}

impl Parser<'_> {
    fn emit_unchanged(&mut self, to: usize) {
        if to > self.last {
            self.current.extend(&self.chars[self.last..to]);
        }
        self.last = to;
    }
    fn emit_static(&mut self, value: &str, next: usize) {
        self.current.push_str(value);
        self.last = next;
    }
    fn emit_group(&mut self, index: usize, next: usize, case_ops: Vec<char>) {
        if !self.current.is_empty() {
            self.pieces
                .push(Piece::Static(std::mem::take(&mut self.current)));
        }
        self.pieces.push(Piece::Group { index, case_ops });
        self.last = next;
    }
}

/// `$12` with fewer than 12 groups is `$1` then "2"; with no such group at all it stays
/// literal.
fn substitute(mut index: usize, groups: &[Option<String>]) -> String {
    if groups.is_empty() {
        return String::new();
    }
    if index == 0 {
        return groups[0].clone().unwrap_or_default();
    }
    let mut rest = String::new();
    while index > 0 {
        if index < groups.len() {
            return groups[index].clone().unwrap_or_default() + &rest;
        }
        rest.insert_str(0, &(index % 10).to_string());
        index /= 10;
    }
    format!("${rest}")
}

fn apply_case_ops(value: &str, ops: &[char]) -> String {
    if ops.is_empty() {
        return value.to_string();
    }
    let mut out = String::new();
    let mut op = 0;
    for (i, c) in value.char_indices() {
        if op >= ops.len() {
            out.push_str(&value[i..]);
            break;
        }
        match ops[op] {
            'U' => out.extend(c.to_uppercase()),
            'u' => {
                out.extend(c.to_uppercase());
                op += 1;
            }
            'L' => out.extend(c.to_lowercase()),
            'l' => {
                out.extend(c.to_lowercase());
                op += 1;
            }
            _ => out.push(c),
        }
    }
    out
}

/// VS Code `buildReplaceStringWithCasePreserved`.
pub fn case_preserved(groups: &[Option<String>], value: &str) -> String {
    let Some(Some(m)) = groups.first() else {
        return value.to_string();
    };
    if m.is_empty() {
        return value.to_string();
    }
    let split_alike = |sep: char| {
        m.contains(sep) && value.contains(sep) && m.split(sep).count() == value.split(sep).count()
    };
    let (hyphens, underscores) = (split_alike('-'), split_alike('_'));
    if hyphens && !underscores {
        return per_part(m, value, '-');
    }
    if !hyphens && underscores {
        return per_part(m, value, '_');
    }
    if m.to_uppercase() == *m {
        return value.to_uppercase();
    }
    if m.to_lowercase() == *m {
        return value.to_lowercase();
    }
    let first: String = m.chars().take(1).collect();
    let mut rest = value.chars();
    match rest.next() {
        Some(c) if first.to_lowercase() != first => c.to_uppercase().chain(rest).collect(),
        Some(c) if first.to_uppercase() != first => c.to_lowercase().chain(rest).collect(),
        _ => value.to_string(),
    }
}

fn per_part(m: &str, value: &str, sep: char) -> String {
    let parts: Vec<&str> = m.split(sep).collect();
    value
        .split(sep)
        .enumerate()
        .map(|(i, v)| case_preserved(&[parts.get(i).map(|p| p.to_string())], v))
        .collect::<Vec<_>>()
        .join(&sep.to_string())
}

// ---- editor model -----------------------------------------------------------------------

impl Editor {
    pub fn find_state(&self) -> &FindState {
        &self.find.state
    }

    /// The view consumes this after a find command to move focus into the widget.
    pub fn take_find_focus(&mut self) -> Option<FindFocus> {
        self.find.focus_request.take()
    }

    /// Typing in the find input: re-search and select the next match from where find
    /// started (VS Code `cursorMoveOnType`).
    pub fn set_find_search(&mut self, search: &str) {
        if self.find.state.search == search {
            return;
        }
        self.find.state.search = search.to_string();
        let start = self.find.start;
        if !self.find_matches().is_empty() {
            self.move_to_next_match_from(start);
        }
    }

    /// Whether a find for `search` (with the current options) runs on the backtracking
    /// engine, whose searches may cost up to their budget each: the widget then waits for
    /// typing to pause before searching.
    pub fn find_uses_backtracking(&self, search: &str) -> bool {
        let state = FindState {
            search: search.to_string(),
            ..self.find.state.clone()
        };
        compile(&state).is_ok_and(|re| re.is_some_and(|re| re.is_fancy()))
    }

    pub fn set_find_replace(&mut self, replace: &str) {
        self.find.state.replace = replace.to_string();
    }

    /// Clicking a toggle in the widget (the `toggleFind*` commands do the same).
    pub fn set_find_options(&mut self, is_regex: bool, whole_word: bool, match_case: bool) {
        let s = &mut self.find.state;
        (s.is_regex, s.whole_word, s.match_case) = (is_regex, whole_word, match_case);
    }

    /// The widget's chevron: show or hide the replace row.
    pub fn set_find_replace_revealed(&mut self, revealed: bool) {
        self.find.state.replace_revealed = revealed;
    }

    /// The scope actually searched: multi-line ranges cover whole lines, and a range ending
    /// at a line start stops at the previous line's end.
    pub fn find_scope(&self) -> Option<Vec<Range<usize>>> {
        let scope = self.find.state.scope.as_ref()?;
        Some(
            scope
                .iter()
                .map(|r| {
                    let (sr, er) = (self.row_of(r.start), self.row_of(r.end));
                    if sr == er {
                        return r.clone();
                    }
                    let last = if r.end == self.line_start(er) {
                        er - 1
                    } else {
                        er
                    };
                    self.line_start(sr)..self.line_range(last).end
                })
                .collect(),
        )
    }

    fn find_key(&self) -> CacheKey {
        let s = &self.find.state;
        CacheKey {
            version: self.version(),
            search: s.search.clone(),
            is_regex: s.is_regex,
            whole_word: s.whole_word,
            match_case: s.match_case,
            scope: s.scope.clone(),
            word_separators: self.options.word_separators.clone(),
        }
    }

    fn query(&self) -> Result<Option<Query<'_>>, String> {
        let s = &self.find.state;
        let multiline = if s.is_regex {
            is_multiline_regex_source(&s.search)
        } else {
            s.search.contains('\n')
        };
        Ok(compile(s)?.map(|re| Query {
            re,
            whole_word: s.whole_word,
            seps: &self.options.word_separators,
            multiline,
            single_line_literal: !s.is_regex && !s.search.contains(['\n', '\r']),
        }))
    }

    /// Highlighted matches (at most [`MATCHES_LIMIT`]), in document order.
    pub fn find_matches(&mut self) -> &[Range<usize>] {
        let key = self.find_key();
        if self.find.key.as_ref() != Some(&key) {
            let scope = self.find_scope();
            // The text is read only for a search that has something to look for.
            let ((matches, long_lines), error) = match self.query().and_then(|q| {
                q.map(|q| find_all(&self.text(), &q, scope.as_deref(), MATCHES_LIMIT))
                    .transpose()
            }) {
                Ok(found) => (found.unwrap_or_default(), None),
                Err(e) => ((Vec::new(), 0), Some(e)),
            };
            self.find.matches = matches.into();
            self.find.matches_gen += 1;
            self.find.error = error;
            self.find.long_lines = long_lines;
            self.find.key = Some(key);
        }
        &self.find.matches
    }

    /// Bumped whenever the computed find matches list is replaced (cache keys).
    pub fn find_matches_generation(&self) -> u64 {
        self.find.matches_gen
    }

    /// [`Self::find_matches`] as a shared list: a frame takes it by reference count.
    pub fn find_matches_shared(&mut self) -> Arc<[Range<usize>]> {
        self.find_matches();
        self.find.matches.clone()
    }

    /// Every match, past the highlight limit too (navigation and replace work on all).
    /// A search that gives up past the limit finds nothing and says so on the find input.
    fn all_find_matches(&mut self) -> Vec<Range<usize>> {
        let limited = self.find_matches();
        if limited.len() < MATCHES_LIMIT {
            return limited.to_vec();
        }
        let scope = self.find_scope();
        let found = match self.query() {
            Ok(Some(q)) => find_all(&self.text(), &q, scope.as_deref(), usize::MAX),
            Ok(None) => return Vec::new(),
            Err(e) => Err(e),
        };
        match found {
            Ok((all, _)) => all,
            Err(e) => {
                self.find.error = Some(e);
                Vec::new()
            }
        }
    }

    /// Every match with its groups, for replacing; a search that gives up finds nothing
    /// (so nothing is edited) and says so on the find input.
    fn find_captures_for_replace(&mut self) -> Vec<GroupMatch> {
        let scope = self.find_scope();
        let found = match self.query() {
            Ok(Some(q)) => find_all_captures(&self.text(), &q, scope.as_deref()),
            Ok(None) => return Vec::new(),
            Err(e) => Err(e),
        };
        found.unwrap_or_else(|e| {
            self.find.error = Some(e);
            Vec::new()
        })
    }

    pub fn find_match_info(&mut self) -> MatchInfo {
        let sel = self.selections.primary().range();
        let matches = self.find_matches();
        let count = matches.len();
        // Sorted and disjoint: the first match that does not end before the selection.
        let first = matches.partition_point(|m| m.end < sel.start);
        let position = match matches.get(first) {
            Some(m) if m.start <= sel.end => first + 1,
            _ => matches.partition_point(|m| m.start < sel.start),
        };
        let position = if position > count { 0 } else { position };
        MatchInfo {
            position,
            count,
            error: self.find.error.clone(),
            long_lines_skipped: self.find.long_lines,
        }
    }

    /// The match the primary selection is exactly on (painted as the current match).
    pub fn current_find_match(&mut self) -> Option<Range<usize>> {
        let sel = self.selections.primary().range();
        let matches = self.find_matches();
        let at = matches.partition_point(|m| m.start < sel.start);
        matches.get(at).filter(|m| **m == sel).cloned()
    }

    fn set_current_find_match(&mut self, m: Range<usize>) {
        self.selections = Selections::single(SelRange::new(m.start, m.end));
        self.reveal_offset_center_if_outside(m.start);
    }

    fn uses_line_anchors(&self) -> bool {
        let s = &self.find.state;
        s.is_regex && (s.search.contains('^') || s.search.contains('$'))
    }

    /// VS Code `_nextSearchPosition`: past an empty match.
    fn next_search_position(&self, pos: usize) -> usize {
        let row = self.row_of(pos);
        if self.uses_line_anchors() || pos >= self.line_range(row).end {
            if row + 1 >= self.row_count() {
                0
            } else {
                self.line_start(row + 1)
            }
        } else {
            pos + self.char_after(pos).map_or(1, char::len_utf8)
        }
    }

    /// VS Code `_prevSearchPosition`.
    fn prev_search_position(&self, pos: usize) -> usize {
        let row = self.row_of(pos);
        if self.uses_line_anchors() || pos <= self.line_start(row) {
            let prev = if row == 0 {
                self.row_count() - 1
            } else {
                row - 1
            };
            self.line_range(prev).end
        } else {
            pos - self.char_before(pos).map_or(1, char::len_utf8)
        }
    }

    fn move_to_next_match_from(&mut self, pos: usize) {
        let matches = self.all_find_matches();
        let Some(mut m) = match_after(&matches, pos) else {
            return;
        };
        if m.is_empty() && m.start == pos {
            let next = self.next_search_position(pos);
            if let Some(n) = match_after(&matches, next) {
                m = n;
            }
        }
        self.set_current_find_match(m);
    }

    fn move_to_prev_match_from(&mut self, pos: usize) {
        let matches = self.all_find_matches();
        let Some(mut m) = match_before(&matches, pos) else {
            return;
        };
        if m.is_empty() && m.start == pos {
            let prev = self.prev_search_position(pos);
            if let Some(p) = match_before(&matches, prev) {
                m = p;
            }
        }
        self.set_current_find_match(m);
    }

    /// Word under an empty primary selection or the selected text (VS Code
    /// `getSelectionSearchString`); `multiple` also accepts a multi-line selection.
    fn selection_search_string(&self, multiple: bool) -> Option<String> {
        let sel = self.selections.primary().range();
        if !multiple && self.row_of(sel.start) != self.row_of(sel.end) {
            return None;
        }
        if sel.is_empty() {
            let row = self.row_of(sel.start);
            let start = self.line_start(row);
            let line = self.line_text(row);
            return words::word_at(&line, sel.start - start, &self.options.word_separators)
                .map(|w| line[w].to_string());
        }
        (sel.len() < SEED_MAX_LEN).then(|| self.rope().slice(sel).into_owned())
    }

    /// VS Code `CommonFindController._start`.
    fn start_find(&mut self, seed: Seed, force_replace: bool, focus: Option<FindFocus>) {
        let was_visible = self.find.state.revealed;
        let seeded = match seed {
            Seed::None => None,
            Seed::Single => self.selection_search_string(false).map(|s| {
                if self.find.state.is_regex {
                    escape_regexp_characters(&s)
                } else {
                    s
                }
            }),
            Seed::Multiple => self.selection_search_string(true),
        };
        let s = &mut self.find.state;
        if let Some(seeded) = seeded {
            s.search = seeded;
        }
        s.revealed = true;
        if force_replace {
            s.replace_revealed = true;
        } else if !was_visible {
            s.replace_revealed = false;
        }
        self.find.focus_request = focus;
        self.find.start = self.selections.primary().head;
    }

    /// Replace byte ranges of the text (sorted, not overlapping) as one undo step: the
    /// Search view's Replace All in a file open in an editor.
    pub fn apply_replacements(
        &mut self,
        edits: &[(Range<usize>, String)],
    ) -> Result<(), EditorError> {
        if edits.is_empty() {
            return Ok(());
        }
        self.catch_up();
        self.buf_mut().break_undo_group();
        self.edit(edits, UndoGroup::Break)?;
        self.buf_mut().break_undo_group();
        Ok(())
    }

    /// Select `range` and bring it mid-viewport if it is off screen (opening a search
    /// result).
    pub fn select_and_reveal(&mut self, range: Range<usize>) {
        let len = self.rope().len_bytes();
        let (start, end) = (
            self.rope().clip(range.start.min(len), Bias::Left),
            self.rope().clip(range.end.min(len), Bias::Right),
        );
        self.set_selections(Selections::single(SelRange::new(start, end)));
        self.reveal_offset_center_if_outside(start);
    }

    /// Scroll so `offset`'s row sits mid-viewport, unless it is already visible
    /// (`revealRangeInCenterIfOutsideViewport`).
    pub fn reveal_offset_center_if_outside(&mut self, offset: usize) {
        let row = self.layout_row(self.display_point(offset).row);
        let rows = self.viewport_rows() as f32;
        let top = self.scroll_row();
        if row < top || row > top + rows - 1.0 {
            self.reveal_offset_center(offset);
        } else if self.wrap_pending() {
            self.pending_reveal = Some((offset, false));
        }
    }

    /// `revealRangeInCenterIfOutsideViewport`: a range taller than the viewport goes to its
    /// top, one outside it is centred, one inside it stays.
    pub fn reveal_range_center_if_outside(&mut self, range: Range<usize>) {
        let len = self.rope().len_bytes();
        let start = self.display_point(range.start.min(len)).row as f32;
        let end = self.display_point(range.end.min(len)).row as f32 + 1.0;
        let rows = self.viewport_rows() as f32;
        let top = self.scroll_row();
        if end - start > rows {
            self.set_scroll_row(start);
        } else if start < top || end > top + rows {
            self.set_scroll_row(((start + end) / 2.0 - rows / 2.0).max(0.0));
        }
    }

    /// Scroll so `offset`'s row sits mid-viewport (`revealRangeInCenter`).
    pub fn reveal_offset_center(&mut self, offset: usize) {
        let row = self.layout_row(self.display_point(offset).row);
        let rows = self.viewport_rows() as f32;
        self.set_scroll_row((row - ((rows - 1.0) / 2.0).floor()).max(0.0));
        if self.wrap_pending() {
            self.pending_reveal = Some((offset, true));
        }
    }

    /// Keep the find scope on its text across edits.
    pub(crate) fn map_find_scope(&mut self, changes: &nv_text::ChangeSet) {
        if let Some(scope) = &mut self.find.state.scope {
            for r in scope.iter_mut() {
                let start = changes.map(r.start, Assoc::Before);
                let end = changes.map(r.end, Assoc::After).max(start);
                *r = start..end;
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Seed {
    None,
    Single,
    Multiple,
}

// ---- commands ---------------------------------------------------------------------------

/// Cmd+F.
pub fn start_find_action(ed: &mut Editor, _: &Args) -> R {
    ed.start_find(Seed::Single, false, Some(FindFocus::FindInput));
    Ok(())
}

/// Cmd+E: seed from the selection (multi-line too) and show the widget without focusing it.
pub fn start_find_with_selection(ed: &mut Editor, _: &Args) -> R {
    ed.start_find(Seed::Multiple, false, None);
    Ok(())
}

/// Alt+Cmd+F: seeds only from a non-empty single-line selection, then focuses the replace
/// input; otherwise focuses the find input.
pub fn start_find_replace_action(ed: &mut Editor, _: &Args) -> R {
    let sel = ed.selections.primary().range();
    let seed = !sel.is_empty() && ed.row_of(sel.start) == ed.row_of(sel.end);
    let (seed, focus) = if seed {
        (Seed::Single, FindFocus::ReplaceInput)
    } else {
        (Seed::None, FindFocus::FindInput)
    };
    ed.start_find(seed, true, Some(focus));
    Ok(())
}

fn ensure_started(ed: &mut Editor) {
    if !ed.find.state.revealed {
        let seed = if ed.find.state.search.is_empty() {
            Seed::Single
        } else {
            Seed::None
        };
        ed.start_find(seed, false, None);
    }
}

/// Enter / F3 / Cmd+G.
pub fn next_match_find_action(ed: &mut Editor, _: &Args) -> R {
    ensure_started(ed);
    let pos = ed.selections.primary().end();
    ed.move_to_next_match_from(pos);
    Ok(())
}

/// Shift+Enter / Shift+F3 / Shift+Cmd+G.
pub fn previous_match_find_action(ed: &mut Editor, _: &Args) -> R {
    ensure_started(ed);
    let pos = ed.selections.primary().start();
    ed.move_to_prev_match_from(pos);
    Ok(())
}

fn seed_from_selection(ed: &mut Editor) {
    if let Some(s) = ed.selection_search_string(false) {
        ed.find.state.search = if ed.find.state.is_regex {
            escape_regexp_characters(&s)
        } else {
            s
        };
    }
    if !ed.find.state.revealed {
        ed.start_find(Seed::None, false, None);
    }
}

/// Cmd+F3: search for the selection (or the word under the cursor), then find next.
pub fn next_selection_match_find_action(ed: &mut Editor, _: &Args) -> R {
    seed_from_selection(ed);
    let pos = ed.selections.primary().end();
    ed.move_to_next_match_from(pos);
    Ok(())
}

pub fn previous_selection_match_find_action(ed: &mut Editor, _: &Args) -> R {
    seed_from_selection(ed);
    let pos = ed.selections.primary().start();
    ed.move_to_prev_match_from(pos);
    Ok(())
}

/// Alt+Enter: a selection on every match; the match already selected stays primary.
pub fn select_all_matches(ed: &mut Editor, _: &Args) -> R {
    if !ed.find.state.revealed {
        return Ok(());
    }
    let matches = ed.all_find_matches();
    if matches.is_empty() {
        return Ok(());
    }
    let current = ed.selections.primary().range();
    let primary = matches.iter().position(|m| *m == current).unwrap_or(0);
    let ranges = matches
        .iter()
        .map(|m| SelRange::new(m.start, m.end))
        .collect();
    ed.selections = Selections::from_ranges(ranges, primary);
    Ok(())
}

fn replace_pattern(state: &FindState) -> ReplacePattern {
    if state.is_regex {
        ReplacePattern::parse(&state.replace)
    } else {
        ReplacePattern::literal(&state.replace)
    }
}

/// Enter in the replace input / Shift+Cmd+1: replace the selected match and move to the
/// next; when the selection is not on a match, just select the next one.
pub fn replace_one(ed: &mut Editor, _: &Args) -> R {
    if !ed.find.state.revealed || ed.find_matches().is_empty() {
        return Ok(());
    }
    let sel = ed.selections.primary().range();
    // A search that gave up edits nothing (its error is on the find input).
    let found = ed.find_captures_for_replace();
    let target = found
        .iter()
        .find(|(m, _)| m.start >= sel.start)
        .or(found.first())
        .cloned();
    let Some((m, groups)) = target else {
        return Ok(());
    };
    if m != sel {
        ed.find.start = ed.selections.primary().head;
        ed.set_current_find_match(m);
        return Ok(());
    }
    let with = replace_pattern(&ed.find.state).build(&groups, ed.find.state.preserve_case);
    let at = m.start + with.len();
    ed.buf_mut().break_undo_group();
    ed.edit_then_select(&[(m, with)], UndoGroup::Break, |_, _| {
        Selections::single(SelRange::cursor(at))
    })?;
    ed.buf_mut().break_undo_group();
    ed.find.start = at;
    if !ed.find_matches().is_empty() {
        ed.move_to_next_match_from(at);
    }
    Ok(())
}

/// Cmd+Enter in the replace input / Alt+Cmd+Enter: replace every match in one undo step.
pub fn replace_all(ed: &mut Editor, _: &Args) -> R {
    if !ed.find.state.revealed || ed.find_matches().is_empty() {
        return Ok(());
    }
    // A search that gave up edits nothing (its error is on the find input).
    let found = ed.find_captures_for_replace();
    if found.is_empty() {
        return Ok(());
    }
    let pattern = replace_pattern(&ed.find.state);
    let preserve = ed.find.state.preserve_case;
    let edits: Vec<(Range<usize>, String)> = found
        .into_iter()
        .map(|(m, groups)| (m, pattern.build(&groups, preserve)))
        .collect();
    ed.buf_mut().break_undo_group();
    ed.edit(&edits, UndoGroup::Break)?;
    ed.buf_mut().break_undo_group();
    Ok(())
}

/// Escape: hide the widget and drop the find scope; the search string is kept.
pub fn close_find_widget(ed: &mut Editor, _: &Args) -> R {
    ed.find.state.revealed = false;
    ed.find.state.scope = None;
    Ok(())
}

pub fn toggle_case_sensitive(ed: &mut Editor, _: &Args) -> R {
    ed.find.state.match_case = !ed.find.state.match_case;
    Ok(())
}

pub fn toggle_whole_word(ed: &mut Editor, _: &Args) -> R {
    ed.find.state.whole_word = !ed.find.state.whole_word;
    Ok(())
}

pub fn toggle_regex(ed: &mut Editor, _: &Args) -> R {
    ed.find.state.is_regex = !ed.find.state.is_regex;
    Ok(())
}

pub fn toggle_preserve_case(ed: &mut Editor, _: &Args) -> R {
    ed.find.state.preserve_case = !ed.find.state.preserve_case;
    Ok(())
}

/// Alt+Cmd+L: limit find to the current non-empty selections, or turn the limit off. A
/// selection ending at column 1 of a later line stops at the previous line's end.
pub fn toggle_find_in_selection(ed: &mut Editor, _: &Args) -> R {
    if ed.find.state.scope.is_some() {
        ed.find.state.scope = None;
        return Ok(());
    }
    let scope: Vec<Range<usize>> = ed
        .selections
        .ranges()
        .iter()
        .map(|r| {
            let (start, mut end) = (r.start(), r.end());
            let er = ed.row_of(end);
            if end == ed.line_start(er) && er > ed.row_of(start) {
                end = ed.line_range(er - 1).end;
            }
            start..end
        })
        .filter(|r| !r.is_empty())
        .collect();
    if !scope.is_empty() {
        ed.find.state.scope = Some(scope);
    }
    Ok(())
}
