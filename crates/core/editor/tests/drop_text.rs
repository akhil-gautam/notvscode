use nv_editor::EditorOptions;
use nv_editor::testing::{editor, editor_with, exec, marked};

#[test]
fn drop_text_moves_and_copies() {
    let mut ed = editor("«ab|»cd ef");
    assert!(ed.drop_text(0..2, 5, false));
    assert_eq!(marked(&ed), "cd «ab|»ef");

    let mut ed = editor("ab cd «ef|»");
    assert!(ed.drop_text(6..8, 3, false));
    assert_eq!(marked(&ed), "ab «ef|»cd ");

    let mut ed = editor("«ab|»cd");
    assert!(ed.drop_text(0..2, 4, true));
    assert_eq!(marked(&ed), "abcd«ab|»");

    let mut ed = editor("«ab|»cd");
    assert!(ed.drop_text(0..2, 0, true));
    assert_eq!(marked(&ed), "«ab|»abcd");

    let mut ed = editor("«ab|»cd");
    assert!(ed.drop_text(0..2, 2, true));
    assert_eq!(marked(&ed), "ab«ab|»cd");

    let mut ed = editor("«a\nb|»\nc\nd");
    assert!(ed.drop_text(0..3, 7, false));
    assert_eq!(marked(&ed), "\nc\nd«a\nb|»");

    let mut ed = editor("«é|»a b");
    assert!(ed.drop_text(0..2, 4, false));
    assert_eq!(marked(&ed), "a «é|»b");

    let mut ed = editor("«ab|» «cd|» e");
    assert!(ed.drop_text(0..2, 7, false));
    assert_eq!(marked(&ed), " cd e«ab|»");
    assert_eq!(ed.selections().len(), 1);
}

#[test]
fn drop_text_refuses_what_the_bundle_refuses() {
    for (src, target, copy) in [
        (0..2, 0, false),
        (0..2, 2, false),
        (0..2, 1, false),
        (0..2, 1, true),
        (0..2, 99, false),
        (0..99, 3, false),
        (1..1, 3, false),
    ] {
        let mut ed = editor("«ab|»cd");
        let before_ver = ed.version();
        assert!(!ed.drop_text(src.clone(), target, copy));
        assert_eq!(marked(&ed), "«ab|»cd");
        assert_eq!(ed.version(), before_ver);
    }

    // Inside a multibyte character.
    for (src, target) in [(0..1, 3), (0..2, 1)] {
        let mut ed = editor("«é|»x");
        let before_ver = ed.version();
        assert!(!ed.drop_text(src, target, false));
        assert_eq!(marked(&ed), "«é|»x");
        assert_eq!(ed.version(), before_ver);
    }

    // Read-only, drag_and_drop off, column_selection on.
    for opts in [
        EditorOptions {
            read_only: true,
            ..Default::default()
        },
        EditorOptions {
            drag_and_drop: false,
            ..Default::default()
        },
        EditorOptions {
            column_selection: true,
            ..Default::default()
        },
    ] {
        let mut ed = editor_with("«ab|»cd", None, opts);
        let before_ver = ed.version();
        assert!(!ed.drop_text(0..2, 4, false));
        assert_eq!(marked(&ed), "«ab|»cd");
        assert_eq!(ed.version(), before_ver);
    }
}

#[test]
fn drop_text_is_one_undo_step() {
    let mut ed = editor("«ab|»cd ef");
    assert!(ed.drop_text(0..2, 5, false));
    assert_eq!(ed.text(), "cd abef");
    exec(&mut ed, "undo");
    assert_eq!(ed.text(), "abcd ef");
}

#[test]
fn drag_source_at() {
    let ed = editor("a«bc|»d");
    assert_eq!(ed.drag_source_at(0), None);
    assert_eq!(ed.drag_source_at(1), Some(1..3));
    assert_eq!(ed.drag_source_at(2), Some(1..3));
    assert_eq!(ed.drag_source_at(3), Some(1..3));
    assert_eq!(ed.drag_source_at(4), None);

    let ed = editor("a|bcd");
    assert_eq!(ed.drag_source_at(1), None);

    // T19-03: only the primary selection starts a drag (last range is primary by default).
    let ed = editor("«ab|» «cd|»");
    assert_eq!(ed.drag_source_at(2), None);
    assert_eq!(ed.drag_source_at(3), Some(3..5));
    assert_eq!(ed.drag_source_at(5), Some(3..5));

    // When the first selection is primary (marked with `‖`), only it starts a drag.
    let ed = editor("«ab‖» «cd|»");
    assert_eq!(ed.drag_source_at(2), Some(0..2));
    assert_eq!(ed.drag_source_at(3), None);

    // Option guards match VS Code's mouse handler (WB 1043866).
    for opts in [
        EditorOptions {
            read_only: true,
            ..Default::default()
        },
        EditorOptions {
            drag_and_drop: false,
            ..Default::default()
        },
        EditorOptions {
            column_selection: true,
            ..Default::default()
        },
    ] {
        let ed = editor_with("a«bc|»d", None, opts);
        assert_eq!(ed.drag_source_at(2), None);
    }
}
