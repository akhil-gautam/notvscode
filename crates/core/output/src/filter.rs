//! The Output panel's filter box: `'Filter (e.g. text, !excludeText, text1,text2)'` (wb.js nls)
//! and the log-level toggles (`workbench.actions.<viewId>.toggle.<trace|debug|info|warn|error>`,
//! group `2_log_filter`).
use crate::LogLevel;

/// Which log levels show. A line without a level always passes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LevelMask(u8);

impl Default for LevelMask {
    fn default() -> LevelMask {
        LevelMask(0b11111)
    }
}

impl LevelMask {
    fn bit(level: LogLevel) -> u8 {
        1 << (level as u8 - 1)
    }

    pub fn shows(self, level: LogLevel) -> bool {
        self.0 & Self::bit(level) != 0
    }

    pub fn set(&mut self, level: LogLevel, shown: bool) {
        if shown {
            self.0 |= Self::bit(level);
        } else {
            self.0 &= !Self::bit(level);
        }
    }

    pub fn toggle(&mut self, level: LogLevel) {
        self.0 ^= Self::bit(level);
    }

    fn allows(self, level: Option<LogLevel>) -> bool {
        level.is_none_or(|l| self.shows(l))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    includes: Vec<String>,
    excludes: Vec<String>,
    pub levels: LevelMask,
}

/// A comma outside double quotes separates terms (VS Code's `splitByCommaRespectingQuotes`: the
/// quotes stay in the term); a term starting with `!` excludes lines containing the rest
/// (case-insensitive); the other terms include. Empty terms are ignored.
pub fn parse(input: &str) -> Filter {
    let mut filter = Filter::default();
    for term in split_respecting_quotes(input) {
        let term = term.trim();
        match term.strip_prefix('!') {
            Some(rest) => {
                let rest = rest.trim();
                if !rest.is_empty() {
                    filter.excludes.push(rest.to_lowercase());
                }
            }
            None if !term.is_empty() => filter.includes.push(term.to_lowercase()),
            None => {}
        }
    }
    filter
}

impl Filter {
    /// Whether the line shows: its level is on, no exclude term is in it, and (when there are
    /// include terms) one of them is.
    pub fn matches(&self, line: &str, level: Option<LogLevel>) -> bool {
        if !self.levels.allows(level) {
            return false;
        }
        if self.includes.is_empty() && self.excludes.is_empty() {
            return true;
        }
        let lower = line.to_lowercase();
        if self.excludes.iter().any(|t| lower.contains(t.as_str())) {
            return false;
        }
        self.includes.is_empty() || self.includes.iter().any(|t| lower.contains(t.as_str()))
    }
}

/// Split at commas outside `"…"`; an empty piece is dropped, as in VS Code.
fn split_respecting_quotes(input: &str) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut start = 0;
    let mut quoted = false;
    for (at, c) in input.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => {
                pieces.push(&input[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    pieces.push(&input[start..]);
    pieces
}
