//! The editor's find widget: Cmd+F opens it seeded and focused, typing finds as you type,
//! Enter / Shift+Enter step, the toggles and Replace, Escape closes back into the text.
mod support;

use gpui::{TestAppContext, px};
use support::{Harness, setup};

fn open_text(h: &Harness, cx: &mut TestAppContext, text: &str) {
    let p = h.file("a.txt", text);
    h.open(cx, &p);
}

fn find_input(h: &Harness, cx: &mut TestAppContext) -> String {
    h.window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap();
            v.read(cx).editor().find_state().search.clone()
        })
        .unwrap()
}

/// The count label and the primary selection.
fn found(h: &Harness, cx: &mut TestAppContext) -> (String, std::ops::Range<usize>) {
    h.window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap();
            v.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    (
                        e.find_match_info().label(),
                        e.selections().primary().range(),
                    )
                })
            })
        })
        .unwrap()
}

#[gpui::test]
fn cmd_f_opens_the_widget_focused_and_finds_as_you_type(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_text(&h, cx, "abc abc\nABC\n");
    cx.simulate_keystrokes(h.any, "cmd-f");
    cx.run_until_parked();
    assert!(h.context_true(cx, "findWidgetVisible"));
    assert!(h.context_true(cx, "findInputFocussed"));
    assert!(h.context_true(cx, "editorFocus"));
    assert!(!h.context_true(cx, "editorTextFocus"));
    // Seeded with the word at the cursor.
    assert_eq!(find_input(&h, cx), "abc");
    let widget = h.bounds(cx, "find-widget").expect("drawn");
    assert_eq!(widget.size, gpui::size(px(419.), px(34.)));
    let input = h.bounds(cx, "find-input").expect("drawn");
    assert_eq!(input.size.height, px(25.));
    let option = h.bounds(cx, "find-match-case").expect("drawn");
    assert_eq!(option.size.width, px(20.));
    // Typing replaces the seed (it was selected) and selects the first match.
    cx.simulate_input(h.any, "b");
    cx.run_until_parked();
    assert_eq!(find_input(&h, cx), "b");
    assert_eq!(found(&h, cx), ("1 of 3".to_string(), 1..2));
    assert_eq!(h.text(cx), "abc abc\nABC\n", "the text is untouched");
    cx.simulate_keystrokes(h.any, "enter");
    assert_eq!(found(&h, cx), ("2 of 3".to_string(), 5..6));
    cx.simulate_keystrokes(h.any, "shift-enter");
    assert_eq!(found(&h, cx), ("1 of 3".to_string(), 1..2));
    // Backspace edits the find input, not the text.
    cx.simulate_keystrokes(h.any, "backspace");
    cx.run_until_parked();
    assert_eq!(find_input(&h, cx), "");
    assert_eq!(found(&h, cx).0, "No results");
    assert_eq!(h.text(cx), "abc abc\nABC\n");
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert!(!h.context_true(cx, "findWidgetVisible"));
    assert!(
        h.context_true(cx, "editorTextFocus"),
        "focus is back in the text"
    );
    assert!(h.bounds(cx, "find-widget").is_none());
}

#[gpui::test]
fn the_toggles_narrow_the_matches(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_text(&h, cx, "abc abc\nABC abcd\n");
    cx.simulate_keystrokes(h.any, "cmd-f");
    cx.run_until_parked();
    assert_eq!(found(&h, cx).0, "1 of 4");
    h.click(cx, "find-match-case");
    assert_eq!(found(&h, cx).0, "1 of 3");
    cx.simulate_keystrokes(h.any, "alt-cmd-w");
    cx.run_until_parked();
    assert_eq!(
        found(&h, cx).0,
        "1 of 2",
        "Match Whole Word from the keyboard"
    );
    h.click(cx, "find-regex");
    cx.simulate_keystrokes(h.any, "cmd-a");
    cx.simulate_input(h.any, "a(");
    cx.run_until_parked();
    let error = h
        .window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap();
            v.update(cx, |v, cx| {
                v.update_editor(cx, |e| e.find_match_info().error)
            })
        })
        .unwrap();
    assert!(error.is_some(), "an invalid regex is reported");
}

#[gpui::test]
fn replace_one_and_replace_all_from_the_replace_input(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_text(&h, cx, "foo foo foo\n");
    cx.simulate_keystrokes(h.any, "alt-cmd-f");
    cx.run_until_parked();
    // No selection: the find input is focused, the replace row is open.
    assert!(h.context_true(cx, "findInputFocussed"));
    let widget = h.bounds(cx, "find-widget").expect("drawn");
    assert_eq!(widget.size.height, px(62.));
    cx.simulate_input(h.any, "foo");
    cx.run_until_parked();
    // The chevron closes the row, then opens it with focus in the replace input.
    h.click(cx, "find-toggle-replace");
    assert_eq!(h.bounds(cx, "find-widget").unwrap().size.height, px(34.));
    h.click(cx, "find-toggle-replace");
    assert!(h.context_true(cx, "replaceInputFocussed"));
    cx.simulate_input(h.any, "bar");
    cx.run_until_parked();
    // Typing selected the first match; Enter replaces it and moves on.
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(h.text(cx), "bar foo foo\n");
    cx.simulate_keystrokes(h.any, "cmd-enter");
    cx.run_until_parked();
    assert_eq!(h.text(cx), "bar bar bar\n");
    assert_eq!(found(&h, cx).0, "No results");
}

#[gpui::test]
fn the_close_button_hides_the_widget(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_text(&h, cx, "one two\n");
    cx.simulate_keystrokes(h.any, "cmd-f");
    cx.run_until_parked();
    let close = h.bounds(cx, "find-close").expect("drawn");
    assert_eq!(close.size.width, px(22.));
    h.click(cx, "find-close");
    assert!(!h.context_true(cx, "findWidgetVisible"));
    assert!(h.context_true(cx, "editorTextFocus"));
}

/// A regex that backtracks too much stops at once and says so under the find input
/// (VS Code's input validation message), instead of freezing and showing "No results".
#[gpui::test]
fn a_regex_that_takes_too_long_shows_an_error_under_the_input(cx: &mut TestAppContext) {
    let h = setup(cx);
    let line = "a".repeat(40);
    let text = format!("{}\n", vec![line.as_str(); 200].join("\n"));
    open_text(&h, cx, &text);
    cx.simulate_keystrokes(h.any, "cmd-f alt-cmd-r");
    cx.run_until_parked();
    cx.simulate_input(h.any, "(a|a)*\\1b");
    cx.executor()
        .advance_clock(nv_editor_view::find_widget::FIND_ON_TYPE_DELAY);
    cx.run_until_parked();
    assert_eq!(find_input(&h, cx), "(a|a)*\\1b");
    let error = h
        .window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap();
            v.update(cx, |v, cx| {
                v.update_editor(cx, |e| e.find_match_info().error)
            })
        })
        .unwrap();
    assert_eq!(error.as_deref(), Some(nv_editor::find::TOO_EXPENSIVE));
    let input = h.bounds(cx, "find-input").expect("drawn");
    let message = h
        .bounds(cx, "find-input-message")
        .expect("the message is drawn");
    assert_eq!(message.origin.x, input.origin.x);
    assert!(message.origin.y >= input.origin.y + input.size.height - px(1.));
    // Fixing the pattern takes the message away.
    cx.simulate_keystrokes(h.any, "cmd-a");
    cx.simulate_input(h.any, "a+");
    cx.run_until_parked();
    assert!(h.bounds(cx, "find-input-message").is_none());
}

/// A pattern for the backtracking engine is searched once typing pauses, not on every
/// keystroke; lines too long for that engine are skipped, and a warning under the input
/// says how many.
#[gpui::test]
fn a_backtracking_find_waits_for_a_pause_and_reports_long_lines(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_text(&h, cx, &format!("bar foo\n{}\n", "a".repeat(20_000)));
    cx.simulate_keystrokes(h.any, "cmd-f alt-cmd-r");
    cx.run_until_parked();
    cx.simulate_input(h.any, "(?=.*foo)bar");
    cx.run_until_parked();
    assert_eq!(
        find_input(&h, cx),
        "(?=.*foo",
        "the last pattern `regex` takes"
    );
    cx.executor()
        .advance_clock(nv_editor_view::find_widget::FIND_ON_TYPE_DELAY);
    cx.run_until_parked();
    assert_eq!(find_input(&h, cx), "(?=.*foo)bar");
    assert_eq!(found(&h, cx), ("1 of 1".to_string(), 0..3));
    let skipped = h
        .window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap();
            v.update(cx, |v, cx| {
                v.update_editor(cx, |e| e.find_match_info().long_lines_skipped)
            })
        })
        .unwrap();
    assert_eq!(skipped, 1);
    assert!(h.bounds(cx, "find-input-message").is_some());
    // A plain pattern is searched as you type again.
    cx.simulate_keystrokes(h.any, "cmd-a");
    cx.simulate_input(h.any, "foo");
    cx.run_until_parked();
    assert_eq!(find_input(&h, cx), "foo");
    assert!(h.bounds(cx, "find-input-message").is_none());
}

#[gpui::test]
fn the_inputs_follow_a_theme_switch(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_text(&h, cx, "abc\n");
    cx.simulate_keystrokes(h.any, "cmd-f");
    cx.run_until_parked();
    let styles = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                let v = wb.active_view().unwrap().read(cx);
                let find = v.style().find.clone();
                let inputs = v.find_input_styles(cx);
                (find.input_foreground, find.placeholder, inputs)
            })
            .unwrap()
    };
    let (dark_fg, _, _) = styles(&h, cx);
    let path = h.dir.join("settings.json");
    std::fs::write(&path, r#"{ "workbench.colorTheme": "Light Modern" }"#).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
    let (fg, placeholder, inputs) = styles(&h, cx);
    assert_ne!(fg, dark_fg, "the theme changed");
    for input in inputs {
        assert_eq!(input.foreground, fg);
        assert_eq!(input.cursor, fg);
        assert_eq!(input.placeholder, placeholder);
    }
}

/// A command right after typing a backtracking pattern, inside the pause before it is
/// searched, acts on that pattern, not on the one before it: pasting `a(?=b)` over `a` and
/// pressing Alt+Cmd+Enter replaces only the `a` before `b`.
#[gpui::test]
fn a_command_inside_the_typing_pause_uses_the_typed_pattern(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_text(&h, cx, "a ab a\n");
    cx.simulate_keystrokes(h.any, "alt-cmd-f alt-cmd-r");
    cx.run_until_parked();
    cx.simulate_input(h.any, "a");
    cx.run_until_parked();
    assert_eq!(found(&h, cx).0, "1 of 3");
    h.click(cx, "find-toggle-replace");
    h.click(cx, "find-toggle-replace");
    cx.simulate_input(h.any, "X");
    h.click(cx, "find-input");
    assert!(h.context_true(cx, "findInputFocussed"));
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("a(?=b)".into()));
    cx.simulate_keystrokes(h.any, "cmd-a cmd-v");
    // Within the pause: nothing searched it yet.
    assert_eq!(find_input(&h, cx), "a");
    cx.simulate_keystrokes(h.any, "alt-cmd-enter");
    cx.run_until_parked();
    assert_eq!(h.text(cx), "a Xb a\n");
    assert_eq!(find_input(&h, cx), "a(?=b)");
    // Enter in the pause moves to the typed pattern's match.
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("a(?= )".into()));
    cx.simulate_keystrokes(h.any, "cmd-a cmd-v enter");
    cx.run_until_parked();
    assert_eq!(found(&h, cx), ("1 of 1".to_string(), 0..1));
}
