//! The syntax-tree memory budget in the workbench: the documents on screen keep their trees,
//! the others lose them (least recently shown first) and parse again when shown.
mod support;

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

#[gpui::test]
fn the_tab_on_screen_keeps_its_tree_and_the_hidden_one_loses_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.rs", &rust(100));
    let b = h.file("b.rs", &rust(100));
    let _restore = Budget(set_tree_budget(1));
    h.open(cx, &a);
    h.open(cx, &b);
    cx.run_until_parked();
    assert_eq!(trees(&h, cx), [true, false], "a is hidden, b is shown");
    h.open(cx, &a);
    cx.run_until_parked();
    assert_eq!(
        trees(&h, cx),
        [false, true],
        "showing a again keeps it and drops b's"
    );
}
