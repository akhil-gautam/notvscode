//! The suggest widget over the fake server: Ctrl+Space, words typed and `.` ask for
//! completions; the list follows the word before the cursor and closes when it is left;
//! Enter, Tab, a click or a commit character accepts.
use crate::support;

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

/// A forgotten document (an explorer delete, a workspace edit) ends its session; no key
/// does, as cmd-w blurs and so cancels it first.
#[gpui::test]
fn forgetting_the_document_ends_the_session(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let apple = 1;\nlet apricot = 2;\nap\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 34);
    keys(&h, cx, "ctrl-space");
    until(cx, "the suggestions", |cx| open(&h, cx));
    h.window
        .update(cx, |wb, _, _| {
            let id = wb.active_document().unwrap().id;
            wb.forget_document(id);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.suggest_widget().is_none())
            .unwrap()
    );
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
    keys(&h, cx, "cmd-shift-e");
    assert_eq!(state(&h, cx), None, "the editor lost focus");
}

/// Ask with Ctrl+Space at `offset` and wait for the list.
fn suggest_at(h: &Harness, cx: &mut TestAppContext, offset: usize) {
    cursor_at(h, cx, offset);
    keys(h, cx, "ctrl-space");
    until(cx, "the suggestions", |cx| open(h, cx));
}

#[gpui::test]
fn enter_inserts_the_item_over_the_word_as_one_undo_step(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let apple = 1;\nap\n");
    h.open(cx, &p);
    ready(&h, cx);
    suggest_at(&h, cx, 17);
    assert!(h.context_true(cx, "suggestionMakesTextEdit"));
    keys(&h, cx, "enter");
    assert_eq!(marked(&h, cx), "let apple = 1;\napple|\n");
    assert_eq!(state(&h, cx), None);
    keys(&h, cx, "cmd-z");
    assert_eq!(marked(&h, cx), "let apple = 1;\nap|\n");
}

#[gpui::test]
fn tab_inserts_and_shift_enter_replaces_the_rest_of_the_word(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let apple = 1;\napxyz\napxyz\n");
    h.open(cx, &p);
    ready(&h, cx);
    suggest_at(&h, cx, 17);
    keys(&h, cx, "shift-enter");
    assert_eq!(marked(&h, cx), "let apple = 1;\napple|\napxyz\n");
    suggest_at(&h, cx, 23);
    keys(&h, cx, "tab");
    assert_eq!(marked(&h, cx), "let apple = 1;\napple\napple|xyz\n");
}

#[gpui::test]
fn a_click_accepts_its_row(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let apple = 1;\nlet apricot = 2;\nap\n");
    h.open(cx, &p);
    ready(&h, cx);
    suggest_at(&h, cx, 34);
    h.click(cx, "suggest-row-1");
    assert_eq!(
        marked(&h, cx),
        "let apple = 1;\nlet apricot = 2;\napricot|\n"
    );
}

#[gpui::test]
fn a_snippet_item_starts_snippet_mode(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fnsn\n");
    h.open(cx, &p);
    ready(&h, cx);
    suggest_at(&h, cx, 4);
    assert_eq!(labels(&h, cx), ["fnsnip"]);
    keys(&h, cx, "enter");
    assert_eq!(marked(&h, cx), "fn «name|»() {\n    \n}\n");
    assert!(h.context_true(cx, "inSnippetMode"));
}

#[gpui::test]
fn a_commit_character_accepts_then_is_typed(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let v = 1;\n\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 11);
    typed(&h, cx, "v.");
    until(cx, "the methods", |cx| open(&h, cx));
    typed(&h, cx, "l(");
    assert_eq!(marked(&h, cx), "let v = 1;\nv.len(|)\n");
    assert_eq!(state(&h, cx), None);
}

/// VS Code never inserts the commit character before the item: undoing the accept
/// gives the text as it was typed, without the character.
#[gpui::test]
fn undoing_a_commit_character_accept_leaves_no_state_with_the_character(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let v = 1;\n\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 11);
    typed(&h, cx, "v.");
    until(cx, "the methods", |cx| open(&h, cx));
    typed(&h, cx, "l(");
    assert_eq!(h.text(cx), "let v = 1;\nv.len()\n");
    let mut seen = Vec::new();
    for _ in 0..2 {
        keys(&h, cx, "cmd-z");
        seen.push(h.text(cx));
    }
    assert_eq!(
        seen,
        ["let v = 1;\nv.len\n", "let v = 1;\nv.l\n"],
        "the typed `(`, then the accept"
    );
}

/// The import an item brings (additional text edits) takes the file's line ending.
#[gpui::test]
fn additional_edits_on_a_crlf_file_keep_crlf(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "Impo\r\n");
    h.open(cx, &p);
    ready(&h, cx);
    suggest_at(&h, cx, 4);
    assert_eq!(labels(&h, cx), ["Imported"]);
    keys(&h, cx, "enter");
    until(cx, "the import", |cx| {
        h.text(cx) == "use imported;\r\nImported\r\n"
    });
}

#[gpui::test]
fn edits_from_resolving_the_item_add_its_import(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "Impo\n");
    h.open(cx, &p);
    ready(&h, cx);
    suggest_at(&h, cx, 4);
    assert_eq!(labels(&h, cx), ["Imported"]);
    keys(&h, cx, "enter");
    until(cx, "the import", |cx| {
        h.text(cx) == "use imported;\nImported\n"
    });
    let resolves = server_log(&h, cx)
        .into_iter()
        .filter(|l| l.starts_with("completionItem/resolve"))
        .count();
    assert!(resolves >= 1);
}

#[gpui::test]
fn every_cursor_after_the_same_word_gets_the_item(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let apple = 1;\nap\nap\nxy\n");
    h.open(cx, &p);
    ready(&h, cx);
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_selections(nv_text::Selections::from_ranges(
                        vec![
                            nv_text::SelRange::cursor(17),
                            nv_text::SelRange::cursor(20),
                            nv_text::SelRange::cursor(23),
                        ],
                        0,
                    ))
                })
            })
        })
        .unwrap();
    keys(&h, cx, "ctrl-space");
    until(cx, "the suggestions", |cx| open(&h, cx));
    keys(&h, cx, "enter");
    // The third cursor's word differs, so only the item goes in there.
    assert_eq!(h.text(cx), "let apple = 1;\napple\napple\nxyapple\n");
}

fn accept_on_enter(h: &Harness, cx: &mut TestAppContext, value: &str) {
    h.window
        .update(cx, |wb, _, _| {
            wb.settings
                .set_user(Some(&format!(
                    r#"{{ "editor.acceptSuggestionOnEnter": "{value}" }}"#
                )))
                .unwrap()
        })
        .unwrap();
}

/// Type `word` on the second line, so the quick (automatic) suggestions list it.
fn type_the_word(h: &Harness, cx: &mut TestAppContext, word: &str) {
    cursor_at(h, cx, 15);
    typed(h, cx, word);
    quick(h, cx);
    assert!(open(h, cx), "the list shows");
}

#[gpui::test]
fn enter_accepts_an_exactly_typed_word_by_default(cx: &mut TestAppContext) {
    let h = setup(cx, &["--include-current"]);
    let p = h.file("a.rs", "let apple = 1;\n\n");
    h.open(cx, &p);
    ready(&h, cx);
    type_the_word(&h, cx, "apple");
    assert!(h.context_true(cx, "suggestionMakesTextEdit"));
    keys(&h, cx, "enter");
    // Accepted: the list closed and no newline was typed.
    assert_eq!(marked(&h, cx), "let apple = 1;\napple|\n");
    assert_eq!(state(&h, cx), None);
}

#[gpui::test]
fn smart_enter_types_a_newline_after_an_exactly_typed_word_in_an_automatic_list(
    cx: &mut TestAppContext,
) {
    let h = setup(cx, &["--include-current"]);
    let p = h.file("a.rs", "let apple = 1;\n\n");
    h.open(cx, &p);
    ready(&h, cx);
    accept_on_enter(&h, cx, "smart");
    type_the_word(&h, cx, "apple");
    assert!(!h.context_true(cx, "suggestionMakesTextEdit"));
    assert!(h.context_true(cx, "acceptSuggestionOnEnter"));
    keys(&h, cx, "enter");
    assert_eq!(marked(&h, cx), "let apple = 1;\napple\n|\n");
}

#[gpui::test]
fn smart_enter_still_accepts_an_exactly_typed_word_in_a_manual_list(cx: &mut TestAppContext) {
    let h = setup(cx, &["--include-current"]);
    let p = h.file("a.rs", "let apple = 1;\napple\n");
    h.open(cx, &p);
    ready(&h, cx);
    accept_on_enter(&h, cx, "smart");
    suggest_at(&h, cx, 20);
    assert!(h.context_true(cx, "suggestionMakesTextEdit"), "explicit");
    keys(&h, cx, "enter");
    assert_eq!(marked(&h, cx), "let apple = 1;\napple|\n");
    assert_eq!(state(&h, cx), None);
}

#[gpui::test]
fn off_leaves_enter_alone(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let apple = 1;\nap\n");
    h.open(cx, &p);
    ready(&h, cx);
    accept_on_enter(&h, cx, "off");
    suggest_at(&h, cx, 17);
    assert!(!h.context_true(cx, "acceptSuggestionOnEnter"));
}

#[gpui::test]
fn an_import_item_typed_in_full_keeps_its_import(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "Imported\n");
    h.open(cx, &p);
    ready(&h, cx);
    suggest_at(&h, cx, 8);
    keys(&h, cx, "enter");
    until(cx, "the import", |cx| {
        h.text(cx) == "use imported;\nImported\n"
    });
}

#[gpui::test]
fn smart_enter_keeps_the_import_of_a_fully_typed_item(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "\n");
    h.open(cx, &p);
    ready(&h, cx);
    accept_on_enter(&h, cx, "smart");
    cursor_at(&h, cx, 0);
    typed(&h, cx, "Imported");
    quick(&h, cx);
    until(cx, "the item resolved", |cx| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.suggest_widget().and_then(|w| {
                    w.read(cx)
                        .selected_suggestion()
                        .map(|s| s.item.additional_text_edits.is_some())
                })
            })
            .unwrap()
            == Some(true)
    });
    cx.run_until_parked();
    // It has additional edits, so it makes a text edit even though the word is typed.
    assert!(h.context_true(cx, "suggestionMakesTextEdit"));
    keys(&h, cx, "enter");
    assert_eq!(h.text(cx), "use imported;\nImported\n");
}

#[gpui::test]
fn an_accept_with_additional_edits_is_one_undo_step(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "Impo\n");
    h.open(cx, &p);
    ready(&h, cx);
    suggest_at(&h, cx, 4);
    until(cx, "the item resolved", |cx| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.suggest_widget().and_then(|w| {
                    w.read(cx)
                        .selected_suggestion()
                        .map(|s| s.item.additional_text_edits.is_some())
                })
            })
            .unwrap()
            == Some(true)
    });
    keys(&h, cx, "enter");
    assert_eq!(h.text(cx), "use imported;\nImported\n");
    keys(&h, cx, "cmd-z");
    assert_eq!(h.text(cx), "Impo\n");
}

fn wait_ms(cx: &mut TestAppContext, ms: u64) {
    let deadline = std::time::Instant::now() + Duration::from_millis(ms);
    while std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
        cx.run_until_parked();
    }
}

/// Closing the list before the server answers cancels the request, and its late reply
/// opens nothing.
#[gpui::test]
fn closing_the_list_cancels_the_request_and_the_late_reply_shows_nothing(cx: &mut TestAppContext) {
    let h = setup(cx, &["--delay", "textDocument/completion", "300"]);
    let p = h.file("a.rs", "let apple = 1;\nap\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 17);
    keys(&h, cx, "ctrl-space");
    assert_eq!(state(&h, cx), Some(WidgetState::Pending));
    // Leaving the line closes it.
    cursor_at(&h, cx, 3);
    assert_eq!(state(&h, cx), None);
    until(cx, "the cancel", |cx| {
        server_log(&h, cx)
            .iter()
            .any(|l| l.starts_with("cancelled "))
    });
    wait_ms(cx, 400);
    assert_eq!(state(&h, cx), None, "the late reply opened nothing");
}

/// A second request replaces the first, which the server is told to drop.
#[gpui::test]
fn a_newer_request_cancels_the_one_before(cx: &mut TestAppContext) {
    let h = setup(cx, &["--delay", "textDocument/completion", "300"]);
    let p = h.file("a.rs", "let apple = 1;\nap\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 17);
    keys(&h, cx, "ctrl-space");
    keys(&h, cx, "ctrl-space");
    until(cx, "the cancel", |cx| {
        server_log(&h, cx)
            .iter()
            .any(|l| l.starts_with("cancelled "))
    });
    until(cx, "the suggestions", |cx| open(&h, cx));
}

#[test]
fn snippet_variables_name_the_file_the_folder_and_the_clipboard() {
    let vars = nv_shell::suggest_accept::snippet_variables(
        Some("/w/src/main.rs".into()),
        Some("/w".into()),
        Some("clip".into()),
    );
    assert_eq!(vars("TM_FILENAME").as_deref(), Some("main.rs"));
    assert_eq!(vars("TM_FILENAME_BASE").as_deref(), Some("main"));
    assert_eq!(vars("TM_DIRECTORY").as_deref(), Some("/w/src"));
    assert_eq!(vars("RELATIVE_FILEPATH").as_deref(), Some("src/main.rs"));
    assert_eq!(vars("WORKSPACE_NAME").as_deref(), Some("w"));
    assert_eq!(vars("CLIPBOARD").as_deref(), Some("clip"));
    assert_eq!(vars("UNKNOWN"), None);
}

#[test]
fn snippet_time_variables_use_iana_timezone_and_single_instant() {
    // I3 / SV-04: CURRENT_TIMEZONE_NAME is the IANA zone name (not the UTC offset), and all
    // time variables in one insertion share a single captured `now()`.
    let vars = nv_shell::suggest_accept::snippet_variables(None, None, None);
    let tz = vars("CURRENT_TIMEZONE_NAME").expect("CURRENT_TIMEZONE_NAME");
    let offset = vars("CURRENT_TIMEZONE_OFFSET").expect("CURRENT_TIMEZONE_OFFSET");
    assert!(
        !tz.is_empty() && !tz.starts_with('+') && !tz.starts_with('-') && tz != offset,
        "expected IANA timezone name, got {tz:?} (offset {offset:?})"
    );
    assert!(
        tz.contains('/') || tz == "UTC" || tz == "GMT",
        "expected IANA timezone identifier, got {tz:?}"
    );

    let ms1 = vars("CURRENT_MILLISECONDS_UNIX").expect("CURRENT_MILLISECONDS_UNIX");
    std::thread::sleep(Duration::from_millis(5));
    let ms2 = vars("CURRENT_MILLISECONDS_UNIX").expect("CURRENT_MILLISECONDS_UNIX");
    assert_eq!(
        ms1, ms2,
        "all time variables in one insertion must share a single now()"
    );
}

fn resolves(h: &Harness, cx: &mut TestAppContext) -> usize {
    server_log(h, cx)
        .into_iter()
        .filter(|l| l.starts_with("completionItem/resolve"))
        .count()
}

#[gpui::test]
fn an_accept_while_the_item_resolves_waits_for_that_one_request(cx: &mut TestAppContext) {
    let h = setup(cx, &["--delay", "completionItem/resolve", "700"]);
    let p = h.file("a.rs", "Impo\n");
    h.open(cx, &p);
    ready(&h, cx);
    suggest_at(&h, cx, 4);
    // The resolve that selecting the item sent is still out when Enter accepts it.
    keys(&h, cx, "enter");
    assert_eq!(h.text(cx), "Imported\n");
    until(cx, "the import", |cx| {
        h.text(cx) == "use imported;\nImported\n"
    });
    assert_eq!(resolves(&h, cx), 1);
    // The late import joins the accept's undo step (it is one step with it).
    keys(&h, cx, "cmd-z");
    assert_eq!(h.text(cx), "Impo\n");
}

#[gpui::test]
fn resolved_edits_are_dropped_when_the_text_changed_meanwhile(cx: &mut TestAppContext) {
    let h = setup(cx, &["--delay", "completionItem/resolve", "700"]);
    let p = h.file("a.rs", "Impo\n");
    h.open(cx, &p);
    ready(&h, cx);
    suggest_at(&h, cx, 4);
    keys(&h, cx, "enter");
    typed(&h, cx, "!");
    wait_ms(cx, 1500);
    assert_eq!(resolves(&h, cx), 1);
    assert_eq!(
        h.text(cx),
        "Imported!\n",
        "the import would land in changed text"
    );
}

/// With a late edit in play (the accept joins it), typing after is still its own step. (The
/// group is Mixed here, which never joins typing; the pure-insertion test below is the one
/// that depends on the stop after the accept.)
#[gpui::test]
fn typing_after_an_accept_with_late_edits_is_its_own_undo_step(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "Impo\n");
    h.open(cx, &p);
    ready(&h, cx);
    suggest_at(&h, cx, 4);
    until(cx, "the item resolved", |cx| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.suggest_widget().and_then(|w| {
                    w.read(cx)
                        .selected_suggestion()
                        .map(|s| s.item.additional_text_edits.is_some())
                })
            })
            .unwrap()
            == Some(true)
    });
    keys(&h, cx, "enter");
    typed(&h, cx, " x");
    assert_eq!(h.text(cx), "use imported;\nImported x\n");
    // One undo takes back what was typed, not the item too.
    keys(&h, cx, "cmd-z");
    assert_eq!(h.text(cx), "use imported;\nImported\n");
    keys(&h, cx, "cmd-z");
    assert_eq!(h.text(cx), "Impo\n");
}

#[gpui::test]
fn a_second_resolve_is_not_sent_for_an_item_that_resolved_without_edits(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let apple = 1;\nap\n");
    h.open(cx, &p);
    ready(&h, cx);
    suggest_at(&h, cx, 17);
    // Selecting the item resolved it (its documentation arrives, no edits).
    until(cx, "the resolve", |cx| resolves(&h, cx) == 1);
    wait_ms(cx, 100);
    keys(&h, cx, "enter");
    wait_ms(cx, 300);
    assert_eq!(h.text(cx), "let apple = 1;\napple\n");
    assert_eq!(resolves(&h, cx), 1, "accepting resolves nothing again");
}

#[gpui::test]
fn typing_after_a_pure_insertion_accept_is_its_own_undo_step(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    // Nothing typed yet, so the accept replaces nothing: a plain insertion.
    let p = h.file("a.rs", "let apple = 1;\n\n");
    h.open(cx, &p);
    ready(&h, cx);
    suggest_at(&h, cx, 15);
    keys(&h, cx, "enter");
    // Wait for the item to go in, then type at once, well inside the 300 ms in which the
    // buffer would join the typing to the insertion if the accept left no undo stop.
    until(cx, "the item to go in", |cx| {
        h.text(cx) != "let apple = 1;\n\n"
    });
    let accepted = h.text(cx);
    typed(&h, cx, "x");
    keys(&h, cx, "cmd-z");
    assert_eq!(h.text(cx), accepted, "one undo takes back only the x");
    keys(&h, cx, "cmd-z");
    assert_eq!(h.text(cx), "let apple = 1;\n\n", "and the next the item");
}

#[gpui::test]
fn a_choice_tabstop_lists_its_options_and_picking_replaces_the_text(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "chsn\n");
    h.open(cx, &p);
    ready(&h, cx);
    suggest_at(&h, cx, 4);
    assert_eq!(labels(&h, cx), ["choicesnip"]);
    keys(&h, cx, "enter");
    // The first tabstop is a choice: its options are offered over the selected first one.
    assert_eq!(h.text(cx), "pick alpha then x\n");
    assert!(h.context_true(cx, "inSnippetChoice"));
    assert_eq!(labels(&h, cx), ["alpha", "beta", "gamma"]);
    keys(&h, cx, "down");
    keys(&h, cx, "enter");
    // The pick runs `jumpToNextSnippetPlaceholder`: the cursor is at the next tabstop.
    assert_eq!(marked(&h, cx), "pick beta then «x|»\n");
    assert!(h.context_true(cx, "inSnippetMode"));
    assert!(!h.context_true(cx, "inSnippetChoice"));
    assert_eq!(state(&h, cx), None);
    // Back to the choice, it lists again.
    keys(&h, cx, "shift-tab");
    assert_eq!(labels(&h, cx), ["alpha", "beta", "gamma"]);
    keys(&h, cx, "escape");
    assert_eq!(state(&h, cx), None);
    assert!(h.context_true(cx, "inSnippetMode"));
}

/// The options are filtered by `{placeholder}_{option}`, so the first letter of another
/// option typed over the selection narrows the list to it.
#[gpui::test]
fn typing_over_a_choice_narrows_the_options(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "cho\n");
    h.open(cx, &p);
    ready(&h, cx);
    suggest_at(&h, cx, 3);
    keys(&h, cx, "enter");
    assert_eq!(labels(&h, cx), ["alpha", "beta", "gamma"]);
    typed(&h, cx, "g");
    assert_eq!(labels(&h, cx), ["gamma"]);
    keys(&h, cx, "enter");
    assert_eq!(marked(&h, cx), "pick gamma then «x|»\n");
}

/// The details panel's `(detail, docs)` while it shows.
fn details(h: &Harness, cx: &mut TestAppContext) -> Option<(String, String)> {
    h.window
        .update(cx, |wb, _, cx| {
            let panel = wb.suggest_details_panel(cx)?;
            let panel = panel.read(cx);
            Some((panel.detail().to_string(), panel.docs()))
        })
        .unwrap()
}

#[gpui::test]
fn ctrl_space_in_the_list_toggles_the_details_beside_it(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let apple = 1;\nlet apricot = 2;\nap\n");
    h.open(cx, &p);
    ready(&h, cx);
    suggest_at(&h, cx, 34);
    assert_eq!(details(&h, cx), None, "closed until asked for");
    keys(&h, cx, "ctrl-space");
    // The documentation arrives with the resolve of the focused item.
    until(cx, "the documentation", |cx| {
        details(&h, cx).is_some_and(|(_, docs)| docs.contains("Docs for"))
    });
    assert_eq!(
        details(&h, cx),
        Some(("fake".to_string(), "Docs for apple".to_string()))
    );
    // Beside the list: to its right, level with its top.
    until(cx, "the panel to be drawn", |cx| {
        h.bounds(cx, "suggest-details").is_some()
    });
    let list = h.bounds(cx, "suggest-widget").expect("the list");
    let panel = h.bounds(cx, "suggest-details").expect("the panel");
    assert_eq!(panel.origin.y, list.origin.y);
    assert!(
        (panel.origin.x - (list.origin.x + list.size.width)).abs() <= gpui::px(2.0),
        "{panel:?} beside {list:?}"
    );
    assert!(h.context_true(cx, "suggestWidgetDetailsVisible"));
    // Another item, its documentation.
    keys(&h, cx, "down");
    until(cx, "the second item's documentation", |cx| {
        details(&h, cx).is_some_and(|(_, docs)| docs == "Docs for apricot")
    });
    // Closed again, and the choice is remembered for the next list.
    keys(&h, cx, "ctrl-space");
    assert_eq!(details(&h, cx), None);
    keys(&h, cx, "ctrl-space");
    until(cx, "the panel", |cx| details(&h, cx).is_some());
    keys(&h, cx, "escape");
    assert_eq!(state(&h, cx), None);
    suggest_at(&h, cx, 34);
    until(cx, "the panel on the next list", |cx| {
        details(&h, cx).is_some_and(|(_, docs)| docs.contains("Docs for"))
    });
}

/// `toggleSuggestionDetails` turns the panel on only for an item with something to show
/// (`documentation || detail !== label`), and does not remember a choice it did not make.
#[gpui::test]
fn the_details_toggle_needs_something_to_show(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "plai\n");
    h.open(cx, &p);
    ready(&h, cx);
    suggest_at(&h, cx, 4);
    assert_eq!(labels(&h, cx), ["plainitem"]);
    keys(&h, cx, "ctrl-space");
    assert_eq!(details(&h, cx), None);
    let remembered = h
        .window
        .update(cx, |wb, _, cx| wb.suggest_details_visible(cx))
        .unwrap();
    assert!(!remembered, "nothing to show, so nothing was switched on");
}

/// A detail and documentation of 300,000 characters are cut at 100,000 (VS Code cuts the
/// detail there) before they are laid out on every frame.
#[gpui::test]
fn the_details_are_cut_at_a_hundred_thousand_characters(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "hug\n");
    h.open(cx, &p);
    ready(&h, cx);
    suggest_at(&h, cx, 3);
    assert_eq!(labels(&h, cx), ["hugedoc"]);
    keys(&h, cx, "ctrl-space");
    until(cx, "the panel", |cx| details(&h, cx).is_some());
    let (detail, docs) = details(&h, cx).unwrap();
    assert!(detail.chars().count() <= 100_000, "{} chars", detail.len());
    assert!(docs.chars().count() <= 100_000, "{} chars", docs.len());
    assert!(detail.len() > 50_000 && docs.len() > 50_000, "still there");
}

/// The documentation is built when the focused item or its text changes, not on every
/// refilter.
#[gpui::test]
fn the_details_are_not_built_again_for_the_same_item(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let apple = 1;\nlet apricot = 2;\nap\n");
    h.open(cx, &p);
    ready(&h, cx);
    suggest_at(&h, cx, 34);
    keys(&h, cx, "ctrl-space");
    until(cx, "the documentation", |cx| {
        details(&h, cx).is_some_and(|(_, docs)| docs.contains("Docs for"))
    });
    let builds = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.suggest_details_builds())
            .unwrap()
    };
    let before = builds(cx);
    // `ap` -> `app`: apple stays focused; the list refilters.
    typed(&h, cx, "p");
    assert_eq!(labels(&h, cx), ["apple"]);
    assert_eq!(builds(cx), before, "rebuilt for the same item");
}

fn set_user_settings(h: &Harness, cx: &mut TestAppContext, json: &str) {
    h.window
        .update(cx, |wb, _, _| wb.settings.set_user(Some(json)).unwrap())
        .unwrap();
}

#[gpui::test]
fn without_a_server_snippets_still_complete(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let p = h.file("a.js", "");
    h.open(cx, &p);
    typed(&h, cx, "lo");
    quick(&h, cx);
    assert_eq!(state(&h, cx), Some(WidgetState::Open));
    assert_eq!(labels(&h, cx), ["log"]);
    keys(&h, cx, "enter");
    assert_eq!(h.text(cx), "console.log();\n");
    let (in_snip, head) = h
        .window
        .update(cx, |wb, _, cx| {
            let e = wb.active_view().unwrap().read(cx).editor();
            (e.in_snippet_mode(), e.selections().primary().head)
        })
        .unwrap();
    assert!(in_snip);
    assert_eq!(head, "console.log(".len());
}

#[gpui::test]
fn snippet_items_merge_with_server_items_and_survive_a_server_error(cx: &mut TestAppContext) {
    // Fake server answers `local` and `loop` from words in the file; JS built-in adds `log`.
    let h = setup(cx, &[]);
    // Register fake server for javascript too by using a `.rs` file with a user snippet `log`,
    // since `support::fake::setup` registers the fake server for `rust`.
    let user_dir = h.dir.join("user-snips");
    std::fs::create_dir_all(&user_dir).unwrap();
    std::fs::write(
        user_dir.join("rust.json"),
        r#"{"Log": {"prefix": "log", "body": "println!(\"$1\");"}}"#,
    )
    .unwrap();
    cx.update(|cx| nv_shell::snippets::load_user_snippets(cx, Some(user_dir.clone())));

    let p = h.file("a.rs", "let local = 1;\nlet looper = 2;\nlo");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 33);
    keys(&h, cx, "ctrl-space");
    until(cx, "merged suggestions", |cx| open(&h, cx));
    let got = labels(&h, cx);
    assert!(got.contains(&"local".to_string()), "got: {got:?}");
    assert!(got.contains(&"looper".to_string()), "got: {got:?}");
    assert_eq!(
        got.iter().filter(|l| l.as_str() == "log").count(),
        1,
        "got: {got:?}"
    );

    // Server without a completion provider (`--bare`) still lists `log`.
    let h2 = setup(cx, &["--bare"]);
    cx.update(|cx| nv_shell::snippets::load_user_snippets(cx, Some(user_dir.clone())));
    let p2 = h2.file("b.rs", "lo");
    h2.open(cx, &p2);
    ready(&h2, cx);
    cursor_at(&h2, cx, 2);
    keys(&h2, cx, "ctrl-space");
    assert_eq!(state(&h2, cx), Some(WidgetState::Open));
    assert_eq!(labels(&h2, cx), ["log"]);

    // Server that errors/crashes on `lo` still lists `log` and is not stuck Pending/Loading.
    let h3 = setup(cx, &["--crash-on", "lo"]);
    cx.update(|cx| nv_shell::snippets::load_user_snippets(cx, Some(user_dir)));
    let p3 = h3.file("c.rs", "");
    h3.open(cx, &p3);
    ready(&h3, cx);
    typed(&h3, cx, "lo");
    keys(&h3, cx, "ctrl-space");
    until(cx, "snippet fallback on server error", |cx| {
        state(&h3, cx) == Some(WidgetState::Open)
    });
    assert_eq!(labels(&h3, cx), ["log"]);
}

#[gpui::test]
fn snippet_suggestions_setting(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let user_dir = h.dir.join("user-snips");
    std::fs::create_dir_all(&user_dir).unwrap();
    std::fs::write(
        user_dir.join("rust.json"),
        r#"{"Log": {"prefix": "log", "body": "println!(\"$1\");"}}"#,
    )
    .unwrap();
    cx.update(|cx| nv_shell::snippets::load_user_snippets(cx, Some(user_dir)));

    // File contains `lo_z` (server variable) and `fnsnip` is always returned by fake_lsp as
    // CompletionItemKind::SNIPPET (T17-02).
    let p = h.file("a.rs", "let lo_z = 1;\nfn");
    h.open(cx, &p);
    ready(&h, cx);

    // T17-02: `editor.snippetSuggestions: "none"` drops BOTH file snippets AND server
    // Snippet-kind items (`fnsnip`).
    set_user_settings(&h, cx, r#"{"editor.snippetSuggestions": "none"}"#);
    cursor_at(&h, cx, 16); // after `fn`
    keys(&h, cx, "ctrl-space");
    until(cx, "filtered", |cx| {
        state(&h, cx).is_some_and(|s| s != WidgetState::Pending && s != WidgetState::Loading)
    });
    assert!(
        !labels(&h, cx).contains(&"fnsnip".to_string()),
        "server Snippet item should be dropped when snippetSuggestions is none: {:?}",
        labels(&h, cx)
    );
    keys(&h, cx, "escape");

    // `editor.suggest.showSnippets: false` also drops both file and server snippets.
    set_user_settings(&h, cx, r#"{"editor.suggest.showSnippets": false}"#);
    keys(&h, cx, "ctrl-space");
    until(cx, "filtered showSnippets false", |cx| {
        state(&h, cx).is_some_and(|s| s != WidgetState::Pending && s != WidgetState::Loading)
    });
    assert!(!labels(&h, cx).contains(&"fnsnip".to_string()));
    keys(&h, cx, "escape");

    // Ordering: `"top"`, `"bottom"`, `"inline"` with `lo` (`lo_z` vs `log`).
    let p2 = h.file("b.rs", "let lo_z = 1;\nlo");
    h.open(cx, &p2);
    ready(&h, cx);
    set_user_settings(&h, cx, r#"{"editor.snippetSuggestions": "top"}"#);
    cursor_at(&h, cx, 16);
    keys(&h, cx, "ctrl-space");
    until(cx, "top order", |cx| open(&h, cx));
    assert_eq!(labels(&h, cx).first().map(String::as_str), Some("log"));
    keys(&h, cx, "escape");

    set_user_settings(&h, cx, r#"{"editor.snippetSuggestions": "bottom"}"#);
    keys(&h, cx, "ctrl-space");
    until(cx, "bottom order", |cx| open(&h, cx));
    assert_eq!(labels(&h, cx).last().map(String::as_str), Some("log"));
    keys(&h, cx, "escape");
}

#[gpui::test]
fn snippet_accept_replaces_the_prefix_text(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let p = h.file("a.js", "log()");
    h.open(cx, &p);
    cursor_at(&h, cx, 2); // `lo|g()`
    keys(&h, cx, "ctrl-space");
    assert_eq!(state(&h, cx), Some(WidgetState::Open));
    keys(&h, cx, "enter");
    assert_eq!(h.text(cx), "console.log();\ng()");

    // With `editor.suggest.insertMode: "replace"`, `g` is consumed too.
    set_user_settings(&h, cx, r#"{"editor.suggest.insertMode": "replace"}"#);
    let p2 = h.file("b.js", "log()");
    h.open(cx, &p2);
    cursor_at(&h, cx, 2);
    keys(&h, cx, "ctrl-space");
    assert_eq!(state(&h, cx), Some(WidgetState::Open));
    keys(&h, cx, "enter");
    assert_eq!(h.text(cx), "console.log();\n()");
}

#[gpui::test]
fn untitled_and_read_only_documents_snippets(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.files.newUntitledFile", window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_language(Some(
                        nv_syntax::LanguageRegistry::builtin()
                            .by_id("javascript")
                            .unwrap(),
                    ));
                });
            });
        })
        .unwrap();
    typed(&h, cx, "lo");
    quick(&h, cx);
    assert_eq!(state(&h, cx), Some(WidgetState::Open));
    assert_eq!(labels(&h, cx), ["log"]);

    // Read-only editor shows nothing.
    let p = h.file("ro.js", "lo");
    h.open(cx, &p);
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| e.options.read_only = true);
            });
        })
        .unwrap();
    cursor_at(&h, cx, 2);
    keys(&h, cx, "ctrl-space");
    assert_eq!(state(&h, cx), None);
}

/// T17-03: `editor.suggest.snippetsPreventQuickSuggestions` suppresses quick suggestions while
/// `in_snippet_mode()` is true, while Ctrl+Space still works.
#[gpui::test]
fn snippets_prevent_quick_suggestions(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let p = h.file("a.js", "");
    h.open(cx, &p);
    set_user_settings(
        &h,
        cx,
        r#"{"editor.suggest.snippetsPreventQuickSuggestions": true}"#,
    );
    // Enter snippet mode via `insertSnippet`.
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command_with(
                "editor.action.insertSnippet",
                &nv_command::Args(serde_json::json!({"snippet": "wrap($1)$0"})),
                window,
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();
    // Typing `lo` while in snippet mode must NOT trigger quick suggestions.
    typed(&h, cx, "lo");
    cx.executor().advance_clock(Duration::from_millis(20));
    cx.run_until_parked();
    assert_eq!(state(&h, cx), None);
    // Explicit Ctrl+Space still opens suggest!
    keys(&h, cx, "ctrl-space");
    assert_eq!(state(&h, cx), Some(WidgetState::Open));
    assert_eq!(labels(&h, cx), ["log"]);
}

/// I2 / R3: `suggest_request` must slice only a bounded window around the cursor rather than
/// copying the whole current line on every request.
#[gpui::test]
fn suggest_request_on_three_megabyte_line_is_bounded(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let mut big = "x".repeat(3_000_000);
    big.push_str(" lo");
    let end = big.len();
    let p = h.file("big.js", &big);
    h.open(cx, &p);
    cursor_at(&h, cx, end);

    let start = std::time::Instant::now();
    keys(&h, cx, "ctrl-space");
    let elapsed = start.elapsed();

    assert_eq!(state(&h, cx), Some(WidgetState::Open));
    assert_eq!(labels(&h, cx), ["log"]);
    let sliced = h
        .window
        .read_with(cx, |wb, _| wb.last_snippet_window_bytes())
        .unwrap();
    assert!(
        sliced < 32_768,
        "suggest_request copied {sliced} bytes of a 3 MB line (expected bounded window < 32 KiB)"
    );
    assert!(
        elapsed < Duration::from_millis(500),
        "suggest_request on 3 MB line took {elapsed:?}"
    );

    // Accepting the snippet still replaces `lo` at the true document byte offset.
    keys(&h, cx, "enter");
    let text = h.text(cx);
    assert!(text.ends_with(" console.log();\n"));
}

#[gpui::test]
fn accepting_suggestion_uses_the_session_view_not_cursor_view(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let text = "let apple = 1;\nlet apricot = 2;\nap\n";
    let p = h.file("a.rs", text);
    h.open(cx, &p);
    ready(&h, cx);

    let run_cmd = |h: &Harness, cx: &mut TestAppContext, id: &str| {
        h.window
            .update(cx, |wb, window, cx| {
                wb.run_command(id, window, cx);
            })
            .unwrap();
        cx.run_until_parked();
    };
    run_cmd(&h, cx, "workbench.action.splitEditorRight");
    run_cmd(&h, cx, "workbench.action.focusFirstEditorGroup");
    let view_a = h
        .window
        .update(cx, |wb, _, _| wb.active_view().unwrap())
        .unwrap();

    let word_at = text.rfind("ap").unwrap() + 2;
    cursor_at(&h, cx, word_at);
    run_cmd(&h, cx, "workbench.action.focusSecondEditorGroup");
    let view_b = h
        .window
        .update(cx, |wb, _, _| wb.active_view().unwrap())
        .unwrap();
    assert_ne!(
        view_a.entity_id(),
        view_b.entity_id(),
        "the split gave the file a second view"
    );
    cursor_at(&h, cx, 0);

    run_cmd(&h, cx, "workbench.action.focusFirstEditorGroup");
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| { wb.active_view().unwrap().entity_id() })
            .unwrap(),
        view_a.entity_id()
    );
    keys(&h, cx, "ctrl-space");
    until(cx, "the suggestions", |cx| open(&h, cx));

    // Activate view B's group in the group model (as group activation paths do) and emit
    // view B's Scrolled event: cursor_group and cursor_view become view B while gpui focus
    // and the suggest session stay on view A.
    h.window
        .update(cx, |wb, _, _| {
            let b_group = wb
                .doc_for_any_path(&p)
                .and_then(|id| wb.doc(id))
                .and_then(|d| {
                    d.views()
                        .find(|(_, v)| v.entity_id() == view_b.entity_id())
                        .map(|(g, _)| g)
                })
                .unwrap();
            let gi = wb
                .groups
                .groups()
                .iter()
                .position(|g| g.id == b_group)
                .unwrap();
            wb.groups.focus_group(gi);
        })
        .unwrap();
    view_b.update(cx, |_, cx| {
        cx.emit(nv_editor_view::EditorEvent::Scrolled);
    });
    assert_eq!(state(&h, cx), Some(WidgetState::Open), "suggest still open");
    h.window
        .update(cx, |wb, _, _cx| {
            let d = wb.doc_for_any_path(&p).and_then(|id| wb.doc(id)).unwrap();
            assert_eq!(
                d.cursor_view().entity_id(),
                view_b.entity_id(),
                "cursor_view now points at view B"
            );
        })
        .unwrap();

    run_cmd(&h, cx, "acceptSelectedSuggestion");
    assert_eq!(
        h.window
            .update(cx, |wb, _, cx| {
                let id = wb.doc_for_any_path(&p).unwrap();
                wb.doc(id).unwrap().primary_view().read(cx).editor().text()
            })
            .unwrap(),
        "let apple = 1;\nlet apricot = 2;\napple\n",
        "the suggestion lands at the session view's cursor"
    );
}
