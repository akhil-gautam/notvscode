//! The sticky scroll model: candidates, the stuck lines and the push-up offset.
#![allow(clippy::single_range_in_vec_init)]
use nv_display::{WordBreak, WrapIndent, WrapSpec};
use nv_editor::folding::FoldRange;
use nv_editor::sticky::{
    StickyNode, StickyState, candidates, max_sticky_lines, nodes_from_ranges, nodes_from_symbols,
    stuck,
};
use nv_editor::testing::editor_with;
use nv_editor::{Editor, EditorOptions};
use nv_settings::StickyModel;
use nv_syntax::{Symbol, SymbolKind};
use nv_text::Rope;
use proptest::prelude::*;

const STICKY: &str = "|fn main() {\n    let a = 1;\n    if a > 0 {\n        b();\n        c();\n    }\n    d();\n}\n\nfn other() {\n    e();\n    f();\n}";

fn ed() -> Editor {
    let mut ed = editor_with(STICKY, None, EditorOptions::default());
    ed.set_viewport_rows(40);
    ed
}

fn at(ed: &mut Editor, scroll: f32) -> StickyState {
    ed.set_scroll_row(scroll);
    ed.sticky_state(StickyModel::Indentation, 5)
}

fn range(start: u32, end: u32) -> FoldRange {
    FoldRange {
        start,
        end,
        kind: None,
    }
}

fn node(start: u32, last: u32, children: Vec<StickyNode>) -> StickyNode {
    StickyNode {
        start,
        last,
        children,
    }
}

#[test]
fn scroll_3_sticks_both_scopes() {
    let mut ed = ed();
    let s = at(&mut ed, 3.0);
    assert_eq!(s.start_rows, [0, 2]);
    assert_eq!(s.end_rows, [7, 5]);
    assert_eq!(s.last_line_relative_position, 0.0);
}

#[test]
fn a_nested_scope_pushes_the_one_below_it_up_as_it_leaves() {
    let mut ed = ed();
    let s = at(&mut ed, 3.5);
    assert_eq!(s.start_rows, [0, 2]);
    assert_eq!(s.last_line_relative_position, -0.5);
    let s = at(&mut ed, 4.0);
    assert_eq!(s.start_rows, [0, 2]);
    assert_eq!(s.last_line_relative_position, -1.0);
    let s = at(&mut ed, 4.01);
    assert_eq!(s.start_rows, [0]);
    assert_eq!(s.last_line_relative_position, 0.0);
}

#[test]
fn the_outer_scope_is_pushed_up_by_the_next_one() {
    let mut ed = ed();
    let s = at(&mut ed, 6.5);
    assert_eq!(s.start_rows, [0]);
    assert_eq!(s.last_line_relative_position, -0.5);
    assert!(at(&mut ed, 8.0).start_rows.is_empty());
    assert_eq!(at(&mut ed, 9.5).start_rows, [9]);
}

#[test]
fn nothing_sticks_at_the_top() {
    let mut ed = ed();
    assert_eq!(at(&mut ed, 0.0), StickyState::default());
}

#[test]
fn the_limit_is_a_quarter_of_the_viewport_rounded_and_at_most_the_setting() {
    assert_eq!(max_sticky_lines(8.0, 5), 2);
    assert_eq!(max_sticky_lines(40.0, 5), 5);
    assert_eq!(max_sticky_lines(22.0, 5), 5);
    assert_eq!(max_sticky_lines(18.0, 5), 5);
    assert_eq!(max_sticky_lines(10.0, 5), 3);
    assert_eq!(max_sticky_lines(40.0, 1), 1);
    let mut ed = ed();
    ed.set_viewport_rows(8);
    assert_eq!(at(&mut ed, 3.0).start_rows.len(), 2);
}

#[test]
fn the_limit_stops_the_scan() {
    let mut ed = ed();
    ed.set_scroll_row(3.0);
    let s = ed.sticky_state(StickyModel::Indentation, 1);
    assert_eq!(s.start_rows, [0]);
}

fn symbol(rope: &Rope, start: u32, end: u32, selection: u32, children: Vec<Symbol>) -> Symbol {
    let row = |r: u32| rope.line_to_byte(r as usize);
    let end_at = rope.line_range(end as usize).end;
    Symbol {
        name: format!("s{start}"),
        detail: None,
        kind: SymbolKind::Function,
        range: row(start)..end_at,
        selection_range: row(selection)..row(selection) + 1,
        deprecated: false,
        children,
    }
}

fn lines(n: usize) -> Rope {
    Rope::from_str(&"x\n".repeat(n))
}

#[test]
fn a_scope_of_two_rows_is_not_a_candidate_for_the_outline_but_is_for_ranges() {
    let nodes = nodes_from_ranges(&[range(0, 1)]);
    assert_eq!(nodes, [node(0, 1, vec![])]);
    let c = candidates(&nodes, 0..10, 10, &[]);
    assert_eq!(c.len(), 1);
    let rope = lines(5);
    // Rows 0..=2: the node's last row is 1, a candidate.
    let nodes = nodes_from_symbols(&rope, &[symbol(&rope, 0, 2, 0, vec![])]);
    assert_eq!(nodes, [node(0, 1, vec![])]);
    assert_eq!(candidates(&nodes, 0..10, 10, &[]).len(), 1);
    // Rows 0..=1: last 0 is not past the start, so it is never a candidate.
    let nodes = nodes_from_symbols(&rope, &[symbol(&rope, 0, 1, 0, vec![])]);
    assert_eq!(nodes, [node(0, 0, vec![])]);
    assert!(candidates(&nodes, 0..10, 10, &[]).is_empty());
}

#[test]
fn candidates_outside_the_visible_rows_are_not_listed() {
    let ranges = nodes_from_ranges(&[range(0, 6), range(2, 4), range(9, 11)]);
    let starts = |v| {
        candidates(&ranges, v, 13, &[])
            .iter()
            .map(|c| c.start)
            .collect::<Vec<_>>()
    };
    assert_eq!(starts(3..8), [0, 2]);
    assert_eq!(starts(10..13), [9]);
}

#[test]
fn candidates_have_the_heights_of_their_candidate_ancestors_as_top() {
    let ranges = nodes_from_ranges(&[range(0, 6), range(2, 4), range(9, 11)]);
    let c = candidates(&ranges, 0..13, 13, &[]);
    let tops: Vec<(u32, u32, f32)> = c.iter().map(|c| (c.start, c.last, c.top)).collect();
    assert_eq!(tops, [(0, 6, 0.0), (2, 4, 1.0), (9, 11, 0.0)]);
    assert!(c.iter().all(|c| c.height == 1.0));
}

#[test]
fn candidates_inside_a_folded_region_are_dropped() {
    let ranges = nodes_from_ranges(&[range(0, 6), range(2, 4), range(9, 11)]);
    let c = candidates(&ranges, 0..13, 13, &[1..7]);
    let starts: Vec<u32> = c.iter().map(|c| c.start).collect();
    assert_eq!(starts, [0, 9]);
}

#[test]
fn a_child_that_starts_on_its_parents_line_is_not_a_candidate_twice() {
    let ranges = nodes_from_ranges(&[range(0, 5), range(0, 3)]);
    let c = candidates(&ranges, 0..10, 10, &[]);
    assert_eq!(c.iter().map(|c| c.start).collect::<Vec<_>>(), [0]);
}

#[test]
fn symbols_become_nodes_by_the_vs_code_rules() {
    let rope = lines(12);
    // A class on rows 0..=9 with a method (2..=5), a one-row field (row 1) and a method on
    // the class's own line (row 0, rows 0..=4) holding a nested function (rows 1..=3).
    let nested = symbol(&rope, 1, 3, 1, vec![]);
    let same_line = symbol(&rope, 0, 4, 0, vec![nested]);
    let method = symbol(&rope, 2, 5, 2, vec![]);
    let field = symbol(&rope, 1, 1, 1, vec![]);
    let class = symbol(&rope, 0, 9, 0, vec![field, method, same_line]);
    let nodes = nodes_from_symbols(&rope, &[class]);
    assert_eq!(
        nodes,
        [node(0, 8, vec![node(1, 2, vec![]), node(2, 4, vec![])])]
    );
}

#[test]
fn siblings_with_the_same_start_sort_by_last_descending() {
    let rope = lines(12);
    let short = symbol(&rope, 2, 4, 2, vec![]);
    let long = symbol(&rope, 2, 8, 2, vec![]);
    let class = symbol(&rope, 0, 10, 0, vec![short, long]);
    let nodes = nodes_from_symbols(&rope, &[class]);
    let kids: Vec<(u32, u32)> = nodes[0]
        .children
        .iter()
        .map(|n| (n.start, n.last))
        .collect();
    assert_eq!(kids, [(2, 7), (2, 3)]);
}

#[test]
fn the_outline_wins_over_the_folding_provider_over_indentation() {
    let text = "|fn a() {\n    let x = 1;\n    g();\n}\n";
    let mut ed = editor_with(text, Some("rust"), EditorOptions::default());
    ed.set_viewport_rows(40);
    let outline = ed.sticky_model(StickyModel::Outline);
    assert_eq!(
        outline.iter().map(|n| n.start).collect::<Vec<_>>(),
        [0],
        "{outline:?}"
    );
    ed.set_scroll_row(1.0);
    assert_eq!(ed.sticky_state(StickyModel::Outline, 5).start_rows, [0]);
    // Plain text has no outline: `Outline` falls through to indentation.
    let mut plain = editor_with(STICKY, None, EditorOptions::default());
    let a = plain.sticky_model(StickyModel::Outline);
    let b = plain.sticky_model(StickyModel::Indentation);
    assert_eq!(*a, *b);
    // With provider ranges for this text they come before indentation.
    let version = plain.version();
    plain.set_provider_fold_ranges(version, vec![range(0, 7)]);
    let c = plain.sticky_model(StickyModel::FoldingProvider);
    assert_eq!(*c, [node(0, 7, vec![])]);
    let d = plain.sticky_model(StickyModel::Outline);
    assert_eq!(*d, [node(0, 7, vec![])]);
    let e = plain.sticky_model(StickyModel::Indentation);
    assert_eq!(e.len(), 2, "indentation ignores the provider");
}

#[test]
fn the_model_is_built_once_per_buffer_version() {
    let mut ed = ed();
    for s in [1.0, 3.0, 5.0] {
        let _ = at(&mut ed, s);
    }
    assert_eq!(ed.sticky_model_builds(), 1);
    ed.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(0)));
    nv_editor::testing::type_into(&mut ed, "x");
    let _ = at(&mut ed, 3.0);
    assert_eq!(ed.sticky_model_builds(), 2);
    let _ = ed.sticky_state(StickyModel::FoldingProvider, 5);
    assert_eq!(ed.sticky_model_builds(), 3, "a kind builds its own");
}

#[test]
fn a_selection_inside_a_folded_scope_still_uses_the_hidden_filter() {
    let mut ed = ed();
    ed.refresh_folding();
    let main = ed
        .folding()
        .regions()
        .iter()
        .position(|r| (r.start, r.end) == (0, 6))
        .unwrap();
    ed.fold_set_collapsed(&[main], true);
    // `main`'s body is hidden: scrolling to its header row sticks nothing for the hidden `if`.
    let s = at(&mut ed, 0.0);
    assert!(s.start_rows.is_empty(), "{s:?}");
    let s = at(&mut ed, 1.0);
    assert!(!s.start_rows.contains(&2), "{s:?}");
}

#[test]
fn wrapped_rows_move_the_top_and_bottom_of_a_line() {
    let mut ed = editor_with(
        "|aaaa bbbb cccc dddd eeee\nx\ny\n",
        None,
        EditorOptions::default(),
    );
    let spec = WrapSpec {
        column: 10,
        indent: WrapIndent::None,
        word_break: WordBreak::Normal,
        tab_size: 4,
    };
    ed.set_wrap(Some(spec));
    let rows = ed.display_map().row_span_of(&ed.rope(), 0);
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert_eq!((ed.line_top(0), ed.line_bottom(0)), (0.0, 3.0));
    assert_eq!(ed.line_top(1), 3.0);
}

#[test]
fn folded_rows_have_no_height() {
    let mut ed = ed();
    ed.refresh_folding();
    let main = ed
        .folding()
        .regions()
        .iter()
        .position(|r| (r.start, r.end) == (0, 6))
        .unwrap();
    ed.fold_set_collapsed(&[main], true);
    assert_eq!(ed.line_bottom(0), 1.0);
    assert_eq!(ed.line_top(1), ed.line_bottom(1));
}

proptest! {
    #[test]
    fn random_range_trees_never_panic_and_stuck_lines_nest(
        raw in proptest::collection::vec((0u32..60, 1u32..20), 0..30),
        scroll in 0.0f32..80.0,
        limit in 1usize..8,
        rows in 4.0f32..60.0,
    ) {
        let ranges: Vec<FoldRange> = raw.iter().map(|&(s, len)| range(s, s + len)).collect();
        let roots = nodes_from_ranges(&ranges);
        let first = scroll.floor() as u32;
        let visible = first..first + rows.ceil() as u32 + 1;
        let c = candidates(&roots, visible, 100, &[]);
        let top = |r: u32| r as f32;
        let bottom = |r: u32| r as f32 + 1.0;
        let s = stuck(&c, limit, scroll, &top, &bottom);
        prop_assert!(s.start_rows.len() <= limit);
        prop_assert!(s.start_rows.windows(2).all(|w| w[0] < w[1]));
        for (a, b) in s.start_rows.iter().zip(&s.end_rows) {
            prop_assert!(b > a);
        }
        prop_assert!(s.last_line_relative_position <= 0.0);
        prop_assert!(s.last_line_relative_position > -1.0);
    }
}

#[test]
fn each_view_of_a_document_has_its_own_stuck_lines_and_follows_edits() {
    let mut left = ed();
    let mut right = left.sibling();
    right.set_viewport_rows(40);
    left.set_scroll_row(3.0);
    right.set_scroll_row(0.0);
    assert_eq!(
        left.sticky_state(StickyModel::Indentation, 5).start_rows,
        [0, 2]
    );
    assert!(
        right
            .sticky_state(StickyModel::Indentation, 5)
            .start_rows
            .is_empty()
    );
    // An edit in the left view reaches the right one: its next model is for the new text.
    nv_editor::testing::type_into(&mut left, "\n");
    right.catch_up();
    right.set_scroll_row(4.0);
    assert_eq!(
        right.sticky_state(StickyModel::Indentation, 5).start_rows,
        [1, 3]
    );
    assert_eq!(right.sticky_model_builds(), 2);
}
