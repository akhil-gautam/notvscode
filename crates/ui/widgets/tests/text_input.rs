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

/// The caret from a right click is a byte offset on a character boundary, whatever the
/// width of the characters before it, and it follows the pointer along the text.
#[gpui::test]
fn a_right_click_in_multi_byte_text_lands_on_a_character_boundary(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton, VisualTestContext, point, px};
    let text = "é日😀aé日😀";
    let mut carets = Vec::new();
    for x in (0..120).step_by(5) {
        let (window, input, _) = host(cx);
        let any: AnyWindowHandle = window.into();
        cx.simulate_input(any, text);
        let vcx = &mut VisualTestContext::from_window(any, cx);
        vcx.simulate_mouse_down(
            point(px(x as f32), px(10.)),
            MouseButton::Right,
            Modifiers::none(),
        );
        let caret = input.read_with(cx, |i, _| i.selected_range());
        assert!(
            caret.is_empty() && text.is_char_boundary(caret.start),
            "x {x}: {caret:?}"
        );
        carets.push(caret.start);
        // The edits that follow do not panic on the multi-byte text.
        cx.simulate_keystrokes(any, "backspace");
        cx.simulate_input(any, "ü");
    }
    assert!(carets.windows(2).all(|w| w[0] <= w[1]), "{carets:?}");
    assert!(
        carets.iter().any(|&c| c > 0 && c < text.len()),
        "some pointer lands inside the text: {carets:?}"
    );
    assert_eq!(carets.last(), Some(&text.len()), "past the end is the end");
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

fn compose(
    window: &gpui::WindowHandle<Host>,
    input: &Entity<TextInput>,
    cx: &mut TestAppContext,
    f: impl FnOnce(&mut TextInput, &mut Window, &mut Context<TextInput>),
) {
    window
        .update(cx, |_, window, cx| {
            input.update(cx, |i, cx| f(i, window, cx))
        })
        .unwrap();
}

/// A composition (marked text through its commit) is one undo step: one undo restores the
/// text from before it, with none of the half-composed text left behind.
#[gpui::test]
fn an_ime_composition_is_one_undo_step(cx: &mut TestAppContext) {
    let (window, input, _) = host(cx);
    let any: AnyWindowHandle = window.into();
    cx.simulate_input(any, "ab");
    // CJK: pinyin is marked and grows, then the candidate replaces it.
    compose(&window, &input, cx, |i, w, cx| {
        i.replace_and_mark_text_in_range(None, "n", None, w, cx);
        i.replace_and_mark_text_in_range(None, "ni", None, w, cx);
        i.replace_text_in_range(None, "你", w, cx);
    });
    assert_eq!(text(&input, cx), "ab你");
    input.update(cx, |i, cx| i.undo(cx));
    assert_eq!(text(&input, cx), "ab", "no half-composed text is left");
    input.update(cx, |i, cx| i.redo(cx));
    assert_eq!(text(&input, cx), "ab你");
    // A dead key: option-e marks an accent, the next e commits "é".
    compose(&window, &input, cx, |i, w, cx| {
        i.replace_and_mark_text_in_range(None, "´", None, w, cx);
        i.replace_text_in_range(None, "é", w, cx);
    });
    assert_eq!(text(&input, cx), "ab你é");
    input.update(cx, |i, cx| i.undo(cx));
    assert_eq!(text(&input, cx), "ab你");
    input.update(cx, |i, cx| i.undo(cx));
    assert_eq!(text(&input, cx), "ab");
    input.update(cx, |i, cx| i.undo(cx));
    assert_eq!(text(&input, cx), "", "the first typed run is the next step");
}

/// A composition that is cancelled (the marked text is emptied) is not an undo step.
#[gpui::test]
fn a_cancelled_composition_leaves_no_undo_step(cx: &mut TestAppContext) {
    let (window, input, _) = host(cx);
    let any: AnyWindowHandle = window.into();
    cx.simulate_input(any, "a");
    compose(&window, &input, cx, |i, w, cx| {
        i.replace_and_mark_text_in_range(None, "x", None, w, cx);
        i.replace_and_mark_text_in_range(None, "", None, w, cx);
    });
    assert_eq!(text(&input, cx), "a");
    input.update(cx, |i, cx| i.undo(cx));
    assert_eq!(text(&input, cx), "", "one undo takes back the typed `a`");
}

/// Undoing a Backspace puts the character back with the caret after it (not selected), and
/// a run of Backspaces is one step.
#[gpui::test]
fn undo_of_backspace_leaves_a_caret_and_a_run_of_backspaces_is_one_step(cx: &mut TestAppContext) {
    let (window, input, _) = host(cx);
    let any: AnyWindowHandle = window.into();
    cx.simulate_input(any, "abcdef");
    cx.simulate_keystrokes(any, "backspace backspace backspace");
    assert_eq!(text(&input, cx), "abc");
    input.update(cx, |i, cx| i.undo(cx));
    assert_eq!(text(&input, cx), "abcdef");
    assert_eq!(input.read_with(cx, |i, _| i.selected_range()), 6..6);
    // Typing after the undo replaces nothing.
    cx.simulate_input(any, "!");
    assert_eq!(text(&input, cx), "abcdef!");
}

#[gpui::test]
fn a_run_of_forward_deletes_is_one_step_and_typing_ends_it(cx: &mut TestAppContext) {
    let (window, input, _) = host(cx);
    let any: AnyWindowHandle = window.into();
    cx.simulate_input(any, "abcdef");
    cx.simulate_keystrokes(any, "home delete delete");
    assert_eq!(text(&input, cx), "cdef");
    cx.simulate_input(any, "X");
    cx.simulate_keystrokes(any, "delete");
    assert_eq!(text(&input, cx), "Xdef");
    input.update(cx, |i, cx| i.undo(cx));
    assert_eq!(
        text(&input, cx),
        "Xcdef",
        "the delete after typing is its own step"
    );
    input.update(cx, |i, cx| i.undo(cx));
    assert_eq!(text(&input, cx), "cdef");
    input.update(cx, |i, cx| i.undo(cx));
    assert_eq!(text(&input, cx), "abcdef");
    assert_eq!(input.read_with(cx, |i, _| i.selected_range()), 0..0);
}

/// A paste is always its own step, even one character long after a typed run.
#[gpui::test]
fn a_paste_is_its_own_undo_step(cx: &mut TestAppContext) {
    let (window, input, _) = host(cx);
    let any: AnyWindowHandle = window.into();
    cx.simulate_input(any, "x");
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("y".into()));
    input.update(cx, |i, cx| i.paste(cx));
    cx.simulate_input(any, "z");
    assert_eq!(text(&input, cx), "xyz");
    input.update(cx, |i, cx| i.undo(cx));
    assert_eq!(text(&input, cx), "xy");
    input.update(cx, |i, cx| i.undo(cx));
    assert_eq!(text(&input, cx), "x");
}

/// The caret is a byte offset: undo, redo, cut, paste and the Backspace history keep it on
/// character boundaries with two, three and four byte characters.
#[gpui::test]
fn multi_byte_text_survives_cut_paste_and_undo(cx: &mut TestAppContext) {
    let (window, input, _) = host(cx);
    let any: AnyWindowHandle = window.into();
    cx.simulate_input(any, "é日😀");
    assert_eq!(input.read_with(cx, |i, _| i.selected_range()), 9..9);
    cx.simulate_keystrokes(any, "backspace");
    assert_eq!(text(&input, cx), "é日");
    input.update(cx, |i, cx| i.undo(cx));
    assert_eq!(text(&input, cx), "é日😀");
    assert_eq!(input.read_with(cx, |i, _| i.selected_range()), 9..9);
    // Cut the middle character, paste it at the front, undo both.
    input.update(cx, |i, cx| i.select_range(2..5, cx));
    input.update(cx, |i, cx| i.cut(cx));
    assert_eq!(text(&input, cx), "é😀");
    input.update(cx, |i, cx| {
        i.select_range(0..0, cx);
        i.paste(cx)
    });
    assert_eq!(text(&input, cx), "日é😀");
    assert_eq!(input.read_with(cx, |i, _| i.selected_range()), 3..3);
    input.update(cx, |i, cx| i.undo(cx));
    assert_eq!(text(&input, cx), "é😀");
    input.update(cx, |i, cx| i.undo(cx));
    assert_eq!(text(&input, cx), "é日😀");
    assert_eq!(input.read_with(cx, |i, _| i.selected_range()), 2..5);
    input.update(cx, |i, cx| i.redo(cx));
    input.update(cx, |i, cx| i.redo(cx));
    assert_eq!(text(&input, cx), "日é😀");
    // Forward delete takes the whole emoji; its undo returns the caret before it.
    cx.simulate_keystrokes(any, "end left delete");
    assert_eq!(text(&input, cx), "日é");
    cx.simulate_keystrokes(any, "left");
    input.update(cx, |i, cx| i.undo(cx));
    assert_eq!(text(&input, cx), "日é😀");
    assert_eq!(input.read_with(cx, |i, _| i.selected_range()), 5..5);
}

/// A mouse event that arrives after the text changed and before the next paint is measured
/// against the old layout: the offset it gives is still inside the new text, on a character
/// boundary, so the edit that follows cannot slice mid-character.
#[gpui::test]
fn a_pointer_before_the_repaint_stays_inside_the_new_text(cx: &mut TestAppContext) {
    use gpui::{point, px};
    let (window, input, _) = host(cx);
    let any: AnyWindowHandle = window.into();
    cx.simulate_input(any, "日日日日日日日日日日");
    cx.run_until_parked(); // painted: the layout is the long text's
    for new in ["aé", "é", "日", "a😀"] {
        // In one update, as an event handled before the frame is: no repaint in between.
        let offset = input.update(cx, |i, cx| {
            i.set_text(new, cx);
            i.pointer_offset(point(px(900.), px(10.)))
        });
        assert!(
            offset <= new.len() && new.is_char_boundary(offset),
            "{offset} in {new:?}"
        );
    }
}

/// An IME that commits with the marked range as the replacement range (macOS often does)
/// is the same single step.
#[gpui::test]
fn an_ime_commit_with_an_explicit_marked_range_is_one_undo_step(cx: &mut TestAppContext) {
    let (window, input, _) = host(cx);
    let any: AnyWindowHandle = window.into();
    cx.simulate_input(any, "ab");
    compose(&window, &input, cx, |i, w, cx| {
        i.replace_and_mark_text_in_range(None, "n", None, w, cx);
        i.replace_and_mark_text_in_range(None, "ni", None, w, cx);
        // "ni" sits at UTF-16 2..4.
        i.replace_text_in_range(Some(2..4), "你", w, cx);
    });
    assert_eq!(text(&input, cx), "ab你");
    input.update(cx, |i, cx| i.undo(cx));
    assert_eq!(text(&input, cx), "ab", "no half-composed text is left");
    input.update(cx, |i, cx| i.redo(cx));
    assert_eq!(text(&input, cx), "ab你");
}

/// An undo that lands in the middle of a composition ends it: the edit after it is one step
/// of its own, and its undo returns to the text before that edit.
#[gpui::test]
fn an_undo_during_a_composition_leaves_no_stale_step(cx: &mut TestAppContext) {
    let (window, input, _) = host(cx);
    let any: AnyWindowHandle = window.into();
    cx.simulate_input(any, "x");
    compose(&window, &input, cx, |i, w, cx| {
        i.replace_and_mark_text_in_range(None, "n", None, w, cx);
        i.undo(cx); // the menu's Undo while the composition is up
    });
    assert_eq!(text(&input, cx), "");
    cx.simulate_input(any, "q");
    assert_eq!(text(&input, cx), "q");
    input.update(cx, |i, cx| i.undo(cx));
    assert_eq!(text(&input, cx), "", "undo takes back the `q`, not more");
}

struct NarrowHost {
    input: Entity<TextInput>,
}

impl Render for NarrowHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(gpui::px(120.)).child(self.input.clone())
    }
}

fn narrow(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<TextInput>) {
    let window = cx.add_window(|window, cx| {
        let input = cx.new(|cx| TextInput::new("Type…", style(), cx));
        window.focus(&input.focus_handle(cx), cx);
        NarrowHost { input }
    });
    let input = window.update(cx, |h, _, _| h.input.clone()).unwrap();
    (window.into(), input)
}

/// A query longer than the box scrolls: the caret stays inside the box while typing, Home
/// scrolls back to the start and End to the caret again.
#[gpui::test]
fn a_long_text_scrolls_to_keep_the_caret_visible(cx: &mut TestAppContext) {
    let (any, input) = narrow(cx);
    cx.simulate_input(any, "the quick brown fox jumps over the lazy dog");
    let (scroll, caret, width) = input.read_with(cx, |i, _| i.scroll_probe());
    assert!(scroll > 0., "scrolled: {scroll}");
    assert!(
        caret >= 0. && caret <= width,
        "caret {caret} inside the {width}px box"
    );
    cx.simulate_keystrokes(any, "home");
    let (scroll, caret, _) = input.read_with(cx, |i, _| i.scroll_probe());
    assert_eq!(scroll, 0.);
    assert_eq!(caret, 0.);
    cx.simulate_keystrokes(any, "end");
    let (scroll, caret, width) = input.read_with(cx, |i, _| i.scroll_probe());
    assert!(scroll > 0.);
    assert!(caret >= 0. && caret <= width);
}

/// A click in a scrolled input lands on the character under the pointer, not under the
/// unscrolled text.
#[gpui::test]
fn a_click_in_a_scrolled_input_maps_through_the_scroll(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton, VisualTestContext, point, px};
    let (any, input) = narrow(cx);
    cx.simulate_input(any, "the quick brown fox jumps over the lazy dog");
    let vcx = &mut VisualTestContext::from_window(any, cx);
    vcx.simulate_mouse_down(point(px(8.), px(10.)), MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_up(point(px(8.), px(10.)), MouseButton::Left, Modifiers::none());
    let at = input.read_with(cx, |i, _| i.selected_range().start);
    assert!(at > 10, "the left edge shows text from the middle: {at}");
}

fn sel(input: &Entity<TextInput>, cx: &TestAppContext) -> std::ops::Range<usize> {
    input.read_with(cx, |i, _| i.selected_range())
}

/// Option moves and deletes by words (Unicode word segmentation), Command by line ends,
/// Shift extends: on multi-byte text, every offset a character boundary.
#[gpui::test]
fn option_and_command_keys_move_select_and_delete_by_word_and_line(cx: &mut TestAppContext) {
    let (window, input, _) = host(cx);
    let any: AnyWindowHandle = window.into();
    let text = "héllo wörld ñandú foo";
    cx.simulate_input(any, text);
    assert_eq!(sel(&input, cx), text.len()..text.len());
    cx.simulate_keystrokes(any, "alt-left");
    assert_eq!(sel(&input, cx).start, text.rfind("foo").unwrap());
    cx.simulate_keystrokes(any, "alt-left alt-left");
    assert_eq!(sel(&input, cx).start, text.find("wörld").unwrap());
    cx.simulate_keystrokes(any, "alt-right");
    assert_eq!(
        sel(&input, cx).start,
        text.find("wörld").unwrap() + "wörld".len()
    );
    cx.simulate_keystrokes(any, "alt-shift-right");
    let r = sel(&input, cx);
    assert_eq!(&text[r], " ñandú");
    cx.simulate_keystrokes(any, "cmd-left");
    assert_eq!(sel(&input, cx), 0..0);
    cx.simulate_keystrokes(any, "cmd-shift-right");
    assert_eq!(sel(&input, cx), 0..text.len());
    cx.simulate_keystrokes(any, "right home shift-end");
    assert_eq!(sel(&input, cx), 0..text.len());
    // Deletes: a word back, a word forward, to the line start.
    cx.simulate_keystrokes(any, "end alt-backspace");
    assert_eq!(
        input.read_with(cx, |i, _| i.text().to_string()),
        "héllo wörld ñandú "
    );
    cx.simulate_keystrokes(any, "alt-backspace");
    assert_eq!(
        input.read_with(cx, |i, _| i.text().to_string()),
        "héllo wörld "
    );
    cx.simulate_keystrokes(any, "home alt-delete");
    assert_eq!(input.read_with(cx, |i, _| i.text().to_string()), " wörld ");
    cx.simulate_keystrokes(any, "end cmd-backspace");
    assert_eq!(input.read_with(cx, |i, _| i.text().to_string()), "");
    // Ideographs and emoji: every stop is a character boundary.
    cx.simulate_input(any, "日本語😀é");
    for _ in 0..8 {
        cx.simulate_keystrokes(any, "alt-left");
        let t = input.read_with(cx, |i, _| i.text().to_string());
        assert!(t.is_char_boundary(sel(&input, cx).start));
    }
    cx.simulate_keystrokes(any, "end alt-backspace alt-backspace");
    assert!(input.read_with(cx, |i, _| i.text().to_string()).len() < "日本語😀é".len());
}

/// Control-A/E/B/F/H/D/K as in every macOS text field.
#[gpui::test]
fn control_keys_edit_like_a_mac_text_field(cx: &mut TestAppContext) {
    let (window, input, _) = host(cx);
    let any: AnyWindowHandle = window.into();
    cx.simulate_input(any, "añb日c");
    cx.simulate_keystrokes(any, "ctrl-a");
    assert_eq!(sel(&input, cx), 0..0);
    cx.simulate_keystrokes(any, "ctrl-f ctrl-f");
    assert_eq!(sel(&input, cx).start, "añ".len());
    cx.simulate_keystrokes(any, "ctrl-b");
    assert_eq!(sel(&input, cx).start, 1);
    cx.simulate_keystrokes(any, "ctrl-d");
    assert_eq!(input.read_with(cx, |i, _| i.text().to_string()), "ab日c");
    cx.simulate_keystrokes(any, "ctrl-e");
    assert_eq!(sel(&input, cx).start, "ab日c".len());
    cx.simulate_keystrokes(any, "ctrl-h");
    assert_eq!(input.read_with(cx, |i, _| i.text().to_string()), "ab日");
    cx.simulate_keystrokes(any, "ctrl-a ctrl-f ctrl-k");
    assert_eq!(input.read_with(cx, |i, _| i.text().to_string()), "a");
}

/// A double click selects the word under the pointer, a triple click the whole text.
#[gpui::test]
fn double_click_selects_a_word_and_triple_click_everything(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton, MouseDownEvent, VisualTestContext, point, px};
    let (window, input, _) = host(cx);
    let any: AnyWindowHandle = window.into();
    let text = "héllo wörld 日本語";
    cx.simulate_input(any, text);
    let vcx = &mut VisualTestContext::from_window(any, cx);
    // Find a pointer x over "wörld": scan until the caret of a single click is inside it.
    let mut over_world = None;
    for x in (8..200).step_by(2) {
        vcx.simulate_mouse_down(
            point(px(x as f32), px(10.)),
            MouseButton::Left,
            Modifiers::none(),
        );
        vcx.simulate_mouse_up(
            point(px(x as f32), px(10.)),
            MouseButton::Left,
            Modifiers::none(),
        );
        let at = input.read_with(vcx, |i, _| i.selected_range().start);
        if (text.find("wörld").unwrap() + 1..text.find("wörld").unwrap() + 4).contains(&at) {
            over_world = Some(x);
            break;
        }
    }
    let x = over_world.expect("a pointer over the word");
    for (clicks, expected) in [(2, "wörld"), (3, text)] {
        vcx.simulate_event(MouseDownEvent {
            position: point(px(x as f32), px(10.)),
            button: MouseButton::Left,
            modifiers: Modifiers::none(),
            click_count: clicks,
            first_mouse: false,
        });
        let r = input.read_with(vcx, |i, _| i.selected_range());
        assert_eq!(&text[r], expected, "{clicks} clicks");
    }
}

/// A composition that holds a line break stays on one line: the break becomes a space.
#[gpui::test]
fn marked_text_with_a_line_break_stays_single_line(cx: &mut TestAppContext) {
    let (window, input, _) = host(cx);
    compose(&window, &input, cx, |i, w, cx| {
        i.replace_and_mark_text_in_range(None, "a\nb\r\nc", None, w, cx);
    });
    assert_eq!(text(&input, cx), "a b c");
}
