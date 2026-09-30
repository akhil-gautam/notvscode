//! VS Code's `compareFileNames`: `Intl.Collator(undefined, {numeric: true, sensitivity:
//! 'base'})`, ties broken by the raw strings. The collation is approximated for file
//! names: ICU root order for ASCII (whitespace, punctuation, symbols, digits, letters),
//! digit runs by value, letters case-insensitive with Latin-1 accents folded to their base
//! letter; other characters sort after the letters by code point.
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

fn fold(c: char) -> char {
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
    if let Some(ix) = ASCII_ORDER.find(c) {
        return Class::Other(ix as u32);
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

/// The explorer's name order (`explorer.sortOrder: "default"`, within folders or files).
pub fn compare_file_names(a: &str, b: &str) -> Ordering {
    collate(a, b).then_with(|| a.cmp(b))
}
