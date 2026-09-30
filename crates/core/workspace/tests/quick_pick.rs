//! A plain quick pick's filter and sort (Open Recent): VS Code `matchesFuzzy` and
//! `compareAnything`.
use nv_workspace::quick_pick::{compare_anything, matches_fuzzy};
use std::{cmp::Ordering, ops::Range};

/// One highlighted range.
fn one(r: Range<usize>) -> Option<Vec<Range<usize>>> {
    Some(vec![r; 1])
}

#[test]
fn substrings_prefixes_and_wildcards_match_ignoring_case() {
    assert_eq!(matches_fuzzy("", "notes.md"), Some(vec![]));
    assert_eq!(matches_fuzzy("notes", "notes.md"), one(0..5));
    assert_eq!(matches_fuzzy("MD", "notes.md"), one(6..8));
    assert_eq!(matches_fuzzy("te", "notes.md"), one(2..4));
    assert_eq!(matches_fuzzy("n*md", "notes.md"), one(0..8));
    // Regex characters are literal.
    assert_eq!(matches_fuzzy("s.m", "notes.md"), one(4..7));
    assert_eq!(matches_fuzzy("s.m", "notesxmd"), None);
}

#[test]
fn scattered_characters_do_not_match_but_camel_case_parts_do() {
    // Quick Open's scorer would take these; a plain quick pick does not.
    assert_eq!(matches_fuzzy("ntsm", "notes.md"), None);
    assert_eq!(matches_fuzzy("oe", "notes.md"), None);
    // A part after a separator starts a camel case part.
    assert_eq!(matches_fuzzy("nmd", "notes.md"), Some(vec![0..1, 6..8]));
    // Camel case parts.
    assert_eq!(matches_fuzzy("fb", "FooBar"), Some(vec![0..1, 3..4]));
    assert_eq!(matches_fuzzy("fooba", "FooBar"), one(0..5));
    assert_eq!(matches_fuzzy("wbc", "WorkbenchCommands"), None);
    assert_eq!(
        matches_fuzzy("wc", "WorkbenchCommands"),
        Some(vec![0..1, 9..10])
    );
    // An all-uppercase word matches lowercased.
    assert_eq!(matches_fuzzy("rm", "README_MD"), Some(vec![0..1, 7..8]));
    // An all-lowercase word has no camel case parts.
    assert_eq!(matches_fuzzy("fb", "foobar"), None);
}

#[test]
fn prefix_matches_sort_first_then_shorter_then_suffix_then_name() {
    assert_eq!(
        compare_anything("notes.md", "my-notes", "no"),
        Ordering::Less
    );
    assert_eq!(compare_anything("notes", "notes.md", "no"), Ordering::Less);
    assert_eq!(compare_anything("a.md", "md-b", "md"), Ordering::Greater);
    assert_eq!(compare_anything("x.md", "md.x", "d"), Ordering::Less);
    assert_eq!(compare_anything("file10", "file9", "le"), Ordering::Greater);
}
