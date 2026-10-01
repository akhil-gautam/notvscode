//! A port of VS Code's `fuzzyScore` and friends from `vs/base/common/filters.ts` (MIT,
//! © Microsoft): the matcher trees use to find and to navigate by typing. Positions count
//! chars (VS Code counts UTF-16 units; they agree outside the astral planes).
use std::ops::Range;

/// VS Code only scores the first 128 characters of the pattern and the word.
const MAX_LEN: usize = 128;

/// `FuzzyScoreOptions`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FuzzyScoreOptions {
    pub first_match_can_be_weak: bool,
    pub boost_full_match: bool,
}

impl FuzzyScoreOptions {
    /// `FuzzyScoreOptions.default`.
    pub const DEFAULT: Self = Self {
        first_match_can_be_weak: false,
        boost_full_match: true,
    };
    /// What trees use: `{ firstMatchCanBeWeak: true, boostFullMatch: true }`.
    pub const TREE: Self = Self {
        first_match_can_be_weak: true,
        boost_full_match: true,
    };
}

/// A match: its score and the matched chars of the word, ascending (`createMatches`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FuzzyScore {
    pub score: i32,
    pub matches: Vec<Range<usize>>,
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// `isSeparatorAtPos`.
fn is_separator_at(word_low: &[char], pos: isize) -> bool {
    let Some(&c) = usize::try_from(pos).ok().and_then(|p| word_low.get(p)) else {
        return false;
    };
    matches!(
        c,
        '_' | '-'
            | '.'
            | ' '
            | '/'
            | '\\'
            | '\''
            | '"'
            | ':'
            | '$'
            | '<'
            | '>'
            | '('
            | ')'
            | '['
            | ']'
            | '{'
            | '}'
    ) || is_emoji_imprecise(c as u32)
}

/// `strings.isEmojiImprecise`.
fn is_emoji_imprecise(x: u32) -> bool {
    (0x1F1E6..=0x1F1FF).contains(&x)
        || matches!(x, 8986 | 8987 | 9200 | 9203 | 11088 | 11093)
        || (9728..=10175).contains(&x)
        || (127744..=128591).contains(&x)
        || (128640..=128764).contains(&x)
        || (128992..=129008).contains(&x)
        || (129280..=129535).contains(&x)
        || (129648..=129782).contains(&x)
}

/// `isWhitespaceAtPos`.
fn is_whitespace_at(word_low: &[char], pos: isize) -> bool {
    usize::try_from(pos)
        .ok()
        .and_then(|p| word_low.get(p))
        .is_some_and(|c| matches!(c, ' ' | '\t'))
}

/// `isUpperCaseAtPos`.
fn is_upper_at(pos: isize, word: &[char], word_low: &[char]) -> bool {
    let at = |s: &[char]| usize::try_from(pos).ok().and_then(|p| s.get(p).copied());
    at(word) != at(word_low)
}

/// `isPatternInWord`, filling `min_word_match_pos` as it goes.
fn pattern_in_word(pattern_low: &[char], word_low: &[char], min_pos: &mut [usize]) -> bool {
    let (mut p, mut w) = (0, 0);
    while p < pattern_low.len() && w < word_low.len() {
        if pattern_low[p] == word_low[w] {
            min_pos[p] = w;
            p += 1;
        }
        w += 1;
    }
    p == pattern_low.len()
}

/// `_fillInMaxWordMatchPos`.
fn fill_max_word_match_pos(pattern_low: &[char], word_low: &[char], max_pos: &mut [usize]) {
    let (mut p, mut w) = (pattern_low.len() as isize - 1, word_low.len() as isize - 1);
    while p >= 0 && w >= 0 {
        if pattern_low[p as usize] == word_low[w as usize] {
            max_pos[p as usize] = w as usize;
            p -= 1;
        }
        w -= 1;
    }
}

/// `_doScore`.
#[allow(clippy::too_many_arguments)]
fn do_score(
    pattern: &[char],
    pattern_low: &[char],
    pattern_pos: usize,
    word: &[char],
    word_low: &[char],
    word_pos: usize,
    new_match_start: bool,
    first_match_strong: &mut bool,
) -> Option<i32> {
    if pattern_low[pattern_pos] != word_low[word_pos] {
        return None;
    }
    let (wp, len) = (word_pos as isize, word.len());
    let mut score = 1;
    let mut gap = false;
    let exact = pattern[pattern_pos] == word[word_pos];
    if word_pos == pattern_pos {
        // Same position in both: a prefix so far.
        score = if exact { 7 } else { 5 };
    } else if is_upper_at(wp, word, word_low) && (wp == 0 || !is_upper_at(wp - 1, word, word_low)) {
        // Hit on an upper case char that starts a word part.
        score = if exact { 7 } else { 5 };
        gap = true;
    } else if is_separator_at(word_low, wp) && (wp == 0 || !is_separator_at(word_low, wp - 1)) {
        score = 5;
    } else if is_separator_at(word_low, wp - 1) || is_whitespace_at(word_low, wp - 1) {
        // Hit after a separator.
        score = 5;
        gap = true;
    }
    if score > 1 && pattern_pos == 0 {
        *first_match_strong = true;
    }
    if !gap {
        gap = is_upper_at(wp, word, word_low)
            || is_separator_at(word_low, wp - 1)
            || is_whitespace_at(word_low, wp - 1);
    }
    if pattern_pos == 0 {
        // The first char of the pattern, matched after the word's start.
        if word_pos > 0 {
            score -= if gap { 3 } else { 5 };
        }
    } else if new_match_start {
        // Starts a new run of matches.
        score += if gap { 2 } else { 0 };
    } else {
        // Continues a run.
        score += if gap { 0 } else { 1 };
    }
    if word_pos + 1 == len {
        // The word's last char: prefer words that continue past the match.
        score -= if gap { 3 } else { 5 };
    }
    Some(score)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Arrow {
    None,
    Diag,
    Left,
    LeftLeft,
}

/// `fuzzyScore(pattern, pattern.toLowerCase(), 0, word, word.toLowerCase(), 0, options)`:
/// `None` when `pattern` does not match `word`, or matches it only weakly (from its middle)
/// and `options` does not allow that.
pub fn fuzzy_score(pattern: &str, word: &str, options: FuzzyScoreOptions) -> Option<FuzzyScore> {
    let pattern: Vec<char> = pattern.chars().take(MAX_LEN).collect();
    let word: Vec<char> = word.chars().take(MAX_LEN).collect();
    let pattern_low: Vec<char> = pattern.iter().copied().map(lower).collect();
    let word_low: Vec<char> = word.iter().copied().map(lower).collect();
    let (plen, wlen) = (pattern.len(), word.len());
    let mut min_pos = vec![0; plen];
    let mut max_pos = vec![0; plen];
    if plen == 0
        || wlen == 0
        || plen > wlen
        || !pattern_in_word(&pattern_low, &word_low, &mut min_pos)
    {
        return None;
    }
    fill_max_word_match_pos(&pattern_low, &word_low, &mut max_pos);

    let mut table = vec![vec![0i32; wlen + 1]; plen + 1];
    let mut diag = vec![vec![0u32; wlen + 1]; plen + 1];
    let mut arrows = vec![vec![Arrow::None; wlen + 1]; plen + 1];
    let mut first_match_strong = false;
    for p in 0..plen {
        let row = p + 1;
        let min_word = min_pos[p];
        let max_word = max_pos[p];
        let next_max_word = if p + 1 < plen { max_pos[p + 1] } else { wlen };
        for w in min_word..next_max_word {
            let col = w + 1;
            let score = if w <= max_word {
                do_score(
                    &pattern,
                    &pattern_low,
                    p,
                    &word,
                    &word_low,
                    w,
                    diag[row - 1][col - 1] == 0,
                    &mut first_match_strong,
                )
            } else {
                None
            };
            let diag_score = score.map(|s| s + table[row - 1][col - 1]);
            let can_come_left = w > min_word;
            let penalty = |c: usize| if diag[row][c] > 0 { -5 } else { 0 };
            let left_score = if can_come_left {
                table[row][col - 1] + penalty(col - 1)
            } else {
                0
            };
            let can_come_left_left = w > min_word + 1 && diag[row][col - 1] > 0;
            let left_left_score = if can_come_left_left {
                table[row][col - 2] + penalty(col - 2)
            } else {
                0
            };
            if can_come_left_left
                && (!can_come_left || left_left_score >= left_score)
                && diag_score.is_none_or(|d| left_left_score >= d)
            {
                // Two chars skipped after a run: still part of it.
                table[row][col] = left_left_score;
                arrows[row][col] = Arrow::LeftLeft;
                diag[row][col] = 0;
            } else if can_come_left && diag_score.is_none_or(|d| left_score >= d) {
                table[row][col] = left_score;
                arrows[row][col] = Arrow::Left;
                diag[row][col] = 0;
            } else if let Some(d) = diag_score {
                table[row][col] = d;
                arrows[row][col] = Arrow::Diag;
                diag[row][col] = diag[row - 1][col - 1] + 1;
            }
        }
    }
    if !first_match_strong && !options.first_match_can_be_weak {
        return None;
    }

    let (mut row, mut col) = (plen, wlen as isize);
    let mut score = table[row][wlen];
    let mut positions = Vec::with_capacity(plen);
    let mut backwards_diag_length = 0;
    let mut max_match_column = 0;
    while row >= 1 {
        // Find the column the match of this row came from.
        let mut diag_column = col;
        while diag_column >= 1 {
            match arrows[row][diag_column as usize] {
                Arrow::LeftLeft => diag_column -= 2,
                Arrow::Left => diag_column -= 1,
                _ => break,
            }
        }
        if diag_column < 1 || col < 1 {
            // Every row has a match; a table without one is a bug, not a match.
            return None;
        }
        // Prefer a longer run that ends here over a jump to an earlier, equal char.
        if backwards_diag_length > 1
            && pattern_low[row - 1] == word_low[col as usize - 1]
            && !is_upper_at(diag_column - 1, &word, &word_low)
            && backwards_diag_length + 1 > diag[row][diag_column as usize]
        {
            diag_column = col;
        }
        if diag_column == col {
            backwards_diag_length += 1;
        } else {
            backwards_diag_length = 1;
        }
        if max_match_column == 0 {
            max_match_column = diag_column;
        }
        row -= 1;
        col = diag_column - 1;
        positions.push(col as usize);
    }
    if wlen == plen && options.boost_full_match {
        score += 2;
    }
    // Penalise the chars skipped before the last match.
    score -= max_match_column as i32 - plen as i32;
    positions.reverse();
    Some(FuzzyScore {
        score,
        matches: create_matches(&positions),
    })
}

/// `createMatches`: ascending positions as runs.
fn create_matches(positions: &[usize]) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for &p in positions {
        match out.last_mut() {
            Some(last) if last.end == p => last.end = p + 1,
            _ => out.push(p..p + 1),
        }
    }
    out
}

/// The tree find widget's contiguous match type: `pattern` as a case-insensitive substring
/// of `word`, its first occurrence.
pub fn contiguous_match(pattern: &str, word: &str) -> Option<Vec<Range<usize>>> {
    let pattern_low: Vec<char> = pattern.chars().map(lower).collect();
    let word_low: Vec<char> = word.chars().map(lower).collect();
    if pattern_low.is_empty() {
        return Some(Vec::new());
    }
    word_low
        .windows(pattern_low.len())
        .position(|w| w == pattern_low.as_slice())
        .map(|at| std::iter::once(at..at + pattern_low.len()).collect())
}

/// `matchesPrefix`: `word` starts with `prefix`, ignoring case.
pub fn matches_prefix(prefix: &str, word: &str) -> bool {
    let mut w = word.chars().map(lower);
    prefix.chars().map(lower).all(|c| w.next() == Some(c))
}

/// `matchesFuzzy2`: [`fuzzy_score`] as trees use it, as matched char runs.
pub fn matches_fuzzy2(pattern: &str, word: &str) -> Option<Vec<Range<usize>>> {
    fuzzy_score(pattern, word, FuzzyScoreOptions::TREE).map(|s| s.matches)
}
