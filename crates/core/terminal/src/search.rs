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
    selection::{Selection, SelectionType},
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

/// The most rows of equal text [`reanchor`] looks at before it settles for the best of them.
const REANCHOR_CANDIDATES: usize = 32;

/// Where `current` (a match of `old`) is in `new`, a search made after more output arrived.
/// Once the scrollback is full every new line drops the oldest and moves every row up, and
/// `alacritty_terminal` parses on its own thread without a count of the lines scrolled, so the
/// match is found again by what is on its row: `fingerprint` is the text of the row it was on
/// and `rows` reads a row of the buffer now. The candidates are the matches of `new` at the
/// same column and length on a row at or above the old one, tried nearest first until the
/// shift passes `max_shift` (the buffer's length: no row moves further); the first whose row
/// reads as `fingerprint` and whose neighbours in `old` are all found the same distance up is
/// the one. Rows of equal text are an acceptable ambiguity, and then the most neighbours
/// found wins, the nearest on a tie, among at most [`REANCHOR_CANDIDATES`] of them. `None`
/// when no such row is left: the match scrolled out of the buffer, and no other one is taken
/// for it (matches at the same place on every row, as a timestamp or a prompt gives, differ
/// by their text).
pub fn reanchor(
    rows: impl Fn(i32) -> Option<String>,
    fingerprint: &str,
    old: &[Match],
    current: Match,
    new: &[Match],
    max_shift: i32,
) -> Option<Match> {
    let span = |m: &Match| (m.end.line - m.start.line, m.end.column);
    let at = old.binary_search_by(|m| m.start.cmp(&current.start)).ok();
    let neighbours: Vec<GridPoint> = at.map_or_else(Vec::new, |i| {
        (i.saturating_sub(2)..(i + 3).min(old.len()))
            .filter(|&j| j != i)
            .map(|j| old[j].start)
            .collect()
    });
    let has = |start: GridPoint| new.binary_search_by(|m| m.start.cmp(&start)).is_ok();
    let end = new.partition_point(|m| m.start <= current.start);
    let mut best: Option<(usize, Match)> = None;
    let mut seen = 0;
    for c in new[..end].iter().rev() {
        let shift = current.start.line - c.start.line;
        if shift > max_shift {
            break;
        }
        if c.start.column != current.start.column || span(c) != span(&current) {
            continue;
        }
        if rows(c.start.line).as_deref() != Some(fingerprint) {
            continue;
        }
        let score = neighbours
            .iter()
            .filter(|n| {
                n.line >= shift
                    && has(GridPoint {
                        line: n.line - shift,
                        column: n.column,
                    })
            })
            .count();
        if score == neighbours.len() {
            return Some(*c);
        }
        if best.is_none_or(|(s, _)| score > s) {
            best = Some((score, *c));
        }
        seen += 1;
        if seen == REANCHOR_CANDIDATES {
            break;
        }
    }
    best.map(|(_, m)| m)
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

fn row_text(
    term: &alacritty_terminal::Term<crate::terminal::Listener>,
    line: i32,
) -> Option<String> {
    let at = line - term.history_size() as i32;
    if at < term.topmost_line().0 || at > term.bottommost_line().0 {
        return None;
    }
    let row = &term.grid()[alacritty_terminal::index::Line(at)];
    let text: String = (0..term.columns())
        .map(|c| &row[Column(c)])
        .filter(|cell| {
            !cell
                .flags
                .contains(alacritty_terminal::term::cell::Flags::WIDE_CHAR_SPACER)
        })
        .map(|cell| cell.c)
        .collect();
    Some(text.trim_end().to_string())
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

    /// The text of buffer row `line` (see [`GridPoint`]) without its trailing blanks; `None`
    /// past the buffer.
    pub fn buffer_row_text(&self, line: i32) -> Option<String> {
        self.with_term(|term| row_text(term, line))
    }

    /// [`Terminal::find_all`], and `with` run on its matches, a reader of the buffer's rows and
    /// the buffer's length, all under one lock: output parsed meanwhile cannot shift the rows
    /// `with` reads against the line numbers of the matches.
    pub fn find_all_with<R>(
        &self,
        q: &SearchQuery,
        with: impl FnOnce(&[Match], &dyn Fn(i32) -> Option<String>, usize) -> R,
    ) -> (Vec<Match>, R) {
        let mut regex = compile(q);
        self.with_term(|term| {
            let matches: Vec<Match> = match regex.as_mut() {
                Some(regex) => {
                    let start = Point::new(term.topmost_line(), Column(0));
                    let end = Point::new(term.bottommost_line(), term.last_column());
                    RegexIter::new(start, end, Direction::Right, term, regex)
                        .take(MAX_MATCHES)
                        .map(|m| Match::of(&m, term.history_size()))
                        .collect()
                }
                None => Vec::new(),
            };
            let result = with(
                &matches,
                &|line| row_text(term, line),
                term.history_size() + term.screen_lines(),
            );
            (matches, result)
        })
    }

    /// How many rows the buffer holds: the scrollback and the screen.
    pub fn buffer_rows(&self) -> usize {
        self.with_term(|term| term.history_size() + term.screen_lines())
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

    /// Make match `m` the selection, as xterm's search addon does with a result
    /// (`_selectResult`, ASAR 25792116: `terminal.select(col, row, size)`), so Copy copies it.
    pub fn select_match(&mut self, m: Match) {
        self.with_term_mut(|term| {
            let history = term.history_size();
            let mut selection =
                Selection::new(SelectionType::Simple, m.start.point(history), Side::Left);
            selection.update(m.end.point(history), Side::Right);
            term.selection = Some(selection);
        });
    }

    /// The selection's first and last cell, as a [`Match`] is given: where a refresh of the
    /// find widget starts (xterm's `getSelectionPosition`), and which cells
    /// [`select_match`](Self::select_match) selected.
    pub fn selection_cells(&self) -> Option<Match> {
        self.with_term(|term| {
            let range = term.selection.as_ref()?.to_range(term)?;
            let history = term.history_size();
            Some(Match {
                start: GridPoint::of(range.start, history),
                end: GridPoint::of(range.end, history),
            })
        })
    }
}
