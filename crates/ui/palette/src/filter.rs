//! The command palette's matching and order: VS Code `CommandsQuickAccessProvider` with its
//! `WORD_FILTER = or(matchesContiguousSubString, matchesWords)` (not a fuzzy scorer).
use std::{cmp::Ordering, collections::HashMap, ops::Range};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteItem {
    pub id: &'static str,
    /// "Category: Title".
    pub label: String,
    pub category: Option<&'static str>,
    /// The macOS label of the command's keybinding (`⇧⌘P`, chords space-separated).
    pub keybinding: Option<String>,
}

/// One row the palette shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteMatch {
    /// Index into the items.
    pub ix: usize,
    /// Matched byte ranges of the label (drawn in `list.highlightForeground`).
    pub highlights: Vec<Range<usize>>,
    /// In the recently used commands.
    pub recent: bool,
    /// In the product's suggested commands (and not recent): the "commonly used" group.
    pub suggested: bool,
    /// Another match has the same label, so the row shows its command id (VS Code sets
    /// `description = commandId` on both).
    pub show_id: bool,
}

/// VS Code `_getPicks`: the items whose label passes the word filter (or whose id is the
/// query), recently used first (most recent first), then Developer commands last, then by
/// label. `recent` holds command ids, most recent first. An empty query keeps every item.
pub fn filter(query: &str, items: &[PaletteItem], recent: &[&str]) -> Vec<PaletteMatch> {
    filter_suggested(query, items, recent, &[])
}

/// [`filter`] with the product's `commandPaletteSuggestedCommandIds`: those that are not
/// recent come right after the recent ones.
pub fn filter_suggested(
    query: &str,
    items: &[PaletteItem],
    recent: &[&str],
    suggested: &[&str],
) -> Vec<PaletteMatch> {
    let q = query.trim();
    let rank = |id: &str| recent.iter().position(|r| *r == id);
    let common = |id: &str| rank(id).is_none() && suggested.contains(&id);
    let mut out: Vec<PaletteMatch> = items
        .iter()
        .enumerate()
        .filter_map(|(ix, it)| {
            let highlights = if q.is_empty() {
                Vec::new()
            } else if let Some(h) = word_filter(q, &it.label) {
                h
            } else if q == it.id {
                Vec::new()
            } else {
                return None;
            };
            Some(PaletteMatch {
                ix,
                highlights,
                recent: rank(it.id).is_some(),
                suggested: common(it.id),
                show_id: false,
            })
        })
        .collect();
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for i in 0..out.len() {
        match seen.get(items[out[i].ix].label.as_str()) {
            Some(&first) => {
                out[first].show_id = true;
                out[i].show_id = true;
            }
            None => {
                seen.insert(&items[out[i].ix].label, i);
            }
        }
    }
    out.sort_by(|a, b| {
        let (x, y) = (&items[a.ix], &items[b.ix]);
        match (rank(x.id), rank(y.id)) {
            (Some(i), Some(j)) => return i.cmp(&j),
            (Some(_), None) => return Ordering::Less,
            (None, Some(_)) => return Ordering::Greater,
            (None, None) => {}
        }
        let by_common = common(y.id).cmp(&common(x.id));
        if by_common != Ordering::Equal {
            return by_common;
        }
        let dev = |it: &PaletteItem| it.category == Some("Developer");
        dev(x)
            .cmp(&dev(y))
            .then_with(|| locale_compare(&x.label, &y.label))
    });
    out
}

/// The label rows that start a group, and the group's label: VS Code puts "recently used"
/// on the first row when it is recent, "commonly used" on the first suggested row, and
/// "other commands" on the first row after either group.
pub fn separators(matches: &[PaletteMatch]) -> Vec<Option<&'static str>> {
    let mut add_other = false;
    let mut add_common = true;
    matches
        .iter()
        .enumerate()
        .map(|(i, m)| {
            if i == 0 && m.recent {
                add_other = true;
                Some("recently used")
            } else if add_common && m.suggested {
                add_other = true;
                add_common = false;
                Some("commonly used")
            } else if add_other && !m.recent && !m.suggested {
                add_other = false;
                Some("other commands")
            } else {
                None
            }
        })
        .collect()
}

/// VS Code `WORD_FILTER`: a contiguous substring, else word starts. Byte ranges of `target`.
pub fn word_filter(word: &str, target: &str) -> Option<Vec<Range<usize>>> {
    let w = folded(word);
    let t = folded(target);
    let ranges = matches_contiguous(&w, &t).or_else(|| matches_words(&w, &t))?;
    // Char ranges to byte ranges.
    let bytes: Vec<usize> = target
        .char_indices()
        .map(|(i, _)| i)
        .chain([target.len()])
        .collect();
    Some(
        ranges
            .into_iter()
            .map(|r| bytes[r.start]..bytes[r.end])
            .collect(),
    )
}

/// VS Code `gpt`: NFD-normalise, remove the combining marks U+0300..U+036F (kept only when the
/// length stays the same, else the original text is used) and lower-case. One char per char
/// of `s`, so indices stay aligned with the target's chars.
pub fn fold_for_match(s: &str) -> Vec<char> {
    use unicode_normalization::UnicodeNormalization;
    let stripped: std::borrow::Cow<str> = if s.is_ascii() {
        std::borrow::Cow::Borrowed(s)
    } else {
        std::borrow::Cow::Owned(
            s.nfd()
                .filter(|c| !('\u{0300}'..='\u{036f}').contains(c))
                .collect(),
        )
    };
    let same_length = s.is_ascii()
        || (stripped.encode_utf16().count() == s.encode_utf16().count()
            && stripped.chars().count() == s.chars().count());
    let base = if same_length { &*stripped } else { s };
    base.chars()
        .map(|c| {
            let mut l = c.to_lowercase();
            match (l.next(), l.next()) {
                (Some(one), None) => one,
                _ => c,
            }
        })
        .collect()
}

fn normalize(s: &str) -> Vec<char> {
    fold_for_match(s)
}

/// How many folded strings are kept (VS Code's `gpt` memoises 10 000).
const FOLD_CACHE_LEN: usize = 10_000;

thread_local! {
    static FOLDS: std::cell::RefCell<std::collections::HashMap<String, std::rc::Rc<[char]>>> =
        Default::default();
}

/// [`fold_for_match`] of `s`, remembered: the typed text and each item's label are folded once,
/// not once per keystroke.
fn folded(s: &str) -> std::rc::Rc<[char]> {
    FOLDS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(hit) = cache.get(s) {
            return hit.clone();
        }
        if cache.len() >= FOLD_CACHE_LEN {
            cache.clear();
        }
        let fold: std::rc::Rc<[char]> = fold_for_match(s).into();
        cache.insert(s.to_string(), fold.clone());
        fold
    })
}

/// `matchesContiguousSubString`.
fn matches_contiguous(w: &[char], t: &[char]) -> Option<Vec<Range<usize>>> {
    if w.len() > t.len() {
        return None;
    }
    (0..=t.len() - w.len())
        .find(|&i| t[i..i + w.len()] == *w)
        .map(|i| std::iter::once(i..i + w.len()).collect())
}

/// `isWordSeparator`: whitespace and ``()[]{}<>`'"-/;:,.?!``.
fn is_separator(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r') || "()[]{}<>`'\"-/;:,.?!".contains(c)
}

/// `charactersMatch`: equal, or both separators.
fn chars_match(a: char, b: char) -> bool {
    a == b || (is_separator(a) && is_separator(b))
}

/// `nextWord`: the next separator, or the char after one.
fn next_word(t: &[char], from: usize) -> usize {
    (from..t.len())
        .find(|&e| is_separator(t[e]) || (e > 0 && is_separator(t[e - 1])))
        .unwrap_or(t.len())
}

/// `matchesWords(word, target, contiguous = false)`.
fn matches_words(w: &[char], t: &[char]) -> Option<Vec<Range<usize>>> {
    let mut memo = HashMap::new();
    let mut j = 0;
    while j < t.len() {
        if let Some(r) = words_at(w, t, 0, j, &mut memo) {
            return Some(r);
        }
        j = next_word(t, j + 1);
    }
    None
}

type Memo = HashMap<(usize, usize), Option<Vec<Range<usize>>>>;

/// `_matchesWords`: `w[i..]` matched from `t[j]`, each next char either continuing the
/// word or starting a later one.
fn words_at(
    w: &[char],
    t: &[char],
    i: usize,
    j: usize,
    memo: &mut Memo,
) -> Option<Vec<Range<usize>>> {
    if i == w.len() {
        return Some(Vec::new());
    }
    if j == t.len() {
        return None;
    }
    if let Some(r) = memo.get(&(i, j)) {
        return r.clone();
    }
    let result = if chars_match(w[i], t[j]) {
        let mut c = j + 1;
        let mut rest = words_at(w, t, i + 1, c, memo);
        while rest.is_none() {
            c = next_word(t, c);
            if c >= t.len() {
                break;
            }
            rest = words_at(w, t, i + 1, c, memo);
            c += 1;
        }
        rest.map(|mut r| {
            // `join`: extend the first range when it starts right after this char.
            match r.first_mut() {
                Some(first) if first.start == j + 1 => first.start = j,
                _ => r.insert(0, j..j + 1),
            }
            r
        })
    } else {
        None
    };
    memo.insert((i, j), result.clone());
    result
}

/// An approximation of `String.prototype.localeCompare` (ICU root collation) for command
/// labels: case-insensitive first, punctuation and spaces before digits before letters,
/// then lowercase before uppercase.
fn locale_compare(a: &str, b: &str) -> Ordering {
    fn class(c: char) -> u8 {
        if c.is_alphabetic() {
            2
        } else if c.is_numeric() {
            1
        } else {
            0
        }
    }
    let primary = |s: &str| {
        s.chars()
            .map(|c| (class(c), normalize(&c.to_string())[0]))
            .collect::<Vec<_>>()
    };
    primary(a)
        .cmp(&primary(b))
        .then_with(|| {
            let tertiary = |s: &str| s.chars().map(|c| c.is_uppercase()).collect::<Vec<_>>();
            tertiary(a).cmp(&tertiary(b))
        })
        .then_with(|| a.cmp(b))
}
