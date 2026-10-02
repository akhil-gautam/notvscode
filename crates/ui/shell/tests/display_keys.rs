//! The display keys reach the focused editor: folding (`cmd-k cmd-0`, `cmd-k cmd-j`,
//! `cmd-alt-[`, `cmd-alt-]`) and Alt+Z.
mod support;

use gpui::TestAppContext;
use support::{Harness, setup};

const TREE: &str =
    "a\n    b\n        c\n        d\n    e\n        f\n        g\nh\n    i\n        j\n        k";

fn rows(h: &Harness, cx: &mut TestAppContext) -> u32 {
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view()
                .unwrap()
                .read(cx)
                .editor()
                .display_row_count()
        })
        .unwrap()
}

#[gpui::test]
fn the_fold_keys_act_on_the_focused_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("tree.txt", TREE);
    h.open(cx, &p);
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |ed| ed.refresh_folding());
            })
        })
        .unwrap();
    assert_eq!(rows(&h, cx), 11);
    // Fold all: the two top regions leave `a` and `h`.
    cx.simulate_keystrokes(h.any, "cmd-k cmd-0");
    assert_eq!(rows(&h, cx), 2);
    cx.simulate_keystrokes(h.any, "cmd-k cmd-j");
    assert_eq!(rows(&h, cx), 11);
    // The cursor is on `a`: fold its region, then open it again.
    cx.simulate_keystrokes(h.any, "cmd-alt-[");
    assert_eq!(rows(&h, cx), 5);
    cx.simulate_keystrokes(h.any, "cmd-alt-]");
    assert_eq!(rows(&h, cx), 11);
}

#[gpui::test]
fn alt_z_wraps_the_focused_editor_and_back(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("long.txt", &format!("{}\n", "word ".repeat(400)));
    h.open(cx, &p);
    let layout = |h: &Harness, cx: &mut TestAppContext| {
        cx.run_until_parked();
        rows(h, cx)
    };
    assert_eq!(layout(&h, cx), 2);
    cx.simulate_keystrokes(h.any, "alt-z");
    assert!(layout(&h, cx) > 2);
    cx.simulate_keystrokes(h.any, "alt-z");
    assert_eq!(layout(&h, cx), 2);
}
