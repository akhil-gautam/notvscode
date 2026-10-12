use nv_lsp::folding::*;
use serde_json::json;

fn r(s: u32, e: u32) -> FoldRange {
    FoldRange {
        start_line: s,
        end_line: e,
        kind: None,
    }
}

#[test]
fn invalid_ranges_are_dropped() {
    let v = json!([
        {"startLine": 0, "endLine": 0},
        {"startLine": 3, "endLine": 2},
        {"startLine": 1, "endLine": 10},
        {"startLine": 1, "endLine": 9},
        {"startLine": "x", "endLine": 4},
        {"endLine": 4},
    ]);
    assert_eq!(ranges_from_response(&v, 10), vec![r(1, 9)]);
}

#[test]
fn sorted_by_start_and_the_first_of_a_start_wins() {
    let v = json!([
        {"startLine": 5, "endLine": 8},
        {"startLine": 1, "endLine": 3},
        {"startLine": 5, "endLine": 6},
    ]);
    assert_eq!(ranges_from_response(&v, 20), vec![r(1, 3), r(5, 8)]);
}

#[test]
fn nested_and_overlapping_ranges_are_left_for_the_editor_merge() {
    let v = json!([
        {"startLine": 1, "endLine": 9},
        {"startLine": 2, "endLine": 4},
        {"startLine": 3, "endLine": 12},
    ]);
    assert_eq!(ranges_from_response(&v, 20).len(), 3);
}

#[test]
fn kinds_map_and_unknown_kinds_are_none() {
    let v = json!([
        {"startLine": 1, "endLine": 2, "kind": "comment"},
        {"startLine": 3, "endLine": 4, "kind": "imports"},
        {"startLine": 5, "endLine": 6, "kind": "region"},
        {"startLine": 7, "endLine": 8, "kind": "other"},
    ]);
    let kinds: Vec<_> = ranges_from_response(&v, 20)
        .iter()
        .map(|r| r.kind)
        .collect();
    assert_eq!(
        kinds,
        vec![
            Some(Kind::Comment),
            Some(Kind::Imports),
            Some(Kind::Region),
            None
        ]
    );
}

#[test]
fn a_reply_is_capped() {
    let items: Vec<_> = (0..70_000u32)
        .map(|i| json!({"startLine": i, "endLine": i + 1}))
        .collect();
    let out = ranges_from_response(&json!(items), 80_000);
    assert_eq!(out.len(), HARD_LIMIT);
}

#[test]
fn any_json_gives_a_list_without_panicking() {
    for v in [
        json!(null),
        json!(3),
        json!("x"),
        json!({}),
        json!([null, 1, []]),
    ] {
        assert!(ranges_from_response(&v, 10).is_empty());
    }
}
