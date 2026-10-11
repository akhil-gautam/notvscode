//! Snippet mode's keys: Tab and Shift+Tab walk the placeholders, Escape leaves.
// `insert_snippet` takes one range per cursor.
#![allow(clippy::single_range_in_vec_init)]
use crate::support;

use gpui::TestAppContext;
use support::Harness;

fn marked(h: &Harness, cx: &mut TestAppContext) -> String {
    h.window
        .update(cx, |wb, _, cx| {
            nv_editor::testing::marked(wb.active_view().unwrap().read(cx).editor())
        })
        .unwrap()
}

fn insert(h: &Harness, cx: &mut TestAppContext, template: &'static str) {
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    let head = e.selections().primary().head;
                    e.insert_snippet(template, &[head..head], &|_| None)
                        .unwrap()
                })
            })
        })
        .unwrap();
    cx.run_until_parked();
}

fn keys(h: &Harness, cx: &mut TestAppContext, keys: &str) {
    cx.simulate_keystrokes(h.any, keys);
    cx.run_until_parked();
}

#[gpui::test]
fn tab_and_shift_tab_walk_the_placeholders_and_escape_leaves(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let p = h.file("a.txt", "");
    h.open(cx, &p);
    insert(&h, cx, "f(${1:a}, ${2:b}) $0");
    assert!(h.context_true(cx, "inSnippetMode"));
    assert!(h.context_true(cx, "hasNextTabstop"));
    assert!(!h.context_true(cx, "hasPrevTabstop"));
    keys(&h, cx, "tab");
    assert_eq!(marked(&h, cx), "f(a, «b|») ");
    assert!(h.context_true(cx, "hasPrevTabstop"));
    keys(&h, cx, "shift-tab");
    assert_eq!(marked(&h, cx), "f(«a|», b) ");
    keys(&h, cx, "escape");
    assert!(!h.context_true(cx, "inSnippetMode"));
    // Out of snippet mode, Tab indents again.
    keys(&h, cx, "tab");
    assert_eq!(marked(&h, cx), "f(  |, b) ", "to the next tab stop");
}
