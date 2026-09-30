//! EditorView in a test window. The test platform's text system advances every char by
//! 0.6 × 12px = 7.2px, so the gutter is 18 + round(3 × 7.2) + 26 = 66px wide and rows are 18px.
use gpui::{
    Entity, EntityInputHandler, Focusable, Pixels, Point, TestAppContext, VisualTestContext, point,
    px,
};
use nv_editor::testing::{editor, marked};
use nv_editor_view::{EditorEvent, EditorStyle, EditorView, plan::RectKind};
use nv_keymap::ContextKeys;
use nv_theme::Theme;
use std::{cell::RefCell, rc::Rc, time::Duration};

const TEXT_X: f32 = 66.0;
const CHAR: f32 = 7.2;
const ROW: f32 = 18.0;

fn open<'a>(
    cx: &'a mut TestAppContext,
    text: &str,
) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    let text = text.to_string();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        EditorView::new(
            editor(&text),
            EditorStyle::from_theme(&Theme::dark_2026()),
            window,
            cx,
        )
    });
    let handle = view.read_with(cx, |v, cx| v.focus_handle(cx));
    // The test platform does not activate new windows, and focus events need an active one.
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&handle, cx);
    });
    cx.run_until_parked();
    (view, cx)
}

fn text(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |v, _| marked(v.editor()))
}

/// Window position of text column `col` (chars) on row `row`, a bit right of the boundary.
fn at(row: u32, col: u32) -> Point<Pixels> {
    point(
        px(TEXT_X + col as f32 * CHAR + 1.0),
        px(row as f32 * ROW + 5.0),
    )
}

#[gpui::test]
fn typed_text_goes_through_the_input_handler(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|");
    cx.simulate_input("ab(");
    assert_eq!(text(&view, cx), "ab(|)");
    cx.simulate_input(")");
    assert_eq!(text(&view, cx), "ab()|");
}

#[gpui::test]
fn enter_inserts_a_line_break_with_indentation(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "  a|");
    cx.simulate_keystrokes("enter");
    assert_eq!(text(&view, cx), "  a\n  |");
}

#[gpui::test]
fn focus_and_blur_drive_events_and_context_keys(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "«a|»");
    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &EditorEvent, _| {
            sink.borrow_mut().push(*ev)
        })
        .detach()
    });
    let mut ctx = ContextKeys::new();
    view.read_with(cx, |v, _| v.write_context(&mut ctx));
    assert!(ctx.is_true("editorTextFocus") && ctx.is_true("editorHasSelection"));
    assert!(!ctx.is_true("editorHasMultipleSelections"));

    cx.update(|window, cx| window.blur(cx));
    cx.run_until_parked();
    assert_eq!(events.borrow().as_slice(), &[EditorEvent::Blurred]);
    view.read_with(cx, |v, _| v.write_context(&mut ctx));
    assert!(!ctx.is_true("editorTextFocus") && !ctx.is_true("editorHasSelection"));
}

#[gpui::test]
fn an_inactive_window_paints_the_editor_unfocused(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "a«b|»c");
    let kinds = |view: &Entity<EditorView>, cx: &mut VisualTestContext| {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        view.read_with(cx, |v, _| {
            v.last_plan()
                .expect("painted")
                .rects
                .iter()
                .map(|r| r.kind)
                .collect::<Vec<_>>()
        })
    };
    assert!(kinds(&view, cx).contains(&RectKind::Cursor));
    cx.deactivate_window();
    cx.run_until_parked();
    assert!(!view.read_with(cx, |v, _| v.is_focused()));
    let painted = kinds(&view, cx);
    assert!(!painted.contains(&RectKind::Cursor), "{painted:?}");
    assert!(painted.contains(&RectKind::Selection), "{painted:?}");
    // Blinking stopped with the cursor hidden.
    assert!(!view.read_with(cx, |v, _| v.cursor_visible()));
}

#[gpui::test]
fn the_cursor_blinks_and_typing_holds_it_solid(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|");
    assert!(view.read_with(cx, |v, _| v.cursor_visible()));
    cx.executor().advance_clock(Duration::from_millis(510));
    cx.run_until_parked();
    assert!(!view.read_with(cx, |v, _| v.cursor_visible()));
    cx.simulate_input("x");
    assert!(view.read_with(cx, |v, _| v.cursor_visible()));
    cx.executor().advance_clock(Duration::from_millis(510));
    cx.run_until_parked();
    assert!(!view.read_with(cx, |v, _| v.cursor_visible()));
}

#[gpui::test]
fn a_solid_cursor_never_blinks(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|");
    view.update(cx, |v, cx| v.set_cursor_blinking(false, cx));
    cx.executor().advance_clock(Duration::from_millis(1100));
    cx.run_until_parked();
    assert!(view.read_with(cx, |v, _| v.cursor_visible()));
    view.update(cx, |v, cx| v.set_cursor_blinking(true, cx));
    cx.executor().advance_clock(Duration::from_millis(510));
    cx.run_until_parked();
    assert!(!view.read_with(cx, |v, _| v.cursor_visible()));
}

#[gpui::test]
fn ime_composition_marks_then_commits(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "a|");
    view.update_in(cx, |v, window, cx| {
        v.replace_and_mark_text_in_range(None, "に", None, window, cx);
        assert_eq!(v.marked_text_range(window, cx), Some(1..2));
        assert_eq!(
            v.selected_text_range(false, window, cx).map(|s| s.range),
            Some(2..2)
        );
        v.replace_and_mark_text_in_range(None, "にほ", None, window, cx);
        v.replace_text_in_range(None, "日本", window, cx);
        assert_eq!(v.marked_text_range(window, cx), None);
    });
    assert_eq!(text(&view, cx), "a日本|");
}

#[gpui::test]
fn unmarking_ends_the_composition(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|");
    view.update_in(cx, |v, window, cx| {
        v.replace_and_mark_text_in_range(None, "k", None, window, cx);
        v.unmark_text(window, cx);
        assert_eq!(v.marked_text_range(window, cx), None);
        v.replace_and_mark_text_in_range(None, "x", None, window, cx);
        v.replace_text_in_range(None, "x", window, cx);
        v.run_command("undo", &nv_command::Args::none(), cx);
    });
    assert_eq!(text(&view, cx), "k|");
}

#[gpui::test]
fn input_handler_speaks_utf16(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "😀b|");
    view.update_in(cx, |v, window, cx| {
        let mut actual = None;
        assert_eq!(
            v.text_for_range(2..3, &mut actual, window, cx).as_deref(),
            Some("b")
        );
        assert_eq!(actual, Some(2..3));
        assert_eq!(
            v.selected_text_range(false, window, cx).map(|s| s.range),
            Some(3..3)
        );
        v.replace_text_in_range(Some(0..2), "x", window, cx);
    });
    assert_eq!(text(&view, cx), "x|b");
}

#[gpui::test]
fn ime_candidate_window_bounds_follow_the_text(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "ab\ncd|");
    view.update_in(cx, |v, window, cx| {
        let b = v
            .bounds_for_range(4..5, Default::default(), window, cx)
            .expect("row is laid out");
        assert_eq!(b.origin, point(px(TEXT_X + CHAR), px(ROW)));
        assert_eq!(b.size.height, px(ROW));
        assert_eq!(v.character_index_for_point(at(1, 1), window, cx), Some(4));
    });
}

#[gpui::test]
fn copy_and_paste_keep_multi_cursor_shape(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "«a|» «b|»\n1\n2");
    view.update(cx, |v, cx| v.copy(cx));
    let item = cx.read_from_clipboard().expect("copied");
    assert_eq!(item.text().as_deref(), Some("a\nb"));
    view.update(cx, |v, cx| {
        v.run_command("cursorBottom", &nv_command::Args::none(), cx);
        v.run_command(
            "editor.action.insertCursorAbove",
            &nv_command::Args::none(),
            cx,
        );
        v.paste(cx);
    });
    assert_eq!(text(&view, cx), "a b\n1a|\n2b|");
}

#[gpui::test]
fn foreign_clipboard_text_pastes_plainly(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|");
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("hi\r\nthere".into()));
    view.update(cx, |v, cx| v.paste(cx));
    assert_eq!(text(&view, cx), "hi\nthere|");
}

#[gpui::test]
fn pasting_without_text_on_the_clipboard_does_nothing(cx: &mut TestAppContext) {
    // VS Code's paste handler returns early when the clipboard has no text (a screenshot).
    let (view, cx) = open(cx, "a«bc|»d");
    let image = gpui::Image::from_bytes(gpui::ImageFormat::Png, vec![0x89, b'P', b'N', b'G']);
    cx.write_to_clipboard(gpui::ClipboardItem {
        entries: vec![gpui::ClipboardEntry::Image(image)],
    });
    view.update(cx, |v, cx| v.paste(cx));
    assert_eq!(text(&view, cx), "a«bc|»d");
}

#[gpui::test]
fn scrolling_alone_does_not_announce_a_change(cx: &mut TestAppContext) {
    let text: String = (0..200).map(|i| format!("{i}\n")).collect();
    let (view, cx) = open(cx, &format!("|{text}"));
    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &EditorEvent, _| {
            sink.borrow_mut().push(*ev)
        })
        .detach()
    });
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: at(1, 1),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-90.))),
        ..Default::default()
    });
    assert_eq!(view.read_with(cx, |v, _| v.editor().scroll_row()), 5.0);
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
    cx.simulate_input("x");
    assert_eq!(events.borrow().as_slice(), &[EditorEvent::Changed]);
}

#[gpui::test]
fn set_editor_replaces_the_text_and_announces_it(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|");
    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &EditorEvent, _| {
            sink.borrow_mut().push(*ev)
        })
        .detach()
    });
    view.update(cx, |v, cx| v.set_editor(editor("|loaded"), cx));
    assert_eq!(text(&view, cx), "|loaded");
    assert_eq!(events.borrow().as_slice(), &[EditorEvent::Changed]);
}

#[gpui::test]
fn a_replaced_editor_paints_its_own_first_line(cx: &mut TestAppContext) {
    // A painted empty placeholder and the loaded file both start at buffer version 0, so a
    // cache keyed without the editor would reuse the placeholder's empty row 0.
    let (view, cx) = open(cx, "|");
    view.update(cx, |v, cx| {
        v.set_editor(nv_editor::Editor::from_text("hello\nworld"), cx)
    });
    cx.run_until_parked();
    view.update_in(cx, |v, window, cx| {
        let b = v
            .bounds_for_range(0..5, Default::default(), window, cx)
            .expect("row 0 is laid out");
        assert_eq!(b.size.width, px(5.0 * CHAR));
        assert_eq!(v.character_index_for_point(at(0, 3), window, cx), Some(3));
    });
}

#[gpui::test]
fn blink_and_unchanged_frames_reuse_the_rows(cx: &mut TestAppContext) {
    // Spec §4: no per-frame String allocation. The rows (text, highlights, shaped lines) are
    // built again only when the text, the rows shown, the tab size or the style change.
    let (view, cx) = open(cx, &format!("|{}", "line\n".repeat(200)));
    let frame = |cx: &mut VisualTestContext| {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        view.read_with(cx, |v, _| v.row_builds())
    };
    let built = frame(cx);
    assert_eq!(frame(cx), built, "an unchanged frame");
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    assert!(!view.read_with(cx, |v, _| v.cursor_visible()));
    assert_eq!(frame(cx), built, "a blink frame");
    cx.simulate_input("x");
    assert_eq!(frame(cx), built + 1, "an edit");
    view.update(cx, |v, cx| v.update_editor(cx, |ed| ed.set_scroll_row(3.0)));
    assert_eq!(frame(cx), built + 2, "a scroll to other rows");
    view.update(cx, |v, cx| {
        v.set_style(EditorStyle::from_theme(&Theme::dark_2026()), cx)
    });
    assert_eq!(frame(cx), built + 3, "a style change");
}

#[gpui::test]
fn blink_frames_reuse_the_minimap(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &format!("|{}", "line\n".repeat(200)));
    let frame = |cx: &mut VisualTestContext| {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        view.read_with(cx, |v, _| v.minimap_builds())
    };
    let built = frame(cx);
    assert!(built > 0, "the minimap is on");
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    assert_eq!(frame(cx), built, "a blink frame");
    cx.simulate_input("x");
    assert_eq!(frame(cx), built + 1, "an edit");
}
