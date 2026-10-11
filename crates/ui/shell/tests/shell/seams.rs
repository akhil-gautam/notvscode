//! One path through every crate the editor spans: an async open, typing, IME composition
//! (with an unmark between two), save, and undo back to the saved text, with the
//! skipped-keybindings notice from launch still showing.
use crate::support;

use gpui::{EntityInputHandler, TestAppContext};
use nv_shell::load_user_keybindings;
use support::setup;

#[gpui::test]
fn open_type_compose_save_and_undo_to_clean(cx: &mut TestAppContext) {
    let h = setup(cx);
    let json = h.file(
        "keybindings.json",
        "[{ \"key\": \"cmd+9\", \"command\": \"no.such\" }]",
    );
    cx.update(|cx| load_user_keybindings(cx, &json)).unwrap();
    let a = h.file("a.txt", "a");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    // Compose "k", then the input source switches (unmarkText), then compose and commit 日.
    h.window
        .update(cx, |wb, window, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.replace_and_mark_text_in_range(None, "k", None, window, cx);
                v.unmark_text(window, cx);
                v.replace_and_mark_text_in_range(None, "に", None, window, cx);
                v.replace_text_in_range(None, "日", window, cx);
            });
        })
        .unwrap();
    assert_eq!(h.text(cx), "xk日a");
    assert!(h.edited(cx));
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "xk日a");
    assert!(!h.edited(cx));
    cx.simulate_input(h.any, "z");
    assert!(h.edited(cx));
    cx.simulate_keystrokes(h.any, "cmd-z");
    assert_eq!(h.text(cx), "xk日a");
    assert!(!h.edited(cx), "undo back to the saved text is clean");
    // The second composition is one undo step of its own.
    cx.simulate_keystrokes(h.any, "cmd-z");
    assert_eq!(h.text(cx), "xka");
    assert!(h.edited(cx));
    let message = h.window.update(cx, |wb, _, _| wb.status_message()).unwrap();
    assert_eq!(
        message.as_deref(),
        Some("1 keybinding in keybindings.json was skipped")
    );
}
