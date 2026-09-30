//! A plain quick pick's filter and sort (VS Code `quickInputList` / `quickInputTree`
//! `filter`), as Open Recent uses it: a row shows when its label or description
//! `matchesFuzzy` the trimmed query (a case-insensitive substring with `*` wildcards, else a
//! camel case match), and with a query rows with a label match sort first, by
//! `compareAnything`. Unlike Quick Open's scorer, scattered characters do not match.
use crate::compare_file_names_default;
use std::{cmp::Ordering, ops::Range};

/// VS Code only runs the camel case matcher on the first 60 characters.
const MAX_CAMEL_CASE: usize = 60;

/// VS Code `matchesFuzzy(word, target, false)`: byte ranges of `target` that `word`
/// matches, or `None`. An empty `word` matches with no ranges.
pub fn matches_fuzzy(word: &str, target: &str) -> Option<Vec<Range<usize>>> {
    if word.is_empty() {
        return Some(Vec::new());
    }
    // `convertSimple2RegExpPattern`: everything literal except `*`.
    let pattern: Vec<String> = word.split('*').map(regex::escape).collect();
    if let Ok(re) = regex::RegexBuilder::new(&pattern.join(".*"))
        .case_insensitive(true)
        .build()
        && let Some(m) = re.find(target)
    {
        return Some(vec![m.range()]);
    }
    // `fuzzyContiguousFilter`: a prefix or a contiguous substring matched above already.
    matches_camel_case(word, target)
}

/// VS Code `isCamelCasePattern`: a query worth running the camel case matcher for.
fn is_camel_case_pattern(word: &str) -> bool {
    let upper = word.chars().filter(char::is_ascii_uppercase).count();
    let lower = word.chars().filter(char::is_ascii_lowercase).count();
    let whitespace = word.chars().filter(|c| c.is_whitespace()).count();
    if (upper == 0 || lower == 0) && whitespace == 0 {
        word.encode_utf16().count() <= 30
    } else {
        upper <= 5
    }
}

/// VS Code `matchesCamelCase`: each character of `word` starts a camel case part of
/// `target` (an uppercase letter, a digit, or after a separator) or continues the previous
/// one: `fB` in `FooBar`, `nmd` in `notes.md`.
pub fn matches_camel_case(word: &str, target: &str) -> Option<Vec<Range<usize>>> {
    let target = target.trim();
    if target.is_empty() || !is_camel_case_pattern(word) {
        return None;
    }
    let chars: Vec<(usize, char)> = target.char_indices().take(MAX_CAMEL_CASE).collect();
    // `analyze` (ASCII classes, like VS Code's char code checks).
    let count = |f: fn(&char) -> bool| chars.iter().filter(|(_, c)| f(c)).count();
    let len = chars.len() as f32;
    let upper = count(char::is_ascii_uppercase) as f32 / len;
    let lower = count(char::is_ascii_lowercase) as f32 / len;
    let alpha = count(char::is_ascii_alphanumeric) as f32 / len;
    let numeric = count(char::is_ascii_digit) as f32 / len;
    // `isCamelCaseWord`, else an `isUpperCaseWord` matches lowercased.
    let fold = if lower > 0.2 && upper < 0.8 && alpha > 0.6 && numeric < 0.2 {
        false
    } else if lower == 0. && upper > 0.6 {
        true
    } else {
        return None;
    };
    let target: Vec<(usize, char)> = if fold {
        chars
            .iter()
            .map(|&(i, c)| (i, c.to_ascii_lowercase()))
            .collect()
    } else {
        chars
    };
    let word: Vec<char> = word.chars().map(|c| c.to_ascii_lowercase()).collect();
    let mut start = 0;
    while start < target.len() {
        if let Some(matched) = camel_from(&word, &target, 0, start) {
            let end_of = |j: usize| target[j].0 + target[j].1.len_utf8();
            // Join adjacent characters into ranges.
            let mut ranges: Vec<Range<usize>> = Vec::new();
            for j in matched {
                let r = target[j].0..end_of(j);
                match ranges.last_mut() {
                    Some(last) if last.end == r.start => last.end = r.end,
                    _ => ranges.push(r),
                }
            }
            return Some(ranges);
        }
        start = next_anchor(&target, start + 1);
    }
    None
}

/// `_matchesCamelCase`: the target indices `word[i..]` matches from `target[j]`.
fn camel_from(word: &[char], target: &[(usize, char)], i: usize, j: usize) -> Option<Vec<usize>> {
    if i == word.len() {
        return Some(Vec::new());
    }
    let &(_, c) = target.get(j)?;
    if word[i] != c.to_ascii_lowercase() {
        return None;
    }
    let mut rest = camel_from(word, target, i + 1, j + 1);
    let mut next = j + 1;
    while rest.is_none() {
        next = next_anchor(target, next);
        if next >= target.len() {
            break;
        }
        rest = camel_from(word, target, i + 1, next);
        next += 1;
    }
    let mut rest = rest?;
    rest.insert(0, j);
    Some(rest)
}

/// `nextAnchor`: an uppercase letter, a digit, or a character after a non-alphanumeric one.
fn next_anchor(target: &[(usize, char)], start: usize) -> usize {
    (start..target.len())
        .find(|&i| {
            let c = target[i].1;
            c.is_ascii_uppercase()
                || c.is_ascii_digit()
                || (i > 0 && !target[i - 1].1.is_ascii_alphanumeric())
        })
        .unwrap_or(target.len())
}

/// VS Code `compareAnything(a, b, query)` (`query` lowercased): prefix matches first, the
/// shorter of two first; then suffix matches; then by file name.
pub fn compare_anything(a: &str, b: &str, query: &str) -> Ordering {
    let (la, lb) = (a.to_lowercase(), b.to_lowercase());
    let (pa, pb) = (la.starts_with(query), lb.starts_with(query));
    if pa != pb {
        return if pa {
            Ordering::Less
        } else {
            Ordering::Greater
        };
    }
    if pa && pb {
        let (na, nb) = (la.encode_utf16().count(), lb.encode_utf16().count());
        if na != nb {
            return na.cmp(&nb);
        }
    }
    let (sa, sb) = (la.ends_with(query), lb.ends_with(query));
    if sa != sb {
        return if sa {
            Ordering::Less
        } else {
            Ordering::Greater
        };
    }
    compare_file_names_default(&la, &lb)
}
