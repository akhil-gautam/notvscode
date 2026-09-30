//! The regex engine behind editor find and workspace search. Patterns compile with the
//! `regex` crate (linear time); when it rejects one that JS accepts (look-around,
//! backreferences), `fancy-regex` takes over, since VS Code users paste JS regexes (VS
//! Code's own search falls back to PCRE2 the same way). Both run with multi-line `^`/`$`
//! and CRLF-aware line anchors. A backtracking search that gives up (its step limit) ends
//! the matches quietly; nothing here panics on a pattern or a text.
use std::ops::Range;

/// `regex`'s default compiled-size limit, applied to the fallback's delegated parts too.
const SIZE_LIMIT: usize = 10 * (1 << 20);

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

    /// Non-overlapping matches, left to right.
    pub fn find_iter<'r, 'h>(&'r self, hay: &'h str) -> Box<dyn Iterator<Item = Range<usize>> + 'r>
    where
        'h: 'r,
    {
        match self {
            SearchRegex::Plain(re) => Box::new(re.find_iter(hay).map(|m| m.range())),
            SearchRegex::Fancy(re) => {
                Box::new(re.find_iter(hay).map_while(Result::ok).map(|m| m.range()))
            }
        }
    }

    /// Non-overlapping matches with their groups, left to right.
    pub fn captures_iter<'r, 'h>(
        &'r self,
        hay: &'h str,
    ) -> Box<dyn Iterator<Item = Captures<'h>> + 'r>
    where
        'h: 'r,
    {
        match self {
            SearchRegex::Plain(re) => Box::new(re.captures_iter(hay).map(move |c| Captures {
                hay,
                groups: c.iter().map(|g| g.map(|g| g.range())).collect(),
            })),
            SearchRegex::Fancy(re) => Box::new(re.captures_iter(hay).map_while(Result::ok).map(
                move |c| Captures {
                    hay,
                    groups: (0..c.len()).map(|i| c.get(i).map(|g| g.range())).collect(),
                },
            )),
        }
    }

    pub fn is_match(&self, hay: &str) -> bool {
        match self {
            SearchRegex::Plain(re) => re.is_match(hay),
            SearchRegex::Fancy(re) => re.is_match(hay).unwrap_or(false),
        }
    }
}
