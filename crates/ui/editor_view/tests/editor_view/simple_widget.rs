//! A simple widget (VS Code `isSimpleWidget`, the Source Control input): its line decorations
//! lane, no scrollbars or overview ruler, no zoom and no find widget, and what a host sizing
//! it to its content reads (the content rows, their change event, the first and last view
//! positions).
use gpui::{
    BorrowAppContext, Entity, Focusable, Modifiers, ScrollDelta, ScrollWheelEvent, TestAppContext,
    VisualTestContext, point, px, size,
};
use nv_command::Args;
use nv_editor::{EditorOptions, testing::editor_with};
use nv_editor_view::{
    EditorEvent, EditorStyle, EditorView, SimpleWidget, plan::RectKind, zoom::EditorZoom,
};
use nv_settings::WordWrap;
use nv_text::{SelRange, Selections};
use nv_theme::Theme;
use std::{cell::Cell, rc::Rc};

fn style(simple: bool) -> EditorStyle {
    let base = EditorStyle::from_theme(&Theme::dark_2026());
    EditorStyle {
        minimap: None,
        word_wrap: WordWrap::On,
        font_size: px(13.),
        line_height: px(20.),
        display: nv_settings::DisplaySettings {
            line_numbers: nv_settings::LineNumbers::Off,
            folding: false,
            scroll_beyond_last_line: false,
            ..base.display.clone()
        },
        folding: false,
        glyph_margin: false,
        simple: simple.then_some(SimpleWidget {
            line_decorations_width: 6.,
        }),
        ..base
    }
}

fn open<'a>(
    cx: &'a mut TestAppContext,
    text: &str,
    simple: bool,
) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    let text = text.to_string();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        EditorView::new(
            editor_with(&text, None, EditorOptions::default()),
            style(simple),
            window,
            cx,
        )
    });
    let handle = view.read_with(cx, |v, cx| v.focus_handle(cx));
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&handle, cx);
    });
    cx.run_until_parked();
    (view, cx)
}

fn repaint(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

#[gpui::test]
fn the_text_starts_after_the_widgets_decorations_lane(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|abc", true);
    repaint(cx);
    let text_x = view.read_with(cx, |v, _| v.last_plan().unwrap().text_x);
    assert_eq!(text_x, 6.0);
}

#[gpui::test]
fn a_text_editor_without_a_gutter_keeps_the_default_decorations_lane(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|abc", false);
    repaint(cx);
    assert_eq!(
        view.read_with(cx, |v, _| v.last_plan().unwrap().text_x),
        10.0
    );
}

#[gpui::test]
fn a_simple_widget_draws_no_scrollbars_or_overview_ruler_but_scrolls(cx: &mut TestAppContext) {
    let text = format!("|{}", "line\n".repeat(200));
    let (view, cx) = open(cx, &text, true);
    repaint(cx);
    let (sliders, overview) = view.read_with(cx, |v, _| {
        let plan = v.last_plan().unwrap();
        let sliders = plan
            .rects
            .iter()
            .filter(|r| {
                matches!(
                    r.kind,
                    RectKind::ScrollbarThumb | RectKind::HorizontalScrollbarThumb
                )
            })
            .count();
        (sliders, plan.overview.is_some())
    });
    assert_eq!(sliders, 0);
    assert!(!overview);
    // The wheel still scrolls the content.
    let bounds = view.read_with(cx, |v, _| v.last_bounds().unwrap());
    cx.simulate_event(ScrollWheelEvent {
        position: bounds.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-60.))),
        modifiers: Modifiers::none(),
        ..Default::default()
    });
    repaint(cx);
    assert!(view.read_with(cx, |v, _| v.scroll_position().0) > 0.0);
}

#[gpui::test]
fn a_text_editor_still_draws_its_scrollbar(cx: &mut TestAppContext) {
    let text = format!("|{}", "line\n".repeat(200));
    let (view, cx) = open(cx, &text, false);
    repaint(cx);
    let sliders = view.read_with(cx, |v, _| {
        v.last_plan()
            .unwrap()
            .rects
            .iter()
            .filter(|r| r.kind == RectKind::ScrollbarThumb)
            .count()
    });
    assert_eq!(sliders, 1);
}

#[gpui::test]
fn the_editor_zoom_does_not_size_a_simple_widget(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|abc", true);
    cx.update(|_, cx| {
        cx.default_global::<EditorZoom>();
        cx.update_global::<EditorZoom, _>(|z, _| z.set(3.0));
    });
    repaint(cx);
    let (font, line) = view.read_with(cx, |v, cx| v.effective_font(cx));
    assert_eq!((font, line), (px(13.), px(20.)));
}

#[gpui::test]
fn find_commands_do_nothing_in_a_simple_widget(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|abc abc", true);
    view.update(cx, |v, cx| {
        assert!(v.run_command("actions.find", &Args::none(), cx));
    });
    repaint(cx);
    assert!(!view.read_with(cx, |v, _| v.editor().find_state().revealed));
}

#[gpui::test]
fn content_rows_count_wrapped_rows_and_their_change_is_announced(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|short", true);
    repaint(cx);
    assert_eq!(view.read_with(cx, |v, _| v.content_rows()), 1);
    let heard = Rc::new(Cell::new(0));
    let h = heard.clone();
    let sub = cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &EditorEvent, _| {
            if *ev == EditorEvent::ContentHeightChanged {
                h.set(h.get() + 1);
            }
        })
    });
    std::mem::forget(sub);
    // Two lines: two rows, at once (the edit updates the display map).
    view.update(cx, |v, cx| {
        v.run_command("type", &Args(serde_json::json!({ "text": "\nb" })), cx);
    });
    assert_eq!(view.read_with(cx, |v, _| v.content_rows()), 2);
    repaint(cx);
    assert!(heard.get() >= 1);
    // A narrow window wraps a long line: the rows grow without an edit, and the next frame
    // announces it.
    view.update(cx, |v, cx| {
        v.run_command(
            "type",
            &Args(serde_json::json!({ "text": " word".repeat(40) })),
            cx,
        );
    });
    repaint(cx);
    let wide = view.read_with(cx, |v, _| v.content_rows());
    let seen = heard.get();
    cx.simulate_resize(size(px(200.), px(400.)));
    repaint(cx);
    let narrow = view.read_with(cx, |v, _| v.content_rows());
    assert!(narrow > wide, "{narrow} > {wide}");
    assert!(heard.get() > seen);
}

#[gpui::test]
fn the_first_and_last_view_positions(cx: &mut TestAppContext) {
    // An empty widget is at both.
    let (view, cx) = open(cx, "|", true);
    assert_eq!(
        view.read_with(cx, |v, _| v.cursor_at_view_edges()),
        (true, true)
    );
    let set = |view: &Entity<EditorView>, cx: &mut VisualTestContext, at: usize| {
        view.update(cx, |v, cx| {
            v.update_editor(cx, |e| {
                e.set_selections(Selections::single(SelRange::cursor(at)))
            })
        });
    };
    view.update(cx, |v, cx| {
        v.run_command("type", &Args(serde_json::json!({ "text": "ab\ncd" })), cx);
    });
    // The end of the text: last, not first.
    assert_eq!(
        view.read_with(cx, |v, _| v.cursor_at_view_edges()),
        (false, true)
    );
    set(&view, cx, 0);
    assert_eq!(
        view.read_with(cx, |v, _| v.cursor_at_view_edges()),
        (true, false)
    );
    set(&view, cx, 3);
    assert_eq!(
        view.read_with(cx, |v, _| v.cursor_at_view_edges()),
        (false, false)
    );
    // The start of a wrapped continuation row is not the first position.
    cx.simulate_resize(size(px(160.), px(400.)));
    view.update(cx, |v, cx| {
        v.update_editor(cx, |e| {
            e.set_selections(Selections::single(SelRange::cursor(0)));
        });
        v.run_command(
            "type",
            &Args(serde_json::json!({ "text": "word ".repeat(20) })),
            cx,
        );
    });
    repaint(cx);
    let second_row = view.read_with(cx, |v, _| {
        let e = v.editor();
        assert!(e.display_row_count() > 2);
        e.display_map().row_range(&e.rope(), 1).start
    });
    set(&view, cx, second_row);
    assert_eq!(
        view.read_with(cx, |v, _| v.cursor_at_view_edges()),
        (false, false)
    );
}

/// A scrolling parent with the editor at its top, 24 px tall (as the Source Control list
/// holds its input).
struct Host {
    editor: Entity<EditorView>,
    scroll: gpui::ScrollHandle,
}

impl gpui::Render for Host {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{InteractiveElement, ParentElement, StatefulInteractiveElement, Styled};
        gpui::div()
            .id("host")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(
                gpui::div()
                    .h(px(24.))
                    .w(px(300.))
                    .child(self.editor.clone()),
            )
            .child(gpui::div().h(px(5000.)).w(px(10.)))
    }
}

/// After a wheel down over the editor: (the editor's scroll row, the parent's scroll y).
fn wheel_in_host(cx: &mut TestAppContext, text: &str, simple: bool) -> (f32, f32) {
    let text = text.to_string();
    let (host, cx) = cx.add_window_view(move |window, cx| {
        let editor = gpui::AppContext::new(cx, |cx| {
            EditorView::new(
                editor_with(&text, None, EditorOptions::default()),
                style(simple),
                window,
                cx,
            )
        });
        Host {
            editor,
            scroll: gpui::ScrollHandle::new(),
        }
    });
    repaint(cx);
    let editor = host.read_with(cx, |h, _| h.editor.clone());
    let bounds = editor.read_with(cx, |v, _| v.last_bounds().unwrap());
    cx.simulate_event(ScrollWheelEvent {
        position: bounds.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-60.))),
        modifiers: Modifiers::none(),
        ..Default::default()
    });
    repaint(cx);
    let row = editor.read_with(cx, |v, _| v.scroll_position().0);
    let parent = host.read_with(cx, |h, _| -f32::from(h.scroll.offset().y));
    (row, parent)
}

#[gpui::test]
fn a_wheel_the_one_line_widget_cannot_use_scrolls_its_parent(cx: &mut TestAppContext) {
    let (row, parent) = wheel_in_host(cx, "|one line", true);
    assert_eq!(row, 0.0);
    assert!(parent > 0.0, "the parent scrolled: {parent}");
}

#[gpui::test]
fn a_wheel_the_widget_uses_stays_in_it(cx: &mut TestAppContext) {
    let (row, parent) = wheel_in_host(cx, &format!("|{}", "line\n".repeat(20)), true);
    assert!(row > 0.0, "the widget scrolled: {row}");
    assert_eq!(parent, 0.0, "the parent did not");
}

#[gpui::test]
fn a_text_editor_keeps_every_wheel(cx: &mut TestAppContext) {
    let (row, parent) = wheel_in_host(cx, "|one line", false);
    assert_eq!((row, parent), (0.0, 0.0), "alwaysConsumeMouseWheel");
}
