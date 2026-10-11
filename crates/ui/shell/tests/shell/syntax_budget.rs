//! The syntax-tree memory budget in the workbench: the documents on screen keep their trees,
//! the others lose them (least recently shown first) and parse again when shown.
use crate::support;

use gpui::TestAppContext;
use nv_syntax::set_tree_budget;
use support::{Harness, setup};

fn rust(kib: usize) -> String {
    "fn f(a: u32) -> u32 { let x = [1, 2, 3]; if a > 2 { return a; } x[0] }\n"
        .repeat(kib * 1024 / 71)
}

/// Whether the budget dropped each open document's tree, in opening order.
fn trees(h: &Harness, cx: &mut TestAppContext) -> Vec<bool> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.documents
                .iter()
                .map(|d| d.primary_view().read(cx).editor().syntax_evicted())
                .collect()
        })
        .unwrap()
}

struct Budget(usize);
impl Drop for Budget {
    fn drop(&mut self) {
        set_tree_budget(self.0);
    }
}

fn frames(h: &Harness, cx: &mut TestAppContext, n: usize) {
    for _ in 0..n {
        h.window
            .update(cx, |_, window, _| window.refresh())
            .unwrap();
        cx.run_until_parked();
    }
}

#[gpui::test]
fn the_tabs_not_painted_lose_their_trees_when_another_installs_one(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.rs", &rust(100));
    let b = h.file("b.rs", &rust(100));
    let c = h.file("c.rs", &rust(100));
    let _restore = Budget(set_tree_budget(1));
    h.open(cx, &a);
    frames(&h, cx, 3);
    h.open(cx, &b);
    frames(&h, cx, 3);
    // c installs its tree; a and b were not painted for frames.
    h.open(cx, &c);
    frames(&h, cx, 1);
    assert_eq!(
        trees(&h, cx),
        [true, true, false],
        "c is shown and keeps its tree"
    );
    // Showing a again: its view paints, the tree comes back and stays.
    h.open(cx, &a);
    frames(&h, cx, 3);
    assert!(!trees(&h, cx)[0]);
}
