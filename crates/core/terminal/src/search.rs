//! Find in the terminal's buffer, scrollback and screen (the xterm.js search addon VS Code's
//! terminal find widget drives): matches of a text or regular expression, the next and the
//! previous one from a match (wrapping round), and scrolling a match into view.
//!
//! The search runs on `alacritty_terminal`'s regex search over the grid, so the scrollback is
//! never copied, wrapped lines are one line and a wide character covers both its cells.
//! [`Terminal::find_all`] stops at [`MAX_MATCHES`], as the widget's highlight limit does.
use crate::Terminal;
use alacritty_terminal::{
    grid::{Dimensions, Scroll},
    index::{Boundary, Column, Direction, Point, Side},
    term::search::{Match as GridMatch, RegexIter, RegexSearch},
};

/// The most matches found and highlighted (`new SearchAddon({ highlightLimit: 2e4 })` and the
/// widget's `matchesLimit: 2e4`, workbench bundle ~15743128 and ~17396341): more are
/// counted as `20000+`.
pub const MAX_MATCHES: usize = 20_000;

/// Text longer than this finds nothing: the pattern would only exhaust the matcher's size
/// limit, and no line of a terminal is longer.
pub const MAX_QUERY_LEN: usize = 4096;

/// What the find widget asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchQuery {
    pub text: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
}

/// A cell of the buffer: `line` is the buffer row, `0` the oldest line kept in the
/// scrollback. New output at the bottom pushes the screen into history without changing a
/// row's number, so a match stays on its text while output arrives (xterm.js keeps its
/// results as buffer rows too). Once the scrollback is full, the oldest rows fall off and
/// every row moves up by the lines dropped; a search made after that sees it, and
/// [`reanchor`] finds a stored match again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct GridPoint {
    pub line: i32,
    pub column: usize,
}

impl GridPoint {
    /// `history` is the scrollback's length now.
    fn of(p: Point, history: usize) -> GridPoint {
        GridPoint {
            line: p.line.0 + history as i32,
            column: p.column.0,
        }
    }

    fn point(self, history: usize) -> Point {
        Point::new(
            alacritty_terminal::index::Line(self.line - history as i32),
            Column(self.column),
        )
    }
}

/// A match: its first and last cell (the end is inclusive; a wide character's match ends on
/// its right-hand cell).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Match {
    pub start: GridPoint,
    pub end: GridPoint,
}

impl Match {
    fn of(m: &GridMatch, history: usize) -> Match {
        Match {
            start: GridPoint::of(*m.start(), history),
            end: GridPoint::of(*m.end(), history),
        }
    }
}

/// Where `current` (a match of `old`) is in `new`, a search made after more output arrived.
/// Once the scrollback is full every new line drops the oldest and moves every row up, and
/// `alacritty_terminal` parses on its own thread without a count of the lines scrolled, so the
/// shift is found from the matches: the candidates are the matches of `new` at the same column
/// and length on a row at or above the old one; each shift `k` is scored by how many of the
/// current match's neighbours in `old` are found `k` rows up in `new`, and the best score wins,
/// the smallest shift on a tie (the nearest row at or above the old one).
pub fn reanchor(old: &[Match], current: Match, new: &[Match]) -> Option<Match> {
    let span = |m: &Match| (m.end.line - m.start.line, m.end.column);
    let at = old.binary_search_by(|m| m.start.cmp(&current.start)).ok();
    let has = |start: GridPoint| new.binary_search_by(|m| m.start.cmp(&start)).is_ok();
    let mut best: Option<(usize, i32, Match)> = None;
    for c in new {
        if c.start.column != current.start.column
            || span(c) != span(&current)
            || c.start.line > current.start.line
        {
            continue;
        }
        let shift = current.start.line - c.start.line;
        let score = at.map_or(0, |i| {
            (i.saturating_sub(2)..(i + 3).min(old.len()))
                .filter(|&j| j != i)
                .filter(|&j| {
                    let start = old[j].start;
                    start.line >= shift
                        && has(GridPoint {
                            line: start.line - shift,
                            column: start.column,
                        })
                })
                .count()
        });
        if best.is_none_or(|(s, k, _)| score > s || score == s && shift < k) {
            best = Some((score, shift, *c));
        }
    }
    best.map(|(_, _, m)| m)
}

/// The regular expression for `q`, `None` for no text or a pattern that is not one. Plain
/// text is escaped; a whole word is between word boundaries (ASCII ones: the matcher is a
/// DFA, which has no Unicode boundaries); the case is always set, because the matcher
/// alone would ignore it unless the text has an uppercase letter.
pub fn pattern(q: &SearchQuery) -> Option<String> {
    if q.text.is_empty() || q.text.chars().count() > MAX_QUERY_LEN {
        return None;
    }
    let body = if q.regex {
        q.text.clone()
    } else {
        regex::escape(&q.text)
    };
    let body = if q.whole_word {
        format!(r"(?-u:\b)(?:{body})(?-u:\b)")
    } else {
        body
    };
    let case = if q.case_sensitive { "(?-i)" } else { "(?i)" };
    let pattern = format!("{case}{body}");
    // Reject what the `regex` crate rejects first: it says so quickly and cheaply.
    regex::Regex::new(&pattern).ok()?;
    Some(pattern)
}

fn compile(q: &SearchQuery) -> Option<RegexSearch> {
    RegexSearch::new(&pattern(q)?).ok()
}

impl Terminal {
    /// Every match in the whole buffer in order, at most [`MAX_MATCHES`]; none for a query
    /// that is empty or an invalid regular expression.
    pub fn find_all(&self, q: &SearchQuery) -> Vec<Match> {
        let Some(mut regex) = compile(q) else {
            return Vec::new();
        };
        self.with_term(|term| {
            let start = Point::new(term.topmost_line(), Column(0));
            let end = Point::new(term.bottommost_line(), term.last_column());
            RegexIter::new(start, end, Direction::Right, term, &mut regex)
                .take(MAX_MATCHES)
                .map(|m| Match::of(&m, term.history_size()))
                .collect()
        })
    }

    /// The match after `from` (the first one when there is none), wrapping round the buffer.
    pub fn find_next(&self, q: &SearchQuery, from: Option<Match>) -> Option<Match> {
        let mut regex = compile(q)?;
        self.with_term(|term| {
            let origin = match from {
                Some(m) => m
                    .end
                    .point(term.history_size())
                    .add(term, Boundary::None, 1),
                None => Point::new(term.topmost_line(), Column(0)),
            };
            term.search_next(&mut regex, origin, Direction::Right, Side::Left, None)
                .map(|m| Match::of(&m, term.history_size()))
        })
    }

    /// The match before `from` (the last one when there is none), wrapping round the buffer.
    pub fn find_previous(&self, q: &SearchQuery, from: Option<Match>) -> Option<Match> {
        let mut regex = compile(q)?;
        self.with_term(|term| {
            let origin = match from {
                Some(m) => m
                    .start
                    .point(term.history_size())
                    .sub(term, Boundary::None, 1),
                None => Point::new(term.bottommost_line(), term.last_column()),
            };
            term.search_next(&mut regex, origin, Direction::Left, Side::Right, None)
                .map(|m| Match::of(&m, term.history_size()))
        })
    }

    /// Scroll so the match is on the screen: where it already is, nothing moves; otherwise
    /// it comes to the middle of the screen (xterm.js's `findNext` scrolls to
    /// `row - floor(rows / 2)`).
    pub fn scroll_to(&mut self, m: Match) {
        self.with_term_mut(|term| {
            let rows = term.screen_lines() as i32;
            let offset = term.grid().display_offset() as i32;
            let history = term.history_size() as i32;
            // The viewport shows lines `-offset ..= rows - 1 - offset`.
            let (first, last) = (-offset, rows - 1 - offset);
            let (start, end) = (m.start.line - history, m.end.line - history);
            if start >= first && end <= last {
                return;
            }
            let want = (rows / 2 - start).clamp(0, history);
            term.scroll_display(Scroll::Delta(want - offset));
        });
    }
}
