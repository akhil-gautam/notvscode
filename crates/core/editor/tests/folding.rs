//! The folding model: merging, queries, hidden ranges and edits.
#![allow(clippy::single_range_in_vec_init)]
use nv_editor::folding::{
    FoldKind, FoldRange, FoldRegion, FoldSource, FoldingModel, MAX_FOLD_LINE, MAX_FOLD_REGIONS,
};
use nv_text::{ChangeSet, Rope};
use proptest::prelude::*;

fn text(rows: usize) -> Rope {
    Rope::from_str(
        &(0..rows)
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

fn ranges(r: &[(u32, u32)]) -> Vec<FoldRange> {
    r.iter()
        .map(|&(start, end)| FoldRange {
            start,
            end,
            kind: None,
        })
        .collect()
}

const TREE: &[(u32, u32)] = &[(0, 9), (1, 4), (2, 3), (5, 8)];

fn model(rope: &Rope, r: &[(u32, u32)]) -> FoldingModel {
    let mut m = FoldingModel::default();
    m.update(rope, &ranges(r), &[]);
    m
}

fn spans(m: &FoldingModel) -> Vec<(u32, u32)> {
    m.regions().iter().map(|r| (r.start, r.end)).collect()
}

fn index_of(m: &FoldingModel, start: u32, end: u32) -> usize {
    m.regions()
        .iter()
        .position(|r| r.start == start && r.end == end)
        .unwrap()
}

fn collapse(m: &mut FoldingModel, start: u32, end: u32) {
    let i = index_of(m, start, end);
    m.toggle(&[i]);
}

fn edit(rope: &mut Rope, edits: &[(std::ops::Range<usize>, &str)]) -> ChangeSet {
    let cs = ChangeSet::from_edits(rope.len_bytes(), edits);
    cs.apply(rope).unwrap();
    cs
}

#[test]
fn regions_nest_by_start_and_get_parents() {
    let m = model(&text(10), TREE);
    assert_eq!(spans(&m), TREE);
    let parents: Vec<_> = m.regions().iter().map(|r| r.parent).collect();
    assert_eq!(parents, [None, Some(0), Some(1), Some(0)]);
}

#[test]
fn sanitize_drops_invalid_and_badly_nested_ranges() {
    let m = model(&text(10), &[(1, 5), (1, 6), (2, 8), (3, 3), (4, 2)]);
    assert_eq!(spans(&m), [(1, 5)]);
}

#[test]
fn ranges_past_the_end_of_the_text_are_dropped() {
    assert!(spans(&model(&text(10), &[(8, 12)])).is_empty());
    assert_eq!(spans(&model(&text(10), &[(7, 9)])), [(7, 9)]);
}

#[test]
fn ranges_beyond_the_line_cap_are_dropped() {
    let rope = text(10);
    let mut m = FoldingModel::default();
    let far = FoldRange {
        start: 0,
        end: MAX_FOLD_LINE,
        kind: None,
    };
    m.update(&rope, &[far], &[]);
    assert!(m.regions().is_empty());
}

#[test]
fn the_region_count_is_capped() {
    let rows = 2 * MAX_FOLD_REGIONS + 10;
    let rope = Rope::from_str(&"x\n".repeat(rows));
    let many: Vec<_> = (0..MAX_FOLD_REGIONS as u32 + 100)
        .map(|i| (2 * i, 2 * i + 1))
        .collect();
    let m = model(&rope, &many);
    assert_eq!(m.regions().len(), MAX_FOLD_REGIONS);
}

#[test]
fn a_collapsed_region_stays_collapsed_when_the_provider_moves_its_end() {
    let rope = text(10);
    let mut m = model(&rope, &[(1, 5)]);
    collapse(&mut m, 1, 5);
    m.update(&rope, &ranges(&[(1, 6)]), &[]);
    assert_eq!(spans(&m), [(1, 6)]);
    assert!(m.regions()[0].collapsed);
}

#[test]
fn a_selection_inside_a_region_whose_end_moved_opens_it() {
    let rope = text(10);
    let mut m = model(&rope, &[(1, 5)]);
    collapse(&mut m, 1, 5);
    m.update(&rope, &ranges(&[(1, 6)]), &[3]);
    assert_eq!(spans(&m), [(1, 6)]);
    assert!(!m.regions()[0].collapsed);
}

#[test]
fn a_collapsed_region_the_provider_dropped_is_kept_as_recovered() {
    let rope = text(10);
    let mut m = model(&rope, &[(1, 5)]);
    collapse(&mut m, 1, 5);
    m.update(&rope, &[], &[]);
    assert_eq!(m.regions().len(), 1);
    assert_eq!(m.regions()[0].source, FoldSource::Recovered);
    assert!(m.regions()[0].collapsed);

    let mut open = model(&rope, &[(1, 5)]);
    open.update(&rope, &[], &[]);
    assert!(open.regions().is_empty());
}

#[test]
fn manual_ranges_win_over_provider_ranges_with_the_same_start() {
    let rope = text(10);
    let mut m = FoldingModel::default();
    m.add_manual(&rope, 2, 4, true);
    m.update(&rope, &ranges(&[(2, 6)]), &[]);
    let r = &m.regions()[0];
    assert_eq!((r.start, r.end), (2, 4));
    assert_eq!(r.source, FoldSource::Manual);
    assert!(r.collapsed);
}

#[test]
fn a_provider_range_a_manual_region_sticks_out_of_is_dropped() {
    let rope = text(10);
    let mut m = FoldingModel::default();
    m.add_manual(&rope, 3, 8, false);
    m.update(&rope, &ranges(&[(1, 5)]), &[]);
    assert_eq!(spans(&m), [(3, 8)]);
}

#[test]
fn a_manual_range_drops_a_provider_range_it_sticks_out_of() {
    let rope = text(10);
    let mut m = model(&rope, &[(1, 5), (6, 8)]);
    assert!(!m.add_manual(&rope, 3, 8, false));
    assert_eq!(spans(&m), [(3, 8), (6, 8)]);
    // The same start: the manual region replaces the provider's.
    let mut m = model(&rope, &[(2, 6)]);
    collapse(&mut m, 2, 6);
    m.add_manual(&rope, 2, 4, true);
    assert_eq!(spans(&m), [(2, 4)]);
    assert_eq!(m.regions()[0].source, FoldSource::Manual);
}

#[test]
fn removing_manual_regions_by_selection_follows_the_bundle() {
    let rope = text(10);
    let mut m = model(&rope, &[(0, 9)]);
    m.add_manual(&rope, 2, 4, true);
    m.add_manual(&rope, 6, 8, true);
    // A cursor inside a manual region removes that region.
    assert!(m.remove_manual_at(&[(7, 7, true)]));
    assert_eq!(spans(&m), [(0, 9), (2, 4)]);
    // A selection removes the manual regions it touches.
    assert!(!m.remove_manual_at(&[(5, 8, false)]));
    assert!(m.remove_manual_at(&[(3, 3, false)]));
    assert_eq!(spans(&m), [(0, 9)]);
    // A cursor with only provider regions around it clears every manual region.
    m.add_manual(&rope, 2, 4, true);
    assert!(m.remove_manual_at(&[(0, 0, true)]));
    assert_eq!(spans(&m), [(0, 9)]);
}

#[test]
fn hidden_ranges_skip_regions_inside_a_collapsed_one() {
    let mut m = model(&text(10), TREE);
    collapse(&mut m, 0, 9);
    collapse(&mut m, 2, 3);
    assert_eq!(m.hidden_ranges(), [1..10]);
    assert!(m.is_hidden(5));
    assert!(!m.is_hidden(0));
}

#[test]
fn hidden_ranges_of_siblings_stay_separate() {
    let mut m = model(&text(10), TREE);
    collapse(&mut m, 1, 4);
    collapse(&mut m, 5, 8);
    assert_eq!(m.hidden_ranges(), [2..5, 6..9]);
    assert!(m.is_hidden(3) && !m.is_hidden(5) && m.is_hidden(7));
}

#[test]
fn toggle_flips_and_reports_whether_hidden_changed() {
    let mut m = model(&text(10), TREE);
    let outer = index_of(&m, 0, 9);
    let inner = index_of(&m, 2, 3);
    assert!(m.toggle(&[outer]));
    assert!(!m.toggle(&[inner]));
    assert!(m.regions()[inner].collapsed);
    assert!(m.toggle(&[outer]));
    assert_eq!(m.hidden_ranges(), [3..4]);
}

#[test]
fn all_regions_at_line_lists_innermost_first_with_levels() {
    let m = model(&text(10), TREE);
    let seen = std::cell::RefCell::new(Vec::new());
    let got = m.all_regions_at_line(2, &|_, level| {
        seen.borrow_mut().push(level);
        true
    });
    assert_eq!(got, [2, 1, 0]);
    assert_eq!(*seen.borrow(), [1, 2, 3]);
    assert_eq!(m.all_regions_at_line(6, &|_, _| true), [3, 0]);
    assert_eq!(m.region_at_line(6), Some(3));
    assert_eq!(m.region_at_line(9), Some(0));
}

#[test]
fn regions_inside_counts_levels_from_one() {
    let m = model(&text(10), TREE);
    let level_of = |parent: Option<usize>| {
        let seen = std::cell::RefCell::new(Vec::new());
        let got = m.regions_inside(parent, &|r: &FoldRegion, level| {
            seen.borrow_mut().push(((r.start, r.end), level));
            true
        });
        (got, seen.into_inner())
    };
    let (all, levels) = level_of(None);
    assert_eq!(all, [0, 1, 2, 3]);
    assert_eq!(levels, [((0, 9), 1), ((1, 4), 2), ((2, 3), 3), ((5, 8), 2)]);
    let (inner, levels) = level_of(Some(1));
    assert_eq!(inner, [2]);
    assert_eq!(levels, [((2, 3), 1)]);
}

#[test]
fn an_edit_above_a_fold_moves_it_and_keeps_it_folded() {
    let mut rope = text(10);
    let mut m = model(&rope, &[(1, 5)]);
    collapse(&mut m, 1, 5);
    let cs = edit(&mut rope, &[(0..0, "x\n")]);
    assert!(m.map_through(&rope, &cs));
    assert_eq!(spans(&m), [(2, 6)]);
    assert!(m.regions()[0].collapsed);
    assert_eq!(m.hidden_ranges(), [3..7]);
}

#[test]
fn pressing_enter_at_the_start_of_the_last_row_keeps_the_closing_row_in_the_region() {
    let mut rope = text(10);
    let mut m = model(&rope, &[(1, 3)]);
    let at = rope.line_to_byte(3);
    let cs = edit(&mut rope, &[(at..at, "\n")]);
    m.map_through(&rope, &cs);
    assert_eq!(spans(&m), [(1, 4)]);
}

#[test]
fn pressing_enter_at_the_start_of_the_first_row_moves_the_whole_region() {
    let mut rope = text(10);
    let mut m = model(&rope, &[(1, 3)]);
    let at = rope.line_to_byte(1);
    let cs = edit(&mut rope, &[(at..at, "\n")]);
    m.map_through(&rope, &cs);
    assert_eq!(spans(&m), [(2, 4)]);
}

#[test]
fn deleting_all_of_a_regions_rows_removes_it() {
    let mut rope = text(10);
    let mut m = model(&rope, &[(1, 5), (7, 9)]);
    let (from, to) = (rope.line_to_byte(1), rope.line_to_byte(6));
    let cs = edit(&mut rope, &[(from..to, "")]);
    m.map_through(&rope, &cs);
    assert_eq!(spans(&m), [(2, 4)]);
}

#[test]
fn an_edit_inside_a_collapsed_region_keeps_it() {
    let mut rope = text(10);
    let mut m = model(&rope, &[(1, 5)]);
    collapse(&mut m, 1, 5);
    let at = rope.line_to_byte(3) + 1;
    let cs = edit(&mut rope, &[(at..at, "abc")]);
    assert!(!m.map_through(&rope, &cs));
    assert_eq!(spans(&m), [(1, 5)]);
    assert!(m.regions()[0].collapsed);
}

#[test]
fn remove_manual_drops_only_manual_regions_that_intersect() {
    let rope = text(10);
    let mut m = model(&rope, &[(0, 9)]);
    m.add_manual(&rope, 2, 4, true);
    m.add_manual(&rope, 6, 8, false);
    assert!(m.remove_manual(&[3..4]));
    assert_eq!(spans(&m), [(0, 9), (6, 8)]);
    assert!(!m.remove_manual(&[5..5]));
    assert!(!m.remove_manual(&[0..2]));
    assert_eq!(m.regions()[1].parent, Some(0));
}

#[test]
fn listing_a_region_twice_flips_it_once() {
    let mut m = model(&text(10), TREE);
    let i = index_of(&m, 1, 4);
    assert!(m.toggle(&[i, i]));
    assert!(m.regions()[i].collapsed);
}

#[test]
fn an_update_opens_a_collapsed_region_a_selection_starts_inside_of() {
    let rope = text(10);
    let mut m = model(&rope, &[(1, 5)]);
    collapse(&mut m, 1, 5);
    // The header row is not inside; a row of the body is.
    m.update(&rope, &ranges(&[(1, 5)]), &[1]);
    assert!(m.regions()[0].collapsed);
    m.update(&rope, &ranges(&[(1, 5)]), &[3]);
    assert!(!m.regions()[0].collapsed);
}

#[test]
fn an_opened_recovered_region_stays_until_it_is_removed() {
    let rope = text(10);
    let mut m = model(&rope, &[(1, 5)]);
    collapse(&mut m, 1, 5);
    m.update(&rope, &[], &[]);
    m.toggle(&[0]);
    m.update(&rope, &[], &[]);
    assert_eq!(m.regions()[0].source, FoldSource::Recovered);
    assert!(!m.regions()[0].collapsed);
}

#[test]
fn kinds_survive_a_merge() {
    let rope = text(10);
    let mut m = FoldingModel::default();
    m.update(
        &rope,
        &[FoldRange {
            start: 1,
            end: 3,
            kind: Some(FoldKind::Comment),
        }],
        &[],
    );
    assert_eq!(m.regions()[0].kind, Some(FoldKind::Comment));
}

fn check(m: &FoldingModel, rows: u32) {
    for (i, r) in m.regions().iter().enumerate() {
        assert!(r.start < r.end && r.end < rows, "{r:?} in {rows} rows");
        if let Some(p) = r.parent {
            assert!(p < i);
            assert!(r.contained_by(&m.regions()[p]), "{r:?} not in its parent");
        }
        if i > 0 {
            assert!(m.regions()[i - 1].start < r.start);
        }
    }
    let hidden = m.hidden_ranges();
    for w in hidden.windows(2) {
        assert!(w[0].end <= w[1].start, "{hidden:?} overlap");
    }
    for h in &hidden {
        assert!(h.start >= 1 && h.start < h.end && h.end <= rows);
    }
}

proptest! {
    #[test]
    fn random_edits_never_leave_a_region_out_of_bounds_or_misnested(
        lines in proptest::collection::vec("[a-z ]{0,5}", 1..30),
        provider in proptest::collection::vec((0u32..32, 0u32..32), 0..12),
        toggles in proptest::collection::vec(0usize..12, 0..4),
        edits in proptest::collection::vec(
            (0usize..400, 0usize..40, proptest::sample::select(vec!["", "x", "\n", "ab\ncd\n", "\n\n"])),
            1..8,
        ),
    ) {
        let mut rope = Rope::from_str(&lines.join("\n"));
        let mut provider: Vec<_> = provider;
        provider.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
        let mut m = FoldingModel::default();
        m.update(&rope, &ranges(&provider), &[]);
        check(&m, rope.len_lines() as u32);
        for t in toggles {
            if t < m.regions().len() {
                m.toggle(&[t]);
            }
        }
        check(&m, rope.len_lines() as u32);
        for (at, len, with) in edits {
            let from = at.min(rope.len_bytes());
            let to = (from + len).min(rope.len_bytes());
            let cs = edit(&mut rope, &[(from..to, with)]);
            m.map_through(&rope, &cs);
            check(&m, rope.len_lines() as u32);
            if let Some(r) = m.regions().first() {
                prop_assert!(m.region_at_line(r.start).is_some());
            }
        }
    }
}
