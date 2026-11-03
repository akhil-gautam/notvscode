//! EditorView in a test window. The test platform's text system advances every char by
//! 0.6 × 12px = 7.2px, so the gutter is 18 + round(3 × 7.2) + 26 = 66px wide and rows are 18px.
use gpui::{
    Entity, EntityInputHandler, Focusable, Modifiers, MouseButton, Pixels, Point, TestAppContext,
    VisualTestContext, point, px,
};
use nv_editor::testing::{editor, marked};
use nv_editor_view::{
    EditorEvent, EditorStyle, EditorView,
    plan::{Decorations, QuickDiffKind, QuickDiffMark, RectKind},
};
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
            sink.borrow_mut().push(ev.clone())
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

/// F3-m3: the live focus agrees with the cached flags while the window is inactive (gpui
/// blurs every view then, though `window.focus` still names the view).
#[gpui::test]
fn an_inactive_windows_editor_has_no_live_focus(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "a«b|»c");
    let live = |view: &Entity<EditorView>, cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            let mut ctx = ContextKeys::new();
            view.read(cx).write_context_in(window, cx, &mut ctx);
            (
                view.read(cx).contains_focus_in(window, cx),
                ctx.is_true("editorTextFocus"),
                ctx.is_true("editorHasSelection"),
            )
        })
    };
    assert_eq!(live(&view, cx), (true, true, true));
    cx.deactivate_window();
    cx.run_until_parked();
    assert!(
        !view.read_with(cx, |v, _| v.contains_focus()),
        "the cached flag"
    );
    assert_eq!(live(&view, cx), (false, false, false), "the live focus");
    assert!(!cx.update(|window, cx| view.read(cx).text_focused_in(window, cx)));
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
            sink.borrow_mut().push(ev.clone())
        })
        .detach()
    });
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: at(1, 1),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-90.))),
        ..Default::default()
    });
    assert_eq!(view.read_with(cx, |v, _| v.editor().scroll_row()), 5.0);
    // Only the lines on screen are reported, for features that ask about them.
    assert!(
        events.borrow().iter().all(|e| *e == EditorEvent::Scrolled),
        "{:?}",
        events.borrow()
    );
    events.borrow_mut().clear();
    cx.simulate_input("x");
    // (Typing reveals the cursor, which scrolls back: that is reported too.)
    let others: Vec<_> = events
        .borrow()
        .iter()
        .filter(|e| **e != EditorEvent::Scrolled)
        .cloned()
        .collect();
    assert_eq!(
        others.as_slice(),
        &[EditorEvent::Typed, EditorEvent::Changed],
        "typing says it was typed, then announces the change"
    );
}

#[gpui::test]
fn set_editor_replaces_the_text_and_announces_it(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|");
    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &EditorEvent, _| {
            sink.borrow_mut().push(ev.clone())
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
fn the_minimap_chars_follow_a_resize_that_keeps_its_width(cx: &mut TestAppContext) {
    // The minimap is capped at `maxColumn` (120) on a wide editor, so a narrower window
    // moves it without changing its width or its rows: the cached chars move with it.
    let (view, cx) = open(cx, &format!("|{}", "line\n".repeat(200)));
    let frame = |cx: &mut VisualTestContext| {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        view.read_with(cx, |v, _| {
            let mm = v
                .last_plan()
                .and_then(|p| p.minimap)
                .expect("the minimap is on");
            (mm, v.minimap_runs())
        })
    };
    let (wide, runs) = frame(cx);
    assert_eq!(wide.width, 120.0);
    // The minimap draws its first char 8 device pixels in: 4 CSS pixels at the test
    // window's scale factor of 2.
    assert_eq!(runs[0].x, wide.x + wide.geometry.gutter);
    cx.simulate_resize(gpui::size(px(1500.), px(1080.)));
    let (narrow, runs) = frame(cx);
    assert_eq!(narrow.width, 120.0, "still capped");
    assert_ne!(narrow.x, wide.x);
    assert_eq!(
        runs[0].x,
        narrow.x + narrow.geometry.gutter,
        "drawn where the minimap is now"
    );
    assert_eq!(runs.len(), 200);
}

#[gpui::test]
fn the_minimap_follows_the_window_scale_factor(cx: &mut TestAppContext) {
    // gpui's test window has a scale factor of 2.0.
    let (view, cx) = open(cx, &format!("|{}", "line\n".repeat(20)));
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let (mm, runs) = view.read_with(cx, |v, _| {
        (
            v.last_plan()
                .and_then(|p| p.minimap)
                .expect("the minimap is on"),
            v.minimap_runs(),
        )
    });
    let g = mm.geometry;
    assert_eq!(g.scale, 2);
    assert_eq!(g.device_line_height, 4);
    assert_eq!(g.row_pitch, 2.0);
    assert_eq!(g.char_width, 1.0);
    assert_eq!(g.gutter, 4.0);
    assert_eq!(runs[0].x, mm.x + 4.0);
}

#[gpui::test]
fn a_left_minimap_leaves_the_right_edge_to_the_scrollbar(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &format!("|{}", "line\n".repeat(200)));
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let right_text_x = view.read_with(cx, |v, _| v.last_plan().unwrap().text_x);
    let mut style = EditorStyle::from_theme(&Theme::dark_2026());
    style.minimap.as_mut().unwrap().side = nv_editor_view::minimap::MinimapSide::Left;
    view.update(cx, |v, cx| v.set_style(style, cx));
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let (mm, runs, text_x, width) = view.read_with(cx, |v, _| {
        (
            v.last_plan().and_then(|p| p.minimap).unwrap(),
            v.minimap_runs(),
            v.last_plan().unwrap().text_x,
            v.minimap_width(),
        )
    });
    assert_eq!(mm.x, 0.0);
    assert!(
        runs.iter().all(|r| r.x < width),
        "every char is inside the minimap"
    );
    assert_eq!(text_x, right_text_x + width);
}

#[gpui::test]
fn a_press_on_a_fill_minimap_drags_the_slider_from_its_centre(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &format!("|{}", "line\n".repeat(300)));
    let mut style = EditorStyle::from_theme(&Theme::dark_2026());
    style.minimap.as_mut().unwrap().size = nv_editor_view::minimap::MinimapSize::Fill;
    view.update(cx, |v, cx| v.set_style(style, cx));
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let (mm, bounds) = view.read_with(cx, |v, _| {
        (
            v.last_plan().and_then(|p| p.minimap).unwrap(),
            v.last_bounds().unwrap(),
        )
    });
    assert!(mm.geometry.height_is_editor_height);
    let press = |cx: &mut VisualTestContext, y: f32| {
        let at = gpui::point(bounds.origin.x + px(mm.x + 10.0), bounds.origin.y + px(y));
        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        view.read_with(cx, |v, _| v.editor().scroll_row())
    };
    // A press at the slider's centre (it is at the top): no scroll, and no revealing a line.
    assert_eq!(press(cx, mm.slider_height / 2.0), 0.0);
    assert!(press(cx, 200.0) > 0.0);
}

#[gpui::test]
fn a_scroll_step_builds_only_the_minimap_rows_it_brings_in(cx: &mut TestAppContext) {
    // 1000 rows do not fit the minimap, so its rows scroll under the slider: one row of
    // scrolling shows at most a row more at either end.
    let text: String = (0..1000).map(|i| format!("let x{i} = {i};\n")).collect();
    let (view, cx) = open(cx, &format!("|{text}"));
    let frame = |cx: &mut VisualTestContext| {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        view.read_with(cx, |v, _| v.minimap_rows_built())
    };
    let first = frame(cx);
    assert!(first > 500, "the whole minimap at first: {first}");
    let mut built = first;
    for row in 1..=60 {
        view.update(cx, |v, cx| {
            v.update_editor(cx, |ed| ed.set_scroll_row(row as f32))
        });
        let now = frame(cx);
        assert!(
            now - built <= 2,
            "scroll to {row} built {} rows",
            now - built
        );
        built = now;
    }
    // The rows now drawn are the ones row 60 shows.
    let (start, runs) = view.read_with(cx, |v, _| {
        let mm = v.last_plan().and_then(|p| p.minimap).unwrap();
        (mm.start_row, v.minimap_runs())
    });
    assert!(start > 0);
    let first_row: Vec<f32> = runs.iter().filter(|r| r.y == 0.0).map(|r| r.w).collect();
    let digits = start.to_string().len() as f32;
    assert_eq!(
        first_row,
        [3.0, 1.0 + digits, 1.0, digits + 1.0],
        "row {start}"
    );
    cx.simulate_input("x");
    assert_eq!(frame(cx) - built, first, "an edit builds them all again");
}

#[gpui::test]
fn the_minimap_slider_shows_on_hover_and_drags_the_scroll(cx: &mut TestAppContext) {
    use gpui::{CursorStyle, Modifiers, MouseButton};
    let (view, cx) = open(cx, &format!("|{}", "line\n".repeat(1000)));
    let mm = view.read_with(cx, |v, _| v.last_plan().and_then(|p| p.minimap).unwrap());
    // 1080px of 18px rows: a 60-row viewport, a 120px slider over 960px of travel, and 1001
    // rows (the last one empty) to scroll through.
    assert!(!mm.fits);
    assert_eq!((mm.slider_top, mm.slider_height), (0.0, 120.0));
    let x = px(mm.x + 20.0);
    let text = point(px(300.), px(300.));
    assert_eq!(
        view.read_with(cx, |v, _| v.cursor_style_at(point(x, px(500.)))),
        CursorStyle::Arrow
    );
    assert_eq!(
        view.read_with(cx, |v, _| v.cursor_style_at(text)),
        CursorStyle::IBeam
    );
    let slider = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.minimap_slider_color());
    let style = view.read_with(cx, |v, _| v.style().minimap.clone().unwrap());
    cx.simulate_mouse_move(text, None, Modifiers::default());
    assert_eq!(slider(cx), None, "mouseover only");
    // Over the minimap but off the slider: its plain colour (`.minimap-slider:hover` is the
    // hover one); over the slider itself: the hover colour.
    cx.simulate_mouse_move(point(x, px(500.)), None, Modifiers::default());
    assert_eq!(slider(cx), Some(style.slider));
    cx.simulate_mouse_move(point(x, px(60.)), None, Modifiers::default());
    assert_eq!(slider(cx), Some(style.slider_hover));
    // Grab the slider 60px down and drag it 480px: half of its travel.
    cx.simulate_mouse_down(point(x, px(60.)), MouseButton::Left, Modifiers::default());
    assert_eq!(slider(cx), Some(style.slider_active));
    let scroll = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.editor().scroll_row());
    assert_eq!(scroll(cx), 0.0, "a press on the slider does not jump");
    // Anywhere in the window, even over the text.
    cx.simulate_mouse_move(
        point(px(300.), px(540.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    assert_eq!(scroll(cx), 480.0 / 960.0 * 1000.0);
    cx.simulate_mouse_up(
        point(px(300.), px(540.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    cx.simulate_mouse_move(point(px(300.), px(900.)), None, Modifiers::default());
    assert_eq!(scroll(cx), 480.0 / 960.0 * 1000.0, "the drag ended");
    assert_eq!(slider(cx), None);
    let cursor = view.read_with(cx, |v, _| v.editor().selections().primary().head);
    assert_eq!(cursor, 0, "the cursor stays");
}

#[gpui::test]
fn new_diagnostics_repaint_and_shape_their_rows_again(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|let old = 1;\nnext");
    let frame = |cx: &mut VisualTestContext| {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        view.read_with(cx, |v, _| v.row_builds())
    };
    let built = frame(cx);
    let deprecated = nv_editor::Diagnostic {
        range: 4..7,
        severity: nv_editor::Severity::Warning,
        unnecessary: false,
        deprecated: true,
    };
    let hint = nv_editor::Diagnostic {
        range: 0..3,
        severity: nv_editor::Severity::Hint,
        unnecessary: false,
        deprecated: false,
    };
    view.update(cx, |v, cx| v.set_diagnostics(&[deprecated, hint], cx));
    assert_eq!(frame(cx), built + 1, "struck-through text is shaped again");
    assert_eq!(frame(cx), built + 1, "and kept");
    view.update(cx, |v, cx| v.set_diagnostics(&[], cx));
    assert_eq!(frame(cx), built + 2);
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

/// Focus moving into the find widget is not a change of the text: only the context keys
/// move, and hosts (status bar, dirty dot, auto save) are not told the editor changed.
#[gpui::test]
fn focusing_the_find_widget_does_not_say_the_editor_changed(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "a|b");
    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &EditorEvent, _| {
            sink.borrow_mut().push(ev.clone())
        })
        .detach()
    });
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.run_command("actions.find", &nv_command::Args::none(), cx);
            v.sync_find_widget(window, cx);
        });
    });
    cx.run_until_parked();
    let mut ctx = ContextKeys::new();
    view.read_with(cx, |v, _| v.write_context(&mut ctx));
    assert!(
        ctx.is_true("findInputFocussed"),
        "the find input has the focus"
    );
    assert!(
        !events.borrow().contains(&EditorEvent::Changed),
        "{:?}",
        events.borrow()
    );
    assert!(events.borrow().contains(&EditorEvent::WidgetFocusMoved));
}

#[gpui::test]
fn decorations_reach_the_painted_plan(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "a|\nb");
    let marks = |view: &Entity<EditorView>, cx: &mut VisualTestContext| {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        view.read_with(cx, |v, _| {
            v.last_plan()
                .expect("painted")
                .rects
                .iter()
                .filter(|r| matches!(r.kind, RectKind::QuickDiff { .. }))
                .map(|r| (r.x, r.y))
                .collect::<Vec<_>>()
        })
    };
    assert!(marks(&view, cx).is_empty());
    view.update(cx, |v, cx| {
        v.set_decorations(
            Decorations {
                marks: vec![QuickDiffMark {
                    kind: QuickDiffKind::Modified,
                    rows: 1..2,
                    secondary: false,
                }],
                ..Decorations::default()
            },
            cx,
        )
    });
    assert_eq!(marks(&view, cx), [(45.0, ROW)]);
}

/// Cmd+E on a multi-line selection seeds the real multi-line search string; the find input is one
/// line and shows it folded, and the folded text is not an edit of the search.
#[gpui::test]
fn find_with_a_multi_line_selection_keeps_the_line_breaks(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "«one\ntwo»\nx one\ntwo");
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.run_command("actions.findWithSelection", &nv_command::Args::none(), cx);
            v.sync_find_widget(window, cx);
        });
    });
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.editor().find_state().search, "one\ntwo");
    });
}

/// With a multi-line search active the box shows it folded; a command that syncs the widget
/// again must leave the box (its caret, its undo history) alone.
#[gpui::test]
fn syncing_the_widget_does_not_reset_a_box_that_shows_the_folded_search(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "«one\ntwo»\nx one\ntwo");
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.run_command("actions.findWithSelection", &nv_command::Args::none(), cx);
            v.sync_find_widget(window, cx);
        });
    });
    cx.run_until_parked();
    let input = view.read_with(cx, |v, _| v.find_input_for_test());
    cx.update(|_, cx| input.update(cx, |i, cx| i.select_range(1..1, cx)));
    cx.update(|window, cx| view.update(cx, |v, cx| v.sync_find_widget(window, cx)));
    cx.run_until_parked();
    assert_eq!(input.read_with(cx, |i, _| i.selected_range()), 1..1);
    assert_eq!(input.read_with(cx, |i, _| i.text().to_string()), "one two");
}
