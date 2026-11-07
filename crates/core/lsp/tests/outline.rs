#![allow(clippy::single_range_in_vec_init)] // expected highlight lists
use nv_lsp::Severity;
use nv_lsp::outline::{
    FilterMode, KIND_SETTINGS, KindFilter, OutlineState, Problems, SortBy, problem_badge,
    problems_by_path, reveal_path, rows, rows_with, sort_children,
};
use nv_syntax::{Symbol, SymbolKind};
use std::collections::HashSet;

fn sym(
    name: &str,
    kind: SymbolKind,
    range: std::ops::Range<usize>,
    children: Vec<Symbol>,
) -> Symbol {
    Symbol {
        name: name.into(),
        detail: None,
        kind,
        selection_range: range.start..range.start,
        range,
        children,
        deprecated: false,
    }
}

fn names(rows: &[nv_lsp::outline::Row]) -> Vec<String> {
    rows.iter()
        .map(|r| format!("{}{}", "  ".repeat(r.depth), r.symbol.name))
        .collect()
}

fn none(_: &[usize]) -> Option<Problems> {
    None
}

fn all(symbols: &[Symbol], sort: SortBy) -> Vec<String> {
    names(&rows(
        symbols,
        sort,
        "",
        &HashSet::new(),
        &KindFilter::default(),
        &none,
    ))
}

#[test]
fn position_name_and_kind_sorts_follow_the_bundle_comparator() {
    let tree = vec![
        sym("a10", SymbolKind::Function, 30..40, vec![]),
        sym("b", SymbolKind::Class, 20..30, vec![]),
        sym("a2", SymbolKind::Function, 10..20, vec![]),
        sym("A2", SymbolKind::Function, 10..15, vec![]),
    ];
    // Position: start, then end; names break a tie of whole ranges.
    assert_eq!(all(&tree, SortBy::Position), ["A2", "a2", "b", "a10"]);
    // Name: numeric collation puts a2 before a10; a lowercase name before its capital.
    assert_eq!(all(&tree, SortBy::Name), ["a2", "A2", "a10", "b"]);
    // Kind: the kind's number, then the name.
    assert_eq!(all(&tree, SortBy::Kind), ["b", "a2", "A2", "a10"]);
}

#[test]
fn children_sort_inside_their_parent() {
    let tree = vec![sym(
        "P",
        SymbolKind::Class,
        0..100,
        vec![
            sym("z", SymbolKind::Method, 50..60, vec![]),
            sym("y", SymbolKind::Method, 10..20, vec![]),
        ],
    )];
    assert_eq!(all(&tree, SortBy::Position), ["P", "  y", "  z"]);
    assert_eq!(all(&tree, SortBy::Name), ["P", "  y", "  z"]);
    let mut kids: Vec<&Symbol> = tree[0].children.iter().collect();
    sort_children(&mut kids, SortBy::Position);
    assert_eq!(kids[0].name, "y");
}

fn tree() -> Vec<Symbol> {
    vec![
        sym(
            "Widget",
            SymbolKind::Class,
            0..100,
            vec![
                sym("draw", SymbolKind::Method, 10..30, vec![]),
                sym("size", SymbolKind::Property, 40..50, vec![]),
            ],
        ),
        sym("main", SymbolKind::Function, 110..150, vec![]),
    ]
}

#[test]
fn filter_keeps_parents_of_matches_and_returns_match_ranges() {
    let t = tree();
    let out = rows(
        &t,
        SortBy::Position,
        "dr",
        &HashSet::new(),
        &KindFilter::default(),
        &none,
    );
    assert_eq!(names(&out), ["Widget", "  draw"]);
    assert_eq!(out[0].name_matches, Vec::<std::ops::Range<usize>>::new());
    assert_eq!(out[1].name_matches, [0..2]);
    assert_eq!(out[1].path, [0, 0]);
    // Highlight mode keeps everything and marks the matches.
    let out = rows_with(
        &t,
        SortBy::Position,
        "ma",
        FilterMode::Highlight,
        &HashSet::new(),
        &KindFilter::default(),
        &none,
    );
    assert_eq!(out.len(), 4);
    assert_eq!(out[3].name_matches, [0..2]);
}

#[test]
fn a_filter_opens_collapsed_parents() {
    let t = tree();
    let collapsed: HashSet<Vec<usize>> = [vec![0]].into();
    let out = rows(
        &t,
        SortBy::Position,
        "size",
        &collapsed,
        &KindFilter::default(),
        &none,
    );
    assert_eq!(names(&out), ["Widget", "  size"]);
}

#[test]
fn kind_filter_hides_disabled_kinds_with_their_children() {
    // The tree filter returns Hidden for the class, which takes its subtree with it
    // (the plan expected the children promoted; the bundle's IndexTreeModel does not).
    let t = tree();
    let mut kinds = KindFilter::default();
    kinds.0[SymbolKind::Class as usize] = false;
    let out = rows(&t, SortBy::Position, "", &HashSet::new(), &kinds, &none);
    assert_eq!(names(&out), ["main"]);
    // A hidden leaf kind only hides itself.
    let mut kinds = KindFilter::default();
    kinds.0[SymbolKind::Property as usize] = false;
    let out = rows(&t, SortBy::Position, "", &HashSet::new(), &kinds, &none);
    assert_eq!(names(&out), ["Widget", "  draw", "main"]);
}

#[test]
fn kind_settings_read_the_bundles_keys() {
    assert_eq!(KIND_SETTINGS.len(), 26);
    assert_eq!(KIND_SETTINGS[SymbolKind::Null as usize], "outline.showNull");
    let f = KindFilter::from_settings(&|k| (k == "outline.showMethods").then_some(false));
    assert!(!f.allows(SymbolKind::Method));
    assert!(f.allows(SymbolKind::Class));
}

#[test]
fn collapsed_paths_hide_descendants() {
    let t = tree();
    let collapsed: HashSet<Vec<usize>> = [vec![0]].into();
    let out = rows(
        &t,
        SortBy::Position,
        "",
        &collapsed,
        &KindFilter::default(),
        &none,
    );
    assert_eq!(names(&out), ["Widget", "main"]);
}

#[test]
fn problem_badge_is_the_number_under_ten_else_plus_9() {
    assert_eq!(problem_badge(1), "1");
    assert_eq!(problem_badge(9), "9");
    assert_eq!(problem_badge(10), "+9");
    assert_eq!(problem_badge(250), "+9");
}

fn count_and_top(
    map: &std::collections::HashMap<Vec<usize>, Problems>,
    path: &[usize],
) -> Option<(u32, Severity)> {
    map.get(path).map(|p| (p.count, p.top))
}

#[test]
fn a_symbols_problems_are_the_ones_its_children_did_not_claim() {
    // class 0..100 { method 10..30, method 40..60 }, then a free function.
    let class = sym(
        "C",
        SymbolKind::Class,
        0..100,
        vec![
            sym("m1", SymbolKind::Method, 10..30, vec![]),
            sym("m2", SymbolKind::Method, 40..60, vec![]),
        ],
    );
    let tree = vec![class, sym("f", SymbolKind::Function, 100..120, vec![])];
    // The parent's own error only.
    let map = problems_by_path(&tree, &[(5..6, Severity::Error)]);
    assert_eq!(count_and_top(&map, &[0]), Some((1, Severity::Error)));
    assert_eq!(count_and_top(&map, &[0, 0]), None);
    // A child's only: it counts, the parent claims none of its own and shows the bubble (0).
    let map = problems_by_path(
        &tree,
        &[(12..14, Severity::Warning), (45..46, Severity::Error)],
    );
    assert_eq!(count_and_top(&map, &[0, 0]), Some((1, Severity::Warning)));
    assert_eq!(count_and_top(&map, &[0, 1]), Some((1, Severity::Error)));
    assert_eq!(count_and_top(&map, &[0]), Some((0, Severity::Error)));
    // Both: the parent counts only what falls outside its children.
    let map = problems_by_path(
        &tree,
        &[
            (5..6, Severity::Warning),
            (12..14, Severity::Warning),
            (45..46, Severity::Error),
        ],
    );
    assert_eq!(count_and_top(&map, &[0]), Some((1, Severity::Error)));
    assert_eq!(count_and_top(&map, &[0, 0]), Some((1, Severity::Warning)));
    // Hints and infos never count; a marker no symbol reaches is nobody's.
    let map = problems_by_path(
        &tree,
        &[(12..14, Severity::Hint), (130..131, Severity::Error)],
    );
    assert!(map.is_empty());
    // Problems travel on the rows.
    let markers = [(12..14, Severity::Warning)];
    let map = problems_by_path(&tree, &markers);
    let out = rows(
        &tree,
        SortBy::Position,
        "",
        &HashSet::new(),
        &KindFilter::default(),
        &|p| map.get(p).copied(),
    );
    assert_eq!(out[0].problems.map(|p| p.count), Some(0));
    assert_eq!(out[1].problems.map(|p| p.count), Some(1));
    assert_eq!(out[2].problems, None);
}

#[test]
fn a_marker_goes_to_the_first_sibling_it_intersects() {
    let tree = vec![
        sym("a", SymbolKind::Function, 0..20, vec![]),
        sym("b", SymbolKind::Function, 10..30, vec![]),
    ];
    let map = problems_by_path(&tree, &[(12..14, Severity::Error)]);
    assert_eq!(count_and_top(&map, &[0]), Some((1, Severity::Error)));
    assert_eq!(count_and_top(&map, &[1]), None);
}

#[test]
fn deprecated_symbols_show_no_highlight() {
    let mut t = tree();
    t[1].deprecated = true;
    let out = rows(
        &t,
        SortBy::Position,
        "main",
        &HashSet::new(),
        &KindFilter::default(),
        &none,
    );
    assert_eq!(names(&out), ["main"]);
    assert!(out[0].name_matches.is_empty());
}

#[test]
fn reveal_path_follows_the_cursor_into_nested_symbols() {
    let t = tree();
    assert_eq!(reveal_path(&t, 15), [0, 0]);
    assert_eq!(reveal_path(&t, 35), [0]);
    assert_eq!(reveal_path(&t, 120), [1]);
    assert_eq!(reveal_path(&t, 105), Vec::<usize>::new());
}

#[test]
fn state_round_trips_through_json_with_the_wb_defaults() {
    let d = OutlineState::default();
    assert!(!d.follow_cursor && d.filter_on_type && d.sort_by == SortBy::Position);
    assert_eq!(OutlineState::from_json(&d.to_json()), d);
    let s = OutlineState {
        follow_cursor: true,
        filter_on_type: false,
        sort_by: SortBy::Kind,
    };
    assert_eq!(OutlineState::from_json(&s.to_json()), s);
    // Garbage and missing fields fall back to the defaults.
    assert_eq!(OutlineState::from_json("not json"), d);
    assert_eq!(
        OutlineState::from_json(r#"{"sortBy": 1}"#).sort_by,
        SortBy::Name
    );
    assert!(OutlineState::from_json(r#"{"sortBy": 1}"#).filter_on_type);
}

#[test]
fn an_exact_marker_hit_takes_no_step_back() {
    // WB 3050506 `_updateMarker`: the binary search's exact hit starts the claim there; only a
    // miss steps back to an earlier marker that reaches in. Marker A starts before the symbol
    // and reaches into it, marker B's range is the symbol's own.
    let tree = vec![sym("f", SymbolKind::Function, 10..20, vec![])];
    let map = problems_by_path(
        &tree,
        &[(5..15, Severity::Warning), (10..20, Severity::Error)],
    );
    assert_eq!(count_and_top(&map, &[0]), Some((1, Severity::Error)));
    // A miss still steps back: without B, A is claimed.
    let map = problems_by_path(&tree, &[(5..15, Severity::Warning)]);
    assert_eq!(count_and_top(&map, &[0]), Some((1, Severity::Warning)));
}
