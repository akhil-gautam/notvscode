//! The chat input: wrapping, growing, moving through wrapped lines, IME.
mod support;

use gpui::{EntityInputHandler, TestAppContext};
use serde_json::json;
use support::*;

fn long() -> String {
    "lorem ipsum dolor sit amet ".repeat(12)
}

#[gpui::test]
fn the_input_grows_as_it_wraps_and_caps_at_250px(cx: &mut TestAppContext) {
    let mut h = setup(cx, steps(json!([])));
    let one = h.bounds("chat-input").expect("the input").size.height;
    // 12 px padding above and below one 20 px line.
    assert_eq!(f32::from(one), 44.);
    h.type_text(&long());
    let grown = h.bounds("chat-input").unwrap().size.height;
    assert!(
        f32::from(grown) > 44. + 20.,
        "wrapped onto several lines: {grown:?}"
    );
    assert_eq!((f32::from(grown) - 24.) % 20., 0.);
    h.type_text(&long().repeat(4));
    let capped = h.bounds("chat-input").unwrap().size.height;
    assert_eq!(
        f32::from(capped),
        24. + 20. * 11.,
        "at most 250 px, whole lines"
    );
}

#[gpui::test]
fn up_and_down_move_through_wrapped_lines(cx: &mut TestAppContext) {
    let mut h = setup(cx, steps(json!([])));
    let text = long();
    h.type_text(&text);
    h.bounds("chat-input");
    let end = text.len();
    h.keys("up");
    let up = h.read(|p, cx| p.input().read(cx).selection());
    assert!(
        up.start < end && up.start > 0,
        "one wrapped line up: {up:?}"
    );
    h.keys("down");
    assert_eq!(h.read(|p, cx| p.input().read(cx).selection()), end..end);
    h.keys("cmd-up");
    assert_eq!(h.read(|p, cx| p.input().read(cx).selection()), 0..0);
    h.keys("shift-cmd-down");
    assert_eq!(h.read(|p, cx| p.input().read(cx).selection()), 0..end);
}

#[gpui::test]
fn word_and_line_deletion(cx: &mut TestAppContext) {
    let mut h = setup(cx, steps(json!([])));
    h.type_text("fix the bug");
    h.keys("alt-backspace");
    assert_eq!(h.input_text(), "fix the ");
    h.keys("cmd-backspace");
    assert_eq!(h.input_text(), "");
    h.type_text("abc");
    h.keys("left left backspace");
    assert_eq!(h.input_text(), "bc");
    h.keys("cmd-a backspace");
    assert_eq!(h.input_text(), "");
}

#[gpui::test]
fn cmd_z_undoes_and_shift_cmd_z_redoes(cx: &mut TestAppContext) {
    let mut h = setup(cx, steps(json!([])));
    h.type_text("fix");
    h.keys("space alt-backspace");
    assert_eq!(h.input_text(), "");
    h.keys("cmd-z");
    assert_eq!(h.input_text(), "fix ");
    h.keys("shift-cmd-z");
    assert_eq!(h.input_text(), "");
}

#[gpui::test]
fn ime_composition_marks_then_commits(cx: &mut TestAppContext) {
    let mut h = setup(cx, steps(json!([])));
    h.type_text("a");
    let input = h.read(|p, _| p.input().clone());
    h.cx.update(|window, cx| {
        input.update(cx, |i, cx| {
            i.replace_and_mark_text_in_range(None, "ni", Some(2..2), window, cx);
            assert_eq!(i.marked_text_range(window, cx), Some(1..3));
            i.replace_and_mark_text_in_range(None, "你", Some(1..1), window, cx);
            assert_eq!(i.text(), "a你");
            i.replace_text_in_range(None, "你好", window, cx);
            assert_eq!(i.marked_text_range(window, cx), None);
        })
    });
    assert_eq!(h.input_text(), "a你好");
    assert_eq!(h.read(|p, cx| p.input().read(cx).selection()), 7..7);
}

#[gpui::test]
fn clicking_places_the_cursor(cx: &mut TestAppContext) {
    let mut h = setup(cx, steps(json!([])));
    h.type_text("hello world");
    let b = h.bounds("chat-input").unwrap();
    // Left edge of the text, inside the 12 px padding band's first line.
    let p = gpui::point(b.left() + gpui::px(1.), b.top() + gpui::px(12. + 10.));
    h.cx.simulate_click(p, gpui::Modifiers::none());
    assert_eq!(h.read(|p, cx| p.input().read(cx).selection()), 0..0);
    let p = gpui::point(b.right() - gpui::px(2.), b.top() + gpui::px(12. + 10.));
    h.cx.simulate_click(p, gpui::Modifiers::none());
    assert_eq!(h.read(|p, cx| p.input().read(cx).selection()), 11..11);
}
