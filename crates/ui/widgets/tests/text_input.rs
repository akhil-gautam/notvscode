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

#[gpui::test]
fn undo_takes_back_a_typed_run_and_redo_returns_it(cx: &mut TestAppContext) {
    let (window, input, changed) = host(cx);
    let any: AnyWindowHandle = window.into();
    cx.simulate_input(any, "hello");
    cx.simulate_keystrokes(any, "space");
    cx.simulate_input(any, "world");
    // Nothing happens before any edit.
    input.update(cx, |i, cx| i.redo(cx));
    assert_eq!(text(&input, cx), "hello world");
    // A cursor move ends the run: the next typing is another step.
    cx.simulate_keystrokes(any, "left left");
    cx.simulate_input(any, "X");
    assert_eq!(text(&input, cx), "hello worXld");
    input.update(cx, |i, cx| i.undo(cx));
    assert_eq!(text(&input, cx), "hello world");
    assert_eq!(input.read_with(cx, |i, _| i.selected_range()), 9..9);
    input.update(cx, |i, cx| i.undo(cx));
    assert_eq!(text(&input, cx), "");
    input.update(cx, |i, cx| i.undo(cx));
    assert_eq!(text(&input, cx), "", "nothing is left to undo");
    let before = changed.get();
    input.update(cx, |i, cx| i.redo(cx));
    assert_eq!(text(&input, cx), "hello world");
    assert_eq!(changed.get(), before + 1);
    input.update(cx, |i, cx| i.redo(cx));
    assert_eq!(text(&input, cx), "hello worXld");
    // A new edit drops what could be redone.
    input.update(cx, |i, cx| i.undo(cx));
    cx.simulate_input(any, "Y");
    input.update(cx, |i, cx| i.redo(cx));
    assert_eq!(text(&input, cx), "hello worYld");
}

#[gpui::test]
fn cmd_z_and_shift_cmd_z_undo_and_redo(cx: &mut TestAppContext) {
    let (window, input, _) = host(cx);
    let any: AnyWindowHandle = window.into();
    cx.simulate_input(any, "abc");
    cx.simulate_keystrokes(any, "cmd-z");
    assert_eq!(text(&input, cx), "");
    cx.simulate_keystrokes(any, "shift-cmd-z");
    assert_eq!(text(&input, cx), "abc");
}

#[gpui::test]
fn set_text_forgets_the_history(cx: &mut TestAppContext) {
    let (window, input, _) = host(cx);
    let any: AnyWindowHandle = window.into();
    cx.simulate_input(any, "abc");
    input.update(cx, |i, cx| i.set_text("seed", cx));
    input.update(cx, |i, cx| i.undo(cx));
    assert_eq!(text(&input, cx), "seed");
}

#[gpui::test]
fn cut_copy_and_paste_use_the_clipboard(cx: &mut TestAppContext) {
    let (window, input, _) = host(cx);
    let any: AnyWindowHandle = window.into();
    cx.simulate_input(any, "hello world");
    input.update(cx, |i, cx| i.select_range(0..5, cx));
    input.update(cx, |i, cx| i.copy(cx));
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
        Some("hello")
    );
    input.update(cx, |i, cx| i.cut(cx));
    assert_eq!(text(&input, cx), " world");
    input.update(cx, |i, cx| {
        i.select_range(6..6, cx);
        i.paste(cx)
    });
    assert_eq!(text(&input, cx), " worldhello");
    // Copy and cut with nothing selected leave the clipboard and the text alone.
    input.update(cx, |i, cx| {
        i.select_range(0..0, cx);
        i.cut(cx)
    });
    assert_eq!(text(&input, cx), " worldhello");
}

/// A right click focuses the input, puts the caret under the pointer unless it is inside
/// the selection, calls the host's menu hook with the input and the pointer, and goes no
/// further.
#[gpui::test]
fn a_right_click_calls_the_menu_hook_and_stops_there(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton, VisualTestContext, point, px};
    use nv_widgets::TextInputMenuHook;
    let (window, input, _) = host(cx);
    let any: AnyWindowHandle = window.into();
    let calls = Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = calls.clone();
    cx.update(|cx| {
        cx.set_global(TextInputMenuHook(Rc::new(move |input, at, _, _| {
            seen.borrow_mut().push((input.entity_id(), at));
        })))
    });
    cx.simulate_input(any, "hello world");
    input.update(cx, |i, cx| i.select_range(0..5, cx));
    let at = point(px(8.), px(10.));
    let vcx = &mut VisualTestContext::from_window(any, cx);
    vcx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    vcx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    assert_eq!(calls.borrow().as_slice(), [(input.entity_id(), at)]);
    // The click was at the start, on the selection's edge: the selection stays.
    assert_eq!(input.read_with(cx, |i, _| i.selected_range()), 0..5);
    // Outside the selection the caret moves there.
    let far = point(px(400.), px(10.));
    let vcx = &mut VisualTestContext::from_window(any, cx);
    vcx.simulate_mouse_down(far, MouseButton::Right, Modifiers::none());
    assert_eq!(input.read_with(cx, |i, _| i.selected_range()), 11..11);
    assert_eq!(calls.borrow().len(), 2);
}

/// A pointer above or below the text line (in the input's padding) keeps its x: the caret
/// goes to the character there, not to the start (above) or the end (below).
#[gpui::test]
fn a_pointer_above_or_below_the_text_line_points_at_its_x(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton, VisualTestContext, point, px};
    for y in [1., 29.] {
        let (window, input, _) = host(cx);
        let any: AnyWindowHandle = window.into();
        cx.simulate_input(any, "hello world");
        let vcx = &mut VisualTestContext::from_window(any, cx);
        vcx.simulate_mouse_down(
            point(px(8. + 35.), px(y)),
            MouseButton::Right,
            Modifiers::none(),
        );
        let caret = input.read_with(cx, |i, _| i.selected_range());
        assert!(
            caret.start > 0 && caret.start < 11 && caret.is_empty(),
            "y {y}: {caret:?}"
        );
    }
}

/// Without a host hook a right click does nothing (and nothing panics).
#[gpui::test]
fn a_right_click_without_a_hook_does_nothing(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton, VisualTestContext, point, px};
    let (window, input, _) = host(cx);
    let any: AnyWindowHandle = window.into();
    cx.simulate_input(any, "abc");
    let vcx = &mut VisualTestContext::from_window(any, cx);
    vcx.simulate_mouse_down(
        point(px(400.), px(10.)),
        MouseButton::Right,
        Modifiers::none(),
    );
    assert_eq!(text(&input, cx), "abc");
}
