//! Sticky scroll in the app: the toggle writes the user setting, and the focus commands and
//! their arrow keys reach the focused editor.
mod support;

use gpui::TestAppContext;
use support::{Harness, setup};

const SCOPES: &str = "fn main() {\n    let a = 1;\n    if a > 0 {\n        b();\n        c();\n    }\n    d();\n}\n\nfn other() {\n    e();\n    f();\n}\n";

fn user_settings(cx: &mut TestAppContext, h: &Harness, json: &str) -> std::path::PathBuf {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, json).unwrap();
    let p = path.clone();
    cx.update(|cx| nv_shell::load_user_settings(cx, p));
    cx.run_until_parked();
    path
}

fn dispatch(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |_, window, cx| {
            nv_shell::dispatch_command(id, &nv_command::Args::none(), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
}

fn scroll_to(h: &Harness, cx: &mut TestAppContext, row: f32) {
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    ed.refresh_folding();
                    ed.set_scroll_row(row)
                })
            })
        })
        .unwrap();
    cx.update(|cx| cx.refresh_windows());
    cx.run_until_parked();
}

fn cursor_row(h: &Harness, cx: &mut TestAppContext) -> usize {
    h.window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap();
            let ed = v.read(cx).editor();
            ed.rope().byte_to_line(ed.selections().primary().head)
        })
        .unwrap()
}

const INDENTATION: &str = r#"{ "editor.stickyScroll.defaultModel": "indentationModel" }"#;

#[gpui::test]
fn the_toggle_writes_the_opposite_of_the_setting(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = user_settings(cx, &h, "{}\n");
    let p = h.file("a.txt", SCOPES);
    h.open(cx, &p);
    // On by default: the first toggle turns it off, the second on.
    dispatch(&h, cx, "editor.action.toggleStickyScroll");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains(r#""editor.stickyScroll.enabled": false"#),
        "{text}"
    );
    // Back on is the default: the key leaves the user's file.
    dispatch(&h, cx, "editor.action.toggleStickyScroll");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("stickyScroll.enabled"), "{text}");
}

#[gpui::test]
fn the_focus_commands_and_their_keys_move_between_the_sticky_lines(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, INDENTATION);
    let p = h.file("a.txt", SCOPES);
    h.open(cx, &p);
    scroll_to(&h, cx, 3.0);
    assert!(h.context_true(cx, "stickyScrollVisible"));
    assert!(!h.context_true(cx, "stickyScrollFocused"));
    dispatch(&h, cx, "editor.action.focusStickyScroll");
    assert!(h.context_true(cx, "stickyScrollFocused"));
    // Enter goes to the focused line, the last one: `if`.
    cx.simulate_keystrokes(h.any, "enter");
    assert!(!h.context_true(cx, "stickyScrollFocused"));
    assert_eq!(h.text(cx), SCOPES, "Enter did not type a line break");
    assert_eq!(cursor_row(&h, cx), 2);
    // Up moves the sticky focus, not the cursor.
    scroll_to(&h, cx, 3.0);
    dispatch(&h, cx, "editor.action.focusStickyScroll");
    cx.simulate_keystrokes(h.any, "up");
    assert_eq!(cursor_row(&h, cx), 2);
    cx.simulate_keystrokes(h.any, "enter");
    assert_eq!(cursor_row(&h, cx), 0);
    // Escape gives the focus back to the editor.
    scroll_to(&h, cx, 3.0);
    dispatch(&h, cx, "editor.action.focusStickyScroll");
    cx.simulate_keystrokes(h.any, "escape");
    assert!(!h.context_true(cx, "stickyScrollFocused"));
}
