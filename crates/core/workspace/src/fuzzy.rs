//! A port of VS Code's `vs/base/common/fuzzyScorer.ts` (MIT, © Microsoft): the scorer
//! Quick Open ranks files with. `prepare_query` is `prepareQuery`, `score_fuzzy` is
//! `scoreFuzzy`, `score_item` is `scoreItemFuzzy` for a file item (label = file name,
//! description = its folder, path = the full path), and `compare_items` is
//! `compareItemsByFuzzyScore`. Positions count chars (VS Code counts UTF-16 units; they
//! agree outside the astral planes).
use crate::compare_file_names;
use std::{cmp::Ordering, ops::Range};

/// The score of an item whose path is the query (VS Code `PATH_IDENTITY_SCORE`).
pub const PATH_IDENTITY_SCORE: u32 = 1 << 18;
const LABEL_PREFIX_SCORE_THRESHOLD: u32 = 1 << 17;
const LABEL_SCORE_THRESHOLD: u32 = 1 << 16;

/// One piece of a query (VS Code `IPreparedQueryPiece`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryPiece {
    pub normalized: Vec<char>,
    pub normalized_lowercase: Vec<char>,
    pub expect_contiguous_match: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedQuery {
    pub piece: QueryPiece,
    /// The query with `\` turned into `/` (compared against full paths).
    pub path_normalized: String,
    /// `path_normalized` lowercased (the path identity check).
    pub path_normalized_lowercase: String,
    /// The space-separated pieces when there is more than one.
    pub values: Vec<QueryPiece>,
    pub contains_path_separator: bool,
}

impl PreparedQuery {
    pub fn is_empty(&self) -> bool {
        self.piece.normalized.is_empty()
    }
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn normalize(s: &str) -> (String, QueryPiece) {
    let path_normalized = s.replace('\\', "/");
    let mut normalized: Vec<char> = path_normalized
        .chars()
        .filter(|c| !matches!(c, '*' | '\u{2026}' | '"') && !c.is_whitespace())
        .collect();
    if normalized.len() > 1 && normalized.last() == Some(&'#') {
        normalized.pop();
    }
    let normalized_lowercase = normalized.iter().copied().map(lower).collect();
    let quoted = s.len() >= 2 && s.starts_with('"') && s.ends_with('"');
    (
        path_normalized,
        QueryPiece {
            normalized,
            normalized_lowercase,
            expect_contiguous_match: quoted,
        },
    )
}

/// VS Code `prepareQuery`.
pub fn prepare_query(original: &str) -> PreparedQuery {
    let (path_normalized, piece) = normalize(original);
    let parts: Vec<&str> = original.split(' ').collect();
    let values = if parts.len() > 1 {
        parts
            .into_iter()
            .map(|p| normalize(p).1)
            .filter(|p| !p.normalized.is_empty())
            .collect()
    } else {
        Vec::new()
    };
    PreparedQuery {
        contains_path_separator: path_normalized.contains('/'),
        path_normalized_lowercase: path_normalized.to_lowercase(),
        piece,
        path_normalized,
        values,
    }
}

fn separator_bonus(c: char) -> u32 {
    match c {
        '/' | '\\' => 5,
        '_' | '-' | '.' | ' ' | '\'' | '"' | ':' => 4,
        _ => 0,
    }
}

fn consider_as_equal(a: char, b: char) -> bool {
    a == b || (matches!(a, '/' | '\\') && matches!(b, '/' | '\\'))
}

fn char_score(
    query_char: char,
    query_lower_char: char,
    target: &[char],
    target_lower: &[char],
    ix: usize,
    sequence: u32,
) -> u32 {
    if !consider_as_equal(query_lower_char, target_lower[ix]) {
        return 0;
    }
    let mut score = 1;
    if sequence > 0 {
        score += sequence.min(3) * 6 + sequence.saturating_sub(3) * 3;
    }
    if query_char == target[ix] {
        score += 1;
    }
    if ix == 0 {
        score += 8;
    } else {
        let bonus = separator_bonus(target[ix - 1]);
        if bonus > 0 {
            score += bonus;
        } else if target[ix].is_uppercase() && sequence == 0 {
            score += 2;
        }
    }
    score
}

fn starts_with_at(hay: &[char], needle: &[char], at: usize) -> bool {
    hay.len() >= at + needle.len() && hay[at..at + needle.len()] == *needle
}

/// VS Code `scoreFuzzy`: the score of `query` in `target` (0 = no match) and the matched
/// char positions.
pub fn score_fuzzy(
    target: &[char],
    piece: &QueryPiece,
    allow_non_contiguous: bool,
) -> (u32, Vec<usize>) {
    let mut dp = Dp::default();
    let score = dp.run(target, piece, allow_non_contiguous);
    (score, std::mem::take(&mut dp.positions))
}

/// Whether `query_lower` is a subsequence of `target` lowercased (`/` and `\` alike): the
/// necessary condition for [`score_fuzzy`] to score above 0, checked without allocating.
pub fn could_match(query_lower: &[char], target: &str) -> bool {
    if target.is_ascii() && query_lower.iter().all(char::is_ascii) {
        let mut q = query_lower.iter().map(|&c| c as u8);
        let Some(mut want) = q.next() else {
            return true;
        };
        for b in target.bytes() {
            let b = if b == b'\\' {
                b'/'
            } else {
                b.to_ascii_lowercase()
            };
            if b == want {
                match q.next() {
                    Some(next) => want = next,
                    None => return true,
                }
            }
        }
        return false;
    }
    let mut q = query_lower.iter();
    let Some(mut want) = q.next() else {
        return true;
    };
    for c in target.chars() {
        let c = if c == '\\' { '/' } else { lower(c) };
        if c == *want {
            match q.next() {
                Some(next) => want = next,
                None => return true,
            }
        }
    }
    false
}

/// The buffers of one `scoreFuzzy` run, kept across runs.
#[derive(Default)]
struct Dp {
    target_lower: Vec<char>,
    scores: Vec<u32>,
    matches: Vec<u32>,
    /// The matched positions of the last run.
    positions: Vec<usize>,
}

impl Dp {
    fn run(&mut self, target: &[char], piece: &QueryPiece, allow_non_contiguous: bool) -> u32 {
        let query = &piece.normalized;
        let query_lower = &piece.normalized_lowercase;
        let (n, m) = (target.len(), query.len());
        self.positions.clear();
        if n == 0 || m == 0 || n < m {
            return 0;
        }
        self.target_lower.clear();
        self.target_lower.extend(target.iter().copied().map(lower));
        let target_lower = &self.target_lower;
        // Every query char must appear in order for any score (the table would end at 0).
        let mut qi = 0;
        for &c in target_lower {
            if qi < m && consider_as_equal(query_lower[qi], c) {
                qi += 1;
            }
        }
        if qi < m {
            return 0;
        }
        self.scores.clear();
        self.scores.resize(n * m, 0);
        self.matches.clear();
        self.matches.resize(n * m, 0);
        let (scores, matches) = (&mut self.scores, &mut self.matches);
        for qi in 0..m {
            let offset = qi * n;
            for ti in 0..n {
                let current = offset + ti;
                let left = if ti > 0 { scores[current - 1] } else { 0 };
                let (diag, sequence) = if qi > 0 && ti > 0 {
                    let d = offset - n + ti - 1;
                    (scores[d], matches[d])
                } else {
                    (0, 0)
                };
                let score = if diag == 0 && qi > 0 {
                    0
                } else {
                    char_score(
                        query[qi],
                        query_lower[qi],
                        target,
                        target_lower,
                        ti,
                        sequence,
                    )
                };
                let valid = score > 0 && diag + score >= left;
                if valid
                    && (allow_non_contiguous
                        || qi > 0
                        || starts_with_at(target_lower, query_lower, ti))
                {
                    matches[current] = sequence + 1;
                    scores[current] = diag + score;
                } else {
                    matches[current] = 0;
                    scores[current] = left;
                }
            }
        }
        let (mut qi, mut ti) = (m as isize - 1, n as isize - 1);
        while qi >= 0 && ti >= 0 {
            let current = qi as usize * n + ti as usize;
            if matches[current] != 0 {
                self.positions.push(ti as usize);
                qi -= 1;
            }
            ti -= 1;
        }
        self.positions.reverse();
        scores[m * n - 1]
    }
}

/// Score one query piece against a plain label (Go to Symbol's names and containers): the
/// score and matched char ranges, `None` when it does not match. An empty piece matches
/// with score 0.
pub fn score_label(target: &str, piece: &QueryPiece) -> Option<(u32, Vec<Range<usize>>)> {
    if piece.normalized.is_empty() {
        return Some((0, Vec::new()));
    }
    let chars: Vec<char> = target.chars().collect();
    let (score, positions) = score_fuzzy(&chars, piece, !piece.expect_contiguous_match);
    (score > 0).then(|| (score, create_matches(&positions)))
}

/// Char ranges from sorted positions (VS Code `createMatches`).
fn create_matches(positions: &[usize]) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for &p in positions {
        match out.last_mut() {
            Some(r) if r.end == p => r.end += 1,
            _ => out.push(p..p + 1),
        }
    }
    out
}

/// VS Code `normalizeMatches`: sorted, overlapping ranges merged.
fn normalize_matches(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_by_key(|r| r.start);
    let mut out: Vec<Range<usize>> = Vec::new();
    for r in ranges {
        match out.last_mut() {
            Some(last) if !(last.end < r.start || r.end < last.start) => {
                last.start = last.start.min(r.start);
                last.end = last.end.max(r.end);
            }
            _ => out.push(r),
        }
    }
    out
}

/// An item as the scorer sees it.
#[derive(Clone, Copy, Debug)]
pub struct ScoredItem<'a> {
    pub label: &'a str,
    pub description: &'a str,
    pub path: &'a str,
}

/// VS Code `IItemScore`: ranges are char ranges.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ItemScore {
    pub score: u32,
    pub label_match: Vec<Range<usize>>,
    pub description_match: Vec<Range<usize>>,
}

/// Scores many items with the same buffers (Quick Open scores every indexed file on each
/// keystroke). [`score_item`] is one use of a fresh scorer.
#[derive(Default)]
pub struct Scorer {
    label: Vec<char>,
    joined: Vec<char>,
    dp: Dp,
}

impl Scorer {
    fn score_single(
        &mut self,
        description: &str,
        has_path: bool,
        piece: &QueryPiece,
        prefer_label: bool,
        allow_non_contiguous: bool,
    ) -> ItemScore {
        let fuzzy = allow_non_contiguous && !piece.expect_contiguous_match;
        let label = &self.label;
        if prefer_label || description.is_empty() {
            let label_score = self.dp.run(label, piece, fuzzy);
            if label_score > 0 {
                let q = &piece.normalized_lowercase;
                let prefix = label.len() >= q.len()
                    && label[..q.len()]
                        .iter()
                        .copied()
                        .map(lower)
                        .eq(q.iter().copied());
                let (base, label_match) = if prefix {
                    let boost = ((q.len() as f64 / label.len() as f64) * 100.0).round() as u32;
                    (
                        LABEL_PREFIX_SCORE_THRESHOLD + boost,
                        std::iter::once(0..q.len()).collect(),
                    )
                } else {
                    (LABEL_SCORE_THRESHOLD, create_matches(&self.dp.positions))
                };
                return ItemScore {
                    score: base + label_score,
                    label_match,
                    description_match: Vec::new(),
                };
            }
        }
        if !description.is_empty() {
            self.joined.clear();
            self.joined.extend(description.chars());
            if has_path {
                self.joined.push('/');
            }
            let split = self.joined.len();
            self.joined.extend_from_slice(label);
            let score = self.dp.run(&self.joined, piece, fuzzy);
            if score > 0 {
                let (mut label_match, mut description_match) = (Vec::new(), Vec::new());
                for h in create_matches(&self.dp.positions) {
                    if h.start < split && h.end > split {
                        label_match.push(0..h.end - split);
                        description_match.push(h.start..split);
                    } else if h.start >= split {
                        label_match.push(h.start - split..h.end - split);
                    } else {
                        description_match.push(h);
                    }
                }
                return ItemScore {
                    score,
                    label_match,
                    description_match,
                };
            }
        }
        ItemScore::default()
    }

    /// VS Code `scoreItemFuzzy`.
    pub fn score_item(
        &mut self,
        item: ScoredItem,
        query: &PreparedQuery,
        allow_non_contiguous: bool,
    ) -> ItemScore {
        if query.is_empty() {
            return ItemScore::default();
        }
        self.label.clear();
        self.label.extend(item.label.chars());
        let has_path = !item.path.is_empty();
        if has_path && is_path_identity(&query.path_normalized_lowercase, item.path) {
            return ItemScore {
                score: PATH_IDENTITY_SCORE,
                label_match: std::iter::once(0..self.label.len()).collect(),
                description_match: if item.description.is_empty() {
                    Vec::new()
                } else {
                    std::iter::once(0..item.description.chars().count()).collect()
                },
            };
        }
        let prefer_label = !has_path || !query.contains_path_separator;
        if query.values.len() > 1 {
            let mut total = ItemScore::default();
            for piece in &query.values {
                let s = self.score_single(
                    item.description,
                    has_path,
                    piece,
                    prefer_label,
                    allow_non_contiguous,
                );
                if s.score == 0 {
                    return ItemScore::default();
                }
                total.score += s.score;
                total.label_match.extend(s.label_match);
                total.description_match.extend(s.description_match);
            }
            total.label_match = normalize_matches(total.label_match);
            total.description_match = normalize_matches(total.description_match);
            return total;
        }
        self.score_single(
            item.description,
            has_path,
            &query.piece,
            prefer_label,
            allow_non_contiguous,
        )
    }
}

/// `query.toLowerCase() === path.toLowerCase()`, without allocating for ASCII paths.
fn is_path_identity(query_lowercase: &str, path: &str) -> bool {
    if path.is_ascii() {
        return path.len() == query_lowercase.len()
            && path
                .bytes()
                .map(|b| b.to_ascii_lowercase())
                .eq(query_lowercase.bytes());
    }
    path.to_lowercase() == query_lowercase
}

/// VS Code `scoreItemFuzzy`.
pub fn score_item(
    item: ScoredItem,
    query: &PreparedQuery,
    allow_non_contiguous: bool,
) -> ItemScore {
    Scorer::default().score_item(item, query, allow_non_contiguous)
}

fn match_length(m: &[Range<usize>]) -> Option<usize> {
    Some(m.last()?.end - m.first()?.start)
}

fn compare_by_match_length(a: &[Range<usize>], b: &[Range<usize>]) -> Ordering {
    match (match_length(a), match_length(b)) {
        (None, None) => Ordering::Equal,
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (Some(x), Some(y)) => x.cmp(&y),
    }
}

fn match_distance(item: ScoredItem, s: &ItemScore) -> isize {
    let start = match (s.description_match.first(), s.label_match.first()) {
        (Some(d), _) => d.start as isize,
        (None, Some(l)) => l.start as isize,
        _ => -1,
    };
    let end = match (s.label_match.last(), s.description_match.last()) {
        (Some(l), d) => {
            let mut e = l.end as isize;
            if d.is_some() {
                e += item.description.chars().count() as isize;
            }
            e
        }
        (None, Some(d)) => d.end as isize,
        _ => -1,
    };
    end - start
}

/// VS Code `compareAnything` (the last resort).
fn compare_anything(one: &str, other: &str, look_for: &str) -> Ordering {
    let (a, b) = (one.to_lowercase(), other.to_lowercase());
    let (ap, bp) = (a.starts_with(look_for), b.starts_with(look_for));
    if ap != bp {
        return if ap {
            Ordering::Less
        } else {
            Ordering::Greater
        };
    }
    if ap && bp {
        let by_length = a.chars().count().cmp(&b.chars().count());
        if by_length != Ordering::Equal {
            return by_length;
        }
    }
    let (asuf, bsuf) = (a.ends_with(look_for), b.ends_with(look_for));
    if asuf != bsuf {
        return if asuf {
            Ordering::Less
        } else {
            Ordering::Greater
        };
    }
    compare_file_names(&a, &b).then_with(|| a.cmp(&b))
}

fn len(s: &str) -> usize {
    s.chars().count()
}

/// VS Code `compareItemsByFuzzyScore`, given both items' scores.
pub fn compare_items(
    a: ScoredItem,
    sa: &ItemScore,
    b: ScoredItem,
    sb: &ItemScore,
    query: &PreparedQuery,
) -> Ordering {
    let (x, y) = (sa.score, sb.score);
    if (x == PATH_IDENTITY_SCORE || y == PATH_IDENTITY_SCORE) && x != y {
        return if x == PATH_IDENTITY_SCORE {
            Ordering::Less
        } else {
            Ordering::Greater
        };
    }
    if x > LABEL_SCORE_THRESHOLD || y > LABEL_SCORE_THRESHOLD {
        if x != y {
            return y.cmp(&x);
        }
        if x < LABEL_PREFIX_SCORE_THRESHOLD && y < LABEL_PREFIX_SCORE_THRESHOLD {
            let by_length = compare_by_match_length(&sa.label_match, &sb.label_match);
            if by_length != Ordering::Equal {
                return by_length;
            }
        }
        if len(a.label) != len(b.label) {
            return len(a.label).cmp(&len(b.label));
        }
    }
    if x != y {
        return y.cmp(&x);
    }
    let (al, bl) = (!sa.label_match.is_empty(), !sb.label_match.is_empty());
    if al != bl {
        return if al {
            Ordering::Less
        } else {
            Ordering::Greater
        };
    }
    let (da, db) = (match_distance(a, sa), match_distance(b, sb));
    if da != 0 && db != 0 && da != db {
        return da.cmp(&db);
    }
    // fallbackCompare
    let look_for: String = query.piece.normalized.iter().collect();
    let (la, lb) = (
        len(a.label) + len(a.description),
        len(b.label) + len(b.description),
    );
    if la != lb {
        return la.cmp(&lb);
    }
    if len(a.path) != len(b.path) {
        return len(a.path).cmp(&len(b.path));
    }
    // VS Code returns the label comparison whenever the labels differ, even when it finds
    // them equal (case variants); Rust's sort panics on that non-total order, so equal
    // results fall through, and the raw paths settle the rest.
    compare_anything(a.label, b.label, &look_for)
        .then_with(|| compare_anything(a.description, b.description, &look_for))
        .then_with(|| compare_anything(a.path, b.path, &look_for))
        .then_with(|| a.path.cmp(b.path))
        .then_with(|| a.label.cmp(b.label))
        .then_with(|| a.description.cmp(b.description))
}
