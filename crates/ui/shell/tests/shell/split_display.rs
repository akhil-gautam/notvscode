//! Folding and soft wrap per editor view: one document in two groups has its own folds in
//! each (VS Code keeps one folding model per code editor) and wraps in both.
use crate::support;

use std::time::Duration;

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

/// The collapsed (start, end) rows and the display's hidden row ranges of each view of the
/// active document, in group order.
type Folds = (Vec<(u32, u32)>, Vec<std::ops::Range<u32>>);

fn folds(h: &Harness, cx: &mut TestAppContext) -> Vec<Folds> {
    cx.run_until_parked();
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_document()
                .unwrap()
                .views()
                .map(|(_, v)| {
                    let ed = v.read(cx).editor();
                    (ed.folded_ranges(), ed.display_map().hidden().to_vec())
                })
                .collect()
        })
        .unwrap()
}

#[gpui::test]
fn an_edit_in_one_view_moves_the_folds_of_the_other(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_split(&h, cx, "tree.txt", TREE);
    // Both views fold everything: the regions are a (0..6), b (1..3), e (4..6), h (7..10) and i (8..10).
    cx.simulate_keystrokes(h.any, "cmd-k cmd-0 cmd-1 cmd-k cmd-0");
    let before = folds(&h, cx);
    assert_eq!(before.len(), 2);
    assert_eq!(before[0], before[1]);
    assert_eq!(before[0].0.first(), Some(&(0, 6)), "{before:?}");
    // A new first line in the second view: both views keep every region folded, one row down.
    cx.simulate_keystrokes(h.any, "cmd-2 cmd-up enter up");
    let shift = |(f, hidden): &Folds| -> Folds {
        (
            f.iter().map(|&(s, e)| (s + 1, e + 1)).collect(),
            hidden.iter().map(|r| r.start + 1..r.end + 1).collect(),
        )
    };
    let after = folds(&h, cx);
    assert_eq!(after, vec![shift(&before[0]), shift(&before[1])]);
}

#[gpui::test]
fn soft_wrap_applies_in_both_views(cx: &mut TestAppContext) {
    let h = setup(cx);
    let text = format!("{}\n", "word ".repeat(400));
    open_split(&h, cx, "long.txt", &text);
    assert_eq!(rows(&h, cx), vec![2, 2]);
    // Alt+Z is the document's state (VS Code keeps it per model): one toggle wraps both views.
    cx.simulate_keystrokes(h.any, "alt-z");
    let both = rows(&h, cx);
    assert!(both.iter().all(|&n| n > 2), "{both:?}");
    // The second toggle, from the other view, clears it and unwraps both.
    cx.simulate_keystrokes(h.any, "cmd-1 alt-z");
    assert_eq!(rows(&h, cx), vec![2, 2]);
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

/// The fold regions of each view of the active document as (start, end, collapsed), in group order.
fn regions(h: &Harness, cx: &mut TestAppContext) -> Vec<Vec<(u32, u32, bool)>> {
    cx.run_until_parked();
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_document()
                .unwrap()
                .views()
                .map(|(_, v)| {
                    let v = v.read(cx);
                    v.editor()
                        .folding()
                        .regions()
                        .iter()
                        .map(|r| (r.start, r.end, r.collapsed))
                        .collect()
                })
                .collect()
        })
        .unwrap()
}

#[gpui::test]
fn a_view_that_does_not_edit_finds_the_regions_of_new_text(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_split(&h, cx, "small.txt", "a\n    b");
    assert_eq!(
        regions(&h, cx),
        vec![vec![(0, 1, false)], vec![(0, 1, false)]]
    );
    // Typing a new indented block in the focused (second) view; the first only catches up.
    cx.simulate_keystrokes(h.any, "cmd-down");
    cx.simulate_input(h.any, "\nh\n    i\n        j");
    cx.executor().advance_clock(Duration::from_millis(250));
    let both = regions(&h, cx);
    assert_eq!(both[0], both[1], "{both:?}");
    // Typed lines inherit the indent of the line above, so only the deepest block is its own region.
    assert!(both[0].contains(&(3, 4, false)), "{both:?}");
}

#[gpui::test]
fn a_view_split_from_a_folded_one_starts_with_the_same_folds(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file("tree.txt", TREE);
    h.open(cx, &path);
    cx.simulate_keystrokes(h.any, "cmd-k cmd-0");
    assert_eq!(rows(&h, cx), vec![2]);
    // VS Code restores the shared view state, collapsed regions included, into the new editor.
    cx.simulate_keystrokes(h.any, "cmd-\\");
    let both = folds(&h, cx);
    assert_eq!(both.len(), 2);
    assert!(!both[0].0.is_empty(), "{both:?}");
    assert_eq!(both[0], both[1]);
    assert_eq!(rows(&h, cx), vec![2, 2]);
}

#[gpui::test]
fn a_reload_keeps_the_documents_word_wrap_in_every_view(cx: &mut TestAppContext) {
    let h = setup(cx);
    let text = format!("{}\n", "word ".repeat(400));
    open_split(&h, cx, "long.txt", &text);
    cx.simulate_keystrokes(h.any, "alt-z");
    assert!(rows(&h, cx).iter().all(|&n| n > 2));
    std::fs::write(h.dir.join("long.txt"), &text).unwrap();
    let id = h
        .window
        .update(cx, |wb, _, _| wb.active_document().unwrap().id)
        .unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.revert_document_for_test(id, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    // The model survives a revert in VS Code, and its Alt+Z state with it.
    let after = rows(&h, cx);
    assert_eq!(after.len(), 2);
    assert!(after.iter().all(|&n| n > 2), "{after:?}");
}
