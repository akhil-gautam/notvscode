//! Column (box) selection tests (7A-2 Task 14, pre-audit T14-01..T14-10, R4).
use nv_editor::column_select::{column_from_visible, visible_column};
use nv_editor::testing::{editor, editor_with, exec, marked};
use nv_editor::{Editor, EditorOptions};
use nv_text::Buffer;
use std::time::Instant;

fn step(ed: &mut Editor, cmd: &str) -> String {
    exec(ed, cmd);
    marked(ed)
}

#[test]
fn visual_columns() {
    assert_eq!(visible_column("a\tb", 0, 4), 0);
    assert_eq!(visible_column("a\tb", 1, 4), 1);
    assert_eq!(visible_column("a\tb", 2, 4), 4);
    assert_eq!(visible_column("a\tb", 3, 4), 5);
    assert_eq!(visible_column("a\tb", 2, 2), 2);

    assert_eq!(column_from_visible("a\tb", 0, 4), 0);
    assert_eq!(column_from_visible("a\tb", 1, 4), 1);
    assert_eq!(column_from_visible("a\tb", 2, 4), 1);
    assert_eq!(column_from_visible("a\tb", 3, 4), 2);
    assert_eq!(column_from_visible("a\tb", 4, 4), 2);
    assert_eq!(column_from_visible("a\tb", 5, 4), 3);
    assert_eq!(column_from_visible("a\tb", 100, 4), 3);

    // Ties go left.
    assert_eq!(column_from_visible("\t", 2, 4), 0);

    // Grapheme clusters: fullwidth CJK and emoji are 2 wide, combining marks are 0 (T14-03).
    assert_eq!(column_from_visible("é😀x", 1, 4), 2);
    assert_eq!(column_from_visible("é😀x", 2, 4), 2);
    assert_eq!(column_from_visible("é😀x", 3, 4), 6);
    assert_eq!(visible_column("e\u{0301}x", 3, 4), 1);
    assert_eq!(visible_column("e\u{0301}x", 4, 4), 2);
    assert_eq!(visible_column("中a", 3, 4), 2);
    assert_eq!(column_from_visible("中a", 1, 4), 0);
    assert_eq!(column_from_visible("中a", 2, 4), 3);
}

#[test]
fn keyboard_box_follows_the_caret_down_and_right() {
    let mut ed = editor("ab|cd\nabcd\nabcd");
    assert_eq!(
        step(&mut ed, "cursorColumnSelectDown"),
        "ab‖cd\nab|cd\nabcd"
    );
    assert_eq!(
        step(&mut ed, "cursorColumnSelectDown"),
        "ab‖cd\nab|cd\nab|cd"
    );
    assert_eq!(
        step(&mut ed, "cursorColumnSelectRight"),
        "ab«c‖»d\nab«c|»d\nab«c|»d"
    );
    assert_eq!(
        step(&mut ed, "cursorColumnSelectRight"),
        "ab«cd‖»\nab«cd|»\nab«cd|»"
    );
    assert_eq!(
        step(&mut ed, "cursorColumnSelectRight"),
        "ab«cd‖»\nab«cd|»\nab«cd|»"
    );
    assert_eq!(
        step(&mut ed, "cursorColumnSelectLeft"),
        "ab«c‖»d\nab«c|»d\nab«c|»d"
    );
    assert_eq!(
        step(&mut ed, "cursorColumnSelectLeft"),
        "ab‖cd\nab|cd\nab|cd"
    );

    // Left past the anchor goes backward.
    let mut ed = editor("ab|cd\nabcd");
    assert_eq!(step(&mut ed, "cursorColumnSelectDown"), "ab‖cd\nab|cd");
    assert_eq!(step(&mut ed, "cursorColumnSelectLeft"), "a«‖b»cd\na«|b»cd");

    // Left at visual 0 stays.
    let mut ed = editor("|abcd\nabcd");
    assert_eq!(step(&mut ed, "cursorColumnSelectDown"), "‖abcd\n|abcd");
    assert_eq!(step(&mut ed, "cursorColumnSelectLeft"), "‖abcd\n|abcd");

    // Up from the bottom.
    let mut ed = editor("ab|cd\nabcd\nabcd");
    exec(&mut ed, "cursorColumnSelectDown");
    exec(&mut ed, "cursorColumnSelectDown");
    assert_eq!(step(&mut ed, "cursorColumnSelectUp"), "ab‖cd\nab|cd\nabcd");

    let mut ed = editor("abcd\nabcd\nab|cd");
    exec(&mut ed, "cursorColumnSelectUp");
    assert_eq!(step(&mut ed, "cursorColumnSelectUp"), "ab|cd\nab|cd\nab|cd");
    assert_eq!(
        step(&mut ed, "cursorColumnSelectRight"),
        "ab«c|»d\nab«c|»d\nab«c|»d"
    );

    // Page down / page up move by `viewport_rows - 2` (at least 1).
    let mut ed = editor("ab|cd\nabcd\nabcd\nabcd");
    ed.set_viewport_rows(4);
    assert_eq!(
        step(&mut ed, "cursorColumnSelectPageDown"),
        "ab‖cd\nab|cd\nab|cd\nabcd"
    );
    assert_eq!(
        step(&mut ed, "cursorColumnSelectPageUp"),
        "ab|cd\nabcd\nabcd\nabcd"
    );
}

#[test]
fn short_lines_are_skipped_not_extended() {
    let mut ed = editor("abc|d\nab\nabcd");
    exec(&mut ed, "cursorColumnSelectDown");
    assert_eq!(step(&mut ed, "cursorColumnSelectDown"), "abc‖d\nab|\nabc|d");
    assert_eq!(
        step(&mut ed, "cursorColumnSelectRight"),
        "abc«d‖»\nab\nabc«d|»"
    );
    assert_eq!(
        step(&mut ed, "cursorColumnSelectRight"),
        "abc«d‖»\nab\nabc«d|»"
    );
    assert_eq!(step(&mut ed, "cursorColumnSelectLeft"), "abc‖d\nab|\nabc|d");
}

#[test]
fn tabs_count_as_visual_columns() {
    let opts = EditorOptions {
        tab_size: 4,
        ..EditorOptions::default()
    };
    let mut ed = editor_with("a\tb\nabc|defgh", None, opts.clone());
    assert_eq!(step(&mut ed, "cursorColumnSelectUp"), "a\t|b\nabc|defgh");

    let mut ed = editor_with("a\tb\nabcdef|gh", None, opts);
    assert_eq!(step(&mut ed, "cursorColumnSelectUp"), "a\tb|\nabcdef|gh");
}

#[test]
fn mouse_boxes_use_virtual_columns() {
    let mut ed = editor("|abc\nab\nabcd");
    ed.column_select_start(0, 6);
    ed.column_select_extend(2, 6);
    assert_eq!(marked(&ed), "abc‖\nab|\nabcd|");

    ed.column_select_start(0, 1);
    ed.column_select_extend(2, 3);
    assert_eq!(marked(&ed), "a«bc‖»\na«b|»\na«bc|»d");

    ed.column_select_start(2, 1);
    ed.column_select_extend(0, 3);
    assert_eq!(marked(&ed), "a«bc|»\na«b|»\na«bc|»d");
    assert_eq!(ed.selections().primary_index(), 2);

    ed.column_select_extend(1, 3);
    assert_eq!(marked(&ed), "abc\na«b|»\na«bc|»d");
}

#[test]
fn a_huge_visual_column_is_clamped_and_cursor_count_is_limited() {
    let t0 = Instant::now();
    let mut ed = editor("|abc\nab\nabcd");
    ed.column_select_start(0, 4_000_000_000);
    ed.column_select_extend(2, 4_000_000_000);
    assert_eq!(marked(&ed), "abc‖\nab|\nabcd|");
    assert!(t0.elapsed().as_millis() < 100);
    assert_eq!(column_from_visible("abc", usize::MAX, 4), 3);

    let many = "x\n".repeat(19_999) + "x";
    let mut ed = Editor::new(Buffer::new(&many), None, EditorOptions::default());
    ed.column_select_start(0, 0);
    ed.column_select_extend(19_999, 0);
    assert_eq!(ed.selections().len(), 10_000);
    assert_eq!(ed.selections().primary_index(), 0);
    let rope = ed.rope();
    assert_eq!(rope.byte_to_line(ed.selections().ranges()[0].head), 0);
    assert_eq!(
        rope.byte_to_line(ed.selections().ranges()[9_999].head),
        9_999
    );

    ed.column_select_start(19_999, 0);
    ed.column_select_extend(0, 0);
    assert_eq!(ed.selections().len(), 10_000);
    assert_eq!(rope.byte_to_line(ed.selections().ranges()[0].head), 10_000);
    assert_eq!(
        rope.byte_to_line(ed.selections().ranges()[9_999].head),
        19_999
    );
    assert_eq!(rope.byte_to_line(ed.selections().primary().head), 19_999);

    let opts = EditorOptions {
        multi_cursor_limit: 5,
        ..EditorOptions::default()
    };
    let mut ed = Editor::new(Buffer::new(&many), None, opts);
    ed.column_select_start(0, 0);
    ed.column_select_extend(19_999, 0);
    assert_eq!(ed.selections().len(), 5);

    let opts = EditorOptions {
        multi_cursor_limit: 1,
        ..EditorOptions::default()
    };
    let mut ed = editor_with("|a\nb\nc", None, opts);
    ed.column_select_start(0, 0);
    ed.column_select_extend(2, 0);
    assert_eq!(ed.selections().len(), 1);
}

#[test]
fn toggle_column_selection() {
    let mut ed = editor("a«bc\nde|»f");
    assert!(!ed.options.column_selection);
    assert_eq!(
        step(&mut ed, "editor.action.toggleColumnSelection"),
        "a«b‖»c\nd«e|»f"
    );
    assert!(ed.options.column_selection);
    assert_eq!(
        step(&mut ed, "editor.action.toggleColumnSelection"),
        "a«bc\nde|»f"
    );
    assert!(!ed.options.column_selection);

    // Works in read-only editors too.
    let opts = EditorOptions {
        read_only: true,
        ..EditorOptions::default()
    };
    let mut ed = editor_with("a«bc\nde|»f", None, opts);
    assert_eq!(
        step(&mut ed, "editor.action.toggleColumnSelection"),
        "a«b‖»c\nd«e|»f"
    );
    assert!(ed.options.column_selection);
}

#[test]
fn state_is_dropped_by_other_selection_changes() {
    let mut ed = editor("ab|cd\nabcd\nabcd");
    assert_eq!(
        step(&mut ed, "cursorColumnSelectDown"),
        "ab‖cd\nab|cd\nabcd"
    );
    assert_eq!(step(&mut ed, "cursorRight"), "abc‖d\nabc|d\nabcd");
    assert_eq!(
        step(&mut ed, "cursorColumnSelectDown"),
        "abc‖d\nabc|d\nabcd"
    );
}

#[test]
fn column_select_skips_folded_rows() {
    // Pre-audit T14-06: column select works in display rows and never places cursors inside folds.
    let mut ed = editor("aa|aa\n  bb\n  cc\ndddd");
    let v = ed.version();
    ed.set_provider_fold_ranges(
        v,
        vec![nv_editor::folding::FoldRange {
            start: 0,
            end: 2,
            kind: None,
        }],
    );
    exec(&mut ed, "editor.fold");
    assert_eq!(
        step(&mut ed, "cursorColumnSelectDown"),
        "aa‖aa\n  bb\n  cc\ndd|dd"
    );
    assert_eq!(ed.selections().len(), 2);
}
