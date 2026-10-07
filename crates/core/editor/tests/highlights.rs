//! The matching-bracket highlight (`a5._recomputeBrackets`) and the selection highlight
//! (`mae`): which ranges the editor asks the view to paint around its selections.
#![allow(clippy::single_range_in_vec_init)]
use nv_editor::testing::{bracket_work, editor, editor_with, exec, type_into};
use nv_editor::{BracketHighlight, Editor, EditorOptions, SelectionHighlightOptions};
use nv_settings::{MatchBrackets, SelectedTextMatchMode};

fn opts() -> SelectionHighlightOptions {
    SelectionHighlightOptions {
        enabled: true,
        max_length: 200,
        multiline: false,
        match_mode: SelectedTextMatchMode::FindOptions,
    }
}

fn pair(
    open: std::ops::Range<usize>,
    close: std::ops::Range<usize>,
    overview: bool,
) -> BracketHighlight {
    BracketHighlight {
        open,
        close,
        overview,
    }
}

fn brackets(marked: &str, mode: MatchBrackets) -> Vec<BracketHighlight> {
    editor(marked).bracket_highlights(mode, true)
}

#[test]
fn a_cursor_next_to_a_bracket_highlights_it_and_its_partner() {
    assert_eq!(
        brackets("(a b)|", MatchBrackets::Always),
        [pair(0..1, 4..5, true)]
    );
    assert_eq!(
        brackets("|(a)", MatchBrackets::Always),
        [pair(0..1, 2..3, true)]
    );
}

#[test]
fn the_bracket_that_starts_at_the_cursor_wins_over_the_one_ending_there() {
    assert_eq!(
        brackets("(a)|(b)", MatchBrackets::Always),
        [pair(3..4, 5..6, true)]
    );
    assert_eq!(
        brackets("((a)|)", MatchBrackets::Always),
        [pair(0..1, 4..5, true)]
    );
}

#[test]
fn always_falls_back_to_the_enclosing_pair_without_an_overview_mark() {
    assert_eq!(
        brackets("(a |b)", MatchBrackets::Always),
        [pair(0..1, 4..5, false)]
    );
    assert_eq!(brackets("(a |b)", MatchBrackets::Near), []);
}

#[test]
fn never_highlights_nothing() {
    assert_eq!(brackets("(a)|", MatchBrackets::Never), []);
}

#[test]
fn an_unfocused_editor_highlights_no_brackets() {
    let mut ed = editor("(a b)|");
    assert_eq!(ed.bracket_highlights(MatchBrackets::Always, false), []);
    assert_eq!(ed.bracket_highlights(MatchBrackets::Always, true).len(), 1);
}

#[test]
fn only_empty_selections_count() {
    assert_eq!(brackets("«(a)»", MatchBrackets::Always), []);
    assert_eq!(
        brackets("(a|b) «c»", MatchBrackets::Always),
        [pair(0..1, 3..4, false)]
    );
}

#[test]
fn more_than_100_selections_highlight_nothing() {
    let lines = |n: usize| (0..n).map(|_| "(a|)").collect::<Vec<_>>().join("\n");
    assert_eq!(brackets(&lines(101), MatchBrackets::Always), []);
    let hundred = brackets(&lines(100), MatchBrackets::Always);
    assert_eq!(hundred.len(), 100);
    assert!(
        hundred
            .windows(2)
            .all(|w| w[0].open.start < w[1].open.start)
    );
}

#[test]
fn cursors_touching_one_pair_give_it_once() {
    assert_eq!(
        brackets("(|a|)", MatchBrackets::Always),
        [pair(0..1, 2..3, true)]
    );
}

#[test]
fn brackets_inside_strings_do_not_match() {
    let mut ed = editor_with("let s = \"(|\";", Some("rust"), EditorOptions::default());
    assert_eq!(ed.bracket_highlights(MatchBrackets::Near, true), []);
}

#[test]
fn a_bracket_in_a_string_is_skipped_when_looking_for_the_partner() {
    let mut ed = editor_with("f(\"(\")|", Some("rust"), EditorOptions::default());
    assert_eq!(
        ed.bracket_highlights(MatchBrackets::Near, true),
        [pair(1..2, 5..6, true)]
    );
}

#[test]
fn repeat_calls_do_no_new_scan_work() {
    let mut ed = editor("(a b)|");
    ed.bracket_highlights(MatchBrackets::Always, true);
    let work = bracket_work(&ed);
    assert!(work > 0);
    ed.bracket_highlights(MatchBrackets::Always, true);
    assert_eq!(bracket_work(&ed), work);
    type_into(&mut ed, "x");
    ed.bracket_highlights(MatchBrackets::Always, true);
    assert!(bracket_work(&ed) > work);
}

fn none() -> Vec<std::ops::Range<usize>> {
    Vec::new()
}

fn ranges(marked: &str) -> Vec<std::ops::Range<usize>> {
    editor(marked).selection_highlights(&opts(), true)
}

#[test]
fn a_selection_highlights_its_other_occurrences() {
    assert_eq!(ranges("foo bar «foo» baz foo"), [0..3, 16..19]);
}

#[test]
fn the_selection_is_not_highlighted_but_an_adjacent_match_is() {
    assert_eq!(ranges("«ab»ab"), [2..4]);
}

#[test]
fn matches_ignore_case_with_the_default_find_options() {
    assert_eq!(ranges("«Foo» foo FOO"), [4..7, 8..11]);
    let mut ed = editor("«Foo» foo FOO");
    let cs = SelectionHighlightOptions {
        match_mode: SelectedTextMatchMode::CaseSensitive,
        ..opts()
    };
    assert_eq!(ed.selection_highlights(&cs, true), none());
    // The find widget's match-case option reaches `findOptions` also while it is closed.
    ed.set_find_options(false, false, true);
    assert_eq!(ed.selection_highlights(&opts(), true), none());
    let ci = SelectionHighlightOptions {
        match_mode: SelectedTextMatchMode::CaseInsensitive,
        ..opts()
    };
    assert_eq!(ed.selection_highlights(&ci, true), [4..7, 8..11]);
}

#[test]
fn whole_word_comes_only_from_the_find_options() {
    let mut ed = editor("«foo» foobar");
    assert_eq!(ed.selection_highlights(&opts(), true), [4..7]);
    ed.set_find_options(false, true, false);
    assert_eq!(ed.selection_highlights(&opts(), true), none());
    let cs = SelectionHighlightOptions {
        match_mode: SelectedTextMatchMode::CaseSensitive,
        ..opts()
    };
    assert_eq!(ed.selection_highlights(&cs, true), [4..7]);
}

#[test]
fn an_empty_selection_highlights_nothing() {
    assert_eq!(ranges("foo| foo"), none());
}

#[test]
fn blank_selections_are_not_searched() {
    assert_eq!(ranges("a«  »b  c"), none());
    assert_eq!(ranges("a«\t »b\t c"), none());
}

#[test]
fn long_selections_are_not_searched() {
    let at = |max_length| SelectionHighlightOptions {
        max_length,
        ..opts()
    };
    assert_eq!(
        editor("«abcd» abcd").selection_highlights(&at(3), true),
        none()
    );
    assert_eq!(
        editor("«abcd» abcd").selection_highlights(&at(0), true),
        [5..9]
    );
    // Two astral chars are four UTF-16 units.
    assert_eq!(
        editor("«😀😀» 😀😀").selection_highlights(&at(3), true),
        none()
    );
}

#[test]
fn multiline_selections_need_the_option() {
    let multi = SelectionHighlightOptions {
        multiline: true,
        ..opts()
    };
    assert_eq!(ranges("«a\nb»\na\nb"), none());
    assert_eq!(
        editor("«a\nb»\na\nb").selection_highlights(&multi, true),
        [4..7]
    );
}

#[test]
fn several_selections_must_hold_the_same_text() {
    assert_eq!(ranges("«ab» x «ab» x ab"), [10..12]);
    assert_eq!(ranges("«ab» «cd»"), none());
    assert_eq!(ranges("«ab» x | ab"), none());
    assert_eq!(ranges("«ab» «AB» ab"), [6..8]);
}

#[test]
fn at_most_999_matches() {
    let text = format!("{}«a» ", "a ".repeat(2000));
    assert_eq!(ranges(&text).len(), 999);
}

#[test]
fn a_find_widget_showing_the_same_string_hides_the_highlights() {
    let mut ed = editor("foo bar «foo» baz foo");
    exec(&mut ed, "actions.find");
    assert!(ed.find_state().revealed);
    assert_eq!(ed.find_state().search, "foo");
    assert_eq!(ed.selection_highlights(&opts(), false), none());
    assert_eq!(ed.selection_highlights(&opts(), true), [0..3, 16..19]);
    // A regular expression is not what the widget highlights literally.
    ed.set_find_options(true, false, false);
    assert_eq!(ed.selection_highlights(&opts(), false), [0..3, 16..19]);
    // Closed, the usual list.
    exec(&mut ed, "closeFindWidget");
    ed.set_find_options(false, false, false);
    assert_eq!(ed.selection_highlights(&opts(), false), [0..3, 16..19]);
}

#[test]
fn disabled_gives_nothing() {
    let off = SelectionHighlightOptions {
        enabled: false,
        ..opts()
    };
    assert_eq!(editor("«ab» ab").selection_highlights(&off, true), none());
}

#[allow(dead_code)]
fn unused(_: &Editor) {}

#[test]
fn whole_word_matches_stop_at_line_breaks() {
    let mut ed = editor("«foo» bar foo\nfoo\nx");
    ed.set_find_options(false, true, true);
    assert_eq!(ed.selection_highlights(&opts(), true), vec![8..11, 12..15]);
}

#[test]
fn a_selection_over_three_times_the_limit_in_bytes_is_decided_without_a_search() {
    let at = |max_length| SelectionHighlightOptions {
        max_length,
        ..opts()
    };
    let long = "a".repeat(601);
    assert_eq!(
        editor(&format!("«{long}» {long}")).selection_highlights(&at(200), true),
        none()
    );
    // 200 two-byte chars are 200 UTF-16 units: within the limit although over 200 bytes.
    let wide = "é".repeat(200);
    let found = editor(&format!("«{wide}» {wide}")).selection_highlights(&at(200), true);
    assert_eq!(found.len(), 1);
    // Three-byte chars: one unit each, 600 bytes for 200 units, still within.
    let tri = "€".repeat(200);
    assert_eq!(
        editor(&format!("«{tri}» {tri}"))
            .selection_highlights(&at(200), true)
            .len(),
        1
    );
}

#[test]
fn one_call_over_many_unmatched_openers_stops_at_its_byte_budget() {
    // `matchBracket` and `findEnclosingBrackets` give 20 ms (bundle `timeoutMs`); the work
    // bound is PAIR_CALL_BUDGET bytes. Every `(` here is unmatched, so each would send a
    // forward search over the rest of the reach.
    let line = "((((((((((((((((((((((((((((((((((((((((((((((((((\n";
    let text: String = line.repeat(2_500);
    let mut ed = editor(&format!("{text}|x"));
    let before = bracket_work(&ed);
    let found = ed.bracket_highlights(MatchBrackets::Always, true);
    let work = bracket_work(&ed) - before;
    assert!(found.is_empty(), "{found:?}");
    // The pair search and the enclosing search each get the budget, plus one line of
    // overshoot at most.
    assert!(
        work <= 2 * nv_editor::PAIR_CALL_BUDGET + line.len(),
        "{work} bytes against {}",
        nv_editor::PAIR_CALL_BUDGET
    );
}
