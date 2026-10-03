//! Folding and soft wrap per editor view: one document in two groups has its own folds in
//! each (VS Code keeps one folding model per code editor) and wraps in both.
mod support;

use gpui::TestAppContext;
use support::{Harness, setup};

const TREE: &str =
    "a\n    b\n        c\n        d\n    e\n        f\n        g\nh\n    i\n        j\n        k";

/// The display row count of each view of the active document, in group order.
fn rows(h: &Harness, cx: &mut TestAppContext) -> Vec<u32> {
    cx.run_until_parked();
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_document()
                .unwrap()
                .views()
                .map(|(_, v)| v.read(cx).editor().display_row_count())
                .collect()
        })
        .unwrap()
}

fn open_split(h: &Harness, cx: &mut TestAppContext, name: &str, text: &str) {
    let path = h.file(name, text);
    h.open(cx, &path);
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |ed| ed.refresh_folding());
            })
        })
        .unwrap();
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.run_until_parked();
}

#[gpui::test]
fn a_split_view_folds_on_its_own(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_split(&h, cx, "tree.txt", TREE);
    assert_eq!(rows(&h, cx), vec![11, 11]);
    // The focus is in the new group: folding there leaves the first view open.
    cx.simulate_keystrokes(h.any, "cmd-k cmd-0");
    let after = rows(&h, cx);
    assert_eq!(after.iter().filter(|&&n| n == 2).count(), 1, "{after:?}");
    assert_eq!(after.iter().filter(|&&n| n == 11).count(), 1, "{after:?}");
    // Folding the other view too, then opening only the first.
    cx.simulate_keystrokes(h.any, "cmd-1 cmd-k cmd-0");
    assert_eq!(rows(&h, cx), vec![2, 2]);
    cx.simulate_keystrokes(h.any, "cmd-k cmd-j");
    assert_eq!(rows(&h, cx), vec![11, 2]);
}

#[gpui::test]
fn an_edit_in_one_view_moves_the_folds_of_the_other(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_split(&h, cx, "tree.txt", TREE);
    cx.simulate_keystrokes(h.any, "cmd-1 cmd-k cmd-0");
    assert_eq!(rows(&h, cx), vec![2, 11]);
    // A new first line in the second view: the folded view keeps both regions folded.
    cx.simulate_keystrokes(h.any, "cmd-2 cmd-up enter up");
    cx.run_until_parked();
    assert_eq!(rows(&h, cx), vec![3, 12]);
}

#[gpui::test]
fn soft_wrap_applies_in_both_views(cx: &mut TestAppContext) {
    let h = setup(cx);
    let text = format!("{}\n", "word ".repeat(400));
    open_split(&h, cx, "long.txt", &text);
    assert_eq!(rows(&h, cx), vec![2, 2]);
    cx.simulate_keystrokes(h.any, "alt-z");
    let one = rows(&h, cx);
    assert_eq!(one.iter().filter(|&&n| n > 2).count(), 1, "{one:?}");
    cx.simulate_keystrokes(h.any, "cmd-1 alt-z");
    let both = rows(&h, cx);
    assert!(both.iter().all(|&n| n > 2), "{both:?}");
}

#[gpui::test]
fn a_view_split_from_a_wrapped_one_wraps_at_once(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file("long.txt", &format!("{}\n", "word ".repeat(400)));
    h.open(cx, &path);
    cx.simulate_keystrokes(h.any, "alt-z");
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "cmd-\\");
    let both = rows(&h, cx);
    assert_eq!(both.len(), 2);
    assert!(both.iter().all(|&n| n > 2), "{both:?}");
}
