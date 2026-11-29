//! Find in the terminal (P7D-T14): the widget, its keys, the count and the highlights.
//! Terminals here have no process (the test backend), fed by hand.
use crate::support;

use gpui::TestAppContext;
use std::time::Duration;
use support::{Harness, setup};

fn open_terminal(cx: &mut TestAppContext) -> Harness {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    h
}

fn feed(h: &Harness, cx: &mut TestAppContext, text: &str) {
    let text = text.to_string();
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.terminals.active().unwrap().view.clone();
            view.update(cx, |v, cx| {
                v.update_terminal(cx, |t| t.feed(text.as_bytes()));
                v.flush_events(cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
}

fn run(h: &Harness, cx: &mut TestAppContext, command: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(command, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn id(h: &Harness, cx: &mut TestAppContext) -> u32 {
    h.window
        .update(cx, |wb, _, _| wb.terminals.active().unwrap().id)
        .unwrap()
}

/// The count's text, the matches the widget has and the ones the view paints.
fn state(h: &Harness, cx: &mut TestAppContext) -> (Option<String>, usize, usize) {
    h.window
        .update(cx, |wb, _, cx| {
            let id = wb.terminals.active().unwrap().id;
            let painted = wb
                .terminals
                .active()
                .unwrap()
                .view
                .read(cx)
                .find_matches()
                .0
                .len();
            let f = wb.terminal_find(id);
            (
                wb.terminal_find_label(id),
                f.map_or(0, |f| f.match_count()),
                painted,
            )
        })
        .unwrap()
}

fn visible(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window
        .update(cx, |wb, _, _| {
            wb.terminals
                .active()
                .and_then(|t| t.find.as_ref())
                .is_some_and(|f| f.visible)
        })
        .unwrap()
}

fn terminal_focused(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window
        .update(cx, |wb, _, cx| {
            wb.terminals
                .active()
                .is_some_and(|t| t.view.read(cx).is_focused())
        })
        .unwrap()
}

#[gpui::test]
fn cmd_f_opens_the_widget_and_typing_highlights_matches_and_counts_them(cx: &mut TestAppContext) {
    let h = open_terminal(cx);
    feed(&h, cx, "foo one\r\nbar foo two\r\nbaz foo three\r\n");
    assert!(!visible(&h, cx));
    assert_eq!(
        h.resolves(cx, "cmd-f").as_deref(),
        Some("workbench.action.terminal.focusFind")
    );
    cx.simulate_keystrokes(h.any, "cmd-f");
    cx.run_until_parked();
    assert!(visible(&h, cx));
    assert!(h.context_true(cx, "terminalFindVisible"));
    assert!(h.context_true(cx, "terminalFindInputFocused"));
    assert!(h.context_true(cx, "terminalFindFocused"));
    assert!(
        h.context_true(cx, "terminalFocusInAny"),
        "focus in the widget is focus in the terminal"
    );
    assert!(h.bounds(cx, "terminal-find").is_some());
    assert!(h.bounds(cx, "terminal-find-input").is_some());
    cx.simulate_input(h.any, "foo");
    cx.run_until_parked();
    // The search starts from the end like xterm.js's `findPrevious`: the last match is
    // current.
    assert_eq!(state(&h, cx), (Some("3 of 3".into()), 3, 3));
    assert!(h.bounds(cx, "terminal-find-count").is_some());
    // The matches the view paints are the widget's list, not a copy.
    h.window
        .update(cx, |wb, _, cx| {
            let t = wb.terminals.active().unwrap();
            let shared = t.find.as_ref().unwrap().matches().as_ptr();
            assert_eq!(t.view.read(cx).find_matches().0.as_ptr(), shared);
        })
        .unwrap();
}

#[gpui::test]
fn enter_in_the_input_goes_to_the_previous_match_and_shift_enter_to_the_next(
    cx: &mut TestAppContext,
) {
    let h = open_terminal(cx);
    feed(&h, cx, "a hit\r\nb hit\r\nc hit\r\n");
    cx.simulate_keystrokes(h.any, "cmd-f");
    cx.simulate_input(h.any, "hit");
    cx.run_until_parked();
    assert_eq!(state(&h, cx).0.as_deref(), Some("3 of 3"));
    // The default keymap's rows (the bundle's own): Enter is Find Previous, Shift+Enter Find
    // Next. (The 1.140 accessibility help text says the reverse; see the report.)
    assert_eq!(
        h.resolves(cx, "enter").as_deref(),
        Some("workbench.action.terminal.findPrevious")
    );
    assert_eq!(
        h.resolves(cx, "shift-enter").as_deref(),
        Some("workbench.action.terminal.findNext")
    );
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(state(&h, cx).0.as_deref(), Some("2 of 3"));
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(state(&h, cx).0.as_deref(), Some("1 of 3"));
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(state(&h, cx).0.as_deref(), Some("3 of 3"), "wraps");
    cx.simulate_keystrokes(h.any, "shift-enter");
    cx.run_until_parked();
    assert_eq!(state(&h, cx).0.as_deref(), Some("1 of 3"), "wraps forward");
    assert!(
        h.context_true(cx, "terminalFindInputFocused"),
        "the input keeps the focus"
    );
}

#[gpui::test]
fn f3_and_cmd_g_work_from_the_terminal(cx: &mut TestAppContext) {
    let h = open_terminal(cx);
    feed(&h, cx, "a hit\r\nb hit\r\nc hit\r\n");
    cx.simulate_keystrokes(h.any, "cmd-f");
    cx.simulate_input(h.any, "hit");
    cx.run_until_parked();
    // Back to the terminal: the widget stays.
    h.window
        .update(cx, |wb, window, cx| wb.focus_active_terminal(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(terminal_focused(&h, cx));
    assert!(!h.context_true(cx, "terminalFindInputFocused"));
    assert!(h.context_true(cx, "terminalFindVisible"));
    assert_eq!(state(&h, cx).0.as_deref(), Some("3 of 3"));
    // In the terminal the bundle's later `cmd+g` row (goToRecentDirectory) wins over findNext's.
    assert_eq!(
        h.resolves(cx, "cmd-g").as_deref(),
        Some("workbench.action.terminal.goToRecentDirectory")
    );
    for (keys, want) in [
        ("f3", "1 of 3"),
        ("f3", "2 of 3"),
        ("shift-f3", "1 of 3"),
        ("shift-cmd-g", "3 of 3"),
    ] {
        cx.simulate_keystrokes(h.any, keys);
        cx.run_until_parked();
        assert_eq!(state(&h, cx).0.as_deref(), Some(want), "{keys}");
        assert!(terminal_focused(&h, cx), "{keys} leaves the focus");
    }
    // From the find input cmd-g is Find Next.
    cx.simulate_keystrokes(h.any, "cmd-f cmd-g");
    cx.run_until_parked();
    assert_eq!(
        state(&h, cx).0.as_deref(),
        Some("1 of 3"),
        "cmd-g in the input"
    );
    // Written nothing to the shell.
    let sent = h
        .window
        .update(cx, |wb, _, cx| {
            let view = wb.terminals.active().unwrap().view.clone();
            view.update(cx, |v, cx| v.update_terminal(cx, |t| t.take_written()))
        })
        .unwrap();
    assert!(sent.is_empty(), "{sent:?}");
}

#[gpui::test]
fn find_next_opens_the_widget_when_it_is_closed(cx: &mut TestAppContext) {
    let h = open_terminal(cx);
    feed(&h, cx, "x\r\n");
    // F3 with no search: the widget shows (empty), nothing is found.
    cx.simulate_keystrokes(h.any, "f3");
    cx.run_until_parked();
    assert!(visible(&h, cx));
    assert_eq!(state(&h, cx).0.as_deref(), Some("No results"));
}

#[gpui::test]
fn escape_closes_and_returns_focus_to_the_terminal(cx: &mut TestAppContext) {
    let h = open_terminal(cx);
    feed(&h, cx, "hit hit\r\n");
    cx.simulate_keystrokes(h.any, "cmd-f");
    cx.simulate_input(h.any, "hit");
    cx.run_until_parked();
    assert_eq!(state(&h, cx).2, 2, "painted");
    assert_eq!(
        h.resolves(cx, "escape").as_deref(),
        Some("workbench.action.terminal.hideFind")
    );
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert!(!visible(&h, cx));
    assert!(!h.context_true(cx, "terminalFindVisible"));
    assert!(terminal_focused(&h, cx));
    assert_eq!(state(&h, cx).2, 0, "the highlights go with the widget");
    assert!(h.bounds(cx, "terminal-find").is_none());
    // Opened again, it has its text and searches it.
    cx.simulate_keystrokes(h.any, "cmd-f");
    cx.run_until_parked();
    assert_eq!(state(&h, cx).0.as_deref(), Some("2 of 2"));
    // Shift+Escape closes too.
    cx.simulate_keystrokes(h.any, "shift-escape");
    cx.run_until_parked();
    assert!(!visible(&h, cx));
}

#[gpui::test]
fn the_toggles_re_run_the_search(cx: &mut TestAppContext) {
    let h = open_terminal(cx);
    feed(&h, cx, "Foo foo FOO foobar a_foo\r\n");
    cx.simulate_keystrokes(h.any, "cmd-f");
    cx.simulate_input(h.any, "foo");
    cx.run_until_parked();
    assert_eq!(state(&h, cx).1, 5);
    cx.simulate_keystrokes(h.any, "alt-cmd-c");
    cx.run_until_parked();
    assert_eq!(state(&h, cx).1, 3, "match case: foo, foobar, a_foo");
    cx.simulate_keystrokes(h.any, "alt-cmd-w");
    cx.run_until_parked();
    assert_eq!(state(&h, cx).1, 1, "whole word too: only foo");
    cx.simulate_keystrokes(h.any, "alt-cmd-c alt-cmd-w alt-cmd-r");
    cx.run_until_parked();
    assert_eq!(state(&h, cx).1, 5, "regex: `foo` matches the same");
    h.window
        .update(cx, |wb, _, cx| {
            let id = wb.terminals.active().unwrap().id;
            wb.terminals
                .get(id)
                .unwrap()
                .find
                .as_ref()
                .unwrap()
                .query
                .regex
                .then_some(())
                .expect("regex is on");
            let _ = cx;
        })
        .unwrap();
    // The buttons draw the toggles and run the same commands.
    h.click(cx, "terminal-find-regex");
    h.click(cx, "terminal-find-match-case");
    assert_eq!(state(&h, cx).1, 3);
}

#[gpui::test]
fn no_results_says_so(cx: &mut TestAppContext) {
    let h = open_terminal(cx);
    feed(&h, cx, "hello\r\n");
    cx.simulate_keystrokes(h.any, "cmd-f");
    // Empty text: nothing to find.
    assert_eq!(state(&h, cx).0.as_deref(), Some("No results"));
    cx.simulate_input(h.any, "zzz");
    cx.run_until_parked();
    assert_eq!(state(&h, cx), (Some("No results".into()), 0, 0));
    // An invalid regular expression finds nothing either.
    cx.simulate_keystrokes(h.any, "alt-cmd-r");
    cx.simulate_input(h.any, "(");
    cx.run_until_parked();
    assert_eq!(state(&h, cx).0.as_deref(), Some("No results"));
}

#[gpui::test]
fn the_find_state_is_per_terminal(cx: &mut TestAppContext) {
    let h = open_terminal(cx);
    feed(&h, cx, "alpha beta\r\n");
    cx.simulate_keystrokes(h.any, "cmd-f");
    cx.simulate_input(h.any, "alpha");
    cx.run_until_parked();
    let first = id(&h, cx);
    assert_eq!(state(&h, cx).1, 1);
    // A second terminal has no widget and no highlights.
    run(&h, cx, "workbench.action.terminal.new");
    let second = id(&h, cx);
    assert_ne!(first, second);
    assert!(!visible(&h, cx));
    assert!(!h.context_true(cx, "terminalFindVisible"));
    feed(&h, cx, "beta beta\r\n");
    cx.simulate_keystrokes(h.any, "cmd-f");
    cx.simulate_input(h.any, "beta");
    cx.run_until_parked();
    assert_eq!(state(&h, cx).1, 2);
    // The first still has its own text and match.
    h.window
        .update(cx, |wb, _, _| {
            let f = wb.terminal_find(first).unwrap();
            assert!(f.visible);
            assert_eq!(f.text(), "alpha");
            assert_eq!(f.match_count(), 1);
            assert_eq!(wb.terminal_find(second).unwrap().text(), "beta");
        })
        .unwrap();
}

#[gpui::test]
fn a_match_far_up_is_scrolled_into_view(cx: &mut TestAppContext) {
    let h = open_terminal(cx);
    let mut text = String::new();
    for i in 0..300 {
        text.push_str(&format!("line number {i}\r\n"));
    }
    feed(&h, cx, &text);
    let offset = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.terminals
                    .active()
                    .unwrap()
                    .view
                    .read(cx)
                    .terminal()
                    .with_term(|t| t.grid().display_offset())
            })
            .unwrap()
    };
    assert_eq!(offset(&h, cx), 0);
    cx.simulate_keystrokes(h.any, "cmd-f");
    cx.simulate_input(h.any, "number 7");
    cx.run_until_parked();
    // Matches: 7 and 70-79; the last (line 79) is current and scrolled to.
    assert_eq!(state(&h, cx).0.as_deref(), Some("11 of 11"));
    let at_79 = offset(&h, cx);
    assert!(at_79 > 0, "{at_79}");
    // Previous x10 reaches line 7, far up in the scrollback: scrolled into view.
    for _ in 0..10 {
        cx.simulate_keystrokes(h.any, "enter");
    }
    cx.run_until_parked();
    assert_eq!(state(&h, cx).0.as_deref(), Some("1 of 11"));
    assert!(offset(&h, cx) > at_79, "{}", offset(&h, cx));
}

#[gpui::test]
fn output_searches_again_after_a_pause_not_per_batch(cx: &mut TestAppContext) {
    let h = open_terminal(cx);
    feed(&h, cx, "hit\r\n");
    cx.simulate_keystrokes(h.any, "cmd-f");
    cx.simulate_input(h.any, "hit");
    cx.run_until_parked();
    let searches = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| {
                let id = wb.terminals.active().unwrap().id;
                wb.terminal_find(id).unwrap().searches
            })
            .unwrap()
    };
    let before = searches(&h, cx);
    for _ in 0..20 {
        feed(&h, cx, "hit\r\n");
    }
    assert_eq!(searches(&h, cx), before, "not while output keeps coming");
    assert_eq!(state(&h, cx).1, 1, "still the old list");
    cx.executor().advance_clock(Duration::from_millis(250));
    cx.run_until_parked();
    assert_eq!(searches(&h, cx), before + 1, "once, after the pause");
    assert_eq!(state(&h, cx).1, 21);
}

/// Output that scrolls the screen moves the text but not the matches: the refresh keeps the
/// current match and the next step goes on from it.
#[gpui::test]
fn output_between_searches_keeps_the_current_match_and_stepping_continues(cx: &mut TestAppContext) {
    let h = open_terminal(cx);
    feed(&h, cx, "a hit\r\nb hit\r\nc hit\r\n");
    cx.simulate_keystrokes(h.any, "cmd-f");
    cx.simulate_input(h.any, "hit");
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(state(&h, cx).0.as_deref(), Some("2 of 3"));
    let filler: String = (0..60).map(|i| format!("filler {i}\r\n")).collect();
    feed(&h, cx, &filler);
    cx.executor().advance_clock(Duration::from_millis(250));
    cx.run_until_parked();
    assert_eq!(
        state(&h, cx).0.as_deref(),
        Some("2 of 3"),
        "the refresh keeps the current match"
    );
    // Shift+Enter is Find Next: from the second to the third, not from the top.
    cx.simulate_keystrokes(h.any, "shift-enter");
    cx.run_until_parked();
    assert_eq!(state(&h, cx).0.as_deref(), Some("3 of 3"));
}

/// Once the scrollback is full every new line moves every stored row up: the refresh finds the
/// current match again by its place among the others, and the next step goes on from it.
#[gpui::test]
fn a_full_scrollback_keeps_the_current_match_and_stepping_continues(cx: &mut TestAppContext) {
    let h = setup(cx);
    h.window
        .update(cx, |wb, window, cx| {
            wb.settings
                .set_user(Some(r#"{"terminal.integrated.scrollback": 30}"#))
                .unwrap();
            wb.apply_settings(window, cx);
        })
        .unwrap();
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    let hits = [60, 61, 64, 70, 71, 72, 77, 85, 86, 90, 95, 96, 99];
    let line = |i: usize| {
        if hits.contains(&i) {
            format!("hit {i}\r\n")
        } else {
            format!("fill {i}\r\n")
        }
    };
    feed(&h, cx, &(0..100).map(line).collect::<String>());
    cx.simulate_keystrokes(h.any, "cmd-f");
    cx.simulate_input(h.any, "hit");
    cx.run_until_parked();
    assert!(state(&h, cx).1 >= 6, "hits are found");
    // Back three matches from the last: the current one.
    for _ in 0..3 {
        cx.simulate_keystrokes(h.any, "enter");
    }
    cx.run_until_parked();
    let before = state(&h, cx).0.unwrap();
    let total = state(&h, cx).1;
    let at: usize = before.split(' ').next().unwrap().parse().unwrap();
    assert_eq!(at, total - 3);
    // Three more lines scroll three rows out; no hit among them.
    feed(&h, cx, &(100..103).map(line).collect::<String>());
    cx.executor().advance_clock(Duration::from_millis(250));
    cx.run_until_parked();
    assert_eq!(
        state(&h, cx).0.as_deref(),
        Some(format!("{at} of {total}").as_str()),
        "the same match is current"
    );
    // Find Next goes on to the following one.
    cx.simulate_keystrokes(h.any, "shift-enter");
    cx.run_until_parked();
    assert_eq!(
        state(&h, cx).0.as_deref(),
        Some(format!("{} of {total}", at + 1).as_str())
    );
}

/// The text of the current match's row, through the widget and the terminal.
fn current_text(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    h.window
        .update(cx, |wb, _, cx| {
            let t = wb.terminals.active().unwrap();
            let m = wb.terminal_find(t.id)?.current()?;
            t.view.read(cx).terminal().buffer_row_text(m.start.line)
        })
        .unwrap()
}

/// Every line matches at the same column and length (`hit {i}`): with the scrollback full, a
/// refresh keeps the current match on its text, "k of n" moves up by the rows dropped above
/// it, and Find Next goes to the next line's text (P7D-C4-F3-I-1).
#[gpui::test]
fn a_dense_buffer_keeps_the_current_match_on_its_text(cx: &mut TestAppContext) {
    let h = setup(cx);
    h.window
        .update(cx, |wb, window, cx| {
            wb.settings
                .set_user(Some(r#"{"terminal.integrated.scrollback": 30}"#))
                .unwrap();
            wb.apply_settings(window, cx);
        })
        .unwrap();
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    let line = |i: usize| format!("hit {i}\r\n");
    feed(&h, cx, &(0..100).map(line).collect::<String>());
    cx.simulate_keystrokes(h.any, "cmd-f");
    cx.simulate_input(h.any, "hit");
    cx.run_until_parked();
    for _ in 0..10 {
        cx.simulate_keystrokes(h.any, "enter");
    }
    cx.run_until_parked();
    let text = current_text(&h, cx).expect("a current match");
    let n: usize = text.strip_prefix("hit ").unwrap().parse().unwrap();
    let before = state(&h, cx).0.unwrap();
    let at: usize = before.split(' ').next().unwrap().parse().unwrap();
    // Three more lines scroll three rows out; every one of them matches too.
    feed(&h, cx, &(100..103).map(line).collect::<String>());
    cx.executor().advance_clock(Duration::from_millis(250));
    cx.run_until_parked();
    assert_eq!(
        current_text(&h, cx).as_deref(),
        Some(text.as_str()),
        "same text"
    );
    let after = state(&h, cx).0.unwrap();
    let now: usize = after.split(' ').next().unwrap().parse().unwrap();
    assert_eq!(now, at - 3, "{before} -> {after}");
    cx.simulate_keystrokes(h.any, "shift-enter");
    cx.run_until_parked();
    assert_eq!(
        current_text(&h, cx).as_deref(),
        Some(format!("hit {}", n + 1).as_str())
    );
}

#[gpui::test]
fn an_output_refresh_that_finds_the_app_busy_still_searches(cx: &mut TestAppContext) {
    let h = open_terminal(cx);
    feed(&h, cx, "hit\r\n");
    cx.simulate_keystrokes(h.any, "cmd-f");
    cx.simulate_input(h.any, "hit");
    cx.run_until_parked();
    feed(&h, cx, "hit\r\n");
    assert_eq!(state(&h, cx).1, 1);
    crate::busy_app::elapse_while_busy(&h, cx, Duration::from_millis(250));
    crate::busy_app::next_frame(cx);
    assert_eq!(state(&h, cx).1, 2, "searched again once the app was free");
}

fn selection(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.terminals
                .active()
                .unwrap()
                .view
                .read(cx)
                .selection_text()
        })
        .unwrap()
}

/// FW-5 (C4 ruling 11): the current match is the terminal's selection, as xterm's
/// `_selectResult` makes it (ASAR 25792116), so Cmd+C copies it; a search with no match
/// clears the selection; an output refresh with the selection gone (a click) selects the last
/// match, as xterm's `findPreviousWithSelection` starts from the bottom (G2F1 M-1, fix 2).
#[gpui::test]
fn the_current_match_is_selected_and_no_match_clears_the_selection(cx: &mut TestAppContext) {
    let h = open_terminal(cx);
    feed(&h, cx, "alpha beta\r\ngamma beta delta\r\n");
    cx.simulate_keystrokes(h.any, "cmd-f");
    cx.simulate_input(h.any, "beta");
    cx.run_until_parked();
    assert_eq!(selection(&h, cx).as_deref(), Some("beta"), "typing selects");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(state(&h, cx).0.as_deref(), Some("1 of 2"));
    assert_eq!(selection(&h, cx).as_deref(), Some("beta"));
    // The selection is the current match's cells (the first row's beta now).
    let row = h
        .window
        .update(cx, |wb, _, _| {
            let id = wb.terminals.active().unwrap().id;
            wb.terminal_find(id).unwrap().current().unwrap().start.line
        })
        .unwrap();
    assert_eq!(row, 0, "the first row's beta");
    // An output refresh with no selection: the last match (xterm's `_updateMatches`).
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.terminals.active().unwrap().view.clone();
            view.update(cx, |v, cx| v.update_terminal(cx, |t| t.clear_selection()));
        })
        .unwrap();
    feed(&h, cx, "more beta\r\n");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(selection(&h, cx).as_deref(), Some("beta"), "selected again");
    let (cells, current, _, _) = selection_state(&h, cx);
    assert_eq!(cells, current, "the current match's cells");
    assert_eq!(
        current.map(|m| m.start.line),
        Some(2),
        "the last match: `more beta`"
    );
    // No match: the selection goes.
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert!(selection(&h, cx).is_some());
    cx.simulate_input(h.any, "zzz");
    cx.run_until_parked();
    assert_eq!(state(&h, cx).0.as_deref(), Some("No results"));
    assert_eq!(selection(&h, cx), None, "cleared");
}

/// The selection's cells, the current match, the scrollback's length and how far the view is
/// scrolled up.
fn selection_state(
    h: &Harness,
    cx: &mut TestAppContext,
) -> (
    Option<nv_terminal::search::Match>,
    Option<nv_terminal::search::Match>,
    usize,
    usize,
) {
    h.window
        .update(cx, |wb, _, cx| {
            let t = wb.terminals.active().unwrap();
            let current = wb.terminal_find(t.id).and_then(|f| f.current());
            let view = t.view.read(cx);
            let term = view.terminal();
            (
                term.selection_cells(),
                current,
                term.history_size(),
                term.display_offset(),
            )
        })
        .unwrap()
}

fn row_text(h: &Harness, cx: &mut TestAppContext, line: i32) -> Option<String> {
    h.window
        .update(cx, |wb, _, cx| {
            let t = wb.terminals.active().unwrap();
            t.view.read(cx).terminal().buffer_row_text(line)
        })
        .unwrap()
}

/// G2F1 M-1: with scrollback (so a buffer row is not a screen row) and a wide-character row,
/// the selection is exactly the current match's cells; an output refresh starts from the
/// selection and selects without scrolling (`findPrevious(term, {incremental}, {noScroll:
/// true})`, ASAR 25789396, then `findPreviousWithSelection`, ASAR 25781709): the selected
/// match stays, and with the selection gone the last match is taken; once no match is left the
/// refresh clears the selection.
#[gpui::test]
fn the_selection_is_the_current_matchs_cells_in_scrollback_and_refresh_keeps_it(
    cx: &mut TestAppContext,
) {
    let h = open_terminal(cx);
    let mut text = String::from("\u{65e5}\u{672c} beta\r\n");
    for n in 0..60 {
        text.push_str(&format!("filler {n}\r\n"));
    }
    text.push_str("plain beta at the end\r\n");
    feed(&h, cx, &text);
    cx.simulate_keystrokes(h.any, "cmd-f");
    cx.simulate_input(h.any, "beta");
    cx.run_until_parked();
    // Typing selects the last match (on the screen): `plain beta at the end`.
    let (cells, current, history, _) = selection_state(&h, cx);
    assert!(history > 0, "the first rows are in the scrollback");
    let last = current.expect("a current match");
    assert_eq!(cells, Some(last));
    assert_eq!(
        row_text(&h, cx, last.start.line)
            .as_deref()
            .map(str::trim_end),
        Some("plain beta at the end")
    );
    assert_eq!((last.start.column, last.end.column), (6, 9));
    // Enter wraps to the first match, up in the scrollback: `日本` covers four cells.
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    let (cells, current, _, offset) = selection_state(&h, cx);
    let first = current.expect("a current match");
    assert_eq!(first.start.line, 0, "the oldest row");
    assert_eq!(
        row_text(&h, cx, first.start.line)
            .as_deref()
            .map(str::trim_end),
        Some("\u{65e5}\u{672c} beta")
    );
    assert_eq!((first.start.column, first.end.column), (5, 8));
    assert_eq!(cells, Some(first), "the selection is those cells");
    assert_eq!(selection(&h, cx).as_deref(), Some("beta"));
    assert!(offset > 0, "scrolled up to it");
    // Back at the bottom with the selection kept: output keeps the selected match (now one row
    // further from the bottom, the same row of the buffer) and the view stays where it is.
    let terminal = |h: &Harness, cx: &mut TestAppContext, f: fn(&mut nv_terminal::Terminal)| {
        h.window
            .update(cx, |wb, _, cx| {
                let view = wb.terminals.active().unwrap().view.clone();
                view.update(cx, |v, cx| v.update_terminal(cx, f));
            })
            .unwrap();
    };
    terminal(&h, cx, |t| t.scroll_to_bottom());
    feed(&h, cx, "more output\r\n");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    let (cells, current, _, offset) = selection_state(&h, cx);
    assert_eq!(current, Some(first), "still the first match");
    assert_eq!(cells, Some(first), "selected again");
    assert_eq!(offset, 0, "no scroll");
    // With the selection gone (a click), the refresh starts from the bottom: the last match.
    terminal(&h, cx, |t| t.clear_selection());
    feed(&h, cx, "more output\r\n");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    let (cells, current, _, offset) = selection_state(&h, cx);
    let last = current.expect("a current match");
    assert_eq!(
        row_text(&h, cx, last.start.line)
            .as_deref()
            .map(str::trim_end),
        Some("plain beta at the end")
    );
    assert_eq!(cells, Some(last), "selected");
    assert_eq!(offset, 0, "no scroll");
    // The scrollback and the screen cleared: no match is left, the selection goes.
    feed(&h, cx, "\x1b[2J\x1b[3J\x1b[H");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(state(&h, cx).0.as_deref(), Some("No results"));
    let (cells, current, _, _) = selection_state(&h, cx);
    assert_eq!((cells, current), (None, None), "cleared");
}

/// G2F1 fix 2 (m-2): the selected match's text is overwritten while other matches remain: the
/// refresh takes the match before the selection, as `findPreviousWithSelection` does (forward
/// on the selection's row, then back from its end, then the rows above), not the last one and
/// not none.
#[gpui::test]
fn a_refresh_after_the_selected_match_is_overwritten_takes_the_one_before(cx: &mut TestAppContext) {
    let h = open_terminal(cx);
    feed(&h, cx, "one beta\r\ntwo beta\r\nthree beta\r\n");
    cx.simulate_keystrokes(h.any, "cmd-f");
    cx.simulate_input(h.any, "beta");
    cx.run_until_parked();
    // Typing takes the last; Enter (Find Previous) the second.
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(state(&h, cx).0.as_deref(), Some("2 of 3"));
    let (cells, current, history, _) = selection_state(&h, cx);
    assert_eq!(history, 0);
    let second = current.expect("a current match");
    assert_eq!(second.start.line, 1);
    assert_eq!(cells, Some(second));
    // The second row's text written over in place (no erase, so the selection stays).
    feed(&h, cx, "\x1b[2;1Htwo gone\x1b[4;1H");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(
        row_text(&h, cx, 1).as_deref().map(str::trim_end),
        Some("two gone")
    );
    assert_eq!(state(&h, cx).0.as_deref(), Some("1 of 2"));
    let (cells, current, _, _) = selection_state(&h, cx);
    let now = current.expect("a current match");
    assert_eq!(
        now.start.line, 0,
        "`one beta`, the match before the selection"
    );
    assert_eq!(cells, Some(now), "selected");
}
