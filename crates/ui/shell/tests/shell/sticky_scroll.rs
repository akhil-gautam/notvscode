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
    // Checked, the rows show their toggled titles ("Breadcrumbs", "Sticky Scroll"), as
    // MenuItemAction does.
    assert_eq!(entries, ["+ Breadcrumbs", "+ Sticky Scroll"], "{entries:?}");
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

#[gpui::test]
fn c09_sticky_scroll_focus_ignores_typing_paste_delete_and_ime(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    use nv_text::{SelRange, Selections};

    let h = setup(cx);
    user_settings(cx, &h, INDENTATION);
    let p = h.file("a.txt", SCOPES);
    h.open(cx, &p);
    scroll_to(&h, cx, 3.0);

    // A non-empty selection so cut/delete would have something to remove if they fired.
    h.window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap().clone();
            v.update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    ed.set_selections(Selections::single(SelRange::new(10, 14)));
                })
            });
        })
        .unwrap();
    cx.run_until_parked();

    dispatch(&h, cx, "editor.action.focusStickyScroll");
    assert!(h.context_true(cx, "stickyScrollFocused"));
    assert!(!h.context_true(cx, "editorTextFocus"));
    assert!(
        !h.context_true(cx, "textInputFocus"),
        "textInputFocus is false while sticky scroll has focus (VS Code U5i._updateFromFocus)"
    );

    let before_text = h.text(cx);
    let before_sels = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_view()
                .unwrap()
                .read(cx)
                .editor()
                .selections()
                .ranges()
                .to_vec()
        })
        .unwrap();

    cx.write_to_clipboard(gpui::ClipboardItem::new_string("PASTED".into()));
    cx.simulate_input(h.any, "x");
    for key in [
        "backspace",
        "delete",
        "cmd-backspace",
        "ctrl-backspace",
        "alt-backspace",
        "cmd-x",
        "cmd-v",
    ] {
        cx.simulate_keystrokes(h.any, key);
        cx.run_until_parked();
    }

    // Direct IME marked input and commit through the input handler too.
    h.window
        .update(cx, |wb, window, cx| {
            let v = wb.active_view().unwrap().clone();
            v.update(cx, |v, cx| {
                v.replace_and_mark_text_in_range(None, "あ", None, window, cx);
                assert!(v.marked_text_range(window, cx).is_none());
                v.replace_text_in_range(None, "あい", window, cx);
            });
        })
        .unwrap();
    cx.run_until_parked();

    assert_eq!(h.text(cx), before_text, "document text unchanged");
    assert_eq!(
        h.window
            .update(cx, |wb, _, cx| {
                wb.active_view()
                    .unwrap()
                    .read(cx)
                    .editor()
                    .selections()
                    .ranges()
                    .to_vec()
            })
            .unwrap(),
        before_sels,
        "selections unchanged"
    );
    assert!(
        h.context_true(cx, "stickyScrollFocused"),
        "sticky still focused"
    );

    // Escape returns focus to the editor; typing then edits the document again.
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert!(!h.context_true(cx, "stickyScrollFocused"));
    assert!(h.context_true(cx, "textInputFocus"));
    cx.simulate_input(h.any, "Z");
    cx.run_until_parked();
    assert_ne!(
        h.text(cx),
        before_text,
        "typing works after leaving sticky focus"
    );
}

#[gpui::test]
fn edit_menu_undo_and_redo_fall_back_to_the_editor_when_sticky_scroll_is_focused(
    cx: &mut TestAppContext,
) {
    use nv_shell::menus::RunCommand;

    let h = setup(cx);
    user_settings(cx, &h, INDENTATION);
    let p = h.file("a.txt", SCOPES);
    h.open(cx, &p);
    let original = h.text(cx);
    cx.simulate_input(h.any, "z");
    cx.run_until_parked();
    let edited = h.text(cx);
    assert_ne!(edited, original);

    scroll_to(&h, cx, 3.0);
    dispatch(&h, cx, "editor.action.focusStickyScroll");
    assert!(h.context_true(cx, "stickyScrollFocused"));
    assert!(!h.context_true(cx, "editorTextFocus"));

    let menu = |id: &'static str, cx: &mut TestAppContext| {
        cx.update(|cx| cx.dispatch_action(&RunCommand(id)));
        cx.run_until_parked();
        cx.update(|cx| cx.refresh_windows());
        cx.run_until_parked();
    };
    menu("undo", cx);
    assert_eq!(
        h.text(cx),
        original,
        "Edit > Undo fell back to the editor and undid"
    );
    assert!(
        !h.context_true(cx, "stickyScrollFocused"),
        "editor took focus"
    );
    assert!(
        h.context_true(cx, "editorTextFocus"),
        "editor has text focus"
    );

    menu("redo", cx);
    assert_eq!(
        h.text(cx),
        edited,
        "Edit > Redo redid in the focused editor"
    );
    assert!(h.context_true(cx, "editorTextFocus"));
}
