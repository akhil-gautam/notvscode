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
