//! `fuzzyScore` against VS Code 1.139.1's own results for the same calls (scores and
//! highlight ranges taken from its `filters.ts` in the shipped bundle).
// Highlights are a `Vec` of ranges, often one.
#![allow(clippy::single_range_in_vec_init)]
use nv_lsp::fuzzy::{FuzzyOptions, any_score, fuzzy_score, fuzzy_score_graceful};

type Case = (
    &'static str,
    &'static str,
    Option<(i32, &'static [(usize, usize)])>,
);

fn check(cases: &[Case], weak: bool) {
    let options = FuzzyOptions {
        first_match_can_be_weak: weak,
        ..FuzzyOptions::default()
    };
    for (pattern, word, want) in cases {
        let got = fuzzy_score(pattern, 0, word, 0, options).map(|s| {
            let m: Vec<(usize, usize)> = s.matches().iter().map(|r| (r.start, r.end)).collect();
            (s.score, m)
        });
        let want = want.map(|(s, m)| (s, m.to_vec()));
        assert_eq!(got, want, "{pattern:?} in {word:?}");
    }
}

#[test]
fn scores_and_highlights_match_vs_code() {
    check(
        &[
            ("foo", "foo", Some((20, &[(0, 3)]))),
            ("Foo", "foo", Some((18, &[(0, 3)]))),
            ("fo", "foo", Some((10, &[(0, 2)]))),
            ("cons", "console", Some((26, &[(0, 4)]))),
            ("cons", "Console", Some((24, &[(0, 4)]))),
            ("cons", "ArrayBufferConstructor", Some((-8, &[(11, 15)]))),
            ("CC", "camelCase", Some((0, &[(0, 1), (5, 6)]))),
            ("CC", "CamelCase", Some((2, &[(0, 1), (5, 6)]))),
            ("cC", "camelCase", Some((2, &[(0, 1), (5, 6)]))),
            ("title", "window.title", Some((-2, &[(7, 12)]))),
            (
                "title",
                "files.trimTrailingWhitespace",
                Some((-31, &[(6, 7), (8, 9), (10, 11), (14, 15), (22, 23)])),
            ),
            ("is", "isValidViewletId", Some((10, &[(0, 2)]))),
            ("is", "import statement", Some((-2, &[(0, 1), (7, 8)]))),
            ("fba", "foo_bar", Some((3, &[(0, 1), (4, 6)]))),
            ("fb", "FooBar", Some((0, &[(0, 1), (3, 4)]))),
            ("const", "constructor", Some((34, &[(0, 5)]))),
            ("const", "const", Some((36, &[(0, 5)]))),
            ("xyz", "foo", None),
            ("foolong", "foo", None),
        ],
        false,
    );
}

#[test]
fn a_weak_first_match_needs_the_option() {
    check(&[("foo", "xfoo", None)], false);
    check(&[("foo", "xfoo", Some((-6, &[(1, 4)])))], true);
}

#[test]
fn a_pattern_start_skips_leading_chars_and_graceful_forgives_a_swap() {
    let o = FuzzyOptions::default();
    let s = fuzzy_score("  fo", 2, "foo", 0, o).unwrap();
    assert_eq!((s.score, s.matches()), (12, vec![0..2]));
    assert_eq!(fuzzy_score("cnos", 0, "console", 0, o), None);
    let s = fuzzy_score_graceful("cnos", 0, "console", 0, o).unwrap();
    assert_eq!((s.score, s.matches()), (23, vec![0..4]));
    assert_eq!(
        fuzzy_score_graceful("tset", 0, "testing", 0, o).map(|s| s.score),
        Some(23)
    );
    // `anyScore` finds the label's highlights however weak, or none.
    assert_eq!(any_score("foo", 0, "xfoo", 0).matches(), vec![1..4]);
    assert_eq!(any_score("q", 0, "xfoo", 0).score, 0);
}

#[test]
fn any_text_scores_without_panicking() {
    let pieces = ["a", "A", "_", ".", " ", "é", "😀", "b", "\t", "-"];
    let mut seed = 5u64;
    let mut next = |n: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    for _ in 0..3000 {
        let word: String = (0..next(200)).map(|_| pieces[next(pieces.len())]).collect();
        let pattern: String = (0..next(8) + 1)
            .map(|_| pieces[next(pieces.len())])
            .collect();
        let start = next(3);
        for weak in [false, true] {
            let o = FuzzyOptions {
                first_match_can_be_weak: weak,
                boost_full_match: true,
            };
            let _ = fuzzy_score_graceful(&pattern, start, &word, 0, o);
        }
        let _ = any_score(&pattern, start, &word, 0);
    }
}
