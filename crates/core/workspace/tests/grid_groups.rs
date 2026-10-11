use nv_workspace::grid::{Axis, Direction, Layout, Sizing};
use nv_workspace::{Arrange, EditorGroups, GroupId, OpenMode::Pinned, Rect};

use Direction::{Down, Left, Right};
use Sizing::Auto;

/// Tabs of every group: `[a *b]` = active `*`; the active group is marked `>`.
fn show(g: &EditorGroups<char>) -> String {
    g.groups()
        .iter()
        .enumerate()
        .map(|(gi, group)| {
            let tabs: Vec<String> = group
                .tabs()
                .iter()
                .enumerate()
                .map(|(i, t)| {
                    let star = if group.active_index() == Some(i) {
                        "*"
                    } else {
                        ""
                    };
                    format!("{star}{}", t.doc)
                })
                .collect();
            let mark = if gi == g.active_index() { ">" } else { "" };
            format!("{mark}[{}]", tabs.join(" "))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn ids(g: &EditorGroups<char>) -> Vec<u32> {
    g.groups().iter().map(|g| g.id.0).collect()
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= 0.5
}

#[track_caller]
fn assert_rect(g: &EditorGroups<char>, group: usize, want: (f32, f32, f32, f32)) {
    let r: Rect = g
        .rect_of(group)
        .unwrap_or_else(|| panic!("group {group} has no rect"));
    assert!(
        near(r.x, want.0) && near(r.y, want.1) && near(r.w, want.2) && near(r.h, want.3),
        "group {group}: {r:?} != {want:?}"
    );
}

/// `n` empty groups side by side in a 1000 x 800 container.
fn row(n: usize) -> EditorGroups<char> {
    let mut g = EditorGroups::new();
    for _ in 1..n {
        g.add_group(g.len() - 1, Right, Auto);
    }
    g.layout(1000., 800.);
    g
}

/// One tab per group: a, b, c, ...
fn row_with_tabs(n: usize) -> EditorGroups<char> {
    let mut g = row(n);
    for (i, d) in ('a'..).take(n).enumerate() {
        g.open(d, Pinned, Some(i));
    }
    g
}

#[test]
fn the_existing_flat_behaviour_is_unchanged() {
    let mut g: EditorGroups<char> = EditorGroups::new();
    assert_eq!(g.sizes(), &[1.0]);
    g.split_right();
    assert_eq!(g.sizes(), &[0.5, 0.5]);
    g.split_right();
    let third = 1. / 3.;
    assert!(g.sizes().iter().all(|s| (s - third).abs() < 1e-5));
    g.resize(0, 0.1);
    assert!((g.sizes()[0] - (third + 0.1)).abs() < 1e-5);
    assert!((g.sizes()[1] - (third - 0.1)).abs() < 1e-5);
    g.even_sizes();
    assert!(g.sizes().iter().all(|s| (s - third).abs() < 1e-5));
    g.split_left();
    assert_eq!(g.len(), 4);
    assert!(g.sizes().iter().all(|s| (s - 0.25).abs() < 1e-5));
}

#[test]
fn groups_stay_in_appearance_order_after_a_nested_add() {
    let mut g = row(2);
    let at = g.add_group(1, Down, Auto);
    assert_eq!(at, 2);
    assert_eq!(ids(&g), vec![1, 2, 3]);
    assert_rect(&g, 0, (0., 0., 500., 800.));
    assert_rect(&g, 1, (500., 0., 500., 400.));
    assert_rect(&g, 2, (500., 400., 500., 400.));
    // A group left of the whole row goes first and the active group follows its id.
    let mut h = row(2);
    h.focus_group(1);
    let new = h.add_group(0, Left, Auto);
    assert_eq!(new, 0);
    assert_eq!(h.active_index(), 2);
    assert_eq!(ids(&h), vec![3, 1, 2]);
}

#[test]
fn splitting_down_copies_the_active_doc_into_the_new_group_and_activates_it() {
    let mut g = EditorGroups::new();
    g.open('a', Pinned, None);
    g.layout(1000., 800.);
    let at = g.split(0, Down, Auto, Some('a'));
    assert_eq!(at, 1);
    assert_eq!(show(&g), "[*a] >[*a]");
    assert_eq!(g.grid().axis(), Axis::Vertical);
    assert_rect(&g, 1, (0., 400., 1000., 400.));
    assert!(!g.groups()[1].tabs()[0].preview);
}

#[test]
fn split_without_a_copy_leaves_the_new_group_empty() {
    let mut g = EditorGroups::new();
    g.open('a', Pinned, None);
    let at = g.split(0, Right, Auto, None);
    assert_eq!(show(&g), "[*a] >[]");
    assert_eq!(at, 1);
}

fn two_groups(first: &[char], second: &[char]) -> EditorGroups<char> {
    let mut g = row(2);
    for d in first {
        g.open(*d, Pinned, Some(0));
    }
    for d in second {
        g.open(*d, Pinned, Some(1));
    }
    g
}

#[test]
fn merging_moves_the_tabs_to_the_end_of_the_target_and_removes_the_source() {
    let mut g = two_groups(&['a', 'b'], &['c', 'd']);
    let arrived = g.merge_group(1, 0);
    assert_eq!(arrived, vec!['c', 'd']);
    assert_eq!(g.len(), 1);
    assert_eq!(
        g.groups()[0]
            .tabs()
            .iter()
            .map(|t| t.doc)
            .collect::<String>(),
        "abcd"
    );
    assert_eq!(g.sizes(), &[1.0]);
    assert_eq!(g.merge_group(0, 0), Vec::<char>::new());
}

#[test]
fn merging_moves_a_tab_the_target_already_has_to_the_merge_position_unless_it_is_pinned() {
    // Bundle `mergeGroup`: `r.contains(u) && (r.isSticky(u) || preserveExistingIndex) ||
    // (m = c, c++)`: a duplicate that is not pinned takes the next merge index.
    let mut g = two_groups(&['a', 'b', 'c'], &['a', 'd']);
    let arrived = g.merge_group(1, 0);
    assert_eq!(arrived, vec!['a', 'd']);
    assert_eq!(docs(&g, 0), "bcad");
    // A pinned duplicate stays where it is.
    let mut g = two_groups(&['a', 'b', 'c'], &['a', 'd']);
    g.stick(0, 'a');
    g.merge_group(1, 0);
    assert_eq!(docs(&g, 0), "abcd");
}

fn docs(g: &EditorGroups<char>, group: usize) -> String {
    g.groups()[group].tabs().iter().map(|t| t.doc).collect()
}
#[test]
fn merging_activates_the_moved_tab_only_when_the_source_group_was_the_active_one() {
    // Bundle `mergeGroup`: `inactive = !source.isActive(editor) || activeGroup !== source`.
    // The source's active tab arrives but the target keeps its own: group 0 is active.
    let mut g = two_groups(&['a', 'b'], &['c', 'd']);
    g.activate(0, 0);
    g.merge_group(1, 0);
    assert_eq!(g.groups()[0].active_doc(), Some('a'));
    // The source group is the active one: its active tab shows, even if the target had it.
    let mut g = two_groups(&['a', 'b'], &['c', 'd']);
    assert_eq!(g.active_index(), 1);
    g.merge_group(1, 0);
    assert_eq!(g.groups()[0].active_doc(), Some('d'));
    let mut g = two_groups(&['a', 'b'], &['c', 'a']);
    g.activate(0, 1);
    g.activate(1, 1);
    g.merge_group(1, 0);
    assert_eq!(g.groups()[0].active_doc(), Some('a'));
    // A source that is not active and whose active tab is one the target has: target keeps.
    let mut g = two_groups(&['a', 'b'], &['c', 'a']);
    g.activate(0, 1);
    g.merge_group(1, 0);
    assert_eq!(g.groups()[0].active_doc(), Some('b'));
    // The merge activates the target group when the source group was the active one.
    let mut g = two_groups(&['a'], &['b']);
    assert_eq!(g.active_index(), 1);
    g.merge_group(1, 0);
    assert_eq!(g.active_index(), 0);
    let mut g = two_groups(&['a'], &['b']);
    g.focus_group(0);
    g.merge_group(1, 0);
    assert_eq!(g.active_index(), 0);
}
#[test]
fn merge_all_collapses_the_grid_to_one_group_holding_every_tab() {
    let mut g = row_with_tabs(3);
    // Most recently active first: c's group, then b's, then a's.
    g.focus_group(0);
    g.merge_all(0);
    assert_eq!(g.len(), 1);
    // The active group's visible tab stays (`inactive: true` for the others' tabs).
    assert_eq!(show(&g), ">[*a c b]");
    assert_eq!(g.sizes(), &[1.0]);
    // Merging into a later group appends the others in recency order.
    let mut h = row_with_tabs(3);
    h.focus_group(0);
    h.focus_group(1);
    h.merge_all(1);
    assert_eq!(show(&h), ">[*b a c]");
}
#[test]
fn removing_the_active_group_activates_the_most_recently_active_one() {
    let mut g = row_with_tabs(3);
    g.focus_group(0);
    g.focus_group(2);
    g.focus_group(1);
    // Recency: group 1, then 2, then 0.
    g.close_group(1);
    assert_eq!(g.len(), 2);
    assert_eq!(g.active_index(), 1);
    assert_eq!(g.active_doc(), Some('c'));
}

#[test]
fn closing_a_group_in_a_two_dimensional_grid_flattens_the_branch() {
    let mut g = row(2);
    g.add_group(1, Down, Auto);
    assert_eq!(g.get_layout().groups.len(), 2);
    assert!(g.get_layout().groups[1].groups.is_some());
    g.close_group(2);
    assert_eq!(g.len(), 2);
    let layout = g.get_layout();
    assert_eq!(layout.groups.len(), 2);
    assert!(layout.groups.iter().all(|e| e.groups.is_none()));
    assert_rect(&g, 1, (500., 0., 500., 800.));
}

#[test]
fn find_group_prefers_the_most_recently_active_neighbour() {
    let mut g = row(2);
    g.add_group(1, Down, Auto); // H[g1, V(g2, g3)]
    g.focus_group(2);
    g.focus_group(0);
    assert_eq!(g.find_group(0, Right, false), Some(2));
    g.focus_group(1);
    g.focus_group(0);
    assert_eq!(g.find_group(0, Right, false), Some(1));
    assert_eq!(g.find_group(1, Left, false), Some(0));
    assert_eq!(g.find_group(0, Left, false), None);
    assert_eq!(g.find_group(0, Left, true), Some(1));
    assert_eq!(g.find_group(9, Left, true), None);
}

#[test]
fn move_group_keeps_its_tabs_and_changes_its_place() {
    let mut g = row_with_tabs(3);
    let at = g.move_group(0, 2, Right, Auto);
    assert_eq!(at, 2);
    // The active group stays the one it was (c's).
    assert_eq!(show(&g), "[*b] >[*c] [*a]");
    assert_eq!(ids(&g), vec![2, 3, 1]);
    // Into a column under a group: a nested branch.
    let mut h = row_with_tabs(3);
    let at = h.move_group(0, 2, Down, Auto);
    assert_eq!(ids(&h), vec![2, 3, 1]);
    assert_eq!(at, 2);
    assert_rect(&h, 1, (500., 0., 500., 400.));
    assert_rect(&h, 2, (500., 400., 500., 400.));
}

#[test]
fn copy_group_duplicates_the_tabs_in_a_new_group() {
    let mut g = EditorGroups::new();
    g.open('a', Pinned, None);
    g.open('b', Pinned, None);
    g.layout(1000., 800.);
    let at = g.copy_group(0, 0, Right, Auto);
    assert_eq!(at, 1);
    assert_eq!(show(&g), ">[a *b] [a *b]");
    assert_rect(&g, 1, (500., 0., 500., 800.));
}

#[test]
fn arrange_maximize_expand_distribute_delegate_to_the_grid() {
    let mut g = row(3);
    g.arrange(Arrange::Maximize, 1);
    assert!(g.is_maximized() && g.is_group_maximized(1) && !g.is_group_maximized(0));
    assert_rect(&g, 1, (0., 0., 1000., 800.));
    assert_eq!(g.rect_of(0), None);
    g.toggle_maximize(1);
    assert!(!g.is_maximized());
    assert_rect(&g, 0, (0., 0., 333.3, 800.));
    g.arrange(Arrange::Expand, 1);
    assert!(g.is_group_expanded(1) && !g.is_group_expanded(0));
    assert_rect(&g, 1, (220., 0., 560., 800.));
    g.toggle_expand(1);
    assert!(!g.is_group_expanded(1));
    assert_rect(&g, 1, (333.3, 0., 333.3, 800.));
    g.toggle_expand(1);
    assert!(g.is_group_expanded(1));
    g.arrange(Arrange::Distribute, 0);
    assert!(!g.is_group_expanded(1));
    // One group: nothing to arrange.
    let mut one: EditorGroups<char> = EditorGroups::new();
    one.arrange(Arrange::Maximize, 0);
    assert!(!one.is_maximized());
}

#[test]
fn a_group_added_while_the_reference_is_expanded_is_expanded_too() {
    let mut g = row(2);
    g.arrange(Arrange::Expand, 0);
    let at = g.add_group(0, Right, Auto);
    assert!(g.is_group_expanded(at));
    assert!(!g.is_group_expanded(0));
    assert_rect(&g, at, (220., 0., 560., 800.));
}

fn layout_of(json: &str) -> Layout {
    serde_json::from_str(json).unwrap()
}

#[test]
fn apply_layout_with_fewer_groups_merges_the_extras_into_the_last_kept_group() {
    let mut g = row_with_tabs(4);
    let merged = g.apply_layout(&layout_of(r#"{"orientation":0,"groups":[{},{}]}"#));
    assert_eq!(
        merged,
        vec![(GroupId(3), GroupId(2)), (GroupId(4), GroupId(2))]
    );
    assert_eq!(g.len(), 2);
    assert_eq!(
        g.groups()[0]
            .tabs()
            .iter()
            .map(|t| t.doc)
            .collect::<String>(),
        "a"
    );
    assert_eq!(
        g.groups()[1]
            .tabs()
            .iter()
            .map(|t| t.doc)
            .collect::<String>(),
        "bcd"
    );
    assert_rect(&g, 1, (500., 0., 500., 800.));
}

#[test]
fn apply_layout_with_more_groups_creates_empty_ones() {
    let mut g = EditorGroups::new();
    g.open('a', Pinned, None);
    g.layout(1000., 800.);
    let merged = g.apply_layout(&layout_of(
        r#"{"orientation":1,"groups":[{"groups":[{},{}]},{}]}"#,
    ));
    assert!(merged.is_empty());
    assert_eq!(show(&g), ">[*a] [] []");
    assert_eq!(ids(&g), vec![1, 2, 3]);
    assert_eq!(g.grid().axis(), Axis::Vertical);
    assert_rect(&g, 0, (0., 0., 500., 400.));
    assert_rect(&g, 2, (0., 400., 1000., 400.));
}

#[test]
fn apply_layout_keeps_the_active_group_when_it_survives() {
    let mut g = row_with_tabs(3);
    g.focus_group(1);
    g.apply_layout(&layout_of(r#"{"orientation":1,"groups":[{},{},{}]}"#));
    assert_eq!(g.active_index(), 1);
    assert_eq!(g.active_doc(), Some('b'));
    g.focus_group(0);
    g.apply_layout(&layout_of(r#"{"orientation":0,"groups":[{},{}]}"#));
    assert_eq!(g.active_index(), 0);
    assert_eq!(g.active_doc(), Some('a'));
    // Its group merged away: the group it merged into is active.
    let mut h = row_with_tabs(3);
    h.focus_group(2);
    h.apply_layout(&layout_of(r#"{"orientation":0,"groups":[{},{}]}"#));
    assert_eq!(h.active_index(), 1);
}

#[test]
fn get_layout_then_apply_layout_is_the_identity() {
    let mut g = row_with_tabs(3);
    g.add_group(2, Down, Auto);
    g.drag_sash(&[], 0, 100.);
    let before = g.get_layout();
    let order = ids(&g);
    let shown = show(&g);
    g.apply_layout(&before);
    assert_eq!(g.get_layout(), before);
    assert_eq!(ids(&g), order);
    assert_eq!(show(&g), shown);
}

#[test]
fn set_orientation_flips_two_columns_into_two_rows() {
    let mut g = row(2);
    g.set_orientation(Axis::Vertical);
    assert_rect(&g, 0, (0., 0., 1000., 400.));
    assert_rect(&g, 1, (0., 400., 1000., 400.));
    g.set_orientation(Axis::Horizontal);
    assert_rect(&g, 1, (500., 0., 500., 800.));
}

#[test]
fn activating_a_group_leaves_maximize_first() {
    // `doSetGroupActive` -> `doRestoreGroup`: `hasMaximizedGroup() && !isGroupMaximized(e) &&
    // unmaximizeGroup()`.
    let mut g = row(2);
    g.arrange(Arrange::Maximize, 0);
    assert!(g.is_maximized());
    g.focus_group(1);
    assert!(!g.is_maximized());
    assert!(g.rect_of(1).is_some_and(|r| r.w > 0.));
    // Activating the maximized group itself keeps it maximized.
    g.arrange(Arrange::Maximize, 1);
    g.focus_group(1);
    assert!(g.is_maximized());
    // Every way of activating counts: clicking a tab, opening in a group, cycling.
    let mut h = row_with_tabs(2);
    h.arrange(Arrange::Maximize, 0);
    assert_eq!(h.active_index(), 0, "maximize focuses the group");
    h.activate(1, 0);
    assert!(!h.is_maximized());
    h.arrange(Arrange::Maximize, 1);
    h.open('z', Pinned, Some(0));
    assert!(!h.is_maximized());
}

#[test]
fn activating_a_group_at_its_minimum_expands_it() {
    // `doRestoreGroup`: a group at its minimum width or height is expanded.
    let mut g = row(3);
    g.arrange(Arrange::Expand, 0);
    assert_rect(&g, 1, (560., 0., 220., 800.));
    g.focus_group(1);
    assert!(g.is_group_expanded(1));
    assert_rect(&g, 1, (220., 0., 560., 800.));
}

#[test]
fn a_group_at_its_minimum_on_a_wide_editor_does_not_re_equalise_the_row() {
    let mut g = row(2);
    g.layout(5000., 800.);
    g.drag_sash(&[], 0, 2280.);
    assert_rect(&g, 1, (4780., 0., 220., 800.));
    let before = g.rect_of(1).unwrap();
    g.add_group(0, Right, Auto);
    assert_eq!(g.len(), 3);
    assert!(
        near(g.rect_of(2).unwrap().w, before.w),
        "the 220 px group keeps its size"
    );
}

#[test]
fn closing_a_group_follows_the_configured_split_sizing() {
    use nv_workspace::Sizing;
    let mut g = row(3);
    g.drag_sash(&[], 0, 100.);
    g.set_split_sizing(Sizing::Distribute);
    g.close_group(1);
    let w = g.rect_of(0).unwrap().w;
    assert!(
        near(w, g.rect_of(1).unwrap().w),
        "distribute equalises the rest"
    );
}

/// `doRestoreGroup` runs for the group that becomes active when the active one closes.
#[test]
fn closing_the_active_group_expands_the_next_one_when_it_is_at_its_minimum() {
    // `Split` sizing gives the closed space to the last group, so only the restore can widen
    // group 1.
    let mut g = row(3);
    g.set_split_sizing(nv_workspace::Sizing::Split);
    g.focus_group(1);
    g.focus_group(0);
    g.drag_sash(&[], 0, 300.);
    assert_rect(&g, 1, (560., 0., 220., 800.));
    // Group 0 is active, group 1 the most recent other one and at its minimum; the closed
    // group's space goes to the last group, so group 1 stays at 220 unless it is restored.
    g.close_group(0);
    assert_eq!(g.len(), 2);
    assert_eq!(g.active_index(), 0);
    assert!(g.rect_of(0).unwrap().w > 220.5, "{:?}", g.rect_of(0));
}

/// A saved layout without the groups that have nothing to save keeps the rest of the tree:
/// one leaf per remaining group, the others collapsed.
#[test]
fn a_layout_without_some_groups_keeps_the_rest_of_the_tree() {
    use nv_workspace::grid::leaf_count;
    let mut g = row(3);
    g.add_group(2, Down, Auto);
    g.layout(1000., 800.);
    assert_eq!(leaf_count(&g.get_layout()), 4);
    let skip = [g.groups()[1].id, g.groups()[3].id];
    let layout = g.layout_without(&skip);
    assert_eq!(leaf_count(&layout), 2);
    assert_eq!(g.len(), 4, "the live groups are untouched");
    assert_eq!(leaf_count(&g.get_layout()), 4);
}
