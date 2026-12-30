//! Occurrence highlights over the fake server: resting the cursor on a word marks its
//! occurrences by kind; F7 and Shift+F7 walk them; typing, leaving the word and
//! `editor.occurrencesHighlight: off` clear them; a file without a server gets every
//! whole-word match.
use crate::support;

use gpui::TestAppContext;
use nv_editor_view::WordHighlight;
use std::{ops::Range, time::Duration};
use support::Harness;
use support::fake::{ready, setup, until};

fn keys(h: &Harness, cx: &mut TestAppContext, keys: &str) {
    cx.simulate_keystrokes(h.any, keys);
    cx.run_until_parked();
}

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

fn head(h: &Harness, cx: &mut TestAppContext) -> usize {
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view()
                .unwrap()
                .read(cx)
                .editor()
                .selections()
                .primary()
                .head
        })
        .unwrap()
}

fn marked(h: &Harness, cx: &mut TestAppContext) -> Vec<(Range<usize>, WordHighlight)> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view()
                .unwrap()
                .read(cx)
                .word_highlights()
                .to_vec()
        })
        .unwrap()
}

/// Let the cursor rest past the 50ms delay, then wait for the answer.
fn rest(
    h: &Harness,
    cx: &mut TestAppContext,
    what: &str,
    done: impl Fn(&[(Range<usize>, WordHighlight)]) -> bool,
) {
    cx.executor().advance_clock(Duration::from_millis(50));
    until(cx, what, |cx| done(&marked(h, cx)));
}

#[gpui::test]
fn resting_on_a_word_marks_its_writes_and_reads(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let apple = 1;\napple + apple;\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 5);
    rest(&h, cx, "the highlights", |m| m.len() == 3);
    assert_eq!(
        marked(&h, cx),
        [
            (4..9, WordHighlight::Write),
            (15..20, WordHighlight::Read),
            (23..28, WordHighlight::Read)
        ]
    );
    assert!(h.context_true(cx, "hasWordHighlights"));
    // F7 walks them, wrapping around, and they stay.
    keys(&h, cx, "f7");
    assert_eq!(head(&h, cx), 15);
    keys(&h, cx, "f7");
    keys(&h, cx, "f7");
    assert_eq!(head(&h, cx), 4);
    keys(&h, cx, "shift-f7");
    assert_eq!(head(&h, cx), 23);
    cx.executor().advance_clock(Duration::from_millis(50));
    cx.run_until_parked();
    assert_eq!(marked(&h, cx).len(), 3);
    // Leaving the word clears them (past the `;`, no word touches the cursor; at 13 the
    // `1` does, and the textual fallback marks it).
    cursor_at(&h, cx, 14);
    rest(&h, cx, "no highlights", |m| m.is_empty());
    assert!(!h.context_true(cx, "hasWordHighlights"));
}

#[gpui::test]
fn typing_clears_the_highlights(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let apple = 1;\napple;\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 9);
    rest(&h, cx, "the highlights", |m| m.len() == 2);
    cx.simulate_input(h.any, "s");
    cx.run_until_parked();
    assert!(marked(&h, cx).is_empty());
    // Typing on does not bring them back.
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    assert!(marked(&h, cx).is_empty());
}

#[gpui::test]
fn without_a_server_every_whole_word_match_is_marked(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("notes.txt", "apple pineapple apple_x Apple apple\n");
    h.open(cx, &p);
    cursor_at(&h, cx, 1);
    rest(&h, cx, "the textual highlights", |m| !m.is_empty());
    assert_eq!(
        marked(&h, cx),
        [(0..5, WordHighlight::Text), (30..35, WordHighlight::Text)]
    );
}

#[gpui::test]
fn occurrences_highlight_off_marks_nothing(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, r#"{"editor.occurrencesHighlight": "off"}"#).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
    let p = h.file("notes.txt", "apple apple\n");
    h.open(cx, &p);
    cursor_at(&h, cx, 1);
    cx.executor().advance_clock(Duration::from_millis(50));
    cx.run_until_parked();
    assert!(marked(&h, cx).is_empty());
}

#[gpui::test]
fn the_highlight_delay_runs_from_the_cursor_move(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, r#"{"editor.occurrencesHighlightDelay": 250}"#).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
    let p = h.file("notes.txt", "apple apple\n");
    h.open(cx, &p);
    cursor_at(&h, cx, 1);
    // The 50ms the cursor rests, then the rest of the 250ms from the move (the textual
    // scan answers at once, so none of the delay is spent waiting for a server).
    cx.executor().advance_clock(Duration::from_millis(50));
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(199));
    cx.run_until_parked();
    assert!(marked(&h, cx).is_empty(), "199ms into the remaining 200");
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!(marked(&h, cx).len(), 2);
}

#[gpui::test]
fn the_textual_scan_stops_at_999_matches(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let body = "apple\n".repeat(5000);
    let p = h.file("notes.txt", &body);
    h.open(cx, &p);
    cursor_at(&h, cx, 1);
    rest(&h, cx, "the textual highlights", |m| !m.is_empty());
    let found = marked(&h, cx);
    // `findMatches` with its default limit: the first 999, in order.
    assert_eq!(found.len(), 999);
    assert_eq!(found[0].0, 0..5);
    assert_eq!(found[998].0, 998 * 6..998 * 6 + 5);
}

#[gpui::test]
fn a_huge_document_is_scanned_around_the_cursor_only(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    // 6 MiB: over the size above which only the lines around the cursor are scanned, in lines
    // long enough to stay under the 300 000 lines of a large file (which gets none).
    let line = format!("pear x{}\n", " ".repeat(58));
    let line = line.as_str();
    let lines = 6 * 1024 * 1024 / line.len();
    let mut body = line.repeat(lines);
    // The cursor's word occurs here only: the window around it holds it, the rest of the
    // file does not.
    let at_line = lines / 2;
    let offset = at_line * line.len();
    body.replace_range(offset..offset + 4, "kiwi");
    let p = h.file("big.txt", &body);
    h.open(cx, &p);
    cx.run_until_parked();
    until(cx, "the file to load", |cx| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.active_view()
                    .unwrap()
                    .read(cx)
                    .editor()
                    .rope()
                    .len_bytes()
                    == body.len()
            })
            .unwrap()
    });
    cursor_at(&h, cx, offset + 1);
    rest(&h, cx, "the textual highlights", |m| !m.is_empty());
    assert_eq!(marked(&h, cx), [(offset..offset + 4, WordHighlight::Text)]);
    // A word that is everywhere: marked only near the cursor, and no more than 999.
    cursor_at(&h, cx, offset + 6);
    rest(&h, cx, "the other word", |m| m.len() > 1);
    let found = marked(&h, cx);
    assert!(found.len() <= 999, "{}", found.len());
    let (lo, hi) = (
        offset.saturating_sub(2001 * line.len()),
        offset + 2001 * line.len(),
    );
    assert!(
        found.iter().all(|(r, _)| lo <= r.start && r.end <= hi),
        "{:?}",
        &found[..3]
    );
}

#[gpui::test]
fn a_large_file_gets_no_word_highlights(cx: &mut TestAppContext) {
    // VS Code creates no wordHighlighter for a model too large for tokenization (bundle
    // 1.141.0 offset 3 686 558: `!model.isTooLargeForTokenization()`).
    let h = setup(cx, &[]);
    let p = h.file("big.txt", &"apple\n".repeat(300_001));
    h.open(cx, &p);
    assert!(
        h.window
            .update(cx, |wb, _, cx| wb
                .active_view()
                .unwrap()
                .read(cx)
                .editor()
                .is_large_file())
            .unwrap()
    );
    cursor_at(&h, cx, 2);
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    assert_eq!(marked(&h, cx), []);
    assert!(!h.context_true(cx, "hasWordHighlights"));
}

#[gpui::test]
fn has_word_highlights_holds_only_in_the_editor_that_shows_them(cx: &mut TestAppContext) {
    // VS Code binds `hasWordHighlights` in each editor's scoped context: a second editor on
    // the same file has its own.
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let apple = 1;\napple + apple;\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 5);
    rest(&h, cx, "the highlights", |m| m.len() == 3);
    assert!(h.context_true(cx, "hasWordHighlights"));
    keys(&h, cx, "cmd-\\");
    let views = h
        .window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            (view.read(cx).word_highlights().len(), wb.groups.len())
        })
        .unwrap();
    assert_eq!(views, (0, 2), "the new editor shows none yet");
    assert!(
        !h.context_true(cx, "hasWordHighlights"),
        "the other editor's highlights"
    );
}

#[gpui::test]
fn closing_with_a_word_highlight_request_in_flight_releases_the_view(cx: &mut TestAppContext) {
    let h = setup(cx, &["--never-answer", "textDocument/documentHighlight"]);
    let p = h.file("a.rs", "alpha beta alpha\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 0);
    let id = h
        .window
        .update(cx, |wb, window, cx| {
            let id = wb.active_document().unwrap().id;
            wb.trigger_word_highlight(window, cx);
            id
        })
        .unwrap();
    until(cx, "the documentHighlight request", |cx| {
        support::fake::server_log(&h, cx)
            .iter()
            .any(|l| l.contains("documentHighlight"))
    });
    cx.run_until_parked();
    let weak = h
        .window
        .update(cx, |wb, _, _| {
            wb.doc(id).unwrap().primary_view().downgrade()
        })
        .unwrap();
    h.window
        .update(cx, |_, window, cx| {
            nv_shell::globals::dispatch_command(
                "workbench.action.closeActiveEditor",
                &nv_shell::groups::target_args(0, id),
                window,
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();
    assert!(
        weak.upgrade().is_none(),
        "the word highlight task kept a closed EditorView alive"
    );
}

#[gpui::test]
fn closing_a_view_drops_its_shown_word_highlight_cache_handle(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "apple apple\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 0);
    rest(&h, cx, "the word highlights", |m| !m.is_empty());
    let (id, weak) = h
        .window
        .update(cx, |wb, _, _| {
            let d = wb.active_document().unwrap();
            (d.id, d.primary_view().downgrade())
        })
        .unwrap();
    h.window
        .update(cx, |_, window, cx| {
            nv_shell::globals::dispatch_command(
                "workbench.action.closeActiveEditor",
                &nv_shell::groups::target_args(0, id),
                window,
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();
    assert!(
        weak.upgrade().is_none(),
        "the shown word highlight cache kept a closed EditorView alive"
    );
}

#[gpui::test]
fn css_word_highlight_uses_the_language_word_pattern_for_hyphenated_names(cx: &mut TestAppContext) {
    // Fake server serves only `rust`, so CSS gets the textual whole-word scan: its word
    // must come from CSS `wordPattern` (`-` is a word character there, unlike in
    // `editor.wordSeparators`).
    let h = setup(cx, &[]);
    let src = "margin-top: 1px;\nborder: margin-top;\n";
    let p = h.file("a.css", src);
    h.open(cx, &p);
    cursor_at(&h, cx, 2);
    rest(&h, cx, "the textual highlights", |m| !m.is_empty());
    let second = src.rfind("margin-top").unwrap();
    assert_eq!(
        marked(&h, cx),
        [
            (0..10, WordHighlight::Text),
            (second..second + 10, WordHighlight::Text)
        ]
    );
}

#[gpui::test]
fn c_word_highlight_uses_the_language_word_pattern_with_dollar(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let src = "foo$bar = 1;\nint foo$bar;\n";
    let p = h.file("a.c", src);
    h.open(cx, &p);
    cursor_at(&h, cx, 1);
    rest(&h, cx, "the textual highlights", |m| !m.is_empty());
    let second = src.rfind("foo$bar").unwrap();
    assert_eq!(
        marked(&h, cx),
        [
            (0..7, WordHighlight::Text),
            (second..second + 7, WordHighlight::Text)
        ]
    );
}
