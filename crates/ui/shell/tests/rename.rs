//! Rename Symbol over the fake server: F2 opens the box on the word the server names, the
//! name selected; Enter renames every occurrence in one undo step; Escape cancels; the
//! server's refusals show at the cursor.
mod support;

use gpui::TestAppContext;
use support::Harness;
use support::fake::{marked, ready, setup, until};

fn keys(h: &Harness, cx: &mut TestAppContext, keys: &str) {
    cx.simulate_keystrokes(h.any, keys);
    cx.run_until_parked();
}

fn cursor_at(h: &Harness, cx: &mut TestAppContext, range: std::ops::Range<usize>) {
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_selections(nv_text::Selections::single(nv_text::SelRange::new(
                        range.start,
                        range.end,
                    )))
                })
            });
        })
        .unwrap();
    cx.run_until_parked();
}

/// The box's text and selection, while it shows.
fn input(h: &Harness, cx: &mut TestAppContext) -> Option<(String, std::ops::Range<usize>)> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.rename_widget().map(|w| {
                let i = w.read(cx).input().read(cx);
                (i.text().to_string(), i.selected_range())
            })
        })
        .unwrap()
}

fn message(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view()
                .unwrap()
                .read(cx)
                .message()
                .map(str::to_string)
        })
        .unwrap()
}

fn open_box(h: &Harness, cx: &mut TestAppContext) {
    keys(h, cx, "f2");
    until(cx, "the rename box", |cx| input(h, cx).is_some());
}

#[gpui::test]
fn f2_then_enter_renames_every_occurrence_in_one_undo_step(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn apple() {}\napple();\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 16..16);
    open_box(&h, cx);
    assert_eq!(input(&h, cx), Some(("apple".into(), 0..5)));
    cx.simulate_input(h.any, "pear");
    cx.run_until_parked();
    keys(&h, cx, "enter");
    assert_eq!(input(&h, cx), None);
    until(cx, "the rename", |cx| {
        h.text(cx) == "fn pear() {}\npear();\n"
    });
    // The editor has focus again, and the whole rename undoes at once.
    keys(&h, cx, "cmd-z");
    assert_eq!(h.text(cx), "fn apple() {}\napple();\n");
}

#[gpui::test]
fn a_selection_inside_the_word_stays_selected_and_escape_cancels(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn apple() {}\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 4..7);
    open_box(&h, cx);
    assert_eq!(input(&h, cx), Some(("apple".into(), 1..4)));
    keys(&h, cx, "escape");
    assert_eq!(input(&h, cx), None);
    // Typing goes to the editor again.
    cx.simulate_input(h.any, "X");
    cx.run_until_parked();
    assert_eq!(marked(&h, cx), "fn aX|e() {}\n");
}

#[gpui::test]
fn an_unchanged_name_renames_nothing(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn apple() {}\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 4..4);
    open_box(&h, cx);
    keys(&h, cx, "enter");
    assert_eq!(input(&h, cx), None);
    assert_eq!(h.text(cx), "fn apple() {}\n");
    assert_eq!(message(&h, cx), None);
}

#[gpui::test]
fn the_servers_refusals_show_at_the_cursor(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn apple() {}\n");
    h.open(cx, &p);
    ready(&h, cx);
    // No word: prepareRename answers null.
    cursor_at(&h, cx, 11..11);
    keys(&h, cx, "f2");
    until(cx, "the message", |cx| message(&h, cx).is_some());
    assert_eq!(message(&h, cx).unwrap(), "The element can't be renamed.");
    assert_eq!(input(&h, cx), None);
    // A name the server rejects.
    cursor_at(&h, cx, 4..4);
    open_box(&h, cx);
    cx.simulate_input(h.any, "bad");
    cx.run_until_parked();
    keys(&h, cx, "enter");
    until(cx, "the message", |cx| {
        message(&h, cx).as_deref() == Some("The name 'bad' is not allowed.")
    });
    assert_eq!(h.text(cx), "fn apple() {}\n");
}
