//! The port of VS Code's fuzzy scorer, checked against scores worked out from
//! `fuzzyScorer.ts` by hand.
#![allow(clippy::single_range_in_vec_init)] // expected highlight lists
use nv_workspace::fuzzy::{ScoredItem, prepare_query, score_fuzzy, score_item};

fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

#[test]
fn char_scores_follow_vs_code_bonuses() {
    let q = prepare_query("hw");
    // 'h' at 0: match 1 + start of word 8 (case differs: no same-case bonus) = 9;
    // 'W' at 5: match 1 + camel-case upper 2 = 3.
    assert_eq!(
        score_fuzzy(&chars("HelloWorld"), &q.piece, true),
        (12, vec![0, 5])
    );
    let q = prepare_query("lo");
    // 'l','o' consecutive after the first: 1 + 1 (same case) + 6 (sequence) = 8, the 'l'
    // before it 1 + 1 = 2 → the best is "lo" in "Hello" (2 + 8 = 10).
    assert_eq!(
        score_fuzzy(&chars("Hello"), &q.piece, true),
        (10, vec![3, 4])
    );
    let q = prepare_query("a/b");
    // Path separators match either slash; a match after a slash gets 5.
    assert!(score_fuzzy(&chars("a\\b"), &q.piece, true).0 > 0);
}

#[test]
fn contiguous_scoring_needs_the_query_to_start_a_substring() {
    let q = prepare_query("wor");
    assert!(score_fuzzy(&chars("HelloWorld"), &q.piece, false).0 > 0);
    let q = prepare_query("hwo");
    assert_eq!(score_fuzzy(&chars("HelloWorld"), &q.piece, false).0, 0);
    assert!(score_fuzzy(&chars("HelloWorld"), &q.piece, true).0 > 0);
}

#[test]
fn queries_are_normalized_like_prepare_query() {
    let q = prepare_query("src\\ma*in.rs#");
    assert_eq!(q.path_normalized, "src/ma*in.rs#");
    assert_eq!(q.piece.normalized.iter().collect::<String>(), "src/main.rs");
    assert!(q.contains_path_separator);
    let q = prepare_query("foo \"bar\"");
    assert_eq!(q.values.len(), 2);
    assert!(q.values[1].expect_contiguous_match);
    assert!(prepare_query("   ").is_empty());
}

#[test]
fn label_prefix_matches_get_the_prefix_threshold_and_a_length_boost() {
    let q = prepare_query("window");
    let short = score_item(
        ScoredItem {
            label: "window.ts",
            description: "src",
            path: "/w/src/window.ts",
        },
        &q,
        true,
    );
    let long = score_item(
        ScoredItem {
            label: "windowActions.ts",
            description: "src",
            path: "/w/src/windowActions.ts",
        },
        &q,
        true,
    );
    assert!(short.score > long.score);
    assert!(short.score >= 1 << 17);
    assert_eq!(short.label_match, [0..6]);
    let identity = score_item(
        ScoredItem {
            label: "a.rs",
            description: "src",
            path: "/w/src/a.rs",
        },
        &prepare_query("/w/src/a.rs"),
        true,
    );
    assert_eq!(identity.score, 1 << 18);
}

#[test]
fn score_label_matches_symbol_names() {
    use nv_workspace::fuzzy::{prepare_query, score_label};
    let q = prepare_query("rdcf");
    let (score, ranges) = score_label("read_config_file", &q.piece).unwrap();
    assert!(score > 0);
    assert_eq!(ranges.first(), Some(&(0..1)));
    assert!(score_label("write", &q.piece).is_none());
    assert_eq!(
        score_label("x", &prepare_query("").piece),
        Some((0, vec![]))
    );
}

/// `compare_items` must be a total order: Rust's sort panics on comparators that are not
/// (VS Code's JS sort tolerates them). Labels that differ only in case, or descriptions
/// that tie, must still fall through to the paths.
#[test]
fn compare_items_is_a_total_order_over_case_variants() {
    use nv_workspace::fuzzy::compare_items;
    use std::cmp::Ordering;
    let names = [
        "README.md",
        "readme.md",
        "ReadMe.md",
        "index.ts",
        "Index.ts",
        "é.md",
        "ab.md",
    ];
    let dirs = ["x", "y", "z", "X", "Z"];
    let owned: Vec<(String, String, String)> = names
        .iter()
        .flat_map(|n| {
            dirs.iter()
                .map(move |d| (n.to_string(), d.to_string(), format!("/w/{d}/{n}")))
        })
        .collect();
    let items: Vec<ScoredItem> = owned
        .iter()
        .map(|(l, d, p)| ScoredItem {
            label: l,
            description: d,
            path: p,
        })
        .collect();
    for query in ["md", "e", "a"] {
        let q = prepare_query(query);
        let scores: Vec<_> = items.iter().map(|i| score_item(*i, &q, true)).collect();
        let cmp =
            |a: usize, b: usize| compare_items(items[a], &scores[a], items[b], &scores[b], &q);
        let n = items.len();
        for a in 0..n {
            for b in 0..n {
                let ab = cmp(a, b);
                assert_eq!(ab, cmp(b, a).reverse(), "antisymmetry {a} {b}");
                assert_eq!(
                    ab == Ordering::Equal,
                    a == b,
                    "{:?} vs {:?}",
                    items[a],
                    items[b]
                );
                for c in 0..n {
                    if ab == Ordering::Less && cmp(b, c) == Ordering::Less {
                        assert_eq!(cmp(a, c), Ordering::Less, "transitivity {a} {b} {c}");
                    }
                }
            }
        }
    }
}
