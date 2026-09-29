use gpui::{
    AnyWindowHandle, Context, Entity, EntityInputHandler, Focusable, Render, TestAppContext,
    Window, div, prelude::*,
};
use nv_widgets::{TextInput, TextInputEvent, TextInputStyle};
use std::{cell::Cell, rc::Rc};

struct Host {
    input: Entity<TextInput>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.input.clone())
    }
}

fn style() -> TextInputStyle {
    TextInputStyle {
        background: gpui::black(),
        foreground: gpui::white(),
        placeholder: gpui::opaque_grey(0.5, 1.0),
        selection: gpui::blue(),
        cursor: gpui::white(),
    }
}

fn host(cx: &mut TestAppContext) -> (gpui::WindowHandle<Host>, Entity<TextInput>, Rc<Cell<usize>>) {
    let changed = Rc::new(Cell::new(0));
    let changed2 = changed.clone();
    let window = cx.add_window(|window, cx| {
        let input = cx.new(|cx| TextInput::new("Type…", style(), cx));
        cx.subscribe(&input, move |_: &mut Host, _, _: &TextInputEvent, _| {
            changed2.set(changed2.get() + 1)
        })
        .detach();
        window.focus(&input.focus_handle(cx), cx);
        Host { input }
    });
    let input = window.update(cx, |h, _, _| h.input.clone()).unwrap();
    (window, input, changed)
}

#[gpui::test]
fn typing_inserts_and_emits_changed(cx: &mut TestAppContext) {
    let (window, input, changed) = host(cx);
    let any: AnyWindowHandle = window.into();
    cx.simulate_input(any, "héllo");
    assert_eq!(input.read_with(cx, |i, _| i.text().to_string()), "héllo");
    assert_eq!(changed.get(), 5);
}

#[gpui::test]
fn backspace_left_right_and_select_all(cx: &mut TestAppContext) {
    let (window, input, _) = host(cx);
    let any: AnyWindowHandle = window.into();
    cx.simulate_input(any, "abc");
    cx.simulate_keystrokes(any, "backspace");
    assert_eq!(input.read_with(cx, |i, _| i.text().to_string()), "ab");
    cx.simulate_keystrokes(any, "left");
    cx.simulate_input(any, "X");
    assert_eq!(input.read_with(cx, |i, _| i.text().to_string()), "aXb");
    cx.simulate_keystrokes(any, "cmd-a");
    cx.simulate_input(any, "z");
    assert_eq!(input.read_with(cx, |i, _| i.text().to_string()), "z");
}

#[gpui::test]
fn set_text_replaces_and_moves_cursor_to_end(cx: &mut TestAppContext) {
    let (window, input, _) = host(cx);
    let any: AnyWindowHandle = window.into();
    input.update(cx, |i, cx| i.set_text("seed", cx));
    cx.simulate_input(any, "!");
    assert_eq!(input.read_with(cx, |i, _| i.text().to_string()), "seed!");
}

#[gpui::test]
fn backspace_on_empty_is_noop(cx: &mut TestAppContext) {
    let (window, input, changed) = host(cx);
    let any: AnyWindowHandle = window.into();
    cx.simulate_keystrokes(any, "backspace");
    assert_eq!(input.read_with(cx, |i, _| i.text().to_string()), "");
    assert_eq!(changed.get(), 0);
}

fn text(input: &Entity<TextInput>, cx: &TestAppContext) -> String {
    input.read_with(cx, |i, _| i.text().to_string())
}

#[gpui::test]
fn ime_selection_is_relative_to_composed_text(cx: &mut TestAppContext) {
    let (window, input, _) = host(cx);
    let any: AnyWindowHandle = window.into();
    input.update(cx, |i, cx| i.set_text("éa", cx));
    // Selection 1..1 is relative to "あ" (3 bytes), so it must land after it, not mid-char.
    window
        .update(cx, |_, window, cx| {
            input.update(cx, |i, cx| {
                i.replace_and_mark_text_in_range(None, "あ", Some(1..1), window, cx);
                i.unmark_text(window, cx);
                i.replace_text_in_range(None, "x", window, cx);
            })
        })
        .unwrap();
    assert_eq!(text(&input, cx), "éaあx");
    cx.simulate_keystrokes(any, "backspace");
    assert_eq!(text(&input, cx), "éaあ");
}

#[gpui::test]
fn backspace_removes_whole_graphemes(cx: &mut TestAppContext) {
    let (window, input, _) = host(cx);
    let any: AnyWindowHandle = window.into();
    input.update(cx, |i, cx| i.set_text("e\u{301}", cx));
    cx.simulate_keystrokes(any, "backspace");
    assert_eq!(text(&input, cx), "");
    input.update(cx, |i, cx| i.set_text("a👨‍👩‍👧", cx));
    cx.simulate_keystrokes(any, "backspace");
    assert_eq!(text(&input, cx), "a");
}

#[gpui::test]
fn shift_left_twice_then_delete_removes_selection(cx: &mut TestAppContext) {
    let (window, input, _) = host(cx);
    let any: AnyWindowHandle = window.into();
    cx.simulate_input(any, "abcd");
    cx.simulate_keystrokes(any, "shift-left shift-left delete");
    assert_eq!(text(&input, cx), "ab");
}

#[gpui::test]
fn line_breaks_become_spaces(cx: &mut TestAppContext) {
    let (window, input, _) = host(cx);
    window
        .update(cx, |_, window, cx| {
            input.update(cx, |i, cx| {
                i.replace_text_in_range(None, "a\r\nb\rc\nd", window, cx)
            })
        })
        .unwrap();
    assert_eq!(text(&input, cx), "a b c d");
}
