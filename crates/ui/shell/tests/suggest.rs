//! The suggest widget over the fake server: Ctrl+Space, words typed and `.` ask for
//! completions; the list follows the word before the cursor and closes when it is left.
mod support;

use gpui::TestAppContext;
use nv_shell::suggest::WidgetState;
use std::time::Duration;
use support::Harness;
use support::fake::{marked, ready, server_log, setup, until};

fn cursor_at(h: &Harness, cx: &mut TestAppContext, offset: usize) {
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(
                        offset,
                    )))
                })
            });
        })
        .unwrap();
    cx.run_until_parked();
}

fn keys(h: &Harness, cx: &mut TestAppContext, keys: &str) {
    cx.simulate_keystrokes(h.any, keys);
    cx.run_until_parked();
}

fn typed(h: &Harness, cx: &mut TestAppContext, text: &str) {
    for c in text.chars() {
        cx.simulate_input(h.any, &c.to_string());
        cx.run_until_parked();
    }
}

fn state(h: &Harness, cx: &mut TestAppContext) -> Option<WidgetState> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.suggest_widget().map(|w| w.read(cx).state())
        })
        .unwrap()
}

fn labels(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.suggest_widget()
                .map(|w| w.read(cx).labels())
                .unwrap_or_default()
        })
        .unwrap()
}

fn selected(h: &Harness, cx: &mut TestAppContext) -> Option<usize> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.suggest_widget().and_then(|w| w.read(cx).selected())
        })
        .unwrap()
}

fn open(h: &Harness, cx: &mut TestAppContext) -> bool {
    state(h, cx) == Some(WidgetState::Open)
}

/// Let `editor.quickSuggestionsDelay` pass, then wait for the reply.
fn quick(h: &Harness, cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_millis(10));
    until(cx, "the quick suggestions", |cx| {
        state(h, cx).is_none_or(|s| s != WidgetState::Pending)
    });
}

#[gpui::test]
fn ctrl_space_lists_what_matches_the_word_and_escape_hides_it(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let apple = 1;\nlet apricot = 2;\nap\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 34);
    assert!(h.context_true(cx, "editorHasCompletionItemProvider"));
    keys(&h, cx, "ctrl-space");
    until(cx, "the suggestions", |cx| open(&h, cx));
    assert_eq!(labels(&h, cx), ["apple", "apricot"]);
    assert_eq!(selected(&h, cx), Some(0));
    assert!(h.context_true(cx, "suggestWidgetVisible"));
    assert!(h.context_true(cx, "suggestWidgetMultipleSuggestions"));
    assert!(h.context_true(cx, "suggestWidgetHasFocusedSuggestion"));
    let request = server_log(&h, cx)
        .into_iter()
        .find(|l| l.starts_with("textDocument/completion"));
    assert!(request.is_some(), "asked the server");
    let widget = h.bounds(cx, "suggest-widget").expect("drawn");
    let row = h.bounds(cx, "suggest-row-0").expect("a row");
    assert_eq!(widget.size.width.as_f32(), 432.0);
    assert!(
        row.origin.y >= widget.origin.y,
        "the list is below its line"
    );
    keys(&h, cx, "escape");
    assert_eq!(state(&h, cx), None);
    assert!(!h.context_true(cx, "suggestWidgetVisible"));
    assert_eq!(marked(&h, cx), "let apple = 1;\nlet apricot = 2;\nap|\n");
}

#[gpui::test]
fn typing_refilters_and_up_and_down_wrap(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file(
        "a.rs",
        "let apple = 1;\nlet apricot = 2;\nlet avocado = 3;\na\n",
    );
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 50);
    keys(&h, cx, "ctrl-space");
    until(cx, "the suggestions", |cx| open(&h, cx));
    assert_eq!(labels(&h, cx), ["apple", "apricot", "avocado"]);
    keys(&h, cx, "up");
    assert_eq!(selected(&h, cx), Some(2), "wraps to the last");
    keys(&h, cx, "down");
    assert_eq!(selected(&h, cx), Some(0));
    typed(&h, cx, "p");
    assert_eq!(labels(&h, cx), ["apple", "apricot"]);
    typed(&h, cx, "r");
    assert_eq!(labels(&h, cx), ["apricot"]);
    assert!(!h.context_true(cx, "suggestWidgetMultipleSuggestions"));
    // Asked explicitly, typing past every item says so instead of closing.
    typed(&h, cx, "z");
    assert_eq!(state(&h, cx), Some(WidgetState::Empty));
    assert!(!h.context_true(cx, "suggestWidgetHasFocusedSuggestion"));
    // Back over the word start: nothing left to complete closes it.
    keys(&h, cx, "backspace backspace backspace backspace");
    assert_eq!(state(&h, cx), None);
}

#[gpui::test]
fn typing_a_word_suggests_and_typing_past_every_item_closes(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let banana = 1;\n\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 16);
    typed(&h, cx, "ba");
    quick(&h, cx);
    assert_eq!(labels(&h, cx), ["banana"]);
    typed(&h, cx, "q");
    assert_eq!(state(&h, cx), None, "an automatic list closes when empty");
    // In a comment, quick suggestions are off.
    keys(&h, cx, "enter");
    typed(&h, cx, "// ba");
    quick(&h, cx);
    assert_eq!(state(&h, cx), None);
}

#[gpui::test]
fn a_trigger_character_asks_with_it(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let v = 1;\n\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 11);
    typed(&h, cx, "v.");
    until(cx, "the methods", |cx| open(&h, cx));
    assert_eq!(labels(&h, cx), ["len", "pop", "push"]);
    let request = server_log(&h, cx)
        .into_iter()
        .rfind(|l| l.starts_with("textDocument/completion"))
        .unwrap();
    assert!(request.contains(r#""triggerCharacter":".""#), "{request}");
    typed(&h, cx, "p");
    assert_eq!(labels(&h, cx), ["pop", "push"]);
}

#[gpui::test]
fn leaving_the_line_or_the_editor_closes_it(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let apple = 1;\nap\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 17);
    keys(&h, cx, "ctrl-space");
    until(cx, "the suggestions", |cx| open(&h, cx));
    cursor_at(&h, cx, 3);
    assert_eq!(state(&h, cx), None, "another line");
    cursor_at(&h, cx, 17);
    keys(&h, cx, "ctrl-space");
    until(cx, "the suggestions", |cx| open(&h, cx));
    // Clicking a row selects it and keeps the list.
    h.click(cx, "suggest-row-0");
    assert!(open(&h, cx));
    keys(&h, cx, "cmd-shift-e");
    assert_eq!(state(&h, cx), None, "the editor lost focus");
}
