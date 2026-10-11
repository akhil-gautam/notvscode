use nv_workspace::{EditorGroups, OpenMode::*};

/// Tabs of every group: `[a *b ~c]` = active `*`, preview `~`; the active group is marked `>`.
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
                    let mut s = String::new();
                    if group.active_index() == Some(i) {
                        s.push('*');
                    }
                    if t.preview {
                        s.push('~');
                    }
                    s.push(t.doc);
                    s
                })
                .collect();
            let mark = if gi == g.active_index() { ">" } else { "" };
            format!("{mark}[{}]", tabs.join(" "))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn assert_sizes(g: &EditorGroups<char>, want: &[f32]) {
    let got = g.sizes();
    assert!(
        got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-5),
        "{got:?} != {want:?}"
    );
}

#[test]
fn preview_tabs_are_replaced_and_pinned_by_a_pinned_open() {
    let mut g = EditorGroups::new();
    assert_eq!(g.open('a', Pinned, None), None);
    assert_eq!(g.open('b', Preview, None), None);
    assert_eq!(show(&g), ">[a *~b]");
    // The next preview replaces the preview tab in place.
    assert_eq!(g.open('c', Preview, None), Some('b'));
    assert_eq!(show(&g), ">[a *~c]");
    // Opening an open preview doc pinned pins it.
    g.open('c', Pinned, None);
    assert_eq!(show(&g), ">[a *c]");
    // New tabs open right of the active one.
    g.activate(0, 0);
    g.open('d', Pinned, None);
    assert_eq!(show(&g), ">[a *d c]");
    g.open('e', Preview, None);
    g.pin('e');
    assert_eq!(show(&g), ">[a d *e c]");
}

/// VS Code `openEditor`: a preview open goes right of the active tab, closing the old
/// preview wherever it is (the probe gave `[*~x a]`).
#[test]
fn a_preview_open_replaces_an_inactive_preview_right_of_the_active_tab() {
    let mut g = EditorGroups::new();
    g.open('p', Preview, None);
    g.open('a', Pinned, None);
    assert_eq!(show(&g), ">[~p *a]");
    assert_eq!(g.open('x', Preview, None), Some('p'));
    assert_eq!(show(&g), ">[a *~x]");
    // A preview already right of the active tab is replaced in place.
    g.open('b', Pinned, None);
    g.activate(0, 0);
    assert_eq!(show(&g), ">[*a ~x b]");
    assert_eq!(g.open('y', Preview, None), Some('x'));
    assert_eq!(show(&g), ">[a *~y b]");
    // A preview further right comes back next to the active tab.
    g.open('c', Pinned, None);
    g.activate(0, 2);
    assert_eq!(g.open('q', Preview, None), Some('y'));
    g.activate(0, 0);
    assert_eq!(show(&g), ">[*a c ~q b]");
    assert_eq!(g.open('z', Preview, None), Some('q'));
    assert_eq!(show(&g), ">[a *~z c b]");
    // The replaced preview leaves the MRU: closing the active tab goes back to `a`.
    g.close(0, 'z');
    assert_eq!(show(&g), ">[*a c b]");
}

#[test]
fn closing_the_active_tab_activates_the_most_recently_used() {
    let mut g = EditorGroups::new();
    for d in ['a', 'b', 'c', 'd'] {
        g.open(d, Pinned, None);
    }
    g.activate(0, 0);
    g.activate(0, 2);
    assert_eq!(show(&g), ">[a b *c d]");
    assert!(g.close(0, 'c'));
    assert_eq!(show(&g), ">[*a b d]");
    // Closing an inactive tab keeps the active one.
    g.close(0, 'b');
    assert_eq!(show(&g), ">[*a d]");
    g.close(0, 'a');
    assert_eq!(show(&g), ">[*d]");
    g.close(0, 'd');
    assert_eq!(show(&g), ">[]");
    assert!(!g.close(0, 'z'));
}

#[test]
fn split_focus_and_empty_groups_closing() {
    let mut g = EditorGroups::new();
    g.open('a', Preview, None);
    assert_eq!(g.split_right(), 1);
    assert_eq!(show(&g), "[*~a] >[*a]");
    assert_eq!(g.sizes(), &[0.5, 0.5]);
    g.open('b', Pinned, None);
    assert_eq!(show(&g), "[*~a] >[a *b]");
    // Cmd+1 focuses group 1; Cmd+3 creates an empty third group; Cmd+5 does nothing.
    assert!(g.focus_group(0));
    assert_eq!(g.active_doc(), Some('a'));
    assert!(g.focus_group(2));
    assert_eq!(show(&g), "[*~a] [a *b] >[]");
    assert!(!g.focus_group(4));
    // `workbench.editor.splitSizing: "auto"`: equal groups stay equal.
    assert_sizes(&g, &[1. / 3., 1. / 3., 1. / 3.]);
    // Closing the last tab of a group closes the group; the last group stays.
    g.close(0, 'a');
    assert_eq!(g.len(), 2);
    assert_sizes(&g, &[0.5, 0.5]);
    assert_eq!(g.close_group(0), vec!['a', 'b']);
    assert_eq!(show(&g), ">[]");
    assert_eq!(g.sizes(), &[1.0]);
    assert!(g.close_group(0).is_empty());
    assert_eq!(g.len(), 1);
}

#[test]
fn moving_tabs_within_and_between_groups() {
    let mut g = EditorGroups::new();
    for d in ['a', 'b', 'c'] {
        g.open(d, Pinned, None);
    }
    g.move_tab(0, 0, 2);
    assert_eq!(show(&g), ">[b *c a]");
    // Ctrl+Cmd+Right with no next group creates one.
    g.move_active_to_next_group();
    assert_eq!(show(&g), "[*b a] >[*c]");
    g.move_to_group('a', 0, 1, Some(0));
    assert_eq!(show(&g), "[*b] >[*a c]");
    // Moving the only tab out closes the source group.
    g.move_to_group('b', 0, 1, None);
    assert_eq!(show(&g), ">[a *b c]");
    // A lone tab in the last group moves into a new group and its old group closes, as
    // in VS Code (`findGroup(NEXT)` is none, so `addGroup`).
    let mut single = EditorGroups::new();
    single.open('x', Pinned, None);
    let before = single.groups()[0].id;
    single.move_active_to_next_group();
    assert_eq!(show(&single), ">[*x]");
    assert_ne!(single.groups()[0].id, before);
    assert_eq!(single.sizes(), &[1.0]);
}

/// Close Other Editors for a doc the group does not show changes nothing (it closed
/// every tab and left an empty group behind); a click on a tab that does not exist does
/// not focus its group.
#[test]
fn close_and_activate_ignore_what_is_not_there() {
    let mut g = EditorGroups::new();
    g.open('a', Pinned, None);
    g.open('b', Pinned, None);
    g.split_right();
    g.open('c', Pinned, None);
    assert_eq!(show(&g), "[a *b] >[b *c]");
    assert!(!g.close(0, 'z'));
    assert_eq!(show(&g), "[a *b] >[b *c]");
    g.activate(0, 5);
    assert_eq!(show(&g), "[a *b] >[b *c]");
    g.activate(7, 0);
    assert_eq!(show(&g), "[a *b] >[b *c]");
    assert!(g.close(0, 'b'));
    assert_eq!(show(&g), "[*a] >[b *c]");
}

#[test]
fn next_and_previous_editor_cross_groups_and_wrap() {
    let mut g = EditorGroups::new();
    g.open('a', Pinned, None);
    g.open('b', Pinned, None);
    g.split_right();
    g.open('c', Pinned, None);
    assert_eq!(show(&g), "[a *b] >[b *c]");
    // Each group keeps its own active tab.
    g.cycle_editor(true);
    assert_eq!(show(&g), ">[*a b] [b *c]");
    g.cycle_editor(true);
    assert_eq!(show(&g), ">[a *b] [b *c]");
    g.cycle_editor(false);
    g.cycle_editor(false);
    assert_eq!(show(&g), "[*a b] >[b *c]");
    assert!(g.is_open('c'));
    assert!(!g.is_open('z'));
}

#[test]
fn resizing_keeps_a_minimum_and_can_even_out() {
    let mut g: EditorGroups<char> = EditorGroups::new();
    g.split_right();
    g.resize(0, 0.3);
    assert!((g.sizes()[0] - 0.8).abs() < 1e-6);
    g.resize(0, 1.0);
    assert!((g.sizes()[1] - 0.05).abs() < 1e-6);
    g.resize(1, 0.1);
    g.even_sizes();
    assert_eq!(g.sizes(), &[0.5, 0.5]);
}

#[test]
fn split_moving_keeps_each_document_in_one_group() {
    let mut g = EditorGroups::new();
    g.open('a', Pinned, None);
    g.open('b', Pinned, None);
    assert_eq!(g.split_right_moving(), 1);
    assert_eq!(show(&g), "[*a] >[*b]");
    assert_eq!(g.sizes(), &[0.5, 0.5]);
    // The only tab of a group stays; the new group starts empty. Equal groups stay equal.
    assert_eq!(g.split_right_moving(), 2);
    assert_eq!(show(&g), "[*a] [*b] >[]");
    assert_sizes(&g, &[1. / 3., 1. / 3., 1. / 3.]);
    // Uneven groups: the new group takes half of the one it splits (VS Code halves it).
    g.resize(0, 0.1);
    g.focus_group(0);
    g.open('c', Pinned, None);
    g.split_right_moving();
    assert_eq!(show(&g), "[*a] >[*c] [*b] []");
    let third = 1. / 3.;
    assert_sizes(
        &g,
        &[(third + 0.1) / 2., (third + 0.1) / 2., third - 0.1, third],
    );
    let mut empty: EditorGroups<char> = EditorGroups::new();
    empty.split_right_moving();
    assert_eq!(show(&empty), "[] >[]");
}

/// Every size is finite, at least the minimum (or an even share when the row cannot give
/// every group the minimum), and the sizes fill the row.
fn assert_sane_sizes(g: &EditorGroups<char>) {
    let sizes = g.sizes();
    let floor = nv_workspace::MIN_GROUP_FRACTION.min(1.0 / sizes.len() as f32) - 1e-4;
    assert!(
        sizes.iter().all(|s| s.is_finite() && *s >= floor),
        "{sizes:?}"
    );
    let sum: f32 = sizes.iter().sum();
    assert!((sum - 1.0).abs() < 1e-4, "{sizes:?} sums to {sum}");
}

/// The probe: five splits off the last group, then a drag of the sash between the two
/// smallest groups, panicked with "min > max" in `f32::clamp`.
#[test]
fn resizing_tiny_groups_never_panics() {
    let mut g: EditorGroups<char> = EditorGroups::new();
    for _ in 0..5 {
        g.split_right();
    }
    g.resize(4, 0.01);
    assert_sane_sizes(&g);
    for delta in [
        0.01,
        -0.01,
        1.0,
        -1.0,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ] {
        for sash in 0..g.len() {
            g.resize(sash, delta);
            assert_sane_sizes(&g);
        }
    }
    // Uneven sizes: drag the first group wide, then keep splitting the narrow ones.
    let mut g: EditorGroups<char> = EditorGroups::new();
    g.split_right();
    g.resize(0, 0.45);
    for _ in 0..8 {
        g.split_right();
        assert_sane_sizes(&g);
        let last = g.len() - 2;
        g.resize(last, 0.001);
        g.resize(last, f32::NAN);
        assert_sane_sizes(&g);
    }
    // More groups than the minimum allows.
    let mut g: EditorGroups<char> = EditorGroups::new();
    for _ in 0..30 {
        g.split_right();
    }
    for sash in 0..g.len() {
        g.resize(sash, 0.5);
        assert_sane_sizes(&g);
    }
}

/// VS Code's splitview with `splitSizing: "auto"`: when every group has the same size
/// (within 2px), adding or removing one distributes the row evenly again; otherwise the
/// new group takes half of the group it splits and a removed group's share goes to its
/// neighbour (the probe gave `[0.5, 0.25, 0.25]` and `[2/3, 1/3]`).
#[test]
fn equal_groups_stay_equal_when_splitting_and_closing() {
    let mut g: EditorGroups<char> = EditorGroups::new();
    g.split_right();
    g.split_right();
    assert_sizes(&g, &[1. / 3., 1. / 3., 1. / 3.]);
    g.split_right();
    assert_sizes(&g, &[0.25, 0.25, 0.25, 0.25]);
    // Removing the middle of equal groups: the rest are equal again.
    g.close_group(1);
    assert_sizes(&g, &[1. / 3., 1. / 3., 1. / 3.]);
    g.close_group(1);
    assert_sizes(&g, &[0.5, 0.5]);
    // Uneven groups: split halves the active group, close gives the share to the left
    // neighbour (the right one for the first group): `splitSizing: "auto"`.
    g.resize(0, 0.1);
    assert_sizes(&g, &[0.6, 0.4]);
    g.focus_group(0);
    g.split_right();
    assert_sizes(&g, &[0.3, 0.3, 0.4]);
    g.close_group(2);
    assert_sizes(&g, &[0.3, 0.7]);
    g.split_right();
    g.resize(0, 0.1);
    assert_sizes(&g, &[0.4, 0.25, 0.35]);
    g.close_group(0);
    assert_sizes(&g, &[0.65, 0.35]);
}

/// VS Code `doRemoveEmptyGroup`: closing the active group focuses the most recently active
/// other group, not its neighbour (the probe gave group 1).
#[test]
fn closing_the_active_group_focuses_the_most_recently_active_group() {
    let mut g = EditorGroups::new();
    g.open('a', Pinned, None);
    g.split_right();
    g.open('b', Pinned, None);
    g.split_right();
    g.open('c', Pinned, None);
    g.close(1, 'a');
    g.close(2, 'b');
    assert_eq!(show(&g), "[*a] [*b] >[*c]");
    g.focus_group(0);
    g.focus_group(2);
    g.close(2, 'c');
    assert_eq!(show(&g), ">[*a] [*b]");
    // Tab clicks, opens and moves count as activation too.
    g.split_right();
    assert_eq!(show(&g), "[*a] >[*a] [*b]");
    g.activate(2, 0);
    g.open('d', Pinned, Some(0));
    g.move_active_to_next_group();
    assert_eq!(show(&g), "[*a] >[a *d] [*b]");
    assert_eq!(g.close_group(1), vec!['a', 'd']);
    assert_eq!(show(&g), ">[*a] [*b]");
    // Closing a group that is not active keeps the active one.
    g.focus_group(0);
    g.focus_group(1);
    g.close_group(0);
    assert_eq!(show(&g), ">[*b]");
}

/// VS Code's `doMoveEditorAcrossGroups` opens the moved editor with `pinned: true` ("always
/// pin moved editor"): a moved preview arrives pinned and the target's preview stays, so a
/// group still never holds two previews.
#[test]
fn a_moved_editor_arrives_pinned_and_the_targets_preview_stays() {
    let mut g = EditorGroups::new();
    g.open('p', Preview, None);
    g.split_right();
    g.open('a', Pinned, None);
    g.open('x', Preview, None);
    g.focus_group(0);
    g.open('q', Pinned, None);
    g.activate(0, 0);
    assert_eq!(show(&g), ">[*~p q] [p a *~x]");
    // `split_right` showed `p` in both groups; move the right one's copy out first.
    g.close(1, 'p');
    assert_eq!(show(&g), ">[*~p q] [a *~x]");
    g.move_to_group('p', 0, 1, None);
    assert_eq!(show(&g), "[*q] >[a ~x *p]");
    g.move_to_group('q', 0, 1, Some(0));
    assert_eq!(show(&g), ">[*q a ~x p]");
    // At a dropped position.
    g.split_right();
    g.open('z', Preview, None);
    assert_eq!(show(&g), "[*q a ~x p] >[q *~z]");
    g.move_to_group('z', 1, 0, Some(3));
    assert_eq!(show(&g), ">[q a ~x *z p] [*q]");
    let previews = |g: &EditorGroups<char>| {
        g.groups()
            .iter()
            .map(|gr| gr.tabs().iter().filter(|t| t.preview).count())
            .max()
    };
    assert_eq!(previews(&g), Some(1));
}

/// One group's tabs as `^c a b`: `^` marks the sticky (pinned) tabs.
fn sticky_row(g: &EditorGroups<char>, group: usize) -> String {
    let grp = &g.groups()[group];
    grp.tabs()
        .iter()
        .enumerate()
        .map(|(i, t)| format!("{}{}", if grp.is_sticky(i) { "^" } else { "" }, t.doc))
        .collect::<Vec<_>>()
        .join(" ")
}

fn abc() -> EditorGroups<char> {
    let mut g = EditorGroups::new();
    for d in ['a', 'b', 'c'] {
        g.open(d, Pinned, None);
    }
    g
}

#[test]
fn a_pinned_tab_moves_to_the_end_of_the_pinned_region() {
    let mut g = abc();
    g.stick(0, 'c');
    assert_eq!(sticky_row(&g, 0), "^c a b");
    g.stick(0, 'b');
    assert_eq!(sticky_row(&g, 0), "^c ^b a");
    assert_eq!(g.groups()[0].sticky_count(), 2);
    // Pinning a pinned tab changes nothing.
    g.stick(0, 'c');
    assert_eq!(sticky_row(&g, 0), "^c ^b a");
}

#[test]
fn an_unpinned_tab_becomes_the_first_unpinned_one() {
    let mut g = abc();
    g.stick(0, 'c');
    g.stick(0, 'b');
    g.unstick(0, 'c');
    assert_eq!(sticky_row(&g, 0), "^b c a");
    g.unstick(0, 'a');
    assert_eq!(sticky_row(&g, 0), "^b c a", "an unpinned tab stays");
}

#[test]
fn pinning_keeps_the_active_tab_and_makes_a_preview_permanent() {
    let mut g = EditorGroups::new();
    g.open('a', Pinned, None);
    g.open('b', Preview, None);
    g.stick(0, 'b');
    assert_eq!(sticky_row(&g, 0), "^b a");
    assert!(!g.groups()[0].tabs()[0].preview);
    assert_eq!(g.active_doc(), Some('b'));
    assert_eq!(g.groups()[0].active_index(), Some(0));
}

/// `EditorGroupModel.moveEditor`: a tab dragged into the pinned region is pinned, and a
/// pinned tab dragged out of it is unpinned.
#[test]
fn a_tab_dragged_into_the_pinned_region_is_pinned_and_one_dragged_out_is_unpinned() {
    let mut g = abc();
    g.open('d', Pinned, None);
    g.stick(0, 'c');
    g.stick(0, 'b');
    assert_eq!(sticky_row(&g, 0), "^c ^b a d");
    // d to the front: pinned.
    g.move_tab(0, 3, 0);
    assert_eq!(sticky_row(&g, 0), "^d ^c ^b a");
    assert_eq!(g.groups()[0].sticky_count(), 3);
    // A pinned tab moved within the region stays pinned.
    g.move_tab(0, 0, 2);
    assert_eq!(sticky_row(&g, 0), "^c ^b ^d a");
    // Out of it: unpinned.
    g.move_tab(0, 0, 3);
    assert_eq!(sticky_row(&g, 0), "^b ^d a c");
    assert_eq!(g.groups()[0].sticky_count(), 2);
    // An unpinned tab moved within the unpinned ones stays unpinned.
    g.move_tab(0, 2, 3);
    assert_eq!(sticky_row(&g, 0), "^b ^d c a");
    // Dropped on the first unpinned slot it stays unpinned (VS Code's `sticky` is the index of
    // the last pinned tab, so only a slot inside the region pins).
    g.move_tab(0, 3, 2);
    assert_eq!(sticky_row(&g, 0), "^b ^d a c");
    assert_eq!(g.groups()[0].sticky_count(), 2);
    // Dropped on the last pinned slot it is pinned.
    g.move_tab(0, 2, 1);
    assert_eq!(sticky_row(&g, 0), "^b ^a ^d c");
    assert_eq!(g.groups()[0].sticky_count(), 3);
}

/// The unpinned tab one right of the region, moved left onto the region's first unpinned slot
/// (Move Editor Left), stays unpinned; a pinned tab moved right onto it is unpinned.
#[test]
fn moving_onto_the_first_unpinned_slot_changes_no_pin() {
    let mut g = abc();
    g.open('d', Pinned, None);
    g.stick(0, 'b');
    g.stick(0, 'a');
    assert_eq!(sticky_row(&g, 0), "^b ^a c d");
    g.move_tab(0, 3, 2);
    assert_eq!(sticky_row(&g, 0), "^b ^a d c");
    assert_eq!(g.groups()[0].sticky_count(), 2);
    g.move_tab(0, 1, 2);
    assert_eq!(sticky_row(&g, 0), "^b d a c");
    assert_eq!(g.groups()[0].sticky_count(), 1);
}

/// `doMoveEditorInsideGroup` pins the moved editor: a preview tab dragged into the pinned
/// region (or anywhere in its group) is permanent, and the next preview open leaves it alone.
#[test]
fn a_moved_preview_tab_is_pinned_for_good() {
    let mut g = EditorGroups::new();
    g.open('a', Pinned, None);
    g.open('b', Pinned, None);
    g.stick(0, 'a');
    g.open('p', Preview, None);
    assert_eq!(show(&g), ">[a b *~p]");
    g.move_tab(0, 2, 0);
    assert_eq!(sticky_row(&g, 0), "^p ^a b");
    assert!(g.groups()[0].tabs().iter().all(|t| !t.preview));
    assert_eq!(g.groups()[0].sticky_count(), 2);
    // A preview open now adds a tab; the pinned one survives and the region is unchanged.
    assert_eq!(g.open('q', Preview, None), None);
    assert_eq!(g.groups()[0].sticky_count(), 2);
    let docs: Vec<char> = g.groups()[0].tabs().iter().map(|t| t.doc).collect();
    assert!(docs.contains(&'p') && docs.contains(&'q'), "{docs:?}");
    assert!(g.groups()[0].is_sticky(g.groups()[0].index_of('p').unwrap()));
    // Moved within the unpinned tabs, a preview tab is permanent too.
    g.open('r', Preview, None);
    let r = g.groups()[0].index_of('r').unwrap();
    let first_unpinned = g.groups()[0].sticky_count();
    g.move_tab(
        0,
        r,
        if r == first_unpinned {
            r + 1
        } else {
            first_unpinned
        },
    );
    assert!(g.groups()[0].tabs().iter().all(|t| !t.preview));
}

/// A preview open never closes a pinned tab, even one wrongly marked preview, and keeps
/// `sticky` equal to the pinned tabs.
#[test]
fn a_preview_open_never_closes_a_pinned_tab() {
    let mut g = EditorGroups::new();
    g.open('a', Pinned, None);
    g.open('p', Preview, None);
    g.stick(0, 'a');
    g.open('q', Preview, None);
    assert_eq!(g.groups()[0].sticky_count(), 1);
    assert!(g.groups()[0].is_sticky(g.groups()[0].index_of('a').unwrap()));
}

/// A tab dropped from another group on a pinned slot is pinned, on any other it is not;
/// a pinned tab keeps its pin when it moves to another group.
#[test]
fn a_tab_dropped_on_a_pinned_slot_is_pinned_and_a_moved_pinned_tab_stays_pinned() {
    let mut g = abc();
    g.stick(0, 'c');
    g.stick(0, 'b');
    g.focus_group(1);
    g.open('d', Pinned, None);
    g.open('e', Pinned, None);
    g.open('f', Pinned, None);
    // Index 0 is a pinned slot.
    g.move_to_group('d', 1, 0, Some(0));
    assert_eq!(sticky_row(&g, 0), "^d ^c ^b a");
    // The first unpinned slot is not.
    g.move_to_group('e', 1, 0, Some(3));
    assert_eq!(sticky_row(&g, 0), "^d ^c ^b e a");
    // No index (Move to Next Group, Move Left/Right): a pinned tab stays pinned, at the end
    // of the pinned region; an unpinned one is placed as usual.
    g.stick(0, 'e');
    g.move_to_group('e', 0, 1, None);
    assert_eq!(sticky_row(&g, 1), "^e f");
    g.move_to_group('d', 0, 1, None);
    assert_eq!(sticky_row(&g, 1), "^e ^d f");
    g.move_to_group('a', 0, 1, None);
    assert_eq!(sticky_row(&g, 1), "^e ^d a f");
}

#[test]
fn closing_a_pinned_tab_shrinks_the_pinned_region() {
    let mut g = abc();
    g.stick(0, 'c');
    g.stick(0, 'b');
    g.close(0, 'c');
    assert_eq!(sticky_row(&g, 0), "^b a");
    assert_eq!(g.groups()[0].sticky_count(), 1);
}

#[test]
fn splitting_a_tab_moves_it_and_leaves_the_active_tab_of_the_group_alone() {
    let mut g = abc();
    assert_eq!(g.split_doc(0, 'a', true), Some(1));
    let tabs = |i: usize| {
        g.groups()[i]
            .tabs()
            .iter()
            .map(|t| t.doc)
            .collect::<String>()
    };
    assert_eq!((tabs(0), tabs(1)), ("bc".to_string(), "a".to_string()));
    assert_eq!(
        g.groups()[0].active_doc(),
        Some('c'),
        "the source keeps its active tab"
    );
    assert_eq!(g.active_index(), 1, "the new group is focused");
}

#[test]
fn splitting_left_puts_the_new_group_first_and_an_unknown_tab_does_nothing() {
    let mut g = abc();
    assert_eq!(g.split_doc(0, 'b', false), Some(0));
    assert_eq!(g.groups()[0].active_doc(), Some('b'));
    assert_eq!(g.groups()[1].active_doc(), Some('c'));
    assert_eq!(g.split_doc(0, 'z', true), None);
    assert_eq!(g.split_doc(9, 'a', true), None);
    assert_eq!(g.len(), 2);
}

#[test]
fn splitting_left_copies_the_active_tab_into_a_new_first_group() {
    let mut g = abc();
    assert_eq!(g.split_left(), 0);
    assert_eq!(show(&g), ">[*c] [a b *c]");
    assert_eq!(g.active_index(), 0);
    let mut empty = EditorGroups::<char>::new();
    assert_eq!(empty.split_left(), 0);
    assert_eq!(show(&empty), ">[] []");
}

#[test]
fn copying_a_tab_into_a_split_leaves_the_source_group_alone() {
    let mut g = abc();
    assert_eq!(g.split_doc_copy(0, 'a', true), Some(1));
    assert_eq!(show(&g), "[a b *c] >[*a]");
    assert_eq!(g.split_doc_copy(0, 'b', false), Some(0));
    assert_eq!(show(&g), ">[*b] [a b *c] [*a]");
    assert_eq!(g.split_doc_copy(0, 'z', true), None);
    assert_eq!(g.split_doc_copy(9, 'a', true), None);
    assert_eq!(g.len(), 3);
}

#[test]
fn restored_shares_are_clamped_and_normalised() {
    let mut g = abc();
    g.split_right();
    g.split_right();
    g.set_sizes(&[2.0, 1.0, 1.0]);
    assert_eq!(g.sizes(), &[0.5, 0.25, 0.25]);
    // A share below the minimum is raised to it.
    g.set_sizes(&[1.0, 0.0, 1.0]);
    let s = g.sizes();
    assert!((s.iter().sum::<f32>() - 1.0).abs() < 1e-5, "{s:?}");
    assert!(s.iter().all(|x| *x >= 0.049), "{s:?}");
    // The wrong count, or a share that is not a number, changes nothing.
    let before = g.sizes().to_vec();
    g.set_sizes(&[1.0, 1.0]);
    g.set_sizes(&[1.0, f32::NAN, 1.0]);
    g.set_sizes(&[1.0, f32::INFINITY, 1.0]);
    g.set_sizes(&[3.0e38, 3.0e38, 3.0e38]);
    assert_eq!(g.sizes(), &before[..]);
}

#[test]
fn open_at_puts_a_tab_at_an_index_and_pins_it_when_sticky() {
    let mut g = EditorGroups::new();
    for d in ['a', 'b', 'c'] {
        g.open(d, Pinned, None);
    }
    g.open_at('x', Pinned, None, Some(1), false);
    assert_eq!(show(&g), ">[a *x b c]");
    // Past the end clamps.
    g.open_at('y', Pinned, None, Some(9), false);
    assert_eq!(show(&g), ">[a x b c *y]");
    // Sticky goes into the pinned region.
    g.open_at('p', Pinned, None, Some(0), true);
    assert_eq!(show(&g), ">[*p a x b c y]");
    assert_eq!(g.active_group().sticky_count(), 1);
    // Without an index it goes right of the active tab.
    g.open_at('z', Pinned, None, None, false);
    assert_eq!(show(&g), ">[p *z a x b c y]");
}
