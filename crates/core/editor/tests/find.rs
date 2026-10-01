#![allow(clippy::single_range_in_vec_init)] // expected match lists
use nv_editor::{
    FindFocus, MATCHES_LIMIT, MatchInfo, ReplacePattern,
    testing::{editor, exec, marked},
};
use nv_text::{SelRange, Selections};

fn groups(all: &[&str]) -> Vec<Option<String>> {
    all.iter().map(|s| Some(s.to_string())).collect()
}

#[test]
fn cmd_f_seeds_from_the_word_or_single_line_selection_and_focuses_the_input() {
    let mut ed = editor("let fo|o = foo;");
    exec(&mut ed, "actions.find");
    assert_eq!(ed.find_state().search, "foo");
    assert!(ed.find_state().revealed);
    assert!(!ed.find_state().replace_revealed);
    assert_eq!(ed.take_find_focus(), Some(FindFocus::FindInput));
    assert_eq!(ed.take_find_focus(), None);
    // The cursor stays; it is inside match 1 of 2.
    assert_eq!(marked(&ed), "let fo|o = foo;");
    assert_eq!(ed.find_match_info().label(), "1 of 2");

    // A multi-line selection does not seed; the old search string stays.
    let mut ed = editor("«a\nb|»");
    ed.set_find_search("x");
    exec(&mut ed, "actions.find");
    assert_eq!(ed.find_state().search, "x");
}

#[test]
fn a_regex_search_escapes_the_seed() {
    let mut ed = editor("«a.b|» a.b axb");
    exec(&mut ed, "toggleFindRegex");
    exec(&mut ed, "actions.find");
    assert_eq!(ed.find_state().search, "a\\.b");
    assert_eq!(ed.find_match_info().count, 2);
}

#[test]
fn start_replace_focuses_replace_only_when_seeded_from_a_selection() {
    let mut ed = editor("«foo|» foo");
    exec(&mut ed, "editor.action.startFindReplaceAction");
    assert!(ed.find_state().replace_revealed);
    assert_eq!(ed.find_state().search, "foo");
    assert_eq!(ed.take_find_focus(), Some(FindFocus::ReplaceInput));

    let mut ed = editor("fo|o foo");
    exec(&mut ed, "editor.action.startFindReplaceAction");
    assert_eq!(ed.find_state().search, "");
    assert_eq!(ed.take_find_focus(), Some(FindFocus::FindInput));
    // Cmd+F while open keeps the replace row; after closing it collapses again.
    exec(&mut ed, "actions.find");
    assert!(ed.find_state().replace_revealed);
    exec(&mut ed, "closeFindWidget");
    exec(&mut ed, "actions.find");
    assert!(!ed.find_state().replace_revealed);
}

#[test]
fn typing_in_the_find_input_selects_the_next_match_from_where_find_started() {
    let mut ed = editor("ab abc| abd abc");
    exec(&mut ed, "actions.find");
    ed.set_find_search("ab");
    assert_eq!(marked(&ed), "ab abc «ab|»d abc");
    ed.set_find_search("abc");
    assert_eq!(marked(&ed), "ab abc abd «abc|»");
    ed.set_find_search("abz");
    assert_eq!(marked(&ed), "ab abc abd «abc|»");
    assert_eq!(ed.find_match_info().label(), "No results");
}

#[test]
fn next_and_previous_wrap_and_count() {
    let mut ed = editor("|x a x a x");
    exec(&mut ed, "actions.find");
    // Seeded with the word under the cursor, which is inside match 1.
    assert_eq!(ed.find_state().search, "x");
    assert_eq!(ed.find_match_info().label(), "1 of 3");
    assert_eq!(
        exec(&mut ed, "editor.action.nextMatchFindAction"),
        "«x|» a x a x"
    );
    assert_eq!(
        exec(&mut ed, "editor.action.nextMatchFindAction"),
        "x a «x|» a x"
    );
    exec(&mut ed, "editor.action.nextMatchFindAction");
    assert_eq!(
        exec(&mut ed, "editor.action.nextMatchFindAction"),
        "«x|» a x a x"
    );
    assert_eq!(
        exec(&mut ed, "editor.action.previousMatchFindAction"),
        "x a x a «x|»"
    );
    assert_eq!(ed.find_match_info().label(), "3 of 3");
    // A cursor between matches counts the matches before it; before all of them it is "?".
    let mut ed = editor("x a| x");
    exec(&mut ed, "actions.find");
    ed.set_find_search("x");
    assert_eq!(marked(&ed), "x a «x|»");
    exec(&mut ed, "cursorLeft");
    exec(&mut ed, "cursorLeft");
    assert_eq!(ed.find_match_info().label(), "1 of 2");
    let mut ed = editor("a| x");
    ed.set_find_search("x");
    exec(&mut ed, "cursorHome");
    assert_eq!(ed.find_match_info().label(), "? of 1");
}

#[test]
fn f3_with_the_widget_closed_seeds_opens_and_moves() {
    let mut ed = editor("fo|o bar foo");
    assert_eq!(
        exec(&mut ed, "editor.action.nextMatchFindAction"),
        "foo bar «foo|»"
    );
    assert!(ed.find_state().revealed);
    assert_eq!(ed.take_find_focus(), None);
}

#[test]
fn cmd_f3_searches_for_the_selection() {
    let mut ed = editor("«bar|» foo bar");
    assert_eq!(
        exec(&mut ed, "editor.action.nextSelectionMatchFindAction"),
        "bar foo «bar|»"
    );
    assert_eq!(ed.find_state().search, "bar");
    assert_eq!(
        exec(&mut ed, "editor.action.previousSelectionMatchFindAction"),
        "«bar|» foo bar"
    );
}

#[test]
fn toggles_change_the_matches() {
    let mut ed = editor("|Foo foo foobar");
    exec(&mut ed, "actions.find");
    ed.set_find_search("foo");
    assert_eq!(ed.find_match_info().count, 3);
    exec(&mut ed, "toggleFindCaseSensitive");
    assert_eq!(ed.find_match_info().count, 2);
    exec(&mut ed, "toggleFindWholeWord");
    assert_eq!(ed.find_matches(), &[4..7]);
    exec(&mut ed, "toggleFindCaseSensitive");
    assert_eq!(ed.find_matches(), &[0..3, 4..7]);
}

#[test]
fn whole_word_uses_word_separators_and_non_word_match_edges() {
    let mut ed = editor("|a.b a.bc (x) (x)y");
    exec(&mut ed, "toggleFindWholeWord");
    ed.set_find_search("a.b");
    assert_eq!(ed.find_matches(), &[0..3]);
    // A match that starts and ends with separators is a whole word anywhere.
    ed.set_find_search("(x)");
    assert_eq!(ed.find_matches(), &[9..12, 13..16]);
    // Line breaks are word boundaries.
    let mut ed = editor("|abc abc\nabc\r\nabcd");
    exec(&mut ed, "toggleFindWholeWord");
    ed.set_find_search("abc");
    assert_eq!(ed.find_matches(), &[0..3, 4..7, 8..11]);
}

#[test]
fn regex_matches_lines_and_bad_regexes_report_an_error() {
    let mut ed = editor("|one\r\ntwo\r\nthree");
    exec(&mut ed, "toggleFindRegex");
    ed.set_find_search("^t\\w+$");
    assert_eq!(ed.find_matches(), &[5..8, 10..15]);
    ed.set_find_search("(");
    let info = ed.find_match_info();
    assert_eq!(info.count, 0);
    assert!(info.error.is_some());
    assert_eq!(info.label(), "No results");
}

/// The probe: `(a|a)*\1b` over 200 lines of `a`s froze find for 19 s (each line had its
/// own backtracking allowance), then said "No results". One budget covers the whole
/// search now: it stops at the first line that hits the backtrack limit and reports it.
#[test]
fn a_regex_that_backtracks_too_much_reports_an_error_quickly() {
    let line = "a".repeat(40);
    let text: String = std::iter::repeat_n(line.as_str(), 200)
        .collect::<Vec<_>>()
        .join("\n");
    let mut ed = editor(&format!("|{text}"));
    exec(&mut ed, "editor.action.startFindReplaceAction");
    exec(&mut ed, "toggleFindRegex");
    let t = std::time::Instant::now();
    ed.set_find_search("(a|a)*\\1b");
    let info = ed.find_match_info();
    assert!(
        t.elapsed() < std::time::Duration::from_secs(5),
        "{:?}",
        t.elapsed()
    );
    assert_eq!(info.count, 0);
    assert_eq!(info.error.as_deref(), Some(nv_editor::find::TOO_EXPENSIVE));
    // Replace All edits nothing.
    ed.set_find_replace("x");
    exec(&mut ed, "editor.action.replaceAll");
    assert_eq!(ed.text(), text);
    // A simpler pattern clears the error.
    ed.set_find_search("a+");
    let info = ed.find_match_info();
    assert_eq!((info.count, info.error), (200, None));
}

#[test]
fn empty_regex_matches_advance_line_by_line() {
    let mut ed = editor("|a\nb\nc");
    exec(&mut ed, "toggleFindRegex");
    exec(&mut ed, "actions.find");
    ed.set_find_search("^");
    assert_eq!(ed.find_match_info().count, 3);
    // The empty match at the start position is skipped (VS Code `_nextSearchPosition`).
    assert_eq!(marked(&ed), "a\n|b\nc");
    let next = "editor.action.nextMatchFindAction";
    assert_eq!(exec(&mut ed, next), "a\nb\n|c");
    assert_eq!(exec(&mut ed, next), "|a\nb\nc");
    assert_eq!(
        exec(&mut ed, "editor.action.previousMatchFindAction"),
        "a\nb\n|c"
    );
}

#[test]
fn select_all_matches_keeps_the_current_match_primary() {
    let mut ed = editor("|ab ab ab");
    exec(&mut ed, "actions.find");
    exec(&mut ed, "editor.action.nextMatchFindAction");
    exec(&mut ed, "editor.action.nextMatchFindAction");
    assert_eq!(
        exec(&mut ed, "editor.action.selectAllMatches"),
        "«ab|» «ab‖» «ab|»"
    );
    assert_eq!(ed.selections().primary_index(), 1);
    // Closed widget: nothing happens.
    let mut ed = editor("|ab ab");
    ed.set_find_search("ab");
    exec(&mut ed, "closeFindWidget");
    assert_eq!(exec(&mut ed, "editor.action.selectAllMatches"), "«ab|» ab");
}

#[test]
fn replace_one_selects_first_then_replaces_and_moves_on() {
    let mut ed = editor("a| x b x");
    exec(&mut ed, "editor.action.startFindReplaceAction");
    ed.set_find_search("x");
    ed.set_find_replace("yy");
    assert_eq!(marked(&ed), "a «x|» b x");
    assert_eq!(exec(&mut ed, "editor.action.replaceOne"), "a yy b «x|»");
    assert_eq!(exec(&mut ed, "editor.action.replaceOne"), "a yy b yy|");
    assert_eq!(exec(&mut ed, "editor.action.replaceOne"), "a yy b yy|");
    // Each replacement is its own undo step.
    assert_eq!(exec(&mut ed, "undo"), "a yy b «x|»");
}

#[test]
fn replace_all_is_one_undo_step_and_expands_groups() {
    let mut ed = editor("|foo_bar baz_qux");
    exec(&mut ed, "editor.action.startFindReplaceAction");
    exec(&mut ed, "toggleFindRegex");
    ed.set_find_search("(\\w+)_(\\w+)");
    ed.set_find_replace("$2-\\u$1");
    exec(&mut ed, "editor.action.replaceAll");
    assert_eq!(ed.text(), "bar-Foo qux-Baz");
    assert_eq!(ed.find_match_info().label(), "No results");
    exec(&mut ed, "undo");
    assert_eq!(ed.text(), "foo_bar baz_qux");
}

#[test]
fn replace_all_with_preserve_case() {
    let mut ed = editor("|Foo foo FOO");
    exec(&mut ed, "editor.action.startFindReplaceAction");
    ed.set_find_search("foo");
    ed.set_find_replace("bar");
    exec(&mut ed, "togglePreserveCase");
    exec(&mut ed, "editor.action.replaceAll");
    assert_eq!(ed.text(), "Bar bar BAR");
}

#[test]
fn find_in_selection_limits_matches_and_follows_edits() {
    let mut ed = editor("x\n«x x\nx\n|»x");
    exec(&mut ed, "toggleFindInSelection");
    exec(&mut ed, "actions.find");
    ed.set_find_search("x");
    // Lines 2–3 only (the selection ends at column 1 of line 4).
    assert_eq!(ed.find_matches(), &[2..3, 4..5, 6..7]);
    exec(&mut ed, "cursorTop");
    nv_editor::testing::type_into(&mut ed, "x");
    assert_eq!(ed.find_matches(), &[3..4, 5..6, 7..8]);
    exec(&mut ed, "toggleFindInSelection");
    assert_eq!(ed.find_match_info().count, 6);
    // Closing the widget drops the scope.
    let mut ed = editor("«x|» x");
    exec(&mut ed, "toggleFindInSelection");
    exec(&mut ed, "closeFindWidget");
    assert_eq!(ed.find_state().scope, None);
}

#[test]
fn the_count_label_caps_at_the_limit() {
    let info = MatchInfo {
        position: 1,
        count: MATCHES_LIMIT,
        error: None,
        long_lines_skipped: 0,
    };
    assert_eq!(info.label(), "1 of 19999+");
    let text = "a".repeat(MATCHES_LIMIT + 5);
    let mut ed = editor(&format!("|{text}"));
    exec(&mut ed, "actions.find");
    ed.set_find_search("a");
    assert_eq!(ed.find_match_info().count, MATCHES_LIMIT);
    // Navigation still reaches matches past the limit.
    exec(&mut ed, "editor.action.previousMatchFindAction");
    assert_eq!(
        ed.selections().primary().range(),
        MATCHES_LIMIT + 4..MATCHES_LIMIT + 5
    );
}

#[test]
fn replace_patterns_follow_vs_code() {
    let p = ReplacePattern::parse("[$1|$2|$0|$&|$$|$9|$12|\\n\\t\\\\|\\U$1|\\l$2]");
    let g = groups(&["Ab-Cd", "Ab", "Cd"]);
    assert_eq!(
        p.build(&g, false),
        "[Ab|Cd|Ab-Cd|Ab-Cd|$|$9|Ab2|\n\t\\|AB|cd]"
    );
    assert!(p.has_replacement_patterns());
    assert!(!ReplacePattern::parse("plain \\x $").has_replacement_patterns());
    assert_eq!(
        ReplacePattern::parse("plain \\x $").build(&g, false),
        "plain \\x $"
    );
    let lit = ReplacePattern::literal("$1");
    assert_eq!(lit.build(&g, false), "$1");
    assert_eq!(
        ReplacePattern::literal("new-value").build(&groups(&["Old-Value"]), true),
        "New-Value"
    );
    assert_eq!(
        ReplacePattern::literal("newValue").build(&groups(&["oldValue"]), true),
        "newValue"
    );
    assert_eq!(
        ReplacePattern::literal("newValue").build(&groups(&["OldValue"]), true),
        "NewValue"
    );
}

/// VS Code searches line by line unless the regex source has a literal LF, `\n`, `\r` or
/// `\W` (`isMultilineRegexSource`): `\s`, `[^x]` and friends never cross a line break.
#[test]
fn regexes_search_line_by_line_unless_the_source_is_multiline() {
    let mut ed = editor("|a  \n\nb \nc");
    exec(&mut ed, "editor.action.startFindReplaceAction");
    exec(&mut ed, "toggleFindRegex");
    ed.set_find_search("\\s+$");
    assert_eq!(ed.find_matches(), &[1..3, 6..7]);
    ed.set_find_replace("");
    exec(&mut ed, "editor.action.replaceAll");
    // The blank line survives trimming trailing whitespace.
    assert_eq!(ed.text(), "a\n\nb\nc");

    let mut ed = editor("|a\n\n\nb");
    exec(&mut ed, "toggleFindRegex");
    ed.set_find_search("^\\s*$");
    assert_eq!(ed.find_matches(), &[2..2, 3..3]);
    ed.set_find_search("a\\sb");
    assert_eq!(ed.find_match_info().count, 0);
    let mut ed2 = editor("|x\n;");
    exec(&mut ed2, "toggleFindRegex");
    ed2.set_find_search("x[^;]*;");
    assert_eq!(ed2.find_match_info().count, 0);
    // `\n` (and `\W`) make it a multi-line search.
    ed2.set_find_search("x\\n;");
    assert_eq!(ed2.find_matches(), &[0..3]);
    ed2.set_find_search("x\\W;");
    assert_eq!(ed2.find_matches(), &[0..3]);
    // A literal search with a line break is multi-line too.
    let mut ed3 = editor("|a\nb a\nb");
    ed3.set_find_search("a\nb");
    assert_eq!(ed3.find_matches(), &[0..3, 4..7]);
}

/// Multi-line searches run over the text with LF line breaks and map back, so `\n`
/// matches a CRLF break (and covers the `\r` too).
#[test]
fn multiline_searches_match_crlf_line_breaks() {
    let mut ed = editor("|a\r\nb a\r\nb");
    ed.set_find_search("a\nb");
    assert_eq!(ed.find_matches(), &[0..4, 5..9]);
    exec(&mut ed, "toggleFindRegex");
    ed.set_find_search("a\\nb");
    assert_eq!(ed.find_matches(), &[0..4, 5..9]);
    ed.set_find_search("a\\s+b");
    assert_eq!(ed.find_match_info().count, 0);
    ed.set_find_search("a\\W+b");
    assert_eq!(ed.find_matches(), &[0..4, 5..9]);
    exec(&mut ed, "editor.action.startFindReplaceAction");
    ed.set_find_search("a\\n(b)");
    ed.set_find_replace("[$1]");
    exec(&mut ed, "editor.action.replaceAll");
    assert_eq!(ed.text(), "[b] [b]");
}

/// Look-around and backreferences, which JS regexes (and so VS Code) support, fall back to
/// a backtracking engine instead of reporting an invalid regex.
#[test]
fn lookaround_and_backreferences_fall_back_to_a_backtracking_engine() {
    let mut ed = editor("|ab cb abab foobar foobaz");
    exec(&mut ed, "editor.action.startFindReplaceAction");
    exec(&mut ed, "toggleFindRegex");
    ed.set_find_search("(?<=a)b");
    assert_eq!(ed.find_matches(), &[1..2, 7..8, 9..10]);
    assert_eq!(ed.find_match_info().error, None);
    ed.set_find_search("foo(?!bar)");
    assert_eq!(ed.find_matches(), &[18..21]);
    ed.set_find_search("(ab)\\1");
    assert_eq!(ed.find_matches(), &[6..10]);
    ed.set_find_replace("<$1>");
    exec(&mut ed, "editor.action.replaceAll");
    assert_eq!(ed.text(), "ab cb <ab> foobar foobaz");
    // Still an error when neither engine accepts it.
    ed.set_find_search("(?<=a");
    assert!(ed.find_match_info().error.is_some());
}

/// `FIND_COMMANDS` (the ids that keep the find start position) lists exactly the commands
/// the table routes to `find::` handlers.
#[test]
fn find_commands_match_the_command_table() {
    let src = include_str!("../src/commands.rs");
    let entry =
        regex::Regex::new(r#"cmd\(\s*"([^"]+)",\s*"(?:[^"\\]|\\.)*",\s*\w+,\s*([\w:]+),?\s*\)"#)
            .unwrap();
    let entries: Vec<(String, String)> = entry
        .captures_iter(src)
        .map(|c| (c[1].to_string(), c[2].to_string()))
        .collect();
    // Every table entry was read.
    assert_eq!(entries.len(), nv_editor::COMMANDS.len());
    let mut routed: Vec<&str> = entries
        .iter()
        .filter(|(_, handler)| handler.starts_with("find::"))
        .map(|(id, _)| id.as_str())
        .collect();
    routed.sort_unstable();
    let mut listed = nv_editor::find::FIND_COMMANDS.to_vec();
    listed.sort_unstable();
    assert_eq!(routed, listed);
}

/// The backtracker skips lines too long for it (see `nv_regex::MAX_BACKTRACKING_LINE`):
/// the count says how many, and the rest of the text is searched.
#[test]
fn a_look_ahead_skips_long_lines_and_says_so() {
    let text = format!("bar foo\n{}\nfoo bar\n", "a".repeat(200_000));
    let mut ed = editor(&format!("|{text}"));
    exec(&mut ed, "toggleFindRegex");
    exec(&mut ed, "actions.find");
    let t = std::time::Instant::now();
    ed.set_find_search("(?=.*foo)bar");
    let info = ed.find_match_info();
    assert!(
        t.elapsed() < std::time::Duration::from_secs(1),
        "{:?}",
        t.elapsed()
    );
    assert_eq!((info.count, info.error.as_deref()), (1, None));
    assert_eq!(info.long_lines_skipped, 1);
    ed.set_find_search("bar");
    assert_eq!(ed.find_match_info().long_lines_skipped, 0);
}

/// Past the highlight limit, navigation and replace search again without the limit; when
/// that search gives up, the find input says so instead of silently doing nothing.
#[test]
fn a_search_past_the_limit_that_gives_up_is_reported() {
    let text = format!("{}{}\n", "x\n".repeat(MATCHES_LIMIT + 1), "a".repeat(40));
    let mut ed = editor(&format!("|{text}"));
    exec(&mut ed, "toggleFindRegex");
    exec(&mut ed, "actions.find");
    ed.set_find_search("x|(a|a)*\\1b");
    let info = ed.find_match_info();
    assert_eq!(info.count, MATCHES_LIMIT);
    exec(&mut ed, "editor.action.selectAllMatches");
    let info = ed.find_match_info();
    assert_eq!(info.error.as_deref(), Some(nv_editor::find::TOO_EXPENSIVE));
    let mut ed = editor(&format!("|{text}"));
    exec(&mut ed, "toggleFindRegex");
    exec(&mut ed, "editor.action.startFindReplaceAction");
    ed.set_find_search("x|(a|a)*\\1b");
    ed.set_find_replace("y");
    exec(&mut ed, "editor.action.replaceAll");
    assert_eq!(ed.text(), text, "nothing is replaced");
    assert_eq!(
        ed.find_match_info().error.as_deref(),
        Some(nv_editor::find::TOO_EXPENSIVE)
    );
}

/// A multi-line look-ahead over a long text of short lines would freeze the editor in one
/// call: it is not run, and the find input says the pattern is too expensive.
#[test]
fn a_multiline_look_ahead_over_a_long_text_is_reported_not_run() {
    let text = vec!["bar ".repeat(2_250); 50].join("\n");
    let mut ed = editor(&format!("|{text}"));
    exec(&mut ed, "toggleFindRegex");
    exec(&mut ed, "actions.find");
    let t = std::time::Instant::now();
    ed.set_find_search("(?=.*foo)bar\\n");
    let info = ed.find_match_info();
    assert!(
        t.elapsed() < std::time::Duration::from_secs(1),
        "{:?}",
        t.elapsed()
    );
    assert_eq!(
        (info.count, info.error.as_deref()),
        (0, Some(nv_editor::find::TOO_EXPENSIVE))
    );
}

/// The painter takes the highlighted matches by reference count: every frame with the widget
/// open gets the same list until an edit or a new search changes it, not a copy of up to
/// 19,999 ranges.
#[test]
fn the_painter_shares_the_match_list_between_frames() {
    let mut ed = editor("|foo foo foo");
    ed.set_find_search("foo");
    let a = ed.find_matches_shared();
    let b = ed.find_matches_shared();
    assert!(std::sync::Arc::ptr_eq(&a, &b));
    assert_eq!(&*a, &[0..3, 4..7, 8..11]);
    ed.set_find_search("fo");
    let c = ed.find_matches_shared();
    assert!(!std::sync::Arc::ptr_eq(&a, &c));
}

/// Match position and the current match are binary searches: with the maximum number of
/// matches a frame must not scan them all.
#[test]
fn match_info_and_current_match_agree_with_a_linear_scan() {
    let text = "ab ".repeat(2_000);
    let mut ed = editor(&format!("|{text}"));
    ed.set_find_search("ab");
    for at in [0, 1, 2, 3, 5, 2_999, 5_998, 5_999, 6_000] {
        ed.set_selections(Selections::single(SelRange::new(at, at)));
        let sel = ed.selections().primary().range();
        let m = ed.find_matches().to_vec();
        let linear = match m
            .iter()
            .position(|r| r.start <= sel.end && sel.start <= r.end)
        {
            Some(i) => i + 1,
            None => m.partition_point(|r| r.start < sel.start),
        };
        let linear = if linear > m.len() { 0 } else { linear };
        assert_eq!(ed.find_match_info().position, linear, "at {at}");
        assert_eq!(
            ed.current_find_match(),
            m.iter().find(|r| **r == sel).cloned(),
            "at {at}"
        );
    }
}
