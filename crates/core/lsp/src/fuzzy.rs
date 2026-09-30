//! A port of VS Code's `fuzzyScore` (`vs/base/common/filters.ts`, MIT, © Microsoft): the
//! scorer IntelliSense filters and ranks completions with. Positions count chars (VS Code
//! counts UTF-16 units; they agree outside the astral planes).

/// Patterns and words are scored up to this many chars (`_maxLen`).
const MAX_LEN: usize = 128;

/// `FuzzyScore`: the score, where scoring started in the word, and the matched chars
/// (positions relative to `word_start`, last first).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FuzzyScore {
    pub score: i32,
    pub word_start: usize,
    pub positions: Vec<usize>,
}

impl FuzzyScore {
    /// `FuzzyScore.Default`: nothing to score against (ranked last).
    pub fn default_score() -> FuzzyScore {
        FuzzyScore {
            score: -100,
            word_start: 0,
            positions: Vec::new(),
        }
    }

    /// `createMatches`: the matched chars as ranges of the word.
    pub fn matches(&self) -> Vec<std::ops::Range<usize>> {
        let mut out: Vec<std::ops::Range<usize>> = Vec::new();
        for &p in self.positions.iter().rev() {
            let pos = p + self.word_start;
            match out.last_mut() {
                Some(last) if last.end == pos => last.end = pos + 1,
                _ => out.push(pos..pos + 1),
            }
        }
        out
    }
}

/// `FuzzyScoreOptions`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FuzzyOptions {
    /// Without it, the pattern's first char must match at a word start, a capital, or after
    /// a separator (`editor.suggest.matchOnWordStartOnly`).
    pub first_match_can_be_weak: bool,
    /// A pattern as long as the word scores 2 more.
    pub boost_full_match: bool,
}

impl Default for FuzzyOptions {
    fn default() -> Self {
        FuzzyOptions {
            first_match_can_be_weak: false,
            boost_full_match: true,
        }
    }
}

fn lower(s: &[char]) -> Vec<char> {
    s.iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect()
}

/// `isUpperCaseAtPos`.
fn is_upper(pos: usize, word: &[char], word_low: &[char]) -> bool {
    word.get(pos) != word_low.get(pos)
}

/// `isSeparatorAtPos`; emoji are separators too (`isEmojiImprecise`, whose main blocks
/// this keeps).
fn is_separator(word_low: &[char], pos: isize) -> bool {
    if pos < 0 {
        return false;
    }
    match word_low.get(pos as usize) {
        Some(
            '_' | '-' | '.' | ' ' | '/' | '\\' | '\'' | '"' | ':' | '$' | '<' | '>' | '(' | ')'
            | '[' | ']' | '{' | '}',
        ) => true,
        Some(c) => {
            matches!(*c as u32, 0x1F1E6..=0x1F1FF | 0x2600..=0x27BF | 0x1F300..=0x1F64F | 0x1F680..=0x1F6FC | 0x1F7E0..=0x1F7F0 | 0x1F900..=0x1F9FF)
        }
        None => false,
    }
}

/// `isWhitespaceAtPos`.
fn is_whitespace(word_low: &[char], pos: isize) -> bool {
    pos >= 0 && matches!(word_low.get(pos as usize), Some(' ' | '\t'))
}

/// `fuzzyScore(pattern, patternLow, patternStart, word, wordLow, wordStart, options)`.
pub fn fuzzy_score(
    pattern: &str,
    pattern_start: usize,
    word: &str,
    word_start: usize,
    options: FuzzyOptions,
) -> Option<FuzzyScore> {
    let pattern: Vec<char> = pattern.chars().collect();
    let word: Vec<char> = word.chars().collect();
    score_chars(&pattern, pattern_start, &word, word_start, options)
}

fn score_chars(
    pattern: &[char],
    pattern_start: usize,
    word: &[char],
    word_start: usize,
    options: FuzzyOptions,
) -> Option<FuzzyScore> {
    let pattern_len = pattern.len().min(MAX_LEN);
    let word_len = word.len().min(MAX_LEN);
    if pattern_start >= pattern_len
        || word_start >= word_len
        || pattern_len - pattern_start > word_len - word_start
    {
        return None;
    }
    let pattern_low = lower(pattern);
    let word_low = lower(word);
    // `isPatternInWord`, filling in the first word position each pattern char can match.
    let mut min_pos = vec![0usize; pattern_len];
    {
        let (mut p, mut w) = (pattern_start, word_start);
        while p < pattern_len && w < word_len {
            if pattern_low[p] == word_low[w] {
                min_pos[p] = w;
                p += 1;
            }
            w += 1;
        }
        if p != pattern_len {
            return None;
        }
    }
    // `_fillInMaxWordMatchPos`: the last word position each can match.
    let mut max_pos = vec![0usize; pattern_len];
    {
        let (mut p, mut w) = (pattern_len as isize - 1, word_len as isize - 1);
        while p >= pattern_start as isize && w >= word_start as isize {
            if pattern_low[p as usize] == word_low[w as usize] {
                max_pos[p as usize] = w as usize;
                p -= 1;
            }
            w -= 1;
        }
    }
    let cols = word_len - word_start + 2;
    let rows = pattern_len - pattern_start + 1;
    let mut table = vec![vec![0i32; cols]; rows];
    let mut diag = vec![vec![0i32; cols]; rows];
    let mut arrows = vec![vec![0u8; cols]; rows];
    const DIAG: u8 = 1;
    const LEFT: u8 = 2;
    const LEFT_LEFT: u8 = 3;
    let mut strong_first = false;
    let mut row = 1;
    for p in pattern_start..pattern_len {
        let min = min_pos[p];
        let max = max_pos[p];
        let next_max = if p + 1 < pattern_len {
            max_pos[p + 1]
        } else {
            word_len
        };
        for w in min..next_max {
            let column = w - word_start + 1;
            let mut score = i32::MIN;
            let mut can_diag = false;
            if w <= max {
                score = do_score(
                    pattern,
                    &pattern_low,
                    p,
                    pattern_start,
                    word,
                    &word_low,
                    w,
                    word_len,
                    word_start,
                    diag[row - 1][column - 1] == 0,
                    &mut strong_first,
                );
            }
            let mut diag_score = 0;
            if score != i32::MIN {
                can_diag = true;
                diag_score = score + table[row - 1][column - 1];
            }
            let can_left = w > min;
            let left_score = if can_left {
                table[row][column - 1] + if diag[row][column - 1] > 0 { -5 } else { 0 }
            } else {
                0
            };
            let can_left_left = w > min + 1 && diag[row][column - 1] > 0;
            let left_left_score = if can_left_left {
                table[row][column - 2] + if diag[row][column - 2] > 0 { -5 } else { 0 }
            } else {
                0
            };
            if can_left_left
                && (!can_left || left_left_score >= left_score)
                && (!can_diag || left_left_score >= diag_score)
            {
                table[row][column] = left_left_score;
                arrows[row][column] = LEFT_LEFT;
                diag[row][column] = 0;
            } else if can_left && (!can_diag || left_score >= diag_score) {
                table[row][column] = left_score;
                arrows[row][column] = LEFT;
                diag[row][column] = 0;
            } else if can_diag {
                table[row][column] = diag_score;
                arrows[row][column] = DIAG;
                diag[row][column] = diag[row - 1][column - 1] + 1;
            } else {
                // VS Code throws `not possible`: a cell is always reachable.
                return None;
            }
        }
        row += 1;
    }
    if !strong_first && !options.first_match_can_be_weak {
        return None;
    }
    // The last row's last cell: the word's end.
    let mut row = row - 1;
    let mut column = word_len - word_start;
    let mut result = FuzzyScore {
        score: table[row][column],
        word_start,
        positions: Vec::new(),
    };
    let mut backwards_diag = 0;
    let mut max_match_column = 0;
    while row >= 1 {
        let mut diag_column = column;
        loop {
            match arrows[row][diag_column] {
                LEFT_LEFT => diag_column = diag_column.saturating_sub(2),
                LEFT => diag_column = diag_column.saturating_sub(1),
                _ => break,
            }
            if diag_column < 1 {
                break;
            }
        }
        if backwards_diag > 1
            && pattern_low[pattern_start + row - 1] == word_low[word_start + column - 1]
            && !is_upper(diag_column + word_start - 1, word, &word_low)
            && backwards_diag + 1 > diag[row][diag_column]
        {
            diag_column = column;
        }
        if diag_column == column {
            backwards_diag += 1;
        } else {
            backwards_diag = 1;
        }
        if max_match_column == 0 {
            max_match_column = diag_column;
        }
        row -= 1;
        column = diag_column.saturating_sub(1);
        result.positions.push(column);
    }
    if word_len - word_start == pattern_len && options.boost_full_match {
        result.score += 2;
    }
    result.score -= max_match_column as i32 - pattern_len as i32;
    Some(result)
}

#[allow(clippy::too_many_arguments)]
fn do_score(
    pattern: &[char],
    pattern_low: &[char],
    p: usize,
    pattern_start: usize,
    word: &[char],
    word_low: &[char],
    w: usize,
    word_len: usize,
    word_start: usize,
    new_match_start: bool,
    strong_first: &mut bool,
) -> i32 {
    if pattern_low[p] != word_low[w] {
        return i32::MIN;
    }
    let wi = w as isize;
    let mut score = 1;
    let mut gap = false;
    if w == p - pattern_start {
        // A common prefix: `foobar <-> foobaz`.
        score = if pattern[p] == word[w] { 7 } else { 5 };
    } else if is_upper(w, word, word_low) && (w == 0 || !is_upper(w - 1, word, word_low)) {
        // An upper case: `foo <-> forOthers`.
        score = if pattern[p] == word[w] { 7 } else { 5 };
        gap = true;
    } else if is_separator(word_low, wi) && (w == 0 || !is_separator(word_low, wi - 1)) {
        // A separator: `. <-> foo.bar`.
        score = 5;
    } else if is_separator(word_low, wi - 1) || is_whitespace(word_low, wi - 1) {
        // After a separator: `foo <-> bar_foo`.
        score = 5;
        gap = true;
    }
    if score > 1 && p == pattern_start {
        *strong_first = true;
    }
    if !gap {
        gap = is_upper(w, word, word_low)
            || is_separator(word_low, wi - 1)
            || is_whitespace(word_low, wi - 1);
    }
    if p == pattern_start {
        if w > word_start {
            score -= if gap { 3 } else { 5 };
        }
    } else if new_match_start {
        score += if gap { 2 } else { 0 };
    } else {
        score += if gap { 0 } else { 1 };
    }
    if w + 1 == word_len {
        score -= if gap { 3 } else { 5 };
    }
    score
}

/// `fuzzyScoreGracefulAggressive`: also tries the pattern with two neighbouring chars
/// swapped (a typo), for 3 less.
pub fn fuzzy_score_graceful(
    pattern: &str,
    pattern_start: usize,
    word: &str,
    word_start: usize,
    options: FuzzyOptions,
) -> Option<FuzzyScore> {
    let p: Vec<char> = pattern.chars().collect();
    let w: Vec<char> = word.chars().collect();
    let mut top = score_chars(&p, pattern_start, &w, word_start, options);
    if p.len() >= 3 {
        let tries = 7.min(p.len() - 1);
        for moving in pattern_start + 1..tries {
            if moving + 1 >= p.len() || p[moving] == p[moving + 1] {
                continue;
            }
            let mut swapped = p.clone();
            swapped.swap(moving, moving + 1);
            if let Some(mut c) = score_chars(&swapped, pattern_start, &w, word_start, options) {
                c.score -= 3;
                if top.as_ref().is_none_or(|t| c.score > t.score) {
                    top = Some(c);
                }
            }
        }
    }
    top
}

/// `anyScore`: highlights for a match found another way (a `filterText` match): the
/// first pattern suffix that matches anywhere in the word.
pub fn any_score(pattern: &str, pattern_start: usize, word: &str, word_start: usize) -> FuzzyScore {
    let p: Vec<char> = pattern.chars().collect();
    let w: Vec<char> = word.chars().collect();
    let options = FuzzyOptions {
        first_match_can_be_weak: true,
        boost_full_match: true,
    };
    for start in pattern_start..13.min(p.len()) {
        if let Some(s) = score_chars(&p, start, &w, word_start, options) {
            return s;
        }
    }
    FuzzyScore {
        score: 0,
        word_start,
        positions: Vec::new(),
    }
}
