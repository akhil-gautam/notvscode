//! Expand and Shrink Selection over the fake server: one request for every cursor, the
//! server's ranges merged with the editor's own, a walk that Shrink undoes, and no request
//! without a provider.
#![allow(clippy::single_range_in_vec_init)]
use crate::support;

use gpui::TestAppContext;
use nv_text::{SelRange, Selections};
use std::ops::Range;
use support::Harness;
use support::fake::{ready, server_log, setup, until};

const TEXT: &str = "fooBar baz\nqux end\n";

fn cursors(h: &Harness, cx: &mut TestAppContext, at: &[usize]) {
    let ranges: Vec<SelRange> = at.iter().map(|o| SelRange::cursor(*o)).collect();
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| e.set_selections(Selections::from_ranges(ranges, 0)))
            });
        })
        .unwrap();
    cx.run_until_parked();
}

fn selected(h: &Harness, cx: &mut TestAppContext) -> Vec<Range<usize>> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view()
                .unwrap()
                .read(cx)
                .editor()
                .selections()
                .ranges()
                .iter()
                .map(|r| r.range())
                .collect()
        })
        .unwrap()
}

fn run(h: &Harness, cx: &mut TestAppContext, command: &str) {
    let command = command.to_string();
    h.window
        .update(cx, |wb, window, cx| wb.run_command(&command, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn requests(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    server_log(h, cx)
        .into_iter()
        .filter(|l| l.starts_with("selectionRange"))
        .collect()
}

const EXPAND: &str = "editor.action.smartSelect.expand";
const SHRINK: &str = "editor.action.smartSelect.shrink";

#[gpui::test]
fn selection_ranges_are_requested_per_cursor(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", TEXT);
    h.open(cx, &p);
    ready(&h, cx);
    cursors(&h, cx, &[4, 12]);
    run(&h, cx, EXPAND);
    until(cx, "the reply", |cx| selected(&h, cx) == vec![3..6, 11..14]);
    // One request, both positions in it.
    assert_eq!(requests(&h, cx), vec!["selectionRange 0:4,1:1".to_string()]);
    // The walk goes on without asking again.
    run(&h, cx, EXPAND);
    assert_eq!(selected(&h, cx), vec![0..6, 11..18]);
    assert_eq!(requests(&h, cx).len(), 1);
    run(&h, cx, SHRINK);
    assert_eq!(selected(&h, cx), vec![3..6, 11..14]);
    run(&h, cx, SHRINK);
    assert_eq!(selected(&h, cx), vec![4..4, 12..12]);
    assert_eq!(requests(&h, cx).len(), 1);
}

#[gpui::test]
fn a_new_selection_starts_a_new_walk(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", TEXT);
    h.open(cx, &p);
    ready(&h, cx);
    cursors(&h, cx, &[4]);
    run(&h, cx, EXPAND);
    until(cx, "the first reply", |cx| selected(&h, cx) == vec![3..6]);
    cursors(&h, cx, &[12]);
    run(&h, cx, EXPAND);
    until(cx, "the second reply", |cx| requests(&h, cx).len() == 2);
    assert_eq!(selected(&h, cx), vec![11..14]);
}

#[gpui::test]
fn a_reply_after_the_selection_moved_selects_nothing(cx: &mut TestAppContext) {
    let h = setup(cx, &["--delay", "textDocument/selectionRange", "300"]);
    let p = h.file("a.rs", TEXT);
    h.open(cx, &p);
    ready(&h, cx);
    cursors(&h, cx, &[4]);
    run(&h, cx, EXPAND);
    cursors(&h, cx, &[12]);
    until(cx, "the request", |cx| !requests(&h, cx).is_empty());
    std::thread::sleep(std::time::Duration::from_millis(500));
    cx.run_until_parked();
    assert_eq!(selected(&h, cx), vec![12..12]);
}

#[gpui::test]
fn without_a_server_the_editors_own_ranges_are_used(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.txt", TEXT);
    h.open(cx, &p);
    cursors(&h, cx, &[4]);
    run(&h, cx, EXPAND);
    assert_eq!(selected(&h, cx), vec![3..6]);
    run(&h, cx, "editor.action.smartSelect.grow");
    assert_eq!(selected(&h, cx), vec![0..6]);
    run(&h, cx, EXPAND);
    assert_eq!(selected(&h, cx), vec![0..10]);
    run(&h, cx, EXPAND);
    assert_eq!(selected(&h, cx), vec![0..TEXT.len()]);
    run(&h, cx, EXPAND);
    assert_eq!(selected(&h, cx), vec![0..TEXT.len()]);
    assert!(requests(&h, cx).is_empty());
}

#[gpui::test]
fn without_a_server_the_brackets_come_between_the_word_and_the_line(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.json", "[a, b]\n");
    h.open(cx, &p);
    cursors(&h, cx, &[4]);
    for want in [4..5, 1..5, 0..6, 0..7] {
        run(&h, cx, EXPAND);
        assert_eq!(selected(&h, cx), vec![want]);
    }
    assert!(requests(&h, cx).is_empty());
}

#[test]
#[should_panic(expected = "editor command ids are unique")]
fn editor_command_id_collision_panics_loudly() {
    // M3: `register_editor_commands` must fail loudly on any command id collision rather than
    // silently shadowing via a blanket `reg.contains` skip.
    let mut reg: nv_command::Registry<nv_shell::globals::AppHandler> = nv_command::Registry::new();
    reg.register(
        nv_command::CommandMeta {
            id: nv_command::CommandId("cursorLeft"),
            title: "Colliding command",
            category: None,
        },
        std::rc::Rc::new(|_, _, _| {}),
    )
    .unwrap();
    nv_shell::editor_commands::register_editor_commands(&mut reg);
}
