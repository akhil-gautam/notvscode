use nv_workspace::GroupId;
use nv_workspace::grid::{
    Axis, Direction, Grid, Layout, LayoutGroup, MIN_GROUP_HEIGHT, MIN_GROUP_WIDTH, Rect, Sizing,
    leaf_count,
};

use Direction::{Down, Left, Right, Up};
use Sizing::{Auto, Distribute, Split};

fn g(n: u32) -> GroupId {
    GroupId(n)
}

fn r(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= 0.5
}

#[track_caller]
fn assert_rect(grid: &Grid, id: u32, want: Rect) {
    let got = grid
        .rect(g(id))
        .unwrap_or_else(|| panic!("g{id} has no rect"));
    assert!(
        near(got.x, want.x) && near(got.y, want.y) && near(got.w, want.w) && near(got.h, want.h),
        "g{id}: got {got:?}, want {want:?}"
    );
}

fn laid_out(first: u32) -> Grid {
    let mut grid = Grid::new(g(first));
    grid.layout(1000., 800.);
    grid
}

/// [g1 g2] equal columns.
fn row2() -> Grid {
    let mut grid = laid_out(1);
    assert!(grid.add(g(2), g(1), Right, Auto));
    grid
}

/// [g1 g2 g3] equal columns.
fn row3() -> Grid {
    let mut grid = row2();
    assert!(grid.add(g(3), g(2), Right, Auto));
    grid
}

/// H[g1, V(g2, g3)].
fn t_shape() -> Grid {
    let mut grid = row2();
    assert!(grid.add(g(3), g(2), Down, Auto));
    grid
}

fn ids(grid: &Grid) -> Vec<u32> {
    grid.order().into_iter().map(|g| g.0).collect()
}

#[test]
fn a_new_grid_has_one_group_filling_the_container() {
    let grid = laid_out(1);
    assert_eq!(grid.rects(), vec![(g(1), r(0., 0., 1000., 800.))]);
    assert!(grid.sashes().is_empty());
}

#[test]
fn adding_right_makes_two_equal_columns() {
    let grid = row2();
    assert_rect(&grid, 1, r(0., 0., 500., 800.));
    assert_rect(&grid, 2, r(500., 0., 500., 800.));
    assert_eq!(grid.axis(), Axis::Horizontal);
    let sashes = grid.sashes();
    assert_eq!(sashes.len(), 1);
    assert_eq!(sashes[0].path, Vec::<usize>::new());
    assert_eq!(sashes[0].index, 0);
    assert_eq!(sashes[0].axis, Axis::Horizontal);
    assert!(near(sashes[0].rect.x, 500.) && sashes[0].rect.w == 0.);
}

#[test]
fn adding_left_puts_the_new_group_first() {
    let mut grid = laid_out(1);
    assert!(grid.add(g(2), g(1), Left, Auto));
    assert_eq!(ids(&grid), vec![2, 1]);
    assert_rect(&grid, 2, r(0., 0., 500., 800.));
    assert_rect(&grid, 1, r(500., 0., 500., 800.));
}

#[test]
fn adding_below_the_only_group_flips_the_root_axis_to_stacked() {
    let mut grid = laid_out(1);
    assert!(grid.add(g(2), g(1), Down, Auto));
    assert_eq!(grid.axis(), Axis::Vertical);
    assert_rect(&grid, 1, r(0., 0., 1000., 400.));
    assert_rect(&grid, 2, r(0., 400., 1000., 400.));
}

#[test]
fn adding_above_puts_the_new_group_on_top() {
    let mut grid = laid_out(1);
    assert!(grid.add(g(2), g(1), Up, Auto));
    assert_eq!(ids(&grid), vec![2, 1]);
    assert_rect(&grid, 2, r(0., 0., 1000., 400.));
    assert_rect(&grid, 1, r(0., 400., 1000., 400.));
}

#[test]
fn adding_across_the_axis_makes_a_nested_branch() {
    let grid = t_shape();
    assert_rect(&grid, 1, r(0., 0., 500., 800.));
    assert_rect(&grid, 2, r(500., 0., 500., 400.));
    assert_rect(&grid, 3, r(500., 400., 500., 400.));
    assert_eq!(ids(&grid), vec![1, 2, 3]);
    let sashes = grid.sashes();
    assert_eq!(sashes.len(), 2);
    assert_eq!(
        (&sashes[0].path[..], sashes[0].index, sashes[0].axis),
        (&[][..], 0, Axis::Horizontal)
    );
    assert_eq!(
        (&sashes[1].path[..], sashes[1].index, sashes[1].axis),
        (&[1][..], 0, Axis::Vertical)
    );
}

#[test]
fn adding_in_the_same_axis_inside_a_nested_branch_stays_in_it() {
    let mut grid = t_shape();
    assert!(grid.add(g(4), g(3), Down, Auto));
    assert_rect(&grid, 1, r(0., 0., 500., 800.));
    assert_rect(&grid, 2, r(500., 0., 500., 266.7));
    assert_rect(&grid, 3, r(500., 266.7, 500., 266.7));
    assert_rect(&grid, 4, r(500., 533.3, 500., 266.7));
    assert_eq!(grid.sashes().iter().filter(|s| s.path == [1]).count(), 2);
    assert_eq!(
        grid.sashes().iter().filter(|s| s.path.is_empty()).count(),
        1
    );
}

#[test]
fn auto_sizing_splits_only_the_reference_when_the_sizes_differ() {
    let mut grid = row2();
    assert!(near(grid.drag_sash(&[], 0, 250.), 250.));
    assert_rect(&grid, 1, r(0., 0., 750., 800.));
    assert!(grid.add(g(3), g(2), Right, Auto));
    // Bundle over plan: `SplitView.addView` ends in `relayout()`, whose `resize` clamps every
    // view to its minimum (`Mr(size, minimumSize, maximumSize)`) and takes the difference from
    // the others, so the halves of 125 px become 220 px and the first group gives up 190 px.
    // The plan's 750 / 125 / 125 left groups too narrow for a tab.
    assert_rect(&grid, 1, r(0., 0., 560., 800.));
    assert_rect(&grid, 2, r(560., 0., 220., 800.));
    assert_rect(&grid, 3, r(780., 0., 220., 800.));
}
#[test]
fn auto_sizing_distributes_everything_when_the_sizes_are_equal() {
    let grid = row3();
    for (i, id) in [1, 2, 3].into_iter().enumerate() {
        assert_rect(&grid, id, r(333.3 * i as f32, 0., 333.3, 800.));
    }
}

#[test]
fn the_two_pixel_rule_counts_nearly_equal_as_equal() {
    let mut grid = row2();
    grid.drag_sash(&[], 0, 1.);
    assert_rect(&grid, 1, r(0., 0., 501., 800.));
    assert!(grid.is_distributed(&[]));
    grid.drag_sash(&[], 0, 2.);
    assert_rect(&grid, 1, r(0., 0., 503., 800.));
    assert!(!grid.is_distributed(&[]));
}

#[test]
fn split_sizing_halves_the_reference_even_when_the_sizes_are_equal() {
    let mut grid = row2();
    assert!(grid.add(g(3), g(2), Right, Split));
    assert_rect(&grid, 1, r(0., 0., 500., 800.));
    assert_rect(&grid, 2, r(500., 0., 250., 800.));
    assert_rect(&grid, 3, r(750., 0., 250., 800.));
}

#[test]
fn distribute_sizing_equalises_even_when_the_sizes_differ() {
    let mut grid = row2();
    grid.drag_sash(&[], 0, 250.);
    assert!(grid.add(g(3), g(2), Right, Distribute));
    for (i, id) in [1, 2, 3].into_iter().enumerate() {
        assert_rect(&grid, id, r(333.3 * i as f32, 0., 333.3, 800.));
    }
}

#[test]
fn adding_an_existing_group_or_to_an_unknown_reference_is_refused() {
    let mut grid = row2();
    let before = grid.rects();
    assert!(!grid.add(g(2), g(1), Right, Auto));
    assert!(!grid.add(g(9), g(7), Right, Auto));
    assert_eq!(grid.rects(), before);
}

#[test]
fn removing_the_middle_group_of_equal_columns_re_equalises_the_rest() {
    let mut grid = row3();
    assert!(grid.remove(g(2), Auto));
    assert_rect(&grid, 1, r(0., 0., 500., 800.));
    assert_rect(&grid, 3, r(500., 0., 500., 800.));
}

/// g1 100, g2 300, g3 600.
fn uneven() -> Grid {
    let mut grid = row3();
    grid.set_root_shares(&[0.1, 0.3, 0.6]);
    grid
}

#[test]
fn removing_a_group_of_unequal_columns_gives_its_size_to_the_last_one() {
    let mut grid = uneven();
    assert!(grid.remove(g(2), Auto));
    // g1 keeps its 100 px share, drawn at the 220 px minimum.
    assert_rect(&grid, 1, r(0., 0., 220., 800.));
    assert_rect(&grid, 3, r(220., 0., 780., 800.));
}

#[test]
fn removing_the_first_group_gives_its_size_to_the_last_one() {
    let mut grid = uneven();
    assert!(grid.remove(g(1), Auto));
    assert_rect(&grid, 2, r(0., 0., 300., 800.));
    assert_rect(&grid, 3, r(300., 0., 700., 800.));
}

#[test]
fn removing_the_last_group_is_refused() {
    let mut grid = laid_out(1);
    assert!(!grid.remove(g(1), Auto));
    assert!(!grid.remove(g(5), Auto));
    assert_eq!(grid.len(), 1);
}

#[test]
fn a_branch_left_with_one_child_is_replaced_by_it() {
    let mut grid = t_shape();
    assert!(grid.remove(g(3), Auto));
    assert_rect(&grid, 1, r(0., 0., 500., 800.));
    assert_rect(&grid, 2, r(500., 0., 500., 800.));
    let layout = grid.to_layout();
    assert_eq!(layout.groups.len(), 2);
    assert!(layout.groups.iter().all(|e| e.groups.is_none()));
}

#[test]
fn a_root_left_with_one_branch_takes_over_its_axis() {
    let mut stacked = laid_out(1);
    stacked.add(g(3), g(1), Down, Auto); // V[g1, g3]
    stacked.add(g(2), g(1), Right, Auto); // V[H(g1, g2), g3]
    assert_eq!(stacked.axis(), Axis::Vertical);
    assert_eq!(stacked.to_layout().groups.len(), 2);
    assert!(stacked.remove(g(3), Auto));
    assert_eq!(stacked.axis(), Axis::Horizontal);
    assert_eq!(ids(&stacked), vec![1, 2]);
    assert_rect(&stacked, 1, r(0., 0., 500., 800.));
    assert_rect(&stacked, 2, r(500., 0., 500., 800.));
}

#[test]
fn a_replacing_branch_along_the_parents_axis_is_spliced_in() {
    // H[g1, V(g2, H(g3, g4))]
    let mut grid = t_shape();
    assert!(grid.add(g(4), g(3), Right, Auto));
    assert_eq!(grid.to_layout().groups.len(), 2);
    assert!(grid.remove(g(2), Auto));
    let layout = grid.to_layout();
    assert_eq!(layout.groups.len(), 3);
    assert!(layout.groups.iter().all(|e| e.groups.is_none()));
    assert_rect(&grid, 1, r(0., 0., 500., 800.));
    assert_rect(&grid, 3, r(500., 0., 250., 800.));
    assert_rect(&grid, 4, r(750., 0., 250., 800.));
}

#[test]
fn moving_a_group_next_to_another_re_inserts_it_with_the_sizing_rule() {
    let mut grid = row3();
    assert!(grid.move_view(g(1), g(3), Down, Auto));
    // H[g2, V(g3, g1)]: g2 and the branch share the row, g3 and g1 the branch.
    assert_eq!(ids(&grid), vec![2, 3, 1]);
    assert_rect(&grid, 2, r(0., 0., 500., 800.));
    assert_rect(&grid, 3, r(500., 0., 500., 400.));
    assert_rect(&grid, 1, r(500., 400., 500., 400.));
    assert!(!grid.move_view(g(1), g(1), Down, Auto));
    assert!(!grid.move_view(g(1), g(9), Down, Auto));
}

#[test]
fn moving_within_the_same_branch_only_reorders_and_keeps_sizes() {
    let mut grid = uneven();
    assert!(grid.move_view(g(1), g(3), Right, Auto));
    assert_eq!(ids(&grid), vec![2, 3, 1]);
    assert_rect(&grid, 2, r(0., 0., 300., 800.));
    assert_rect(&grid, 3, r(300., 0., 600., 800.));
    assert_rect(&grid, 1, r(900., 0., 100., 800.));
    assert!(grid.move_view(g(1), g(2), Left, Auto));
    assert_eq!(ids(&grid), vec![1, 2, 3]);
    assert_rect(&grid, 1, r(0., 0., 100., 800.));
}

#[test]
fn swapping_two_groups_swaps_their_places_and_keeps_the_sizes() {
    let mut grid = uneven();
    assert!(grid.swap(g(1), g(3)));
    assert_eq!(ids(&grid), vec![3, 2, 1]);
    assert_rect(&grid, 3, r(0., 0., 100., 800.));
    assert_rect(&grid, 2, r(100., 0., 300., 800.));
    assert_rect(&grid, 1, r(400., 0., 600., 800.));
    assert!(!grid.swap(g(1), g(1)));
    assert!(!grid.swap(g(1), g(9)));
}

#[test]
fn neighbours_in_a_two_by_two_grid() {
    // V[H(g1,g2), H(g3,g4)]
    let mut grid = laid_out(1);
    grid.add(g(3), g(1), Down, Auto);
    grid.add(g(2), g(1), Right, Auto);
    grid.add(g(4), g(3), Right, Auto);
    assert_eq!(grid.axis(), Axis::Vertical);
    assert_eq!(ids(&grid), vec![1, 2, 3, 4]);
    assert_eq!(grid.neighbors(g(1), Right, false), vec![g(2)]);
    assert_eq!(grid.neighbors(g(1), Down, false), vec![g(3)]);
    assert_eq!(grid.neighbors(g(4), Left, false), vec![g(3)]);
    assert_eq!(grid.neighbors(g(4), Up, false), vec![g(2)]);
    assert!(grid.neighbors(g(1), Left, false).is_empty());
    assert_eq!(grid.neighbors(g(1), Left, true), vec![g(2)]);
    assert_eq!(grid.neighbors(g(1), Up, true), vec![g(3)]);
}

#[test]
fn neighbours_in_a_t_shape_list_every_touching_group() {
    let grid = t_shape();
    assert_eq!(grid.neighbors(g(1), Right, false), vec![g(2), g(3)]);
    assert_eq!(grid.neighbors(g(2), Left, false), vec![g(1)]);
    assert_eq!(grid.neighbors(g(3), Left, false), vec![g(1)]);
}

/// 400 / 300 / 300.
fn four_three_three() -> Grid {
    let mut grid = row3();
    grid.set_root_shares(&[0.4, 0.3, 0.3]);
    grid
}

#[test]
fn sash_dragging_grows_one_side_and_shrinks_the_following_ones_nearest_first() {
    let mut grid = four_three_three();
    assert!(near(grid.drag_sash(&[], 0, 120.), 120.));
    assert_rect(&grid, 1, r(0., 0., 520., 800.));
    assert_rect(&grid, 2, r(520., 0., 220., 800.));
    assert_rect(&grid, 3, r(740., 0., 260., 800.));
}

#[test]
fn sash_dragging_is_clamped_at_the_minimums() {
    let mut grid = four_three_three();
    let applied = grid.drag_sash(&[], 0, 10_000.);
    assert!(near(applied, 160.), "{applied}");
    let w = |id| grid.rect(g(id)).unwrap().w;
    assert!(near(w(2), MIN_GROUP_WIDTH) && near(w(3), MIN_GROUP_WIDTH));
    assert!(near(w(1), 560.));
}

#[test]
fn sash_dragging_backwards_grows_the_next_group_and_shrinks_the_previous_ones() {
    let mut grid = four_three_three();
    // The sash after g2 moves left by 150: g3 grows, g2 gives 80 (to its minimum), g1 70.
    assert!(near(grid.drag_sash(&[], 1, -150.), -150.));
    assert_rect(&grid, 1, r(0., 0., 330., 800.));
    assert_rect(&grid, 2, r(330., 0., 220., 800.));
    assert_rect(&grid, 3, r(550., 0., 450., 800.));
    assert_eq!(grid.drag_sash(&[], 5, 10.), 0.);
    assert_eq!(grid.drag_sash(&[], 0, f32::NAN), 0.);
}

#[test]
fn double_clicking_a_sash_equalises_every_child_of_its_branch() {
    let mut grid = t_shape();
    grid.set_root_shares(&[0.2, 0.3 + 0.5]);
    grid.drag_sash(&[1], 0, 100.);
    let nested = grid.rect(g(2)).unwrap().h;
    grid.reset_sash(&[]);
    assert_rect(&grid, 1, r(0., 0., 500., 800.));
    assert!(
        near(grid.rect(g(2)).unwrap().h, nested),
        "a nested branch is untouched"
    );
    grid.reset_sash(&[1]);
    assert_rect(&grid, 2, r(500., 0., 500., 400.));
    let mut row = row3();
    row.set_root_shares(&[0.2, 0.3, 0.5]);
    row.reset_sash(&[]);
    assert_rect(&row, 2, r(333.3, 0., 333.3, 800.));
}

#[test]
fn a_container_smaller_than_the_minimums_keeps_every_group_at_its_minimum() {
    let mut grid = row3();
    grid.layout(400., 270.);
    for (i, id) in [1, 2, 3].into_iter().enumerate() {
        assert_rect(&grid, id, r(220. * i as f32, 0., 220., 270.));
    }
}

#[test]
fn a_zero_sized_container_does_not_panic() {
    let mut grid = t_shape();
    grid.layout(0., 0.);
    grid.layout(1., 1.);
    for (_, rect) in grid.rects() {
        assert!(rect.w.is_finite() && rect.h.is_finite() && rect.w >= 0. && rect.h >= 0.);
    }
    grid.layout(f32::NAN, 5.);
    grid.layout(1000., 800.);
    assert_rect(&grid, 1, r(0., 0., 500., 800.));
}

#[test]
fn shrinking_and_growing_the_container_keeps_proportions() {
    let mut grid = row2();
    grid.set_root_shares(&[0.4, 0.6]);
    grid.layout(2000., 800.);
    assert_rect(&grid, 1, r(0., 0., 800., 800.));
    assert_rect(&grid, 2, r(800., 0., 1200., 800.));
}

#[test]
fn the_minimum_height_applies_to_stacked_groups() {
    let mut grid = laid_out(1);
    grid.add(g(2), g(1), Down, Auto);
    grid.add(g(3), g(2), Down, Auto);
    grid.layout(1000., 200.);
    for (i, id) in [1, 2, 3].into_iter().enumerate() {
        assert_rect(
            &grid,
            id,
            r(0., MIN_GROUP_HEIGHT * i as f32, 1000., MIN_GROUP_HEIGHT),
        );
    }
}

#[test]
fn distribute_equalises_every_branch_recursively() {
    let mut grid = t_shape();
    grid.set_root_shares(&[0.2, 0.8]);
    grid.drag_sash(&[1], 0, 100.);
    grid.distribute();
    assert_rect(&grid, 1, r(0., 0., 500., 800.));
    assert_rect(&grid, 2, r(500., 0., 500., 400.));
    assert_rect(&grid, 3, r(500., 400., 500., 400.));
}

#[test]
fn expand_gives_the_group_everything_the_siblings_do_not_need() {
    let mut grid = row3();
    grid.expand(g(2));
    assert_rect(&grid, 1, r(0., 0., 220., 800.));
    assert_rect(&grid, 2, r(220., 0., 560., 800.));
    assert_rect(&grid, 3, r(780., 0., 220., 800.));
    assert!(grid.is_expanded(g(2)));
    assert!(!grid.is_expanded(g(1)));
    let mut t = t_shape();
    t.expand(g(3));
    assert_rect(&t, 1, r(0., 0., 220., 800.));
    assert_rect(&t, 2, r(220., 0., 780., 70.));
    assert_rect(&t, 3, r(220., 70., 780., 730.));
    assert!(t.is_expanded(g(3)));
    assert!(!t.is_expanded(g(2)));
}

#[test]
fn maximize_hides_the_other_groups_and_exit_restores_the_sizes() {
    let mut grid = uneven();
    let before = grid.rects();
    assert!(grid.maximize(g(2)));
    assert_eq!(grid.maximized(), Some(g(2)));
    assert_eq!(grid.rect(g(2)), Some(r(0., 0., 1000., 800.)));
    assert_eq!(grid.rect(g(1)), None);
    assert_eq!(grid.rect(g(3)), None);
    assert!(grid.sashes().is_empty());
    grid.exit_maximize();
    assert_eq!(grid.maximized(), None);
    assert_eq!(grid.rects(), before);
}

#[test]
fn maximize_needs_two_groups() {
    let mut grid = laid_out(1);
    assert!(!grid.maximize(g(1)));
    assert!(grid.maximized().is_none());
    let mut two = row2();
    assert!(!two.maximize(g(9)));
}

#[test]
fn distribute_and_expand_leave_maximize_first() {
    let mut grid = row3();
    grid.maximize(g(1));
    grid.distribute();
    assert_eq!(grid.maximized(), None);
    grid.maximize(g(1));
    grid.expand(g(2));
    assert_eq!(grid.maximized(), None);
}

#[test]
fn a_structural_change_leaves_maximize_first() {
    type Op = Box<dyn Fn(&mut Grid)>;
    let ops: Vec<(&str, Op)> = vec![
        ("add", Box::new(|gr| _ = gr.add(g(9), g(1), Right, Auto))),
        ("remove", Box::new(|gr| _ = gr.remove(g(3), Auto))),
        (
            "move",
            Box::new(|gr| _ = gr.move_view(g(1), g(3), Right, Auto)),
        ),
        ("swap", Box::new(|gr| _ = gr.swap(g(1), g(2)))),
        ("drag", Box::new(|gr| _ = gr.drag_sash(&[], 0, 10.))),
    ];
    for (name, op) in ops {
        let mut grid = row3();
        grid.maximize(g(2));
        op(&mut grid);
        assert_eq!(grid.maximized(), None, "{name}");
    }
}

#[test]
fn the_layout_json_of_a_row_of_two_is_orientation_zero_with_two_empty_groups() {
    let grid = row2();
    let json = serde_json::to_string(&grid.to_layout()).unwrap();
    assert_eq!(
        json,
        r#"{"orientation":0,"groups":[{"size":500.0},{"size":500.0}]}"#
    );
}

fn counter() -> impl FnMut(usize) -> GroupId {
    |n| g(n as u32 + 1)
}

#[test]
fn the_layout_json_of_a_nested_grid_round_trips() {
    let mut grid = t_shape();
    grid.add(g(4), g(3), Right, Auto);
    grid.drag_sash(&[], 0, 100.);
    let layout = grid.to_layout();
    let json = serde_json::to_string(&layout).unwrap();
    let back: Layout = serde_json::from_str(&json).unwrap();
    assert_eq!(back, layout);
    let rebuilt = Grid::from_layout(&back, &mut counter());
    assert_eq!(rebuilt.to_layout(), layout);
    assert_eq!(rebuilt.order(), grid.order());
}

#[test]
fn a_layout_without_sizes_builds_equal_shares() {
    let layout: Layout =
        serde_json::from_str(r#"{"orientation":0,"groups":[{},{"groups":[{},{}]},{}]}"#).unwrap();
    let mut grid = Grid::from_layout(&layout, &mut counter());
    grid.layout(1200., 800.);
    assert_rect(&grid, 1, r(0., 0., 400., 800.));
    assert_rect(&grid, 2, r(400., 0., 400., 400.));
    assert_rect(&grid, 3, r(400., 400., 400., 400.));
    assert_rect(&grid, 4, r(800., 0., 400., 800.));
}

#[test]
fn a_layout_entry_with_a_single_child_group_is_that_child() {
    let layout: Layout = serde_json::from_str(
        r#"{"orientation":0,"groups":[{"size":300,"groups":[{"groups":[{}]}]},{"size":700}]}"#,
    )
    .unwrap();
    assert_eq!(leaf_count(&layout), 2);
    let grid = Grid::from_layout(&layout, &mut counter());
    assert_eq!(grid.len(), 2);
    assert_rect(&grid, 1, r(0., 0., 300., 800.));
    assert_rect(&grid, 2, r(300., 0., 700., 800.));
}

#[test]
fn from_layout_assigns_ids_in_appearance_order() {
    let layout: Layout = serde_json::from_str(
        r#"{"orientation":1,"groups":[{"groups":[{},{}]},{"groups":[{},{}]}]}"#,
    )
    .unwrap();
    let mut asked = Vec::new();
    let grid = Grid::from_layout(&layout, &mut |n| {
        asked.push(n);
        g(10 + n as u32)
    });
    assert_eq!(asked, vec![0, 1, 2, 3]);
    assert_eq!(ids(&grid), vec![10, 11, 12, 13]);
    assert_eq!(grid.axis(), Axis::Vertical);
}

#[test]
fn leaf_count_counts_nested_leaves() {
    let leaf = LayoutGroup::default();
    let branch = |n: usize| LayoutGroup {
        size: None,
        groups: Some(vec![leaf.clone(); n]),
    };
    let layout = Layout {
        orientation: 0,
        groups: vec![leaf.clone(), branch(3), branch(2)],
    };
    assert_eq!(leaf_count(&layout), 6);
    assert_eq!(
        leaf_count(&Layout {
            orientation: 0,
            groups: vec![]
        }),
        0
    );
}

#[test]
fn malformed_layouts_never_panic() {
    let empty = Layout {
        orientation: 0,
        groups: vec![],
    };
    let grid = Grid::from_layout(&empty, &mut counter());
    assert_eq!(grid.len(), 1);
    let odd: Layout = serde_json::from_str(r#"{"orientation":7,"groups":[{},{}]}"#).unwrap();
    assert_eq!(
        Grid::from_layout(&odd, &mut counter()).axis(),
        Axis::Horizontal
    );
    let bad: Layout = serde_json::from_str(
        r#"{"orientation":0,"groups":[{"size":-5},{"size":100},{"groups":[]}]}"#,
    )
    .unwrap();
    let grid = Grid::from_layout(&bad, &mut counter());
    assert_eq!(grid.len(), 3);
    assert_rect(&grid, 1, r(0., 0., 333.3, 800.));
    // A lone branch at the root is that branch.
    let lone: Layout =
        serde_json::from_str(r#"{"orientation":0,"groups":[{"groups":[{},{}]}]}"#).unwrap();
    let grid = Grid::from_layout(&lone, &mut counter());
    assert_eq!(grid.axis(), Axis::Vertical);
    assert_eq!(grid.len(), 2);
    let nan = Layout {
        orientation: 0,
        groups: vec![
            LayoutGroup {
                size: Some(f64::NAN),
                groups: None,
            },
            LayoutGroup {
                size: Some(10.),
                groups: None,
            },
        ],
    };
    let grid = Grid::from_layout(&nan, &mut counter());
    assert_rect(&grid, 1, r(0., 0., 500., 800.));
}

#[test]
fn distribute_sizing_across_the_axis_keeps_the_references_size_at_the_parent_level() {
    // `GridView.addView` replaces the reference by a branch that keeps the reference's size;
    // the sizing applies only inside the new branch.
    let mut grid = row2();
    grid.drag_sash(&[], 0, 250.);
    assert!(grid.add(g(3), g(2), Down, Distribute));
    assert_rect(&grid, 1, r(0., 0., 750., 800.));
    assert_rect(&grid, 2, r(750., 0., 250., 400.));
    assert_rect(&grid, 3, r(750., 400., 250., 400.));
    let mut split = row2();
    split.drag_sash(&[], 0, 250.);
    assert!(split.add(g(3), g(2), Down, Split));
    assert_rect(&split, 1, r(0., 0., 750., 800.));
    let mut auto = row2();
    auto.drag_sash(&[], 0, 250.);
    assert!(auto.add(g(3), g(2), Down, Auto));
    assert_rect(&auto, 1, r(0., 0., 750., 800.));
}

#[test]
fn a_group_is_never_left_under_its_minimum_by_a_structural_change() {
    let mut grid = laid_out(1);
    for n in 2..=4 {
        assert!(grid.add(g(n), g(n - 1), Right, Auto));
    }
    for (_, rect) in grid.rects() {
        assert!(rect.w >= MIN_GROUP_WIDTH - 0.5, "{rect:?}");
    }
    let mut stacked = laid_out(1);
    for n in 2..=5 {
        assert!(stacked.add(g(n), g(n - 1), Down, Auto));
    }
    for (_, rect) in stacked.rects() {
        assert!(rect.h >= MIN_GROUP_HEIGHT - 0.5, "{rect:?}");
    }
    assert!(grid.remove(g(2), Auto));
    for (_, rect) in grid.rects() {
        assert!(rect.w >= MIN_GROUP_WIDTH - 0.5, "{rect:?}");
    }
}

#[test]
fn a_maximized_group_is_not_expanded() {
    let mut grid = row3();
    grid.expand(g(2));
    assert!(grid.is_expanded(g(2)));
    assert!(grid.maximize(g(2)));
    assert!(!grid.is_expanded(g(2)));
}

#[test]
fn side_by_side_follows_getlayout_of_centermaineditorlayout() {
    // One group, and groups stacked on top of each other: nothing is side by side.
    let mut stacked = laid_out(1);
    assert!(!stacked.has_side_by_side());
    stacked.set_axis(Axis::Vertical);
    assert!(stacked.add(g(2), g(1), Down, Auto));
    assert!(!stacked.has_side_by_side());
    // Two columns, and a stacked root with one row holding two groups.
    assert!(row2().has_side_by_side());
    assert!(stacked.add(g(3), g(2), Right, Auto));
    assert!(stacked.has_side_by_side());
}

#[test]
fn the_minimum_width_is_what_every_column_needs() {
    assert_eq!(laid_out(1).min_width(), MIN_GROUP_WIDTH);
    assert_eq!(row3().min_width(), 3. * MIN_GROUP_WIDTH);
    assert_eq!(t_shape().min_width(), 2. * MIN_GROUP_WIDTH);
    let mut maximized = row3();
    assert!(maximized.maximize(g(2)));
    assert_eq!(maximized.min_width(), MIN_GROUP_WIDTH);
}

#[test]
fn a_narrower_container_never_rewrites_the_shares() {
    // Bundle `SplitView.layout` sizes from the saved proportions, clamps for the drawing and
    // never calls `saveProportions`: 300/700 in 1000, then 618.2 (group 0 would be 185, clamped
    // to 220), then 1000 again must give back 300/700 exactly.
    let mut grid = row2();
    grid.set_root_shares(&[0.3, 0.7]);
    grid.layout(1000., 800.);
    assert_rect(&grid, 1, r(0., 0., 300., 800.));
    grid.layout(618.2, 800.);
    let narrow = grid.rect(g(1)).unwrap();
    assert!(near(narrow.w, 220.), "clamped to the minimum: {narrow:?}");
    grid.layout(1000., 800.);
    assert_rect(&grid, 1, r(0., 0., 300., 800.));
    assert_rect(&grid, 2, r(300., 0., 700., 800.));
    assert_eq!(grid.root_shares(), vec![0.3, 0.7], "shares untouched");
}

/// `Grid.resizeView`: the view's own sash moves, or the one before it for the last child.
#[test]
fn resize_view_moves_the_sash_after_the_view_or_before_the_last_one() {
    let mut grid = row2();
    let (dw, dh) = grid.resize_view(g(1), 60., 60.);
    assert!(near(dw, 60.) && near(dh, 0.), "{dw} {dh}");
    assert_rect(&grid, 1, r(0., 0., 560., 800.));
    assert_rect(&grid, 2, r(560., 0., 440., 800.));
    let (dw, _) = grid.resize_view(g(2), 60., 0.);
    assert!(near(dw, 60.), "{dw}");
    assert_rect(&grid, 1, r(0., 0., 500., 800.));
    let (dw, _) = grid.resize_view(g(2), -60., 0.);
    assert!(near(dw, -60.), "{dw}");
    assert_rect(&grid, 2, r(560., 0., 440., 800.));
}

#[test]
fn resize_view_stops_at_the_neighbours_minimum() {
    let mut grid = row2();
    let (dw, _) = grid.resize_view(g(1), 5000., 0.);
    assert!(near(dw, 500. - MIN_GROUP_WIDTH), "{dw}");
    assert_rect(
        &grid,
        2,
        r(1000. - MIN_GROUP_WIDTH, 0., MIN_GROUP_WIDTH, 800.),
    );
}

/// `splitSizing: "split"`: `Grid.removeView` passes no sizing, so the branch's last view takes the
/// space (bundle ~6243569): 300 / 300 / 400 closing the middle leaves 300 / 700.
#[test]
fn closing_a_view_with_split_sizing_gives_the_space_to_the_last_view() {
    let mut grid = row3();
    grid.drag_sash(&[], 0, -33.33);
    grid.drag_sash(&[], 1, -66.67);
    assert_rect(&grid, 1, r(0., 0., 300., 800.));
    assert_rect(&grid, 2, r(300., 0., 300., 800.));
    assert_rect(&grid, 3, r(600., 0., 400., 800.));
    assert!(grid.remove(g(2), Split));
    assert_rect(&grid, 1, r(0., 0., 300., 800.));
    assert_rect(&grid, 3, r(300., 0., 700., 800.));
}

/// Flip Layout (`setGroupOrientation`) draws every group at least at its minimum.
#[test]
fn flipping_the_layout_clamps_the_groups_to_their_minimums() {
    let mut grid = laid_out(1);
    assert!(grid.add(g(2), g(1), Down, Auto));
    grid.drag_sash(&[], 0, 250.);
    assert_rect(&grid, 1, r(0., 0., 1000., 650.));
    grid.set_axis(Axis::Horizontal);
    let narrow = grid.rect(g(2)).unwrap();
    assert!(narrow.w >= MIN_GROUP_WIDTH - 0.01, "{narrow:?}");
    assert!(near(grid.rect(g(1)).unwrap().w + narrow.w, 1000.));
}

/// `applyLayout` with explicit sizes clamps them too.
#[test]
fn a_layout_with_sizes_below_the_minimum_is_drawn_at_the_minimum() {
    let layout = Layout {
        orientation: 0,
        groups: vec![
            LayoutGroup {
                size: Some(980.),
                groups: None,
            },
            LayoutGroup {
                size: Some(20.),
                groups: None,
            },
        ],
    };
    let mut next = 0;
    let grid = Grid::from_layout(&layout, &mut |_| {
        next += 1;
        g(next)
    })
    .with_container(1000., 800.);
    assert!(grid.rect(g(2)).unwrap().w >= MIN_GROUP_WIDTH - 0.01);
}
