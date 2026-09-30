//! The editor status bar items: position, indentation, encoding, line ending, language.
mod support;

use gpui::TestAppContext;
use support::setup;

#[gpui::test]
fn a_rust_file_shows_the_vs_code_items(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file("main.rs", "fn main() {}\n");
    h.open(cx, &path);
    assert_eq!(
        h.status(cx),
        vec!["Ln 1, Col 1", "Spaces: 4", "UTF-8", "LF", "Rust"]
    );
}

#[gpui::test]
fn the_position_follows_the_cursor(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file("a.txt", "hello\n\tx\n");
    h.open(cx, &path);
    cx.simulate_keystrokes(h.any, "cmd-right");
    assert_eq!(h.status(cx)[0], "Ln 1, Col 6");
    // Columns are visual: after a tab the cursor is at column 5.
    cx.simulate_keystrokes(h.any, "down cmd-left");
    assert_eq!(h.status(cx)[0], "Ln 2, Col 5");
    assert_eq!(h.status(cx)[4], "Plain Text");
}

#[gpui::test]
fn selection_count_shows_in_the_status_bar(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("s.txt", "héllo");
    h.open(cx, &p);
    cx.simulate_keystrokes(h.any, "shift-right shift-right");
    assert_eq!(h.status(cx)[0], "Ln 1, Col 3 (2 selected)");
}

#[gpui::test]
fn crlf_and_non_utf8_files(cx: &mut TestAppContext) {
    let h = setup(cx);
    let crlf = h.file("w.py", "a\r\nb\r\n");
    h.open(cx, &crlf);
    assert_eq!(
        h.status(cx),
        vec!["Ln 1, Col 1", "Spaces: 4", "UTF-8", "CRLF", "Python"]
    );
    let bin = h.dir.join("latin1.txt");
    std::fs::write(&bin, b"caf\xe9\n").unwrap();
    h.open(cx, &bin);
    assert_eq!(h.status(cx)[2], "Unknown");
}

#[gpui::test]
fn no_editor_no_items(cx: &mut TestAppContext) {
    let h = setup(cx);
    assert!(h.status(cx).is_empty());
}

#[gpui::test]
fn several_selections_show_vs_codes_label(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("m.txt", "ab\nab\n");
    h.open(cx, &p);
    cx.simulate_keystrokes(h.any, "cmd-alt-down");
    assert_eq!(h.status(cx)[0], "2 selections");
    cx.simulate_keystrokes(h.any, "escape shift-right");
    assert_eq!(h.status(cx)[0], "Ln 1, Col 2 (1 selected)");
    cx.simulate_keystrokes(h.any, "cmd-d");
    assert_eq!(h.status(cx)[0], "2 selections (2 characters selected)");
}

#[gpui::test]
fn selected_characters_count_code_points_and_line_breaks(cx: &mut TestAppContext) {
    let h = setup(cx);
    // VS Code `getCharacterCountInRange`: a surrogate pair is one character, each line
    // break counts the model's EOL length (2 for CRLF).
    let p = h.file("c.txt", "😀x\r\ny");
    h.open(cx, &p);
    cx.simulate_keystrokes(h.any, "cmd-a");
    assert_eq!(h.status(cx)[0], "Ln 2, Col 2 (5 selected)");
}

#[gpui::test]
fn the_column_counts_code_points_and_tab_stops(cx: &mut TestAppContext) {
    let h = setup(cx);
    // VS Code `toStatusbarColumn`: one per code point, tabs to the next tab stop.
    let p = h.file("w.txt", "😀日本x\na\tb\n");
    h.open(cx, &p);
    cx.simulate_keystrokes(h.any, "cmd-right");
    assert_eq!(h.status(cx)[0], "Ln 1, Col 5");
    cx.simulate_keystrokes(h.any, "down cmd-right");
    assert_eq!(h.status(cx)[0], "Ln 2, Col 6");
}

#[gpui::test]
fn a_bom_file_shows_utf8_with_bom(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.dir.join("bom.txt");
    std::fs::write(&p, b"\xef\xbb\xbfabc").unwrap();
    h.open(cx, &p);
    assert_eq!(h.text(cx), "abc");
    assert_eq!(h.status(cx)[2], "UTF-8 with BOM");
}

#[gpui::test]
fn indentation_with_tabs_shows_tab_size(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("t.txt", "a");
    h.open(cx, &p);
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    ed.options.insert_spaces = false;
                    ed.set_tab_size(8);
                })
            })
        })
        .unwrap();
    assert_eq!(h.status(cx)[1], "Tab Size: 8");
}

#[gpui::test]
fn status_items_are_spaced_like_vs_code(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file("main.rs", "fn main() {}\n");
    h.open(cx, &path);
    let label = |cx: &mut TestAppContext, s: &'static str| {
        h.bounds(cx, s).unwrap_or_else(|| panic!("{s} not drawn"))
    };
    let bar = label(cx, "status-bar").right().as_f32();
    // `.statusbar-item-label{margin:0 3px;padding:0 5px}`: 6px between label boxes.
    let a = label(cx, "status-right-0");
    let b = label(cx, "status-right-1");
    assert_eq!((b.left() - a.right()).as_f32(), 6.0);
    // First left item (floating panels): bar padding 6, item and label padding-left 4
    // (`--modern-ui-floating-card-margin`), margin 3.
    let first = label(cx, "status-left-0");
    assert_eq!(first.left().as_f32(), 6.0 + 4.0 + 3.0);
    // Last right item (the bell): item padding-right 2, then the bar's 6.
    let last = label(cx, "status-right-5");
    assert_eq!(last.right().as_f32(), bar - 6.0 - 2.0 - 3.0);
}
