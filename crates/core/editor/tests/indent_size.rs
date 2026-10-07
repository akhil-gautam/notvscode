//! `editor.indentSize` (a number of columns, or `None` to follow the tab size) and
//! `editor.scrollBeyondLastLine`, as the editor consumes them.
use nv_editor::testing::{editor_with, exec};
use nv_editor::{Editor, EditorOptions};

fn with(marked: &str, tab_size: u32, indent_size: Option<u32>) -> Editor {
    editor_with(
        marked,
        None,
        EditorOptions {
            tab_size,
            indent_size,
            ..EditorOptions::default()
        },
    )
}

#[test]
fn tab_inserts_to_the_next_indent_stop_of_the_indent_size() {
    let mut ed = with("|x", 4, Some(2));
    assert_eq!(exec(&mut ed, "tab"), "  |x");
    let mut ed = with("a|x", 4, Some(2));
    assert_eq!(exec(&mut ed, "tab"), "a |x");
    let mut ed = with("|x", 4, None);
    assert_eq!(
        exec(&mut ed, "tab"),
        "    |x",
        "no indent size: the tab size"
    );
}

#[test]
fn indent_and_outdent_step_by_the_indent_size() {
    let mut ed = with("|a\nb", 4, Some(2));
    assert_eq!(exec(&mut ed, "editor.action.indentLines"), "  |a\nb");
    assert_eq!(exec(&mut ed, "editor.action.indentLines"), "    |a\nb");
    assert_eq!(exec(&mut ed, "editor.action.outdentLines"), "  |a\nb");
}

#[test]
fn indent_guides_step_by_the_indent_size() {
    let text = "|a\n    b\n        c\n        d";
    let ed2 = with(text, 4, Some(2));
    let ed4 = with(text, 4, None);
    let rows = [0, 1, 2, 3];
    assert_eq!(ed2.indent_guides(&rows), [0, 2, 4, 4]);
    assert_eq!(ed4.indent_guides(&rows), [0, 1, 2, 2]);
}

#[test]
fn the_indent_size_reader_follows_the_tab_size_by_default() {
    let mut ed = with("|x", 3, None);
    assert_eq!(ed.indent_size(), 3);
    ed.options.indent_size = Some(8);
    assert_eq!(ed.indent_size(), 8);
    ed.options.indent_size = Some(0);
    assert_eq!(ed.indent_size(), 1, "never below one column");
}

#[test]
fn without_scrolling_beyond_the_last_line_the_last_row_stays_at_the_bottom() {
    let text = (0..50).map(|i| format!("l{i}\n")).collect::<String>();
    let mut ed = with(&format!("|{text}"), 4, None);
    ed.set_viewport_rows(10);
    ed.set_scroll_row(1000.0);
    assert_eq!(
        ed.scroll_row(),
        50.0,
        "beyond: the last line reaches the top"
    );
    ed.options.scroll_beyond_last_line = false;
    ed.set_scroll_row(1000.0);
    assert_eq!(
        ed.scroll_row(),
        41.0,
        "the last row at the bottom of a 10-row viewport"
    );
}

#[test]
fn growing_the_window_pulls_the_scroll_back_when_the_last_row_may_not_leave_the_bottom() {
    let text = (0..50).map(|i| format!("l{i}\n")).collect::<String>();
    let mut ed = with(&format!("|{text}"), 4, None);
    ed.options.scroll_beyond_last_line = false;
    ed.set_viewport_rows(10);
    ed.set_scroll_row(1000.0);
    assert_eq!(ed.scroll_row(), 41.0);
    // A taller window shows more rows below the scroll: no blank rows under the last line.
    ed.set_viewport_rows(20);
    assert_eq!(ed.scroll_row(), 31.0);
    // Beyond-last-line on: the last line may sit at the top, so nothing is pulled back.
    ed.options.scroll_beyond_last_line = true;
    ed.set_scroll_row(1000.0);
    ed.set_viewport_rows(30);
    assert_eq!(ed.scroll_row(), 50.0);
}

#[test]
fn a_fractional_viewport_stops_the_scroll_at_the_true_bottom() {
    let text = (0..50).map(|i| format!("l{i}\n")).collect::<String>();
    let mut ed = with(&format!("|{text}"), 4, None);
    ed.options.scroll_beyond_last_line = false;
    // 10.5 rows fit: the last row's bottom meets the viewport's bottom at 51 - 10.5, not 51 - 10.
    ed.set_viewport_extent(10.5);
    assert_eq!(ed.viewport_rows(), 10);
    ed.set_scroll_row(1000.0);
    assert_eq!(ed.scroll_row(), 40.5);
}
