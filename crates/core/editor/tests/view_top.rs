//! A view's top line is a buffer position plus a fraction of a row, so an editor that replaces
//! another (reload, revert, session restore, a search reveal before the first layout) puts the
//! same line at the top whatever its rows count.
use nv_display::{WordBreak, WrapIndent, WrapSpec};
use nv_editor::testing::editor_with;
use nv_editor::{Editor, EditorOptions};
use nv_text::Bias;

const SPEC: WrapSpec = WrapSpec {
    column: 40,
    indent: WrapIndent::None,
    word_break: WordBreak::Normal,
    tab_size: 4,
};

/// Sixty lines of about 150 characters: four display rows each at 40 columns.
fn prose() -> String {
    (0..60)
        .map(|i| format!("{i:02} {}", "word ".repeat(29)))
        .collect::<Vec<_>>()
        .join("\n")
}

fn wrapped(text: &str) -> Editor {
    let mut ed = editor_with(&format!("|{text}"), None, EditorOptions::default());
    ed.set_viewport_rows(20);
    ed.set_wrap(Some(SPEC));
    ed
}

/// The buffer line at the top of the viewport.
fn top_line(ed: &Editor) -> usize {
    let row = ed.scroll_row().floor() as u32;
    let at = ed.offset_at(nv_display::DisplayPoint::new(row, 0), Bias::Left);
    ed.rope().byte_to_line(at)
}

fn scroll_to_line(ed: &mut Editor, line: usize) {
    let row = ed.display_point(ed.rope().line_to_byte(line)).row;
    ed.set_scroll_row(ed.layout_row(row));
}

#[test]
fn the_top_of_a_wrapped_view_lands_on_the_same_line_in_a_replacement_editor() {
    let text = prose();
    let mut old = wrapped(&text);
    scroll_to_line(&mut old, 30);
    // A row below the line's first, a quarter of the way into it.
    old.set_scroll_row(old.scroll_row() + 1.25);
    let (top, carry) = (old.view_top(), old.display_carry());
    let mut new = editor_with(&format!("|{text}"), None, EditorOptions::default());
    new.set_viewport_rows(20);
    new.apply_display_carry(&carry);
    new.set_view_top(top);
    assert!(new.wrap_spec().is_some(), "the wrap is carried over");
    assert_eq!(top_line(&new), 30);
    assert_eq!(new.scroll_row(), old.scroll_row());
}

#[test]
fn a_replacement_editor_without_the_carry_would_land_on_a_display_row_as_a_line() {
    // The old behaviour, pinned as the reason for the carry: display rows read as lines.
    let text = prose();
    let mut old = wrapped(&text);
    scroll_to_line(&mut old, 30);
    let mut new = editor_with(&format!("|{text}"), None, EditorOptions::default());
    new.set_viewport_rows(20);
    new.set_scroll_row(old.scroll_row());
    assert_ne!(top_line(&new), 30);
}

#[test]
fn folds_are_carried_into_the_replacement_editor() {
    let text = "a\n    b\n    c\nd\ne\n    f\n    g\nh";
    let mut old = editor_with(&format!("|{text}"), None, EditorOptions::default());
    old.refresh_folding();
    let i = old
        .folding()
        .regions()
        .iter()
        .position(|r| (r.start, r.end) == (0, 2))
        .unwrap();
    old.fold_toggle(&[i]);
    let j = old
        .folding()
        .regions()
        .iter()
        .position(|r| (r.start, r.end) == (4, 6))
        .unwrap();
    old.fold_toggle(&[j]);
    assert_eq!(old.folded_ranges(), vec![(0, 2), (4, 6)]);
    scroll_to_line(&mut old, 3);
    let (top, carry) = (old.view_top(), old.display_carry());
    let mut new = editor_with(&format!("|{text}"), None, EditorOptions::default());
    new.apply_display_carry(&carry);
    new.set_view_top(top);
    assert_eq!(new.folded_ranges(), vec![(0, 2), (4, 6)]);
    assert_eq!(top_line(&new), 3);
}

#[test]
fn a_reveal_before_the_first_layout_is_redone_when_the_wrap_arrives() {
    // A fresh editor has no wrap yet (the view sets it when it first paints): revealing a
    // search hit then used unwrapped rows.
    let text = prose();
    let mut ed = editor_with(&format!("|{text}"), None, EditorOptions::default());
    ed.set_word_wrap_setting(true);
    ed.set_viewport_rows(20);
    let start = ed.rope().line_to_byte(45);
    ed.select_and_reveal(start..start + 2);
    ed.set_wrap(Some(SPEC));
    let row = ed.layout_row(ed.display_point(start).row);
    let top = ed.scroll_row();
    assert!(
        row >= top && row < top + 20.0,
        "the hit is on screen: row {row}, top {top}"
    );
    assert_eq!(
        row - top,
        9.0,
        "and centred, as a reveal in a laid-out view"
    );
}

#[test]
fn a_user_scroll_cancels_a_reveal_waiting_for_the_wrap() {
    let text = prose();
    let mut ed = editor_with(&format!("|{text}"), None, EditorOptions::default());
    ed.set_word_wrap_setting(true);
    ed.set_viewport_rows(20);
    let start = ed.rope().line_to_byte(45);
    ed.select_and_reveal(start..start + 2);
    ed.set_scroll_row(3.0);
    ed.set_wrap(Some(SPEC));
    assert_eq!(top_line(&ed), 3, "the line that was at row 3 stays on top");
}

#[test]
fn a_top_on_a_continuation_row_set_before_the_wrap_is_exact_once_it_arrives() {
    let text = prose();
    let mut old = wrapped(&text);
    scroll_to_line(&mut old, 30);
    old.set_scroll_row(old.scroll_row() + 2.25);
    let top = old.view_top();
    assert!(
        top.offset > old.rope().line_to_byte(30),
        "mid-line row start"
    );
    // A restored session: the editor has not been laid out, so it does not wrap yet.
    let mut new = editor_with(&format!("|{text}"), None, EditorOptions::default());
    new.set_word_wrap_setting(true);
    new.set_viewport_rows(20);
    new.set_view_top(top);
    new.set_wrap(Some(SPEC));
    assert_eq!(new.view_top(), top);
    assert_eq!(new.scroll_row(), old.scroll_row());
}

#[test]
fn a_user_scroll_cancels_a_top_waiting_for_the_wrap() {
    let text = prose();
    let mut old = wrapped(&text);
    scroll_to_line(&mut old, 30);
    let top = old.view_top();
    let mut new = editor_with(&format!("|{text}"), None, EditorOptions::default());
    new.set_word_wrap_setting(true);
    new.set_viewport_rows(20);
    new.set_view_top(top);
    new.set_scroll_row(3.0);
    new.set_wrap(Some(SPEC));
    assert_eq!(top_line(&new), 3);
}

#[test]
fn folds_carried_across_a_change_follow_their_lines_and_a_changed_fold_is_dropped() {
    use nv_editor::LineMap;
    use nv_text::Rope;
    let old_text = "x\na\n    b\n    c\nd\ne\n    f\n    g\nh";
    let fold = |ed: &mut Editor, r: (u32, u32)| {
        ed.refresh_folding();
        let i = ed
            .folding()
            .regions()
            .iter()
            .position(|x| (x.start, x.end) == r)
            .unwrap();
        ed.fold_toggle(&[i]);
    };
    let mut old = editor_with(&format!("|{old_text}"), None, EditorOptions::default());
    fold(&mut old, (1, 3));
    fold(&mut old, (5, 7));
    let carried = |new_text: &str| {
        let mut carry = old.display_carry();
        let map = LineMap::between(&Rope::from_str(old_text), &Rope::from_str(new_text));
        carry.map_folds(|l| map.map(l));
        let mut new = editor_with(&format!("|{new_text}"), None, EditorOptions::default());
        new.apply_display_carry(&carry);
        new.folded_ranges()
    };
    // Two lines inserted above: both folds move down with their text. Line-number matching
    // would fold the regions that now sit at the old numbers instead.
    assert_eq!(
        carried("p\nq\nx\na\n    b\n    c\nd\ne\n    f\n    g\nh"),
        vec![(3, 5), (7, 9)]
    );
    // A header edited below the first fold: that fold stays, the edited one is dropped.
    assert_eq!(
        carried("x\na\n    b\n    c\nd\nE\n    f\n    g\nh"),
        vec![(1, 3)]
    );
}
