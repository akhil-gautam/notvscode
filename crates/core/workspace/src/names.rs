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

/// `explorer.sortOrder`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortOrder {
    #[default]
    Default,
    Mixed,
    FilesFirst,
    Type,
    Modified,
    FoldersNestsFiles,
}

impl SortOrder {
    /// The setting's value; anything else is `default`.
    pub fn from_setting(value: &str) -> Self {
        match value {
            "mixed" => Self::Mixed,
            "filesFirst" => Self::FilesFirst,
            "type" => Self::Type,
            "modified" => Self::Modified,
            "foldersNestsFiles" => Self::FoldersNestsFiles,
            _ => Self::Default,
        }
    }
}

/// `explorer.sortOrderLexicographicOptions`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lexicographic {
    #[default]
    Default,
    Upper,
    Lower,
    Unicode,
}

impl Lexicographic {
    pub fn from_setting(value: &str) -> Self {
        match value {
            "upper" => Self::Upper,
            "lower" => Self::Lower,
            "unicode" => Self::Unicode,
            _ => Self::Default,
        }
    }
}

/// The explorer's three sort settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SortOptions {
    pub order: SortOrder,
    pub lexicographic: Lexicographic,
    pub reverse: bool,
}

/// What the explorer's order looks at of an entry.
#[derive(Clone, Copy, Debug)]
pub struct SortKey<'a> {
    pub name: &'a str,
    pub is_dir: bool,
    /// Milliseconds since the epoch; `None` when unknown.
    pub mtime: Option<i64>,
}

/// `isLowerCase` of the bundle's `uri` / `pri`: the first character has another case.
fn first_is_lower(s: &str) -> bool {
    s.chars()
        .next()
        .is_some_and(|c| c.to_uppercase().next() != Some(c) || c.to_uppercase().count() > 1)
}

fn first_is_upper(s: &str) -> bool {
    s.chars()
        .next()
        .is_some_and(|c| c.to_lowercase().next() != Some(c) || c.to_lowercase().count() > 1)
}

/// `Rrn`: names that start with an uppercase letter first.
fn upper_first(a: &str, b: &str) -> Ordering {
    if first_is_upper(a) && first_is_lower(b) {
        Ordering::Less
    } else if first_is_lower(a) && first_is_upper(b) {
        Ordering::Greater
    } else {
        Ordering::Equal
    }
}

/// `Drn`: names that start with a lowercase letter first.
fn lower_first(a: &str, b: &str) -> Ordering {
    upper_first(a, b).reverse()
}

/// `Crn`: UTF-16 code unit order.
fn unicode_order(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// `Rue`: the extension a name is sorted by, without the dot. A name that starts with a dot
/// has none (`.eslintrc.json` sorts with the extensionless names), nor has one with no dot.
fn extension(name: &str) -> &str {
    if name.starts_with('.') {
        return "";
    }
    match name.rfind('.') {
        None => "",
        Some(i) => &name[i + 1..],
    }
}

/// `compareFileNamesUpper|Lower|Default` for names: the case rule first, then the default
/// collation.
fn compare_names(a: &str, b: &str, how: Lexicographic) -> Ordering {
    match how {
        Lexicographic::Default => compare_file_names_default(a, b),
        Lexicographic::Upper => upper_first(a, b).then_with(|| compare_file_names_default(a, b)),
        Lexicographic::Lower => lower_first(a, b).then_with(|| compare_file_names_default(a, b)),
        Lexicographic::Unicode => unicode_order(a, b),
    }
}

/// `aee` with the accent-sensitive collator the extensions are compared with (case does not
/// count): the collation, the accents, then the shorter first.
fn compare_extensions_collated(a: &str, b: &str) -> Ordering {
    collate(a, b)
        .then_with(|| accents_and_case(a).0.cmp(&accents_and_case(b).0))
        .then_with(|| a.encode_utf16().count().cmp(&b.encode_utf16().count()))
}

/// `compareFileExtensions{Default,Upper,Lower,Unicode}`: by extension, then by name.
fn compare_by_extension(a: &str, b: &str, how: Lexicographic) -> Ordering {
    let (x, y) = (extension(a), extension(b));
    match how {
        Lexicographic::Unicode => {
            let (x, y) = (x.to_lowercase(), y.to_lowercase());
            unicode_order(&x, &y).then_with(|| unicode_order(a, b))
        }
        Lexicographic::Default => {
            compare_extensions_collated(x, y).then_with(|| compare_file_names_default(a, b))
        }
        Lexicographic::Upper => compare_extensions_collated(x, y)
            .then_with(|| upper_first(a, b))
            .then_with(|| compare_file_names_default(a, b)),
        Lexicographic::Lower => compare_extensions_collated(x, y)
            .then_with(|| lower_first(a, b))
            .then_with(|| compare_file_names_default(a, b)),
    }
}

/// The explorer's order of two entries of a folder (the bundle's `V4e.compare`, minus the
/// roots, which a single-folder window has none of): `reverse` swaps them; the first switch
/// puts folders and files apart (`type`: folders first, two folders by name; `filesFirst`:
/// files first; `mixed`: not apart; the others: folders first); the second orders what is
/// left (`type`: by extension then name; `modified`: newest first, an unknown time last, equal
/// by name; the others by name).
pub fn compare_entries(a: SortKey, b: SortKey, options: SortOptions) -> Ordering {
    let (a, b) = if options.reverse { (b, a) } else { (a, b) };
    let how = options.lexicographic;
    match options.order {
        SortOrder::Type => {
            if a.is_dir != b.is_dir {
                return b.is_dir.cmp(&a.is_dir);
            }
            if a.is_dir {
                return compare_names(a.name, b.name, how);
            }
        }
        SortOrder::FilesFirst => {
            if a.is_dir != b.is_dir {
                return a.is_dir.cmp(&b.is_dir);
            }
        }
        SortOrder::Mixed => {}
        SortOrder::Default | SortOrder::Modified | SortOrder::FoldersNestsFiles => {
            if a.is_dir != b.is_dir {
                return b.is_dir.cmp(&a.is_dir);
            }
        }
    }
    match options.order {
        SortOrder::Type => compare_by_extension(a.name, b.name, how),
        SortOrder::Modified => match (a.mtime, b.mtime) {
            (Some(x), Some(y)) if x != y => y.cmp(&x),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            _ => compare_names(a.name, b.name, how),
        },
        _ => compare_names(a.name, b.name, how),
    }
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
