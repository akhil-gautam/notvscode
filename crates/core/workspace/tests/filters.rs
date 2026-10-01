//! `fuzzyScore` against VS Code 1.139.1's own: each expectation is what the bundled
//! `filters.ts` returns for the same input (score and `createMatches`).
#![allow(clippy::single_range_in_vec_init)] // expected highlight lists
use nv_workspace::filters::{
    FuzzyScoreOptions, contiguous_match, fuzzy_score, matches_fuzzy2, matches_prefix,
};

type Case = (
    &'static str,
    &'static str,
    bool,
    Option<(i32, &'static [(usize, usize)])>,
);

const CASES: &[Case] = &[
    ("abc", "abcde", false, Some((18, &[(0, 3)]))),
    (
        "BK",
        "the_black_knight",
        false,
        Some((-10, &[(4, 5), (10, 11)])),
    ),
    ("fob", "foobar", false, Some((5, &[(0, 2), (3, 4)]))),
    ("fobz", "foobar", false, None),
    ("fo", "barfoo", false, None),
    ("fo", "barfoo", true, Some((-10, &[(3, 5)]))),
    ("fo", "bar_foo", false, Some((-5, &[(4, 6)]))),
    ("gp", "Git: Pull", false, Some((-2, &[(0, 1), (5, 6)]))),
    (
        "is",
        "ImportStatement",
        false,
        Some((-3, &[(0, 1), (6, 7)])),
    ),
    ("is", "isValid", false, Some((10, &[(0, 2)]))),
    (
        "bkn",
        "the_black_knight",
        false,
        Some((-8, &[(4, 5), (10, 12)])),
    ),
    ("no", "match", false, None),
    ("TEdit", "TextEdit", false, Some((9, &[(0, 1), (4, 8)]))),
    (
        "LLL",
        "SVisualLoggerLogsList",
        false,
        Some((-8, &[(7, 8), (13, 14), (17, 18)])),
    ),
    (
        "sllll",
        "SVisualLoggerLogsList",
        false,
        Some((-8, &[(0, 1), (6, 8), (13, 14), (17, 18)])),
    ),
    ("lowrd", "lowWord", false, Some((14, &[(0, 3), (5, 7)]))),
    (
        "myvable",
        "myvariable",
        false,
        Some((23, &[(0, 4), (7, 10)])),
    ),
    ("foobar", "foobar", false, Some((44, &[(0, 6)]))),
    ("form", "editor.formatOnSave", false, Some((-4, &[(7, 11)]))),
    ("ccm", "cacmelCase", false, Some((-1, &[(0, 1), (2, 4)]))),
    ("Three", "HTMLHRElement", false, None),
    ("g p", "Git: Pull", false, Some((4, &[(0, 1), (4, 6)]))),
    ("rs", "main.rs", true, Some((-6, &[(5, 7)]))),
    ("ter", "after", true, Some((-7, &[(2, 5)]))),
    ("aaa", "aaaaaa", true, Some((18, &[(0, 3)]))),
    ("ab", "aXbXab", true, Some((-3, &[(0, 1), (2, 3)]))),
    ("Ö", "öl", true, Some((0, &[(0, 1)]))),
    ("ée", "Écrire", true, Some((-8, &[(0, 1), (5, 6)]))),
    ("e", "", true, None),
    ("", "x", true, None),
];

#[test]
fn fuzzy_score_agrees_with_vs_code() {
    for &(pattern, word, weak, expected) in CASES {
        let options = if weak {
            FuzzyScoreOptions::TREE
        } else {
            FuzzyScoreOptions::DEFAULT
        };
        let got = fuzzy_score(pattern, word, options).map(|s| {
            (
                s.score,
                s.matches.iter().map(|r| (r.start, r.end)).collect(),
            )
        });
        let expected = expected.map(|(score, m)| (score, m.to_vec()));
        assert_eq!(
            got, expected,
            "fuzzyScore({pattern:?}, {word:?}, weak: {weak})"
        );
    }
}

#[test]
fn long_and_odd_input_does_not_panic() {
    let long = "ab".repeat(200);
    assert!(fuzzy_score(&long, &long, FuzzyScoreOptions::TREE).is_some());
    for word in ["\u{1F600}a", "a\u{0130}b", "  ", "\t-_"] {
        let _ = fuzzy_score("a", word, FuzzyScoreOptions::TREE);
        let _ = fuzzy_score(word, word, FuzzyScoreOptions::TREE);
    }
}

#[test]
fn the_tree_helpers() {
    assert!(matches_prefix("MA", "main.rs"));
    assert!(!matches_prefix("mainx", "main"));
    assert!(matches_prefix("", "x"));
    assert_eq!(matches_fuzzy2("ter", "after"), Some(vec![2..5]));
    assert_eq!(contiguous_match("IN", "main"), Some(vec![2..4]));
    assert_eq!(contiguous_match("im", "main"), None);
}
