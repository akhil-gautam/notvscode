//! The minimap's behaviour: autohide, the slider's visibility and the shadow.
use gpui::{
    Entity, Focusable, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext,
    point, px,
};
use nv_editor::testing::editor;
use nv_editor_view::minimap::{MinimapAutohide, MinimapSide};
use nv_editor_view::{EditorStyle, EditorView};
use nv_theme::Theme;
use std::time::Duration;

fn style(autohide: MinimapAutohide) -> EditorStyle {
    let mut style = EditorStyle::from_theme(&Theme::dark_2026());
    style.minimap.as_mut().unwrap().autohide = autohide;
    style
}

fn open<'a>(
    cx: &'a mut TestAppContext,
    text: &str,
    style: EditorStyle,
) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    let text = text.to_string();
    let (view, cx) =
        cx.add_window_view(move |window, cx| EditorView::new(editor(&text), style, window, cx));
    let handle = view.read_with(cx, |v, cx| v.focus_handle(cx));
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&handle, cx);
    });
    cx.run_until_parked();
    (view, cx)
}

fn lines(n: usize) -> String {
    format!("|{}", "line\n".repeat(n))
}

fn wait(cx: &mut VisualTestContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
}

fn frame(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

fn away() -> Point<Pixels> {
    point(px(-20.), px(-20.))
}

fn move_to(cx: &mut VisualTestContext, p: Point<Pixels>) {
    cx.simulate_mouse_move(p, None, Modifiers::default());
    cx.run_until_parked();
}

/// The window point at the middle of the minimap.
fn minimap_point(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> Point<Pixels> {
    view.read_with(cx, |v, _| {
        let mm = v.last_plan().and_then(|p| p.minimap).expect("minimap");
        let b = v.last_bounds().expect("bounds");
        point(
            b.origin.x + px(mm.x + mm.width / 2.0),
            b.origin.y + b.size.height / 2.0,
        )
    })
}

fn visible(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> bool {
    view.read_with(cx, |v, _| v.minimap_visible())
}

fn scroll_to(view: &Entity<EditorView>, cx: &mut VisualTestContext, row: f32) {
    view.update(cx, |v, cx| v.set_scroll_position((row, 0.0), cx));
    frame(cx);
}

#[gpui::test]
fn autohide_none_always_paints_the_minimap(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &lines(300), style(MinimapAutohide::None));
    move_to(cx, away());
    assert!(visible(&view, cx));
    assert!(!view.read_with(cx, |v, _| v.minimap_runs()).is_empty());
}

#[gpui::test]
fn autohide_mouseover_paints_the_minimap_only_under_the_pointer(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &lines(300), style(MinimapAutohide::Mouseover));
    let shown_width = view.read_with(cx, |v, _| v.minimap_width());
    move_to(cx, away());
    frame(cx);
    assert!(!visible(&view, cx));
    assert!(view.read_with(cx, |v, _| v.minimap_runs()).is_empty());
    view.read_with(cx, |v, _| {
        let plan = v.last_plan().unwrap();
        assert_eq!(plan.minimap.map(|m| m.width), Some(shown_width));
        assert_eq!(v.minimap_width(), shown_width);
    });
    let at = minimap_point(&view, cx);
    move_to(cx, at);
    frame(cx);
    assert!(visible(&view, cx));
    assert!(!view.read_with(cx, |v, _| v.minimap_runs()).is_empty());
    // A press there scrolls: a hidden `mouseover` minimap keeps its pointer events.
    move_to(cx, away());
    assert!(!visible(&view, cx), "away again hides it at once");
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    assert!(view.read_with(cx, |v, _| v.editor().scroll_row()) > 0.0);
}

#[gpui::test]
fn autohide_scroll_shows_the_minimap_for_500ms_after_a_scroll(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &lines(300), style(MinimapAutohide::Scroll));
    move_to(cx, away());
    assert!(!visible(&view, cx));
    scroll_to(&view, cx, 5.0);
    assert!(visible(&view, cx));
    wait(cx, 499);
    assert!(visible(&view, cx), "499 ms");
    wait(cx, 1);
    assert!(!visible(&view, cx), "500 ms");
    // A second scroll at 300 ms restarts the 500 ms.
    scroll_to(&view, cx, 10.0);
    wait(cx, 300);
    scroll_to(&view, cx, 15.0);
    wait(cx, 499);
    assert!(visible(&view, cx), "799 ms");
    wait(cx, 1);
    assert!(!visible(&view, cx), "800 ms");
}

#[gpui::test]
fn autohide_scroll_waits_for_the_pointer_to_leave(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &lines(300), style(MinimapAutohide::Scroll));
    move_to(cx, away());
    scroll_to(&view, cx, 5.0);
    wait(cx, 100);
    let at = minimap_point(&view, cx);
    move_to(cx, at);
    wait(cx, 500);
    assert!(visible(&view, cx), "600 ms: the timer saw the pointer");
    move_to(cx, away());
    wait(cx, 399);
    assert!(visible(&view, cx), "999 ms");
    wait(cx, 1);
    assert!(!visible(&view, cx), "1000 ms");
}

#[gpui::test]
fn a_hidden_scroll_minimap_takes_no_clicks(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &lines(300), style(MinimapAutohide::Scroll));
    move_to(cx, away());
    let at = minimap_point(&view, cx);
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    assert!(!view.read_with(cx, |v, _| v.minimap_dragging()));
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
    scroll_to(&view, cx, 5.0);
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    assert!(view.read_with(cx, |v, _| v.minimap_dragging()));
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
}

#[gpui::test]
fn typing_does_not_show_a_scroll_autohide_minimap_unless_the_view_scrolls(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &lines(300), style(MinimapAutohide::Scroll));
    move_to(cx, away());
    cx.simulate_input("x");
    frame(cx);
    assert!(!visible(&view, cx), "a character changes neither");
    cx.simulate_input("\n");
    frame(cx);
    assert!(visible(&view, cx), "a new line changes the scroll height");
}

fn always() -> EditorStyle {
    let mut s = style(MinimapAutohide::None);
    s.minimap.as_mut().unwrap().show_slider_always = true;
    s
}

#[gpui::test]
fn the_slider_is_hidden_when_the_document_cannot_scroll(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|a\nb", always());
    assert_eq!(view.read_with(cx, |v, _| v.minimap_slider_color()), None);
}

#[gpui::test]
fn the_slider_shows_when_the_document_can_scroll(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &lines(100), always());
    assert!(
        view.read_with(cx, |v, _| v.minimap_slider_color())
            .is_some()
    );
}

#[gpui::test]
fn the_slider_takes_the_hover_colour_only_under_the_pointer(cx: &mut TestAppContext) {
    // `.minimap-slider:hover{minimapSlider.hoverBackground}`: elsewhere over the minimap the
    // slider has its plain colour.
    let (view, cx) = open(cx, &lines(300), always());
    let (mm, origin) = view.read_with(cx, |v, _| {
        (
            v.last_plan().and_then(|p| p.minimap).expect("minimap"),
            v.last_bounds().expect("bounds").origin,
        )
    });
    assert!(mm.slider_height + 40.0 < 400.0, "{}", mm.slider_height);
    let style = view.read_with(cx, |v, _| v.style().minimap.clone().unwrap());
    let x = origin.x + px(mm.x + mm.width / 2.0);
    let on = point(x, origin.y + px(mm.slider_top + mm.slider_height / 2.0));
    let off = point(x, origin.y + px(mm.slider_top + mm.slider_height + 20.0));
    move_to(cx, off);
    frame(cx);
    assert_eq!(
        view.read_with(cx, |v, _| v.minimap_slider_color()),
        Some(style.slider)
    );
    move_to(cx, on);
    frame(cx);
    assert_eq!(
        view.read_with(cx, |v, _| v.minimap_slider_color()),
        Some(style.slider_hover)
    );
}

#[gpui::test]
fn the_shadow_shows_while_the_text_can_scroll_under_the_minimap(cx: &mut TestAppContext) {
    let (view, cx) = open(
        cx,
        &format!("|{}\nshort\n", "x".repeat(600)),
        style(MinimapAutohide::None),
    );
    let at = |cx: &mut VisualTestContext, x: f32| {
        view.update(cx, |v, cx| v.set_scroll_position((0.0, x), cx));
        frame(cx);
        view.read_with(cx, |v, _| v.minimap_shadow_visible())
    };
    let max = view.read_with(cx, |v, _| v.max_scroll_x());
    assert!(max > 0.0);
    assert!(at(cx, 0.0));
    assert!(at(cx, max - 1.0));
    assert!(!at(cx, max));
}

#[gpui::test]
fn a_hidden_autohide_minimap_has_no_shadow(cx: &mut TestAppContext) {
    // The shadow is a child of the minimap's node, which gets `opacity: 0` with it.
    let (view, cx) = open(
        cx,
        &format!("|{}\nshort\n", "x".repeat(600)),
        style(MinimapAutohide::Mouseover),
    );
    move_to(cx, away());
    frame(cx);
    assert!(!visible(&view, cx));
    assert!(!view.read_with(cx, |v, _| v.minimap_shadow_visible()));
    let at = minimap_point(&view, cx);
    move_to(cx, at);
    frame(cx);
    assert!(view.read_with(cx, |v, _| v.minimap_shadow_visible()));
}

#[gpui::test]
fn a_short_document_has_no_shadow(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|short\n", style(MinimapAutohide::None));
    assert!(!view.read_with(cx, |v, _| v.minimap_shadow_visible()));
}

#[gpui::test]
fn a_left_minimap_has_no_shadow(cx: &mut TestAppContext) {
    let mut s = style(MinimapAutohide::None);
    s.minimap.as_mut().unwrap().side = MinimapSide::Left;
    let (view, cx) = open(cx, &format!("|{}\n", "x".repeat(600)), s);
    let max = view.read_with(cx, |v, _| v.max_scroll_x());
    assert!(max > 0.0);
    for x in [0.0, max - 1.0, max] {
        view.update(cx, |v, cx| v.set_scroll_position((0.0, x), cx));
        frame(cx);
        assert!(!view.read_with(cx, |v, _| v.minimap_shadow_visible()));
    }
}

#[gpui::test]
fn a_right_click_on_the_scrollbar_or_the_minimap_asks_for_the_scrollbar_menu(
    cx: &mut TestAppContext,
) {
    use nv_editor_view::EditorEvent;
    let (view, cx) = open(
        cx,
        &format!("|{}", format!("{}\n", "x".repeat(400)).repeat(300)),
        style(MinimapAutohide::None),
    );
    let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = events.clone();
    let _sub = cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &EditorEvent, _| {
            if matches!(
                ev,
                EditorEvent::ContextMenu(_) | EditorEvent::ScrollbarContextMenu(_)
            ) {
                sink.borrow_mut().push(ev.clone());
            }
        })
    });
    let (origin, width, height) = view.read_with(cx, |v, _| {
        let b = v.last_bounds().unwrap();
        (b.origin, b.size.width, b.size.height)
    });
    let head = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| v.editor().selections().primary().head)
    };
    let before = head(cx);
    let click = |cx: &mut VisualTestContext, p: Point<Pixels>| {
        events.borrow_mut().clear();
        cx.simulate_mouse_down(p, MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(p, MouseButton::Right, Modifiers::default());
        cx.run_until_parked();
        events.borrow().clone()
    };
    let vertical = point(origin.x + width - px(5.), origin.y + px(200.));
    let minimap = minimap_point(&view, cx);
    let horizontal = point(origin.x + px(300.), origin.y + height - px(4.));
    for p in [vertical, minimap, horizontal] {
        assert_eq!(
            click(cx, p),
            [EditorEvent::ScrollbarContextMenu(p)],
            "{p:?}"
        );
        assert_eq!(head(cx), before, "the cursor does not move");
    }
    let text = point(origin.x + px(300.), origin.y + px(100.));
    assert_eq!(click(cx, text), [EditorEvent::ContextMenu(text)]);
}

#[gpui::test]
fn the_minimap_takes_new_colours_once_the_text_rests(cx: &mut TestAppContext) {
    let body = "fn a() { let b = 1; }\n".repeat(40);
    let ed = nv_editor::testing::editor_with(
        &format!("|{body}"),
        Some("rust"),
        nv_editor::EditorOptions::default(),
    );
    let (view, cx) = cx.add_window_view(move |window, cx| {
        EditorView::new(ed, style(MinimapAutohide::None), window, cx)
    });
    cx.run_until_parked();
    frame(cx);
    // The rows below the first, which the edit does not touch.
    let below = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| {
            let runs = v.minimap_runs();
            let top = runs.iter().map(|r| r.y).fold(f32::MAX, f32::min);
            runs.into_iter().filter(|r| r.y > top).collect::<Vec<_>>()
        })
    };
    let code = below(cx);
    assert!(!code.is_empty());
    // Everything after it is a comment now; its text is the same.
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            let edit = nv_editor::TextEdit {
                range: 0..0,
                new_text: "/*".into(),
            };
            ed.apply_edits(&[edit]).unwrap();
        });
    });
    frame(cx);
    assert_eq!(below(cx), code, "the old colours while typing");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(60));
    cx.run_until_parked();
    frame(cx);
    assert_ne!(below(cx), code, "the comment's colour after the pause");
}

#[gpui::test]
fn a_fold_without_an_edit_refreshes_the_minimap_rows(cx: &mut TestAppContext) {
    // Plenty of rows, so the minimap shows the same row range before and after the fold: only
    // what is on those rows changes.
    let tail: String = (0..2000).map(|i| format!("let v{i} = {i};\n")).collect();
    let mut ed = nv_editor::testing::editor_with(
        &format!("|fn a() {{\n    one\n    two\n    three\n}}\n{tail}"),
        None,
        nv_editor::EditorOptions::default(),
    );
    ed.refresh_folding();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        EditorView::new(ed, style(MinimapAutohide::None), window, cx)
    });
    cx.run_until_parked();
    frame(cx);
    let runs = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.minimap_runs());
    let open = runs(cx);
    let version = view.read_with(cx, |v, _| v.editor().version());
    view.update(cx, |v, cx| v.update_editor(cx, |ed| ed.fold_toggle(&[0])));
    frame(cx);
    assert_eq!(view.read_with(cx, |v, _| v.editor().version()), version);
    assert_ne!(runs(cx), open, "the folded rows are gone from the minimap");
}

#[gpui::test]
fn the_pointer_over_a_left_minimap_is_not_over_the_gutter(cx: &mut TestAppContext) {
    // The minimap's columns are left of the gutter with `side: left`; the controls expand
    // (`mouseover`) only over the gutter itself.
    let mut style = style(MinimapAutohide::None);
    style.minimap.as_mut().unwrap().side = MinimapSide::Left;
    style.display.show_folding_controls = nv_settings::ShowFoldingControls::Mouseover;
    let body = "fn a() {\n    b();\n}\n".repeat(40);
    let (view, cx) = open(cx, &format!("|{body}"), style);
    let marks = |view: &Entity<EditorView>, cx: &mut VisualTestContext| {
        frame(cx);
        view.read_with(cx, |v, _| {
            v.last_plan()
                .expect("painted")
                .fold_marks
                .iter()
                .filter(|m| m.visible)
                .count()
        })
    };
    let over_minimap = minimap_point(&view, cx);
    move_to(cx, over_minimap);
    assert_eq!(marks(&view, cx), 0, "only the expanded ones show over it");
    // Just right of the minimap is the gutter.
    let gutter = view.read_with(cx, |v, _| {
        let mm = v.last_plan().and_then(|p| p.minimap).expect("minimap");
        let b = v.last_bounds().expect("bounds");
        point(
            b.origin.x + px(mm.x + mm.width + 10.0),
            b.origin.y + px(5.0),
        )
    });
    move_to(cx, gutter);
    assert!(marks(&view, cx) > 0, "over the gutter they all show");
}

fn overlay_builds(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> usize {
    view.read_with(cx, |v, _| v.minimap_overlay_builds())
}

#[gpui::test]
fn a_hidden_minimap_builds_no_tints_and_a_shown_one_builds_them_once_per_change(
    cx: &mut TestAppContext,
) {
    let (view, cx) = open(cx, &lines(300), style(MinimapAutohide::Mouseover));
    move_to(cx, away());
    for _ in 0..3 {
        frame(cx);
    }
    assert!(!visible(&view, cx));
    assert_eq!(
        overlay_builds(&view, cx),
        0,
        "nothing is built while hidden"
    );
    // The pointer over it shows it: built once, however many frames follow.
    let at = minimap_point(&view, cx);
    move_to(cx, at);
    frame(cx);
    let first = overlay_builds(&view, cx);
    assert_eq!(first, 1);
    frame(cx);
    frame(cx);
    assert_eq!(overlay_builds(&view, cx), first);
    // A selection changes what it paints over the characters.
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            ed.set_selections(nv_text::Selections::single(nv_text::SelRange::new(0, 4)))
        })
    });
    frame(cx);
    assert_eq!(overlay_builds(&view, cx), first + 1);
    frame(cx);
    assert_eq!(overlay_builds(&view, cx), first + 1);
}
