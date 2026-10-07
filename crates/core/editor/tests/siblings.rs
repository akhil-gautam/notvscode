use nv_editor::testing::{editor, exec, marked, parse, type_into};

#[test]
fn typing_in_the_left_view_moves_the_right_views_cursor() {
    let mut left = editor("ab|c");
    let mut right = left.sibling();
    right.set_selections(parse("ab|c").1);
    type_into(&mut left, "XY");
    right.catch_up();
    assert_eq!(marked(&left), "abXY|c");
    assert_eq!(
        marked(&right),
        "abXY|c",
        "a cursor sits after text inserted at it"
    );
}

#[test]
fn a_selection_in_the_other_view_grows_at_both_edges() {
    let mut left = editor("ab|c");
    let mut right = left.sibling();
    right.set_selections(parse("«ab»c").1);
    type_into(&mut left, "X");
    right.catch_up();
    assert_eq!(
        marked(&right),
        "«abX|»c",
        "its end moved after text inserted at the end"
    );
    left.set_selections(parse("|abXc").1);
    type_into(&mut left, "Y");
    right.catch_up();
    assert_eq!(marked(&right), "«YabX|»c", "its start stayed put");
}

#[test]
fn undo_in_the_other_view_undoes_the_edit() {
    let mut left = editor("abc|");
    let mut right = left.sibling();
    type_into(&mut left, "d");
    right.catch_up();
    exec(&mut right, "undo");
    left.catch_up();
    assert_eq!(left.text(), "abc");
    assert_eq!(right.text(), "abc");
    assert_eq!(left.alternative_version(), right.alternative_version());
}

#[test]
fn catch_up_is_a_no_op_for_the_editor_that_edited() {
    let mut left = editor("abc|");
    let right = left.sibling();
    type_into(&mut left, "d");
    let before = marked(&left);
    left.catch_up();
    assert_eq!(marked(&left), before);
    assert!(left.shares_buffer_with(&right));
}

#[test]
fn a_tracking_sibling_logs_changes_made_through_the_other_view() {
    let mut left = editor("abc|");
    let mut right = left.sibling();
    right.track_changes();
    type_into(&mut left, "d");
    right.catch_up();
    assert_eq!(right.take_changes().len(), 1);
}

#[test]
fn a_dropped_sibling_does_not_pin_the_change_log() {
    let mut left = editor("abc|");
    let right = left.sibling();
    drop(right);
    for _ in 0..50 {
        type_into(&mut left, "x");
    }
    assert_eq!(left.with_buffer(|b| b.log_len()), 0);
}

#[test]
fn a_sibling_with_its_cursor_past_a_deletion_is_clamped_not_a_panic() {
    let mut left = editor("abcdef|");
    let mut right = left.sibling();
    right.set_selections(parse("abcdef|").1);
    exec(&mut left, "deleteWordLeft");
    right.catch_up();
    assert_eq!(left.text(), "");
    assert_eq!(marked(&right), "|");
}

#[test]
fn a_command_in_a_stale_view_catches_up_before_it_edits() {
    let mut left = editor("abc|");
    let mut right = left.sibling();
    right.set_selections(parse("abc|").1);
    type_into(&mut left, "XY");
    // `right` never called catch_up: its cursor still says 3.
    assert_eq!(type_into(&mut right, "Z"), "abcXYZ|");
    left.catch_up();
    assert_eq!(left.text(), "abcXYZ");
}

/// Two views on "abc" with both cursors after "ab"; the left one types "X" there, and the
/// right one is left stale on purpose.
fn stale_pair() -> (nv_editor::Editor, nv_editor::Editor) {
    let mut left = editor("ab|c");
    let mut right = left.sibling();
    right.set_selections(parse("ab|c").1);
    type_into(&mut left, "X");
    (left, right)
}

#[test]
fn committed_text_in_a_stale_view_goes_where_its_cursor_now_is() {
    let (_, mut right) = stale_pair();
    right.input_text(None, "Y").unwrap();
    assert_eq!(marked(&right), "abXY|c");
}

#[test]
fn a_paste_in_a_stale_view_goes_where_its_cursor_now_is() {
    let (_, mut right) = stale_pair();
    right.paste_text("Y").unwrap();
    assert_eq!(marked(&right), "abXY|c");
}

#[test]
fn a_cut_in_a_stale_view_cuts_what_its_selection_now_covers() {
    let mut left = editor("|abc");
    let mut right = left.sibling();
    right.set_selections(parse("a«b»c").1);
    type_into(&mut left, "Q");
    // `right` still says 1..2, which is "Q" no more: the selection moved to "b" at 2..3.
    let payload = right.cut().unwrap();
    assert_eq!(payload.text, "b");
    assert_eq!(right.text(), "Qac");
}

#[test]
fn replacements_in_a_stale_view_keep_its_cursor_with_its_text() {
    let mut left = editor("|abc");
    let mut right = left.sibling();
    right.set_selections(parse("a|bc").1);
    type_into(&mut left, "Q");
    // The caller computed the range against the current text "Qabc".
    right
        .apply_replacements(&[(3..4, "C".to_string())])
        .unwrap();
    assert_eq!(marked(&right), "Qa|bC");
}

#[test]
fn a_remote_edit_ends_a_composition_in_the_other_view() {
    let mut left = editor("ab|c");
    let mut right = left.sibling();
    right.set_selections(parse("ab|c").1);
    right.input_marked(None, "x", None).unwrap();
    left.catch_up();
    exec(&mut left, "deleteRight");
    assert_eq!(left.text(), "abx");
    right.catch_up();
    // The next composition is its own undo step, not joined to the other view's edit.
    right.input_marked(None, "w", None).unwrap();
    assert_eq!(right.text(), "abxw");
    exec(&mut right, "undo");
    assert_eq!(right.text(), "abx");
}

#[test]
fn a_sibling_made_from_a_stale_view_keeps_its_selections_inside_the_text() {
    let mut left = editor("abc|");
    let mut right = left.sibling();
    right.set_selections(parse("abc|").1);
    exec(&mut left, "deleteAllLeft");
    assert_eq!(left.text(), "");
    // `right` never caught up: its cursor still says 3 in a text of length 0.
    let sibling = right.sibling_here();
    assert_eq!(sibling.selections().primary().head, 0);
}

#[test]
fn a_sibling_made_for_a_split_does_not_end_the_undo_step() {
    let mut left = editor("ab|c");
    type_into(&mut left, "X");
    let mut sibling = left.sibling_here();
    assert_eq!(marked(&sibling), "abX|c");
    // The typing step goes on in the original view after the split.
    type_into(&mut left, "Y");
    exec(&mut left, "undo");
    assert_eq!(left.text(), "abc", "XY were one step");
    sibling.catch_up();
    assert_eq!(sibling.text(), "abc");
}

#[test]
fn a_remote_edit_keeps_the_auto_closed_anchors_right() {
    let mut left = editor("| x");
    let mut right = left.sibling();
    right.set_selections(parse("| x").1);
    // The right view types an opener: `()` with the closer auto-inserted.
    type_into(&mut right, "(");
    assert_eq!(marked(&right), "(|) x");
    // The left view edits above it.
    left.catch_up();
    left.set_selections(parse("|() x").1);
    type_into(&mut left, "ABC");
    right.catch_up();
    assert_eq!(marked(&right), "ABC(|) x");
    // The closer is still the auto-inserted one: typing `)` steps over it.
    type_into(&mut right, ")");
    assert_eq!(marked(&right), "ABC()| x");
}

mod display_state {
    use nv_display::{WordBreak, WrapIndent, WrapSpec};
    use nv_editor::folding::FoldingOptions;
    use nv_editor::testing::{editor, parse, type_into};

    const TREE: &str = "|a\n    b\n        c\n    d\nh\n    i\n    j";

    fn options() -> FoldingOptions {
        FoldingOptions::default()
    }

    #[test]
    fn a_sibling_starts_with_every_region_open_from_the_same_settings() {
        let mut left = editor(TREE);
        left.set_folding_options(options());
        let regions = left.folding().regions().len();
        assert!(regions >= 2);
        left.fold_set_collapsed(&[0], true);
        assert!(left.display_row_count() < 7);
        let right = left.sibling();
        assert_eq!(right.folding().regions().len(), regions);
        assert_eq!(
            right.display_row_count(),
            7,
            "nothing is folded in the new view"
        );
        assert!(right.folding_enabled());
    }

    /// The (start, end) rows of the collapsed regions and the display's hidden row ranges.
    type Rows = Vec<(u32, u32)>;

    fn folds(ed: &nv_editor::Editor) -> (Rows, Rows) {
        (
            ed.folded_ranges(),
            ed.display_map()
                .hidden()
                .iter()
                .map(|r| (r.start, r.end))
                .collect(),
        )
    }

    /// Regions of TREE: 0 `a` (0..3), 1 `b` (1..2), 2 `h` (4..6).
    fn two_views_folded() -> (nv_editor::Editor, nv_editor::Editor) {
        let mut left = editor(TREE);
        left.set_folding_options(options());
        let mut right = left.sibling();
        let region = |ed: &nv_editor::Editor, rows: (u32, u32)| {
            ed.folding()
                .regions()
                .iter()
                .position(|r| (r.start, r.end) == rows)
                .expect("region")
        };
        let (b, h) = (region(&left, (1, 2)), region(&left, (4, 6)));
        left.fold_set_collapsed(&[b, h], true);
        right.fold_set_collapsed(&[h], true);
        (left, right)
    }

    #[test]
    fn folds_of_one_view_do_not_follow_into_the_other() {
        let (left, right) = two_views_folded();
        assert_eq!(folds(&left), (vec![(1, 2), (4, 6)], vec![(2, 3), (5, 7)]));
        assert_eq!(folds(&right), (vec![(4, 6)], vec![(5, 7)]));
    }

    #[test]
    fn an_edit_in_one_view_moves_the_folds_of_both() {
        let (mut left, mut right) = two_views_folded();
        // A new first line (the cursor is at the start of `a`).
        type_into(&mut left, "\n");
        right.catch_up();
        assert_eq!(folds(&left), (vec![(2, 3), (5, 7)], vec![(3, 4), (6, 8)]));
        assert_eq!(folds(&right), (vec![(5, 7)], vec![(6, 8)]));
    }

    #[test]
    fn two_edits_pending_in_one_catch_up_map_each_with_its_own_text() {
        let (mut left, mut right) = two_views_folded();
        type_into(&mut left, "\n");
        // A second new line, below `d` and above the folded `h`.
        left.set_selections(parse("\na\n    b\n        c\n    d|\nh\n    i\n    j").1);
        type_into(&mut left, "\n");
        // (The new line takes the indent of the one above it.)
        assert_eq!(
            left.text(),
            "\na\n    b\n        c\n    d\n    \nh\n    i\n    j"
        );
        right.catch_up();
        assert_eq!(folds(&left), (vec![(2, 3), (6, 8)], vec![(3, 4), (7, 9)]));
        assert_eq!(folds(&right), (vec![(6, 8)], vec![(7, 9)]));
    }

    #[test]
    fn a_sibling_wraps_like_the_view_it_came_from() {
        let mut left = editor("|aaaa bbbb cccc dddd\nshort");
        let spec = WrapSpec {
            column: 10,
            indent: WrapIndent::Same,
            word_break: WordBreak::Normal,
            tab_size: 4,
        };
        left.set_wrap(Some(spec));
        let right = left.sibling();
        assert_eq!(right.wrap_spec(), left.wrap_spec());
        assert_eq!(right.display_row_count(), left.display_row_count());
        assert!(right.display_row_count() > 2);
    }

    #[test]
    fn typing_in_one_wrapped_view_rewraps_the_other() {
        let mut left = editor("|aaaa bbbb\nshort");
        let spec = WrapSpec {
            column: 10,
            indent: WrapIndent::Same,
            word_break: WordBreak::Normal,
            tab_size: 4,
        };
        left.set_wrap(Some(spec));
        let mut right = left.sibling();
        assert_eq!(right.display_row_count(), 2);
        type_into(&mut left, "cccc dddd ");
        right.catch_up();
        assert_eq!(right.display_row_count(), left.display_row_count());
        assert!(right.display_row_count() > 2);
    }
}

#[test]
fn a_sibling_draws_control_characters_as_its_source_does() {
    let mut left =
        nv_editor::testing::editor_with("|a\u{1}b", None, nv_editor::EditorOptions::default());
    left.set_render_control_characters(false);
    let mut right = left.sibling();
    assert!(!right.display_map().render_control_characters());
    let rows = |ed: &mut nv_editor::Editor| ed.display_lines(0..1)[0].text.clone();
    assert_eq!(rows(&mut right), "a\u{1}b");
}
