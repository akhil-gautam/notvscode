//! Soft wrap in the editor: affinity, display-row movement, Home and End, and buffer lines and
//! columns.
#![allow(clippy::single_range_in_vec_init)]
use nv_display::{DisplayPoint, WordBreak, WrapIndent, WrapSpec};
use nv_editor::Editor;
use nv_editor::testing::{editor, exec, type_into};
use nv_text::{Affinity, Bias, SelRange, Selections, TextEdit};
use proptest::prelude::*;

fn spec(column: u32, indent: WrapIndent) -> WrapSpec {
    WrapSpec {
        column,
        indent,
        word_break: WordBreak::Normal,
        tab_size: 4,
    }
}

fn wrapped_with(marked: &str, column: u32, indent: WrapIndent) -> Editor {
    // The text format needs a cursor; one at the start when the fixture has none.
    let marked = if marked.contains(['|', '«']) {
        marked.to_string()
    } else {
        format!("|{marked}")
    };
    let mut ed = editor(&marked);
    ed.set_wrap(Some(spec(column, indent)));
    ed
}

/// Fixture W is `"aaaa bbbb cccc\nxy"` wrapped at 10: rows `"aaaa bbbb "` (bytes 0..10),
/// `"cccc"` (10..14), `"xy"` (15..17).
fn wrapped(marked: &str, column: u32) -> Editor {
    wrapped_with(marked, column, WrapIndent::None)
}

fn cursor_at(ed: &mut Editor, offset: usize) {
    ed.set_selections(Selections::single(SelRange::cursor(offset)));
}

fn head(ed: &Editor) -> usize {
    ed.selections().primary().head
}

#[test]
fn end_on_a_wrapped_row_goes_to_the_row_end_first_and_the_line_end_second() {
    let mut ed = wrapped("aa|aa bbbb cccc\nxy", 10);
    assert_eq!(exec(&mut ed, "cursorEnd"), "aaaa bbbb |cccc\nxy");
    assert_eq!(ed.cursor_display_point(), DisplayPoint::new(0, 10));
    assert_eq!(exec(&mut ed, "cursorEnd"), "aaaa bbbb cccc|\nxy");
    assert_eq!(ed.cursor_display_point(), DisplayPoint::new(1, 4));
}

#[test]
fn end_on_the_last_row_of_a_line_goes_to_the_line_end() {
    let mut ed = wrapped("aaaa bbbb cc|cc\nxy", 10);
    assert_eq!(exec(&mut ed, "cursorEnd"), "aaaa bbbb cccc|\nxy");
}

#[test]
fn home_on_a_continuation_row_goes_to_the_row_start_first_and_the_line_start_second() {
    let mut ed = wrapped("aaaa bbbb cc|cc\nxy", 10);
    assert_eq!(exec(&mut ed, "cursorHome"), "aaaa bbbb |cccc\nxy");
    assert_eq!(ed.cursor_display_point(), DisplayPoint::new(1, 0));
    assert_eq!(exec(&mut ed, "cursorHome"), "|aaaa bbbb cccc\nxy");
}

#[test]
fn home_on_an_indented_continuation_row_keeps_the_smart_home_toggle() {
    let mut ed = wrapped_with("    aaaa bb|bb cccc", 10, WrapIndent::Same);
    assert_eq!(exec(&mut ed, "cursorHome"), "    aaaa |bbbb cccc");
    assert_eq!(exec(&mut ed, "cursorHome"), "    |aaaa bbbb cccc");
    assert_eq!(exec(&mut ed, "cursorHome"), "|    aaaa bbbb cccc");
}

#[test]
fn a_cursor_on_a_wrap_boundary_follows_its_affinity() {
    let mut ed = wrapped("aaaa bbbb cccc\nxy", 10);
    cursor_at(&mut ed, 10);
    assert_eq!(ed.cursor_display_point(), DisplayPoint::new(1, 0));
    ed.set_primary_affinity(Affinity::Before);
    assert_eq!(ed.cursor_display_point(), DisplayPoint::new(0, 10));
    assert_eq!(head(&ed), 10);
}

#[test]
fn horizontal_moves_and_typing_reset_the_affinity() {
    let mut ed = wrapped("aa|aa bbbb cccc\nxy", 10);
    exec(&mut ed, "cursorEnd");
    assert_eq!(ed.selections().primary().affinity, Affinity::Before);
    exec(&mut ed, "cursorRight");
    assert_eq!(head(&ed), 11);
    exec(&mut ed, "cursorLeft");
    assert_eq!(head(&ed), 10);
    assert_eq!(ed.cursor_display_point(), DisplayPoint::new(1, 0));

    let mut ed = wrapped("aa|aa bbbb cccc\nxy", 10);
    exec(&mut ed, "cursorEnd");
    type_into(&mut ed, "x");
    assert_eq!(head(&ed), 11);
    assert_eq!(ed.selections().primary().affinity, Affinity::After);
    assert_eq!(&ed.text()[..11], "aaaa bbbb x");
}

#[test]
fn an_edit_elsewhere_keeps_the_affinity_of_a_head_it_does_not_touch() {
    let mut ed = wrapped("aa|aa bbbb cccc\nxy", 10);
    exec(&mut ed, "cursorEnd");
    // The edit is on the second line.
    let before = ed.selections().clone();
    ed.apply_edits(&[TextEdit {
        range: 15..15,
        new_text: "q".into(),
    }])
    .unwrap();
    assert_eq!(ed.selections().primary().affinity, Affinity::Before);
    assert_eq!(ed.selections().primary().head, before.primary().head);
}

#[test]
fn an_edit_next_to_the_head_resets_before_to_after() {
    // The head is at the end of the first row (offset 10, on the break) with `Before`.
    let at_break = |ed: &Editor| {
        (
            ed.selections().primary().head,
            ed.selections().primary().affinity,
        )
    };
    let start = || {
        let mut ed = wrapped("aa|aa bbbb cccc\nxy", 10);
        exec(&mut ed, "cursorEnd");
        assert_eq!(
            (
                ed.selections().primary().head,
                ed.selections().primary().affinity
            ),
            (10, Affinity::Before)
        );
        ed
    };
    // An insert at the head, one that ends at it and one that starts at it all touch it.
    for (range, text) in [(10..10, "z"), (8..10, ""), (10..11, "")] {
        let mut ed = start();
        ed.apply_edits(&[TextEdit {
            range: range.clone(),
            new_text: text.into(),
        }])
        .unwrap();
        assert_eq!(
            ed.selections().primary().affinity,
            Affinity::After,
            "an edit over {range:?} is at the head"
        );
        let _ = at_break(&ed);
    }
    // One further on does not.
    let mut ed = start();
    ed.apply_edits(&[TextEdit {
        range: 12..12,
        new_text: "z".into(),
    }])
    .unwrap();
    assert_eq!(ed.selections().primary().affinity, Affinity::Before);
}

#[test]
fn vertical_moves_walk_display_rows_and_keep_the_goal_column() {
    let mut ed = wrapped("aa|aa bbbb cccc\nxy", 10);
    assert_eq!(exec(&mut ed, "cursorDown"), "aaaa bbbb cc|cc\nxy");
    assert_eq!(exec(&mut ed, "cursorDown"), "aaaa bbbb cccc\nxy|");
    assert_eq!(head(&ed), 17);
    exec(&mut ed, "cursorUp");
    assert_eq!(head(&ed), 12);
    exec(&mut ed, "cursorUp");
    assert_eq!(head(&ed), 2);

    let mut ed = wrapped("aaaa bbbb| cccc\nxy", 10);
    assert_eq!(head(&ed), 9);
    exec(&mut ed, "cursorDown");
    assert_eq!(head(&ed), 14);
    exec(&mut ed, "cursorUp");
    assert_eq!(head(&ed), 9);
}

#[test]
fn vertical_movement_into_a_row_end_keeps_the_cursor_on_that_row() {
    let mut ed = wrapped("aaaa bbbb cccc\nabcdefghij|", 10);
    assert_eq!(head(&ed), 25);
    exec(&mut ed, "cursorUp");
    assert_eq!(head(&ed), 14);
    exec(&mut ed, "cursorUp");
    assert_eq!(head(&ed), 10);
    assert_eq!(ed.cursor_display_point(), DisplayPoint::new(0, 10));
    assert_eq!(ed.selections().primary().affinity, Affinity::Before);
}

#[test]
fn up_on_the_first_row_and_down_on_the_last_move_to_the_document_edges() {
    let mut ed = wrapped("aa|aa bbbb cccc\nxy", 10);
    exec(&mut ed, "cursorUp");
    assert_eq!(head(&ed), 0);
    cursor_at(&mut ed, 15);
    exec(&mut ed, "cursorDown");
    assert_eq!(head(&ed), 17);
}

#[test]
fn select_to_the_row_end_extends_the_selection_to_the_break() {
    let mut ed = wrapped("aa|aa bbbb cccc\nxy", 10);
    assert_eq!(exec(&mut ed, "cursorEndSelect"), "aa«aa bbbb |»cccc\nxy");
}

#[test]
fn page_down_counts_display_rows() {
    let text: String = (0..20).map(|_| format!("{}\n", "a".repeat(20))).collect();
    let mut ed = wrapped(&text, 10);
    assert_eq!(ed.display_row_count(), 41);
    ed.set_viewport_rows(10);
    exec(&mut ed, "cursorPageDown");
    assert_eq!(head(&ed), 4 * 21);
    assert_eq!(ed.cursor_display_point(), DisplayPoint::new(8, 0));
}

#[test]
fn the_status_bar_position_is_the_buffer_line_and_column_on_a_wrapped_row() {
    let mut ed = wrapped("aaaa bbbb cccc\nxy", 10);
    cursor_at(&mut ed, 12);
    assert_eq!(ed.cursor_position(), (1, 13));
    cursor_at(&mut ed, 16);
    assert_eq!(ed.cursor_position(), (2, 2));
    cursor_at(&mut ed, 10);
    assert_eq!(ed.cursor_position(), (1, 11));
    ed.set_primary_affinity(Affinity::Before);
    assert_eq!(ed.cursor_position(), (1, 11));
}

#[test]
fn folded_rows_do_not_change_the_status_bar_position() {
    let mut ed = editor("a\n  b\n  c\nd|\ne");
    ed.refresh_folding();
    ed.fold_toggle(&[0]);
    assert!(ed.display_map().is_hidden(1));
    assert_eq!(ed.cursor_position(), (4, 2));
}

#[test]
fn tab_columns_are_buffer_columns_in_the_status_bar() {
    let ed = editor("\tab|");
    assert_eq!(ed.cursor_position(), (1, 7));
}

#[test]
fn go_to_line_columns_are_buffer_columns() {
    let ed = wrapped("aaaa bbbb cccc\nxy", 10);
    assert_eq!(ed.parse_goto_line("1:13").target, Some(12));
    assert!(ed.parse_goto_line("1:").label.ends_with("(from 1 to 15)."));
    assert_eq!(ed.parse_goto_line("2").target, Some(15));
    assert_eq!(ed.parse_goto_line("2:2").target, Some(16));

    let mut folded = editor("|a\n  b\nc");
    folded.refresh_folding();
    folded.fold_toggle(&[0]);
    assert_eq!(
        folded.parse_goto_line("3").target,
        Some(folded.rope().line_to_byte(2))
    );
    assert_eq!(folded.parse_goto_line("1").target, Some(0));
}

#[test]
fn the_goto_offset_label_uses_the_buffer_column() {
    let ed = wrapped("aaaa bbbb cccc\nxy", 10);
    assert_eq!(
        ed.parse_goto_line(":13").label,
        "Press 'Enter' to go to line 1 at column 13."
    );
}

#[test]
fn tab_key_pads_to_the_buffer_tab_stop_on_a_wrapped_row() {
    let mut ed = wrapped("aaaa bbbb |cccc", 10);
    exec(&mut ed, "tab");
    assert_eq!(ed.text(), "aaaa bbbb   cccc");
}

fn lines_of(n: usize, width: usize) -> String {
    (0..n).map(|i| format!("{i:0>width$}\n")).collect()
}

#[test]
fn rewrapping_keeps_the_top_line_in_view() {
    let mut ed = wrapped(&lines_of(50, 40), 20);
    assert_eq!(ed.display_row_count(), 101);
    ed.set_scroll_row(21.0);
    ed.set_wrap(Some(spec(10, WrapIndent::None)));
    assert_eq!(ed.scroll_row(), 42.0);
    ed.set_wrap(None);
    assert_eq!(ed.scroll_row(), 10.0);
}

#[test]
fn typing_re_wraps_the_edited_line_and_the_cursor_follows() {
    let mut ed = wrapped("aaaa bbbb|", 10);
    assert_eq!(ed.display_row_count(), 1);
    type_into(&mut ed, " c");
    assert_eq!(ed.display_row_count(), 2);
    assert_eq!(ed.cursor_display_point(), DisplayPoint::new(1, 1));
}

#[test]
fn an_edit_in_one_line_leaves_the_other_lines_wrapped_as_they_were() {
    let mut ed = wrapped("aaaa bbbb cccc\nxy|\nzz", 10);
    let before = ed.display_map().lines_wrapped();
    type_into(&mut ed, "q");
    assert_eq!(ed.display_map().lines_wrapped(), before + 1);
}

#[test]
fn toggle_word_wrap_sets_then_clears_the_override() {
    let mut ed = wrapped("aaaa bbbb cccc", 10);
    ed.set_word_wrap_setting(true);
    ed.toggle_word_wrap();
    assert_eq!(ed.word_wrap_override(), Some(false));
    ed.toggle_word_wrap();
    assert_eq!(ed.word_wrap_override(), None);
    let mut plain = editor("|aaaa bbbb cccc");
    plain.toggle_word_wrap();
    assert_eq!(plain.word_wrap_override(), Some(true));
    plain.toggle_word_wrap();
    assert_eq!(plain.word_wrap_override(), None);
}

#[test]
fn a_tab_size_change_rewraps_the_text() {
    let mut ed = wrapped("\t\t\t\tabc", 20);
    assert_eq!(ed.display_row_count(), 1);
    ed.set_tab_size(8);
    assert_eq!(ed.display_row_count(), 2);
    assert_eq!(ed.wrap_spec().unwrap().tab_size, 8);
}

#[test]
fn the_line_count_is_the_buffers() {
    let ed = wrapped("aaaa bbbb cccc\nxy", 10);
    assert_eq!(ed.line_count(), 2);
    assert_eq!(ed.display_row_count(), 3);
}

proptest! {
    #[test]
    fn a_display_point_with_either_affinity_round_trips_through_offset_at(
        text in proptest::collection::vec(prop::sample::select(vec!['a', 'b', ' ', 'c', '(', '日', '\n', '😀', '\t']), 0..60)
            .prop_map(|v| v.into_iter().collect::<String>()),
        column in 1u32..12,
        probes in proptest::collection::vec((0usize..80, any::<bool>()), 1..8),
    ) {
        let mut ed = editor(&format!("|{text}"));
        ed.set_wrap(Some(spec(column, WrapIndent::Same)));
        for (o, before) in probes {
            let o = ed.rope().clip(o.min(ed.rope().len_bytes()), Bias::Left);
            let aff = if before { Affinity::Before } else { Affinity::After };
            let p = ed.display_point_with(o, aff);
            prop_assert!(p.row < ed.display_row_count());
            // Tabs included: the display point and the offset agree on every tab stop, now
            // that a wrapped row's tab stops are the line's own.
            prop_assert_eq!(ed.offset_at(p, Bias::Left), o);
        }
    }
}

#[test]
fn alt_z_before_the_first_layout_flips_the_wrap_setting_not_the_missing_spec() {
    // `editor.wordWrap` is on but nothing has been laid out yet, so no wrap spec is set.
    let mut ed = editor("|abc");
    ed.set_word_wrap_setting(true);
    assert!(ed.wrap_spec().is_none());
    assert!(ed.word_wrap_enabled());
    ed.toggle_word_wrap();
    assert_eq!(ed.word_wrap_override(), Some(false), "on becomes off");
    assert!(!ed.word_wrap_enabled());
    ed.toggle_word_wrap();
    assert_eq!(ed.word_wrap_override(), None, "the second press clears it");
    assert!(ed.word_wrap_enabled());
    // With the setting off the first press turns it on.
    let mut ed = editor("|abc");
    ed.toggle_word_wrap();
    assert_eq!(ed.word_wrap_override(), Some(true));
}
