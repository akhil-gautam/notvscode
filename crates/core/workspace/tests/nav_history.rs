//! The navigation history stacks (VS Code's `EditorNavigationStack`): when a selection adds an
//! entry and when it replaces one, the cap, removal and the go-to rules.
use nv_workspace::GroupId;
use nv_workspace::nav_history::{
    Closeness, Filter, MAX_STACK_SIZE, NavStack, NavStacks, Pane, Reason, Sel,
};

fn g(n: u32) -> GroupId {
    GroupId(n)
}

fn at(line: u32) -> Sel {
    Sel {
        anchor: (line, 1),
        head: (line, 1),
    }
}

fn text(group: u32, doc: u32, line: u32) -> Pane<u32> {
    Pane::Text {
        group: g(group),
        doc,
        sel: at(line),
    }
}

/// `(doc, line)` of every entry; an entry without a selection has line 0.
fn lines(s: &NavStack<u32>) -> Vec<(u32, u32)> {
    s.entries()
        .iter()
        .map(|e| (e.doc, e.sel.map_or(0, |s| s.line())))
        .collect()
}

fn global() -> NavStack<u32> {
    NavStack::new(Filter::Global)
}

#[test]
fn a_far_selection_adds_an_entry() {
    let mut s = global();
    s.notify_navigation(text(1, 1, 1), Some(Reason::User));
    s.notify_navigation(text(1, 1, 30), Some(Reason::Navigation));
    assert_eq!(lines(&s), [(1, 1), (1, 30)]);
    assert_eq!(s.index(), Some(1));
}

#[test]
fn a_nearby_selection_replaces_the_entry() {
    let mut s = global();
    s.notify_navigation(text(1, 1, 1), Some(Reason::User));
    s.notify_navigation(text(1, 1, 5), Some(Reason::User));
    assert_eq!(lines(&s), [(1, 5)]);
}

#[test]
fn a_nearby_jump_adds_an_entry() {
    let mut s = global();
    s.notify_navigation(text(1, 1, 1), Some(Reason::User));
    s.notify_navigation(text(1, 1, 5), Some(Reason::Jump));
    assert_eq!(s.len(), 2);
}

#[test]
fn a_nearby_navigation_adds_an_entry() {
    let mut s = global();
    s.notify_navigation(text(1, 1, 1), Some(Reason::User));
    s.notify_navigation(text(1, 1, 5), Some(Reason::Navigation));
    assert_eq!(s.len(), 2);
}

#[test]
fn the_same_line_replaces_even_for_a_jump() {
    let mut s = global();
    s.notify_navigation(text(1, 1, 3), Some(Reason::User));
    s.notify_navigation(text(1, 1, 3), Some(Reason::Jump));
    assert_eq!(s.len(), 1);
}

#[test]
fn exactly_ten_lines_apart_is_far() {
    let mut s = global();
    s.notify_navigation(text(1, 1, 1), Some(Reason::User));
    s.notify_navigation(text(1, 1, 11), Some(Reason::User));
    assert_eq!(s.len(), 2);
    let mut s = global();
    s.notify_navigation(text(1, 1, 1), Some(Reason::User));
    s.notify_navigation(text(1, 1, 10), Some(Reason::User));
    assert_eq!(s.len(), 1);
}

#[test]
fn a_different_document_adds_an_entry_and_back_returns() {
    let mut s = global();
    s.notify_navigation(text(1, 1, 1), Some(Reason::User));
    s.notify_navigation(text(1, 2, 1), None);
    let mut opened = Vec::new();
    assert!(s.go_back(text(1, 2, 1), &mut |e| opened.push(e.doc)));
    assert!(s.go_forward(text(1, 1, 1), &mut |e| opened.push(e.doc)));
    assert_eq!(opened, [1, 2]);
}

#[test]
fn a_different_group_with_the_same_document_adds_an_entry() {
    let mut s = global();
    s.notify_navigation(text(1, 1, 1), Some(Reason::User));
    s.notify_navigation(text(2, 1, 1), None);
    assert_eq!(s.len(), 2);
    assert_eq!(s.entries()[0].group, g(1));
    assert_eq!(s.entries()[1].group, g(2));
}

#[test]
fn the_stack_keeps_at_most_fifty_entries() {
    let mut s = global();
    for n in 0..60 {
        s.notify_navigation(text(1, 1, 1 + 10 * n), Some(Reason::User));
    }
    assert_eq!(s.len(), MAX_STACK_SIZE);
    assert_eq!(s.index(), Some(49));
    assert_eq!(s.entries()[0].sel.unwrap().line(), 1 + 10 * 10);
}

#[test]
fn a_full_stack_keeps_the_previous_index_on_the_same_entry() {
    let mut s = global();
    for n in 0..MAX_STACK_SIZE as u32 + 1 {
        s.notify_navigation(text(1, 1, 1 + 10 * n), Some(Reason::User));
    }
    // The previous entry was the one before the newest; dropping the oldest shifts both.
    let mut opened = Vec::new();
    assert!(s.go_previous(text(1, 1, 1 + 10 * 50), &mut |e| {
        opened.push(e.sel.unwrap().line())
    }));
    assert_eq!(opened, [1 + 10 * 48]);
}

#[test]
fn moving_a_document_to_another_group_takes_its_entries_and_state_along() {
    let mut s = global();
    s.notify_navigation(text(1, 2, 1), Some(Reason::User));
    s.notify_navigation(text(1, 1, 30), Some(Reason::User));
    s.move_group(1, g(1), g(2));
    assert_eq!(s.entries()[0].group, g(1), "other documents stay");
    assert_eq!(s.entries()[1].group, g(2));
    // The state followed: a nearby selection in the new group replaces the entry.
    s.notify_navigation(text(2, 1, 32), Some(Reason::User));
    assert_eq!(lines(&s), [(2, 1), (1, 32)]);
    assert_eq!(s.entries()[1].group, g(2));
}

#[test]
fn adding_after_going_back_drops_the_forward_entries() {
    let mut s = global();
    for n in 0..3 {
        s.notify_navigation(text(1, 1, 1 + 20 * n), Some(Reason::User));
    }
    s.go_back(text(1, 1, 41), &mut |_| {});
    s.go_back(text(1, 1, 21), &mut |_| {});
    s.notify_navigation(text(1, 1, 100), Some(Reason::User));
    assert_eq!(s.len(), 2);
    assert!(!s.can_go_forward());
}

#[test]
fn navigating_opens_the_entry_and_resets_the_flag() {
    let mut s = global();
    s.notify_navigation(text(1, 1, 1), Some(Reason::User));
    s.notify_navigation(text(1, 2, 1), Some(Reason::User));
    let mut seen = None;
    let before = s.len();
    assert!(s.go_back(text(1, 2, 1), &mut |e| seen = Some(e.doc)));
    assert_eq!(seen, Some(1));
    assert!(!s.is_navigating(), "the flag is reset afterwards");
    assert_eq!(s.len(), before);
}

#[test]
fn notifications_while_the_host_marks_the_stack_navigating_only_follow_the_state() {
    let mut s = global();
    s.notify_navigation(text(1, 1, 1), Some(Reason::User));
    s.set_navigating(true);
    s.notify_navigation(text(1, 1, 500), Some(Reason::User));
    s.notify_navigation(text(1, 2, 1), None);
    assert_eq!(lines(&s), [(1, 1)], "nothing was added");
    s.set_navigating(false);
    // The state followed: a nearby selection replaces the entry rather than adding.
    s.notify_navigation(text(1, 2, 3), Some(Reason::User));
    assert_eq!(s.len(), 1);
    assert_eq!(lines(&s), [(2, 3)]);
}

#[test]
fn removing_a_document_flattens_its_neighbours() {
    let mut s = global();
    s.notify_navigation(text(1, 1, 1), Some(Reason::User));
    s.notify_navigation(text(1, 2, 1), None);
    s.notify_navigation(text(1, 1, 50), Some(Reason::User));
    s.remove_doc(2);
    assert_eq!(lines(&s), [(1, 1), (1, 50)]);
    assert_eq!(s.index(), Some(1));
    // The remembered previous index was reset: going to the previous entry is going back.
    let mut opened = Vec::new();
    assert!(s.go_previous(text(1, 1, 50), &mut |e| opened.push(e.sel.unwrap().line())));
    assert_eq!(opened, [1]);

    let mut s = global();
    s.notify_navigation(text(1, 1, 1), Some(Reason::User));
    s.notify_navigation(text(1, 2, 1), None);
    s.notify_navigation(text(1, 1, 1), None);
    s.remove_doc(2);
    assert_eq!(s.len(), 1);
    assert_eq!(s.index(), Some(0));
    assert!(!s.go_previous(text(1, 1, 1), &mut |_| {}), "nowhere to go");
}

#[test]
fn removing_a_group_drops_its_entries() {
    let mut s = global();
    s.notify_navigation(text(1, 1, 1), Some(Reason::User));
    s.notify_navigation(text(2, 2, 1), None);
    s.notify_navigation(text(1, 3, 1), None);
    s.remove_group(g(2));
    assert_eq!(lines(&s), [(1, 1), (3, 1)]);
    assert_eq!(s.index(), Some(1));
}

#[test]
fn go_previous_returns_to_the_entry_before_the_last_move() {
    let mut s = global();
    for n in 0..3 {
        s.notify_navigation(text(1, 1, 1 + 20 * n), Some(Reason::User));
    }
    let mut opened = Vec::new();
    assert!(s.go_back(text(1, 1, 41), &mut |e| opened.push(e.sel.unwrap().line())));
    assert!(s.go_previous(text(1, 1, 21), &mut |e| opened.push(e.sel.unwrap().line())));
    assert_eq!(opened, [21, 41]);
}

#[test]
fn go_last_jumps_to_the_newest_entry() {
    let mut s = global();
    for n in 0..3 {
        s.notify_navigation(text(1, 1, 1 + 20 * n), Some(Reason::User));
    }
    s.go_back(text(1, 1, 41), &mut |_| {});
    s.go_back(text(1, 1, 21), &mut |_| {});
    let mut opened = Vec::new();
    assert!(s.go_last(&mut |e| opened.push(e.sel.unwrap().line())));
    assert_eq!(opened, [41]);
    assert_eq!(s.index(), Some(2));
    assert!(
        !global().go_last(&mut |_| {}),
        "an empty stack has nowhere to go"
    );
}

#[test]
fn the_edits_stack_only_hears_edit_reasons() {
    let mut stacks = NavStacks::<u32>::new();
    stacks.handle_active_editor_selection_change(text(1, 1, 5), Reason::Edit);
    assert_eq!(stacks.edits.len(), 1);
    assert_eq!(stacks.navigations.len(), 0);
    assert_eq!(stacks.selections.len(), 1);
    stacks.handle_active_editor_selection_change(text(1, 1, 80), Reason::User);
    assert_eq!(stacks.edits.len(), 1);
    assert_eq!(stacks.navigations.len(), 0);
    assert_eq!(stacks.selections.len(), 2);
}

#[test]
fn a_jump_records_where_it_came_from_in_the_navigations_stack() {
    let mut stacks = NavStacks::<u32>::new();
    stacks.handle_active_editor_selection_change(text(1, 1, 1), Reason::User);
    stacks.handle_active_editor_selection_change(text(1, 1, 50), Reason::Jump);
    assert_eq!(lines(&stacks.navigations), [(1, 1), (1, 50)]);
}

#[test]
fn the_edits_and_navigations_stacks_go_to_the_current_entry_first_when_it_is_not_active() {
    let mut s = NavStack::<u32>::new(Filter::Edits);
    s.notify_navigation(text(1, 1, 5), Some(Reason::Edit));
    s.notify_navigation(text(1, 1, 20), Some(Reason::Edit));
    let mut opened = Vec::new();
    assert!(s.go_back(text(1, 1, 90), &mut |e| opened.push(e.sel.unwrap().line())));
    assert_eq!(opened, [20]);
    assert_eq!(s.index(), Some(1), "the index did not move");
    assert!(s.go_back(text(1, 1, 20), &mut |e| opened.push(e.sel.unwrap().line())));
    assert_eq!(opened, [20, 5]);
    assert_eq!(s.index(), Some(0));
}

#[test]
fn the_global_stack_never_goes_to_current_first() {
    let mut s = global();
    s.notify_navigation(text(1, 1, 5), Some(Reason::User));
    s.notify_navigation(text(1, 1, 50), Some(Reason::User));
    let mut opened = Vec::new();
    assert!(s.go_back(text(1, 1, 90), &mut |e| opened.push(e.sel.unwrap().line())));
    assert_eq!(opened, [5]);
}

#[test]
fn pane_other_adds_a_selectionless_entry_and_other_documents_do_not_replace_it() {
    let mut s = global();
    s.notify_navigation(text(1, 1, 1), Some(Reason::User));
    s.notify_navigation(
        Pane::Other {
            group: g(1),
            doc: 2,
        },
        None,
    );
    assert_eq!(lines(&s), [(1, 1), (2, 0)]);
    s.notify_navigation(
        Pane::Other {
            group: g(1),
            doc: 3,
        },
        None,
    );
    assert_eq!(lines(&s), [(1, 1), (2, 0), (3, 0)]);
}

#[test]
fn an_entry_without_a_selection_is_never_the_active_one() {
    // `isCurrentSelectionActive` is false without a selection: the first Back shows the
    // current entry again instead of stepping past it.
    let mut s = NavStack::<u32>::new(Filter::Navigations);
    s.notify_navigation(text(1, 1, 1), Some(Reason::User));
    let other = Pane::Other {
        group: g(1),
        doc: 2,
    };
    s.notify_navigation(other, None);
    let mut opened = Vec::new();
    assert!(s.go_back(other, &mut |e| opened.push(e.doc)));
    assert_eq!(opened, [2]);
    assert_eq!(s.index(), Some(1), "the index did not move");
}

#[test]
fn pane_none_clears_the_selection_state_and_adds_nothing() {
    let mut s = global();
    s.notify_navigation(text(1, 1, 1), Some(Reason::User));
    s.notify_navigation(Pane::None, None);
    assert_eq!(s.len(), 1);
    // The state is gone, so the next selection is added rather than judged against it:
    // line 5 is not line 1, which the entry's own check (the same line replaces) sees.
    s.notify_navigation(text(1, 1, 5), Some(Reason::User));
    assert_eq!(lines(&s), [(1, 1), (1, 5)]);
}

#[test]
fn sel_compare_uses_the_smaller_line_of_anchor_and_head() {
    let a = Sel {
        anchor: (20, 4),
        head: (3, 1),
    };
    assert_eq!(a.line(), 3);
    assert_eq!(a.compare(&at(3)), Closeness::Same);
    assert_eq!(a.compare(&at(12)), Closeness::Near);
    assert_eq!(a.compare(&at(13)), Closeness::Far);
}
