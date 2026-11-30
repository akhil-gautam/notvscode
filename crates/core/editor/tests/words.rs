use nv_editor::{
    DEFAULT_WORD_SEPARATORS as SEPS, registry,
    testing::editor,
    words::{delete_word_left_target, delete_word_right_target, is_whole_word, word_at},
};

#[test]
fn delete_word_targets_follow_the_whitespace_heuristic() {
    assert_eq!(delete_word_left_target("foo bar", 7, SEPS), 4);
    assert_eq!(delete_word_left_target("foo  bar", 5, SEPS), 3);
    assert_eq!(delete_word_left_target("foo bar", 4, SEPS), 0);
    assert_eq!(delete_word_left_target("a.b", 2, SEPS), 1);
    assert_eq!(delete_word_left_target("  x", 2, SEPS), 0);
    assert_eq!(delete_word_right_target("foo bar", 0, SEPS), 3);
    assert_eq!(delete_word_right_target("foo  bar", 3, SEPS), 5);
    // Pre-audit T9-07: on the right one whitespace char is enough (VS Code
    // `_deleteWordRightWhitespace`); this pinned 7 before.
    assert_eq!(delete_word_right_target("foo bar", 3, SEPS), 4);
    assert_eq!(delete_word_right_target("foo", 3, SEPS), 3);
    // NBSP is not whitespace, so it does not trigger the heuristic.
    assert_eq!(delete_word_left_target("a\u{a0}\u{a0}", 5, SEPS), 0);
}

#[test]
fn word_at_prefers_the_word_under_then_before_the_column() {
    assert_eq!(word_at("foo.bar", 1, SEPS), Some(0..3));
    assert_eq!(word_at("foo.bar", 3, SEPS), Some(0..3));
    assert_eq!(word_at("foo.bar", 4, SEPS), Some(4..7));
    assert_eq!(word_at("a . b", 2, SEPS), None);
    assert_eq!(word_at("", 0, SEPS), None);
}

#[test]
fn is_whole_word_checks_both_neighbours() {
    assert!(is_whole_word("a foo.b", 2..5, SEPS));
    assert!(is_whole_word("foo", 0..3, SEPS));
    assert!(!is_whole_word("foobar", 0..3, SEPS));
    assert!(!is_whole_word("xfoo", 1..4, SEPS));
}

#[test]
fn the_registry_builds_and_unknown_ids_are_not_run() {
    assert_eq!(
        registry().len(),
        nv_editor::COMMANDS.len() + nv_editor::DISPLAY_COMMANDS.len()
    );
    let mut ed = editor("a|b");
    assert!(
        !ed.run("no.such.command", &nv_command::Args::none())
            .unwrap()
    );
    assert_eq!(nv_editor::testing::marked(&ed), "a|b");
}
