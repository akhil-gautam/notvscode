//! VS Code's file name orders. `compareFileNames` (Quick Open's tie-break):
//! `Intl.Collator(undefined, {numeric: true, sensitivity: 'base'})`, ties broken by the raw
//! strings. `compareFileNamesDefault` (the explorer's default order): the same collator at
//! variant sensitivity, ties broken by length (shorter first).
//!
//! The collation is approximated for file names. Primary: ICU root order
//! for ASCII (whitespace, punctuation, symbols, digits, letters), digit runs by value
//! (leading zeros ignored), letters case-insensitive with Latin-1 accents folded to their
//! base letter; other characters sort after the letters by code point. Then, left to
//! right, unaccented before accented, then lowercase before uppercase.
use std::cmp::Ordering;

/// ICU root primary order of the printable ASCII non-alphanumerics.
const ASCII_ORDER: &str = " _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
    Other(u32),
    Digits,
    Letter(u32),
    NonAscii(u32),
}

/// Rank of each ASCII character in [`ASCII_ORDER`] (`u8::MAX`: not in it), so a character
/// is not searched for in that string.
const ASCII_RANK: [u8; 128] = {
    let mut table = [u8::MAX; 128];
    let order = ASCII_ORDER.as_bytes();
    let mut i = 0;
    while i < order.len() {
        table[order[i] as usize] = i as u8;
        i += 1;
    }
    table
};

fn fold(c: char) -> char {
    // ASCII has no accents to fold: the common case skips the Latin-1 table.
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    const FROM: &str = "àáâãäåçèéêëìíîïñòóôõöøùúûüýÿ";
    const TO: &str = "aaaaaaceeeeiiiinoooooouuuuyy";
    let lower = c.to_lowercase().next().unwrap_or(c);
    match FROM.chars().position(|f| f == lower) {
        Some(ix) => TO.chars().nth(ix).unwrap_or(lower),
        None => lower,
    }
}

fn class(c: char) -> Class {
    let f = fold(c);
    if f.is_ascii_lowercase() {
        return Class::Letter(f as u32);
    }
    if c.is_ascii() && ASCII_RANK[c as usize] != u8::MAX {
        return Class::Other(u32::from(ASCII_RANK[c as usize]));
    }
    if c.is_control() {
        return Class::Other(0);
    }
    Class::NonAscii(f as u32)
}

/// Compare `a` and `b` at the collation's primary strength.
fn collate(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut digits = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        digits.push(c);
                        it.next();
                    }
                    digits
                };
                let (m, n) = (take(&mut x), take(&mut y));
                let (m, n) = (m.trim_start_matches('0'), n.trim_start_matches('0'));
                let ord = m.len().cmp(&n.len()).then_with(|| m.cmp(n));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(c), Some(d)) => {
                let (cc, dc) = (
                    if c.is_ascii_digit() {
                        Class::Digits
                    } else {
                        class(c)
                    },
                    if d.is_ascii_digit() {
                        Class::Digits
                    } else {
                        class(d)
                    },
                );
                let ord = cc.cmp(&dc);
                if ord != Ordering::Equal {
                    return ord;
                }
                x.next();
                y.next();
            }
        }
    }
}

/// Per collation element (a character, or a whole digit run): (accented, uppercase), the
/// secondary and tertiary weights.
fn accents_and_case(s: &str) -> (Vec<bool>, Vec<bool>) {
    let (mut accents, mut case) = (Vec::new(), Vec::new());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() {
            while chars.next_if(char::is_ascii_digit).is_some() {}
            accents.push(false);
            case.push(false);
            continue;
        }
        accents.push(fold(c) != c.to_lowercase().next().unwrap_or(c));
        case.push(c.is_uppercase());
    }
    (accents, case)
}

/// VS Code `compareFileNames`: case- and accent-insensitive, ties by the raw strings.
pub fn compare_file_names(a: &str, b: &str) -> Ordering {
    collate(a, b).then_with(|| a.cmp(b))
}

/// VS Code `comparePaths` (the Search view's result order): segment by segment with
/// [`compare_file_names`]; a path that ends first (a file) comes before one that goes
/// deeper (into a subfolder).
pub fn compare_paths(a: &std::path::Path, b: &std::path::Path) -> Ordering {
    let a: Vec<_> = a.iter().map(|s| s.to_string_lossy()).collect();
    let b: Vec<_> = b.iter().map(|s| s.to_string_lossy()).collect();
    for i in 0.. {
        let (end_a, end_b) = (i + 1 >= a.len(), i + 1 >= b.len());
        let (Some(x), Some(y)) = (a.get(i), b.get(i)) else {
            return a.len().cmp(&b.len());
        };
        match (end_a, end_b) {
            (true, true) => return compare_file_names(x, y),
            (true, false) => return Ordering::Less,
            (false, true) => return Ordering::Greater,
            (false, false) => match compare_file_names(x, y) {
                Ordering::Equal => {}
                other => return other,
            },
        }
    }
    Ordering::Equal
}

/// VS Code `compareFileNamesDefault`, the explorer's name order (`explorer.sortOrder:
/// "default"`, within folders or files): `a` before `A`, `readme.md` before `README.md`,
/// `foo1` before `foo01`. Names the collator finds equal and of the same length fall back to
/// the raw strings, so the order is total.
pub fn compare_file_names_default(a: &str, b: &str) -> Ordering {
    collate(a, b)
        .then_with(|| {
            let ((x2, x3), (y2, y3)) = (accents_and_case(a), accents_and_case(b));
            x2.cmp(&y2).then_with(|| x3.cmp(&y3))
        })
        .then_with(|| a.encode_utf16().count().cmp(&b.encode_utf16().count()))
        .then_with(|| a.cmp(b))
}

/// VS Code's `tildify` (`W5` in the bundle): `path` with the home directory and the
/// separator after it written as `~/`. A path that is the home directory itself, with no
/// trailing separator, stays as it is. macOS compares case-insensitively, like the bundle.
pub fn tildify(path: &std::path::Path, home: Option<&std::path::Path>) -> String {
    let text = path.to_string_lossy();
    let Some(home) = home.map(|h| h.to_string_lossy()) else {
        return text.into_owned();
    };
    if text.is_empty() || home.is_empty() {
        return text.into_owned();
    }
    let prefix = format!("{}/", home.trim_end_matches('/'));
    let starts = text.get(..prefix.len()).is_some_and(|head| {
        if cfg!(target_os = "macos") {
            head.to_lowercase() == prefix.to_lowercase()
        } else {
            head == prefix
        }
    });
    if starts {
        format!("~/{}", &text[prefix.len()..])
    } else {
        text.into_owned()
    }
}
