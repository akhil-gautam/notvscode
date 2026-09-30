//! The regex engine behind editor find and workspace search. Patterns compile with the
//! `regex` crate (linear time); when it rejects one that JS accepts (look-around,
//! backreferences), `fancy-regex` takes over, since VS Code users paste JS regexes (VS
//! Code's own search falls back to PCRE2 the same way). Both run with multi-line `^`/`$`
//! and CRLF-aware line anchors. A search gets one [`Budget`] for all the lines and matches
//! it runs over: when the backtracker hits its step limit or the budget's time runs out,
//! the search stops and the budget says so, and callers report [`TOO_EXPENSIVE`] instead
//! of showing partial results. Nothing here panics on a pattern or a text.
//!
//! Searches run line by line unless the pattern can match a line break (VS Code
//! `isMultilineRegexSource`), as VS Code's editor find and its ripgrep search do; a
//! multi-line search sees `\r\n` as `\n` ([`segments`]).
use std::{
    borrow::Cow,
    ops::Range,
    time::{Duration, Instant},
};

/// `regex`'s default compiled-size limit, applied to the fallback's delegated parts too.
const SIZE_LIMIT: usize = 10 * (1 << 20);
/// Backtracking steps one match attempt may take (fancy-regex's default, set explicitly):
/// tens of milliseconds.
const BACKTRACK_LIMIT: usize = 1_000_000;

/// Lines (chars) the backtracking engine searches. A look-ahead it hands to `regex`, like
/// `(?=.*foo)`, scans to the end of the line on every attempt, and one attempt cannot be
/// interrupted: a search is quadratic in the line (about 25 ms at this length, 10 s at
/// 200k). Longer lines are skipped and counted ([`Budget::long_lines_skipped`]) so the
/// caller can say so; the cost is missing matches on minified lines, reported, not silent.
pub const MAX_BACKTRACKING_LINE: usize = 10_000;

/// Chars of a whole text the backtracking engine searches for a multi-line pattern, which
/// it gets as one call: a look-ahead like `(?=[\s\S]*foo)` scans to the end of the text on
/// every attempt, so the cost is quadratic in the text however short its lines (about
/// 400 ms at 45k chars in release, 6 s at 200k). A longer text is not searched and the
/// search gives up ([`Budget::is_exhausted`]), as when the budget runs out.
pub const MAX_BACKTRACKING_TEXT: usize = 40_000;

/// "3 long lines were skipped": what a search that skipped lines shows next to its results.
pub fn long_lines_message(n: usize) -> String {
    if n == 1 {
        "1 long line was skipped".to_string()
    } else {
        format!("{n} long lines were skipped")
    }
}

/// Whether `hay` has more chars than the backtracking engine searches in one call.
fn too_large(hay: &str) -> bool {
    hay.len() > MAX_BACKTRACKING_TEXT && hay.chars().count() > MAX_BACKTRACKING_TEXT
}

/// How many lines of `hay` are too long for the backtracking engine.
fn long_lines(hay: &str) -> usize {
    if hay.len() < MAX_BACKTRACKING_LINE {
        return 0;
    }
    hay.split(['\n', '\r'])
        .filter(|l| l.len() >= MAX_BACKTRACKING_LINE && l.chars().count() >= MAX_BACKTRACKING_LINE)
        .count()
}

/// Shown when a search used up its [`Budget`].
pub const TOO_EXPENSIVE: &str = "The regular expression takes too long to evaluate (too much backtracking). Try a simpler pattern.";

/// What one search may spend in the backtracking engine, shared by every line, match and
/// call of that search. The linear engine never uses it up.
#[derive(Clone, Debug)]
pub struct Budget {
    deadline: Option<Instant>,
    exhausted: bool,
    long_lines: usize,
}

impl Budget {
    /// A budget of `time` from now.
    pub fn new(time: Duration) -> Self {
        Budget {
            deadline: Instant::now().checked_add(time),
            exhausted: false,
            long_lines: 0,
        }
    }

    /// The backtracker hit its step limit or the time ran out: the search stopped early.
    pub fn is_exhausted(&self) -> bool {
        self.exhausted
    }

    /// Lines the backtracker skipped for being over [`MAX_BACKTRACKING_LINE`] chars.
    pub fn long_lines_skipped(&self) -> usize {
        self.long_lines
    }

    /// Whether the backtracker may search `hay` at all: not when a line of it is too long
    /// (counted), nor when it is too long as a whole (the search gives up).
    fn admits(&mut self, hay: &str) -> bool {
        let long = long_lines(hay);
        self.long_lines += long;
        if long > 0 {
            return false;
        }
        if too_large(hay) {
            self.exhausted = true;
            return false;
        }
        true
    }

    /// Whether the backtracker may run another match attempt.
    fn allows(&mut self) -> bool {
        if !self.exhausted && self.deadline.is_some_and(|d| Instant::now() >= d) {
            self.exhausted = true;
        }
        !self.exhausted
    }
}

#[derive(Clone, Debug)]
pub enum SearchRegex {
    Plain(regex::Regex),
    Fancy(fancy_regex::Regex),
}

/// One match with its capture groups (byte ranges into the searched text).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Captures<'h> {
    hay: &'h str,
    groups: Vec<Option<Range<usize>>>,
}

impl<'h> Captures<'h> {
    /// The whole match.
    pub fn range(&self) -> Range<usize> {
        self.groups.first().cloned().flatten().unwrap_or(0..0)
    }

    /// Group `i` (0 is the whole match); `None` when it did not take part or does not exist.
    pub fn get(&self, i: usize) -> Option<&'h str> {
        let r = self.groups.get(i)?.clone()?;
        self.hay.get(r)
    }

    /// Groups in the pattern, the whole match included.
    pub fn len(&self) -> usize {
        self.groups.len()
    }

    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// Every group as an owned string.
    pub fn strings(&self) -> Vec<Option<String>> {
        (0..self.len())
            .map(|i| self.get(i).map(str::to_string))
            .collect()
    }
}

impl SearchRegex {
    /// Compile `source` with multi-line and CRLF line anchors. The error is `regex`'s when
    /// the fallback cannot compile the pattern either.
    pub fn new(source: &str, case_insensitive: bool) -> Result<Self, String> {
        let plain = regex::RegexBuilder::new(source)
            .case_insensitive(case_insensitive)
            .multi_line(true)
            .crlf(true)
            .size_limit(SIZE_LIMIT)
            .build();
        match plain {
            Ok(re) => Ok(SearchRegex::Plain(re)),
            // Only a syntax `regex` does not support goes to the backtracker; a pattern too
            // big for `regex` would be too big (and slow) there as well.
            Err(regex::Error::Syntax(err)) => fancy_regex::RegexBuilder::new(source)
                .case_insensitive(case_insensitive)
                .multi_line(true)
                .crlf(true)
                .delegate_size_limit(SIZE_LIMIT)
                .backtrack_limit(BACKTRACK_LIMIT)
                .build()
                .map(SearchRegex::Fancy)
                .map_err(|_| err),
            Err(err) => Err(err.to_string()),
        }
    }

    /// Whether the backtracking fallback runs this pattern.
    pub fn is_fancy(&self) -> bool {
        matches!(self, SearchRegex::Fancy(_))
    }

    /// Non-overlapping matches, left to right. The backtracker stops when `budget` runs
    /// out (see [`Budget::is_exhausted`]), finds nothing in a text with a line over
    /// [`MAX_BACKTRACKING_LINE`] chars, and gives up on one over [`MAX_BACKTRACKING_TEXT`].
    pub fn find_iter<'r, 'h>(
        &'r self,
        hay: &'h str,
        budget: &'r mut Budget,
    ) -> Box<dyn Iterator<Item = Range<usize>> + 'r>
    where
        'h: 'r,
    {
        match self {
            SearchRegex::Plain(re) => Box::new(re.find_iter(hay).map(|m| m.range())),
            SearchRegex::Fancy(_) if !budget.admits(hay) => Box::new(std::iter::empty()),
            SearchRegex::Fancy(re) => {
                let mut matches = re.find_iter(hay);
                Box::new(std::iter::from_fn(move || {
                    if !budget.allows() {
                        return None;
                    }
                    match matches.next()? {
                        Ok(m) => Some(m.range()),
                        Err(_) => {
                            budget.exhausted = true;
                            None
                        }
                    }
                }))
            }
        }
    }

    /// Non-overlapping matches with their groups, left to right, within `budget`.
    pub fn captures_iter<'r, 'h>(
        &'r self,
        hay: &'h str,
        budget: &'r mut Budget,
    ) -> Box<dyn Iterator<Item = Captures<'h>> + 'r>
    where
        'h: 'r,
    {
        match self {
            SearchRegex::Plain(re) => Box::new(re.captures_iter(hay).map(move |c| Captures {
                hay,
                groups: c.iter().map(|g| g.map(|g| g.range())).collect(),
            })),
            SearchRegex::Fancy(_) if !budget.admits(hay) => Box::new(std::iter::empty()),
            SearchRegex::Fancy(re) => {
                let mut matches = re.captures_iter(hay);
                Box::new(std::iter::from_fn(move || {
                    if !budget.allows() {
                        return None;
                    }
                    match matches.next()? {
                        Ok(c) => Some(Captures {
                            hay,
                            groups: (0..c.len()).map(|i| c.get(i).map(|g| g.range())).collect(),
                        }),
                        Err(_) => {
                            budget.exhausted = true;
                            None
                        }
                    }
                }))
            }
        }
    }

    /// The leftmost match starting at or after `start`, which sees the text before it
    /// (for `^`, `\b` and look-behind), within `budget`.
    pub fn find_at(&self, hay: &str, start: usize, budget: &mut Budget) -> Option<Range<usize>> {
        match self {
            SearchRegex::Plain(re) => re.find_at(hay, start).map(|m| m.range()),
            SearchRegex::Fancy(re) => {
                if !budget.allows() || !budget.admits(&hay[start.min(hay.len())..]) {
                    return None;
                }
                match re.find_from_pos(hay, start) {
                    Ok(m) => m.map(|m| m.range()),
                    Err(_) => {
                        budget.exhausted = true;
                        None
                    }
                }
            }
        }
    }
}

/// VS Code `isMultilineRegexSource`: a literal LF, or `\n`, `\r` or `\W`.
pub fn is_multiline_regex_source(source: &str) -> bool {
    let mut chars = source.chars();
    while let Some(c) = chars.next() {
        match c {
            '\n' => return true,
            '\\' => match chars.next() {
                Some('n' | 'r' | 'W') => return true,
                Some(_) => {}
                None => break,
            },
            _ => {}
        }
    }
    false
}

/// The content ranges of the lines in `text[h]` (line breaks excluded; `\r\n`, `\n` and a
/// lone `\r` break lines, like the rope). A range ending after a break has an empty last
/// line.
pub fn line_ranges(text: &str, h: Range<usize>) -> impl Iterator<Item = Range<usize>> + '_ {
    let bytes = text.as_bytes();
    let mut start = Some(h.start);
    std::iter::from_fn(move || {
        let s = start?;
        match bytes[s..h.end]
            .iter()
            .position(|&b| b == b'\n' || b == b'\r')
        {
            Some(i) => {
                let brk = s + i;
                let crlf = bytes[brk] == b'\r' && bytes.get(brk + 1) == Some(&b'\n');
                start = Some(brk + if crlf && brk + 1 < h.end { 2 } else { 1 });
                Some(s..brk)
            }
            None => {
                start = None;
                Some(s..h.end)
            }
        }
    })
}

/// One text a search runs over: a slice of the searched text at `base`, or (multi-line)
/// the slice with its `\r\n` breaks turned into `\n`, with the positions of those `\n` so
/// offsets map back (VS Code `LineFeedCounter`).
#[derive(Clone, Debug)]
pub struct Segment<'t> {
    text: Cow<'t, str>,
    base: usize,
    crlf_lfs: Vec<usize>,
}

impl<'t> Segment<'t> {
    /// `text[r]` as it is.
    pub fn borrowed(text: &'t str, r: Range<usize>) -> Self {
        Segment {
            text: Cow::Borrowed(&text[r.clone()]),
            base: r.start,
            crlf_lfs: Vec::new(),
        }
    }

    /// `text[r]` with every `\r\n` read as `\n`.
    pub fn lf_normalized(text: &'t str, r: Range<usize>) -> Self {
        let slice = &text[r.clone()];
        if !slice.contains("\r\n") {
            return Self::borrowed(text, r);
        }
        let mut lf = String::with_capacity(slice.len());
        let mut crlf_lfs = Vec::new();
        let mut rest = slice;
        while let Some(i) = rest.find("\r\n") {
            lf.push_str(&rest[..i]);
            crlf_lfs.push(lf.len());
            lf.push('\n');
            rest = &rest[i + 2..];
        }
        lf.push_str(rest);
        Segment {
            text: Cow::Owned(lf),
            base: r.start,
            crlf_lfs,
        }
    }

    /// The text to run the regex over.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// An offset in [`Segment::text`] as an offset in the searched text.
    pub fn original(&self, offset: usize) -> usize {
        self.base + offset + self.crlf_lfs.partition_point(|&i| i < offset)
    }
}

/// The segments a search of `text[h]` runs over, lazily: each line, or for a `multiline`
/// pattern the whole range with CRLF read as LF.
pub fn segments(
    text: &str,
    h: Range<usize>,
    multiline: bool,
) -> Box<dyn Iterator<Item = Segment<'_>> + '_> {
    if multiline {
        Box::new(std::iter::once(Segment::lf_normalized(text, h)))
    } else {
        Box::new(line_ranges(text, h).map(|r| Segment::borrowed(text, r)))
    }
}
