//! `editor.detectIndentation`: VS Code's `guessIndentation` cases.
use nv_editor::{GuessedIndentation, guess_indentation};
use nv_text::Rope;

fn guess(text: &str, tab_size: u32, insert_spaces: bool) -> (u32, bool) {
    let GuessedIndentation {
        tab_size,
        insert_spaces,
    } = guess_indentation(&Rope::from_str(text), tab_size, insert_spaces);
    (tab_size, insert_spaces)
}

#[test]
fn nothing_indented_keeps_the_defaults() {
    assert_eq!(guess("", 4, true), (4, true));
    assert_eq!(guess("a\nb\n\n   \nc", 4, true), (4, true));
    assert_eq!(guess("a\nb", 2, false), (2, false));
}

#[test]
fn spaces_guess_the_tab_size() {
    let two = "fn a() {\n  if x {\n    y();\n  }\n}\n";
    assert_eq!(guess(two, 4, true), (2, true));
    assert_eq!(
        guess(two, 4, false),
        (2, true),
        "spaces win over the default"
    );
    let four = "fn a() {\n    if x {\n        y();\n    }\n}\n";
    assert_eq!(guess(four, 2, true), (4, true));
    let three = "a\n   b\n      c\n   d\n";
    assert_eq!(guess(three, 4, true), (3, true));
    // 2 wins over 4 when it is at least half as common.
    let mixed = "a\n    b\nc\n  d\n";
    assert_eq!(guess(mixed, 8, true), (2, true));
    let mostly_four = "a\n    b\nc\n    d\ne\n  f\n";
    assert_eq!(guess(mostly_four, 8, true), (4, true));
}

#[test]
fn tabs_turn_spaces_off_and_keep_the_tab_size() {
    let tabs = "fn a() {\n\tif x {\n\t\ty();\n\t}\n}\n";
    assert_eq!(guess(tabs, 4, true), (4, false));
    assert_eq!(guess(tabs, 8, true), (8, false));
    // A tie keeps the default, and spaces then guess the size.
    assert_eq!(guess("a\n\tb\nc\n  d\n", 4, true), (2, true));
    assert_eq!(guess("a\n\tb\nc\n  d\n", 4, false), (4, false));
}

#[test]
fn alignment_after_a_comma_is_no_hint() {
    let aligned = "const a = 1,\n      b = 2;\nx\n";
    assert_eq!(guess(aligned, 4, true), (4, true));
    // Unless it equals the default tab size with spaces on (a nested list).
    let list = "- item1,\n  - item2\n";
    assert_eq!(guess(list, 2, true), (2, true));
    assert_eq!(guess(list, 4, true), (4, true));
}
