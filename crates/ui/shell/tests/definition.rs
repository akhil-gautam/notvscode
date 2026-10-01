//! Go to Definition and its siblings, the cmd+hover link and the no-result message, over
//! the fake server (`fn`/`let`/`type`/`struct NAME` define NAME, `impl NAME` implements it).
mod support;

use gpui::{
    Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, TestAppContext, point, px,
};
use support::Harness;
use support::fake::{marked, ready, setup, until};

/// Put the active editor's cursor at `offset`.
fn cursor_at(h: &Harness, cx: &mut TestAppContext, offset: usize) {
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(
                        offset,
                    )))
                })
            });
        })
        .unwrap();
}

fn message(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view()
                .and_then(|v| v.read(cx).message().map(str::to_string))
        })
        .unwrap()
}

fn active_file(h: &Harness, cx: &mut TestAppContext) -> String {
    h.window
        .update(cx, |wb, _, _| {
            wb.active_document()
                .and_then(|d| d.path.as_ref())
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        })
        .unwrap()
}

fn keys(h: &Harness, cx: &mut TestAppContext, keys: &str) {
    cx.simulate_keystrokes(h.any, keys);
    cx.run_until_parked();
}

#[gpui::test]
fn f12_moves_to_the_definition_in_the_same_file(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn foo() {}\nfoo();\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 13);
    keys(&h, cx, "f12");
    until(cx, "the cursor to move", |cx| {
        marked(&h, cx) == "fn |foo() {}\nfoo();\n"
    });
}

#[gpui::test]
fn f12_opens_the_defining_file_pinned(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let b = h.file("b.rs", "x\nstruct Bar\n");
    let a = h.file("a.rs", "use Bar\n");
    // b.rs opens as a preview (a single click in the Explorer).
    let preview = b.clone();
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_path_with(preview, nv_workspace::OpenMode::Preview, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    h.open(cx, &a);
    ready(&h, cx);
    cursor_at(&h, cx, 5);
    keys(&h, cx, "f12");
    until(cx, "b.rs to be active", |cx| active_file(&h, cx) == "b.rs");
    until(cx, "the cursor at the definition", |cx| {
        marked(&h, cx) == "x\nstruct |Bar\n"
    });
    let preview = h
        .window
        .update(cx, |wb, _, _| wb.groups.active_group().preview_index())
        .unwrap();
    assert_eq!(preview, None, "code navigation opens pinned editors");
    // cmd+F12 from the use: the fake has no `impl Bar`, so the editor says so.
    h.open(cx, &a);
    cursor_at(&h, cx, 5);
    keys(&h, cx, "cmd-f12");
    until(cx, "the message", |cx| message(&h, cx).is_some());
    assert_eq!(
        message(&h, cx).as_deref(),
        Some("No implementation found for 'Bar'")
    );
}

#[gpui::test]
fn go_to_definition_while_the_server_starts_says_nothing_was_found(cx: &mut TestAppContext) {
    let h = setup(cx, &["--init-delay", "300"]);
    let p = h.file("a.rs", "nothing here\n");
    h.open(cx, &p);
    until(cx, "the text", |cx| h.text(cx) == "nothing here\n");
    h.window
        .update(cx, |wb, window, cx| {
            wb.goto_location(nv_shell::definition::GotoKind::Definition, window, cx)
        })
        .unwrap();
    until(cx, "the message", |cx| message(&h, cx).is_some());
    assert_eq!(
        message(&h, cx).as_deref(),
        Some("No definition found for 'nothing'")
    );
}

#[gpui::test]
fn no_definition_shows_a_message_until_the_cursor_moves_or_escape(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "nothing here\n");
    h.open(cx, &p);
    ready(&h, cx);
    keys(&h, cx, "f12");
    until(cx, "the message", |cx| message(&h, cx).is_some());
    assert_eq!(
        message(&h, cx).as_deref(),
        Some("No definition found for 'nothing'")
    );
    assert!(h.context_true(cx, "messageVisible"));
    assert!(h.bounds(cx, "editor-message").is_some(), "it is drawn");
    keys(&h, cx, "escape");
    assert_eq!(message(&h, cx), None);
    keys(&h, cx, "f12");
    until(cx, "the message again", |cx| message(&h, cx).is_some());
    keys(&h, cx, "right");
    assert_eq!(message(&h, cx), None, "a cursor move closes it");
    // At a word's end the word is the one it ends.
    cursor_at(&h, cx, 12);
    keys(&h, cx, "f12");
    until(cx, "the plain message", |cx| message(&h, cx).is_some());
    assert_eq!(
        message(&h, cx).as_deref(),
        Some("No definition found for 'here'")
    );
}

/// Where column `col` of row `row` of the active editor is on screen.
fn text_point(
    h: &Harness,
    cx: &mut TestAppContext,
    row: u32,
    col: usize,
) -> gpui::Point<gpui::Pixels> {
    // Draw a frame, so the plan is the current one.
    h.bounds(cx, "editor-message");
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            let v = view.read(cx);
            let bounds = v.last_bounds().unwrap();
            let plan = v.last_plan().unwrap();
            let y = plan.rows.iter().find(|r| r.row == row).unwrap().y;
            point(
                bounds.origin.x + px(plan.text_x + col as f32 * 7.2 + 1.0),
                bounds.origin.y + px(y + 5.0),
            )
        })
        .unwrap()
}

fn link(h: &Harness, cx: &mut TestAppContext) -> Option<std::ops::Range<usize>> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().and_then(|v| v.read(cx).link().cloned())
        })
        .unwrap()
}

#[gpui::test]
fn cmd_hover_underlines_a_defined_word_and_cmd_click_goes_there(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let value = 1\nvalue plain\n");
    h.open(cx, &p);
    ready(&h, cx);
    let cmd = Modifiers::command();
    let over_value = text_point(&h, cx, 1, 2);
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_event(MouseMoveEvent {
        position: over_value,
        pressed_button: None,
        modifiers: cmd,
    });
    until(cx, "the link", |cx| link(&h, cx).is_some());
    assert_eq!(link(&h, cx), Some(14..19));
    let runs = h
        .window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            let plan = view.read(cx).last_plan().unwrap().clone();
            plan.snapshot()
        })
        .unwrap();
    assert!(
        runs.contains("5:-@"),
        "the word is drawn as a link:\n{runs}"
    );
    // Over a word without a definition the link goes.
    let over_plain = text_point(&h, cx, 1, 8);
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_event(MouseMoveEvent {
        position: over_plain,
        pressed_button: None,
        modifiers: cmd,
    });
    cx.run_until_parked();
    until(cx, "the link to go", |cx| link(&h, cx).is_none());
    // Letting cmd go without moving clears it too.
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_event(MouseMoveEvent {
        position: over_value,
        pressed_button: None,
        modifiers: Modifiers::none(),
    });
    cx.run_until_parked();
    assert_eq!(link(&h, cx), None);
    // cmd+click on the use goes to the definition.
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_event(MouseDownEvent {
        position: over_value,
        modifiers: cmd,
        button: MouseButton::Left,
        click_count: 1,
        first_mouse: false,
    });
    vcx.simulate_event(MouseUpEvent {
        position: over_value,
        modifiers: cmd,
        button: MouseButton::Left,
        click_count: 1,
    });
    until(cx, "the definition", |cx| {
        marked(&h, cx) == "let |value = 1\nvalue plain\n"
    });
}

#[gpui::test]
fn cmd_hover_asks_once_per_word_and_a_server_without_it_clears_the_link(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let value = 1\nvalue plain\n");
    h.open(cx, &p);
    ready(&h, cx);
    let cmd = Modifiers::command();
    let definitions = |cx: &mut TestAppContext| {
        support::fake::server_log(&h, cx)
            .iter()
            .filter(|l| l.starts_with("textDocument/definition"))
            .count()
    };
    let move_to = |col: usize, cx: &mut TestAppContext| {
        let at = text_point(&h, cx, 1, col);
        let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
        vcx.simulate_event(MouseMoveEvent {
            position: at,
            pressed_button: None,
            modifiers: cmd,
        });
        cx.run_until_parked();
    };
    // Four characters across "plain": one request.
    for col in 6..11 {
        move_to(col, cx);
    }
    until(cx, "the request", |cx| definitions(cx) >= 1);
    assert_eq!(definitions(cx), 1);
    assert_eq!(link(&h, cx), None);
    // The word with a definition gets a link; leaving it for a word that has none removes
    // it (the reply is empty).
    move_to(2, cx);
    until(cx, "the link", |cx| link(&h, cx).is_some());
    move_to(8, cx);
    until(cx, "the link to go", |cx| link(&h, cx).is_none());
}

#[gpui::test]
fn a_different_word_in_the_same_place_is_looked_up_again(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let value = 1\nvalue plain\n");
    h.open(cx, &p);
    ready(&h, cx);
    let definitions = |cx: &mut TestAppContext| {
        support::fake::server_log(&h, cx)
            .iter()
            .filter(|l| l.starts_with("textDocument/definition"))
            .count()
    };
    let hover = |col: usize, cx: &mut TestAppContext| {
        let at = text_point(&h, cx, 1, col);
        let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
        vcx.simulate_event(MouseMoveEvent {
            position: at,
            pressed_button: None,
            modifiers: Modifiers::command(),
        });
        cx.run_until_parked();
    };
    hover(2, cx);
    until(cx, "the first lookup", |cx| definitions(cx) == 1);
    // The same range now holds another word of the same length.
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    ed.apply_edits(&[nv_text::TextEdit {
                        range: 14..19,
                        new_text: "other".into(),
                    }])
                    .unwrap()
                })
            });
        })
        .unwrap();
    cx.run_until_parked();
    hover(3, cx);
    until(cx, "the second lookup", |cx| definitions(cx) == 2);
}
