//! Sticky scroll in the app: the toggle writes the user setting, and the focus commands and
//! their arrow keys reach the focused editor.
use crate::support;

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

fn first_sticky_line(h: &Harness, cx: &mut TestAppContext) -> gpui::Point<gpui::Pixels> {
    h.window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap().read(cx);
            let b = v.last_bounds().unwrap();
            // Over the text of the first sticky line (past the gutter).
            gpui::point(b.origin.x + gpui::px(120.0), b.origin.y + gpui::px(5.0))
        })
        .unwrap()
}

fn right_click(h: &Harness, cx: &mut TestAppContext, at: gpui::Point<gpui::Pixels>) {
    let vcx = &mut gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    vcx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    vcx.run_until_parked();
}

fn menu(h: &Harness, cx: &mut TestAppContext) -> Option<Vec<String>> {
    use nv_widgets::context_menu::Entry;
    h.window
        .update(cx, |wb, _, cx| wb.context_menu_entries(cx))
        .unwrap()
        .map(|entries| {
            entries
                .iter()
                .map(|e| match e {
                    Entry::Separator => "|".to_string(),
                    Entry::Item(i) => format!("{}{}", if i.checked { "+ " } else { "" }, i.label),
                    Entry::Submenu(s) => format!("{} >", s.label),
                })
                .collect()
        })
}

#[gpui::test]
fn a_right_click_on_the_widget_shows_the_sticky_scroll_menu_and_leaves_the_caret(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    user_settings(cx, &h, INDENTATION);
    let p = h.file("a.txt", SCOPES);
    h.open(cx, &p);
    scroll_to(&h, cx, 3.0);
    let before = cursor_row(&h, cx);
    let at = first_sticky_line(&h, cx);
    right_click(&h, cx, at);
    let entries = menu(&h, cx).expect("a menu opened");
    // Checked, the row shows the toggled title ("Sticky Scroll"), as MenuItemAction does.
    // The Breadcrumbs row (`breadcrumbs.toggle`) joins it when that command is registered.
    assert_eq!(entries, ["+ Sticky Scroll"], "{entries:?}");
    assert!(
        !entries.iter().any(|e| e.starts_with("Cut")),
        "not the editor menu: {entries:?}"
    );
    assert_eq!(cursor_row(&h, &mut *cx), before, "the caret did not move");
}

#[test]
fn the_sticky_menu_has_the_two_rows_of_the_bundle() {
    use nv_shell::context_menus::{MENU_ITEMS, STICKY_SCROLL_CONTEXT};
    let rows: Vec<&str> = MENU_ITEMS
        .iter()
        .filter(|i| i.menu == STICKY_SCROLL_CONTEXT)
        .map(|i| i.title)
        .collect();
    assert_eq!(rows, ["Toggle Editor Sticky Scroll", "Toggle Breadcrumbs"]);
}

#[gpui::test]
fn after_a_click_in_the_text_the_arrows_move_the_cursor_again(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, INDENTATION);
    let p = h.file("a.txt", SCOPES);
    h.open(cx, &p);
    scroll_to(&h, cx, 3.0);
    dispatch(&h, cx, "editor.action.focusStickyScroll");
    assert!(h.context_true(cx, "stickyScrollFocused"));
    // A press well below the two sticky lines, in the text.
    let at = h
        .window
        .update(cx, |wb, _, cx| {
            let b = wb.active_view().unwrap().read(cx).last_bounds().unwrap();
            gpui::point(b.origin.x + gpui::px(120.0), b.origin.y + gpui::px(100.0))
        })
        .unwrap();
    let vcx = &mut gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_click(at, gpui::Modifiers::none());
    vcx.run_until_parked();
    assert!(!h.context_true(cx, "stickyScrollFocused"));
    assert!(h.context_true(cx, "editorTextFocus"));
    let row = cursor_row(&h, cx);
    cx.simulate_keystrokes(h.any, "down");
    assert_eq!(cursor_row(&h, cx), row + 1);
}
