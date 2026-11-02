//! View zones in the RenderPlan and zone widgets in an EditorView (7.2px chars, 18px rows,
//! text from x 66).
use gpui::{
    Context, Entity, EntityInputHandler, Focusable, IntoElement, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, Pixels, Point, Render, ScrollDelta, ScrollWheelEvent,
    TestAppContext, VisualTestContext, Window, div, point, prelude::*, px,
};
use nv_editor::testing::{editor, marked};
use nv_editor_view::{
    EditorStyle, EditorView,
    plan::{
        Metrics, MonoMeasure, ViewState, build_plan, editor_rows_to_shape, editor_visible_rows,
    },
};
use nv_theme::Theme;

const M: Metrics = Metrics {
    line_height: 18.0,
    digit_width: 7.2,
    width: 400.0,
    height: 90.0,
    cursor_width: 2.0,
    minimap_width: 0.0,
    minimap_left: false,
    folding: true,
    glyph_margin: true,
    line_numbers: true,
    line_decorations: 10.0,
};

#[test]
fn rows_below_a_zone_move_down_and_the_zone_is_planned() {
    let mut ed = editor("a\n|b\nc\nd\ne\nf");
    ed.add_zone(0, 2.0);
    // Five 18px rows fit: a, the zone (2 rows), b, c.
    assert_eq!(editor_visible_rows(&ed, &M), 0..4);
    assert_eq!(editor_rows_to_shape(&ed, &M), 0..5);
    let lines = ed.display_lines(editor_visible_rows(&ed, &M));
    let p = build_plan(&ed, &lines, &M, &MonoMeasure(7.2), &ViewState::default());
    let rows: Vec<_> = p.rows.iter().map(|r| (r.row, r.y)).collect();
    assert_eq!(rows, vec![(0, 0.0), (1, 54.0), (2, 72.0)]);
    assert!(
        p.snapshot().ends_with("Zone 1 y=18.0 h=36.0\n"),
        "{}",
        p.snapshot()
    );
    // Row 3 starts at layout row 5: the viewport's bottom edge.
    assert!(p.rows.iter().all(|r| r.row != 3));
}

#[test]
fn scrolled_into_a_zone_the_rows_below_it_start_mid_viewport() {
    let mut ed = editor("|a\nb\nc\nd\ne\nf\ng\nh");
    ed.set_viewport_rows(5);
    ed.add_zone(0, 3.0);
    ed.set_scroll_row(2.0);
    // Row 0 is above the viewport (the zone's row stays in the range); row 4 starts at the
    // bottom edge, like the row past a whole viewport without zones.
    assert_eq!(editor_visible_rows(&ed, &M), 0..5);
    let lines = ed.display_lines(editor_visible_rows(&ed, &M));
    let p = build_plan(&ed, &lines, &M, &MonoMeasure(7.2), &ViewState::default());
    let rows: Vec<_> = p.rows.iter().map(|r| (r.row, r.y)).collect();
    assert_eq!(rows, vec![(1, 36.0), (2, 54.0), (3, 72.0)]);
    assert!(p.snapshot().contains("Zone 1 y=-18.0 h=54.0"));
}

struct Probe;

impl Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().debug_selector(|| "zone-probe".into()).size_full()
    }
}

fn open<'a>(
    cx: &'a mut TestAppContext,
    text: &str,
) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    let text = text.to_string();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let style = EditorStyle {
            minimap: None,
            ..EditorStyle::from_theme(&Theme::dark_2026())
        };
        EditorView::new(editor(&text), style, window, cx)
    });
    let handle = view.read_with(cx, |v, cx| v.focus_handle(cx));
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&handle, cx);
    });
    cx.run_until_parked();
    (view, cx)
}

fn click(cx: &mut VisualTestContext, position: Point<Pixels>) {
    cx.simulate_event(MouseDownEvent {
        position,
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: 1,
        first_mouse: false,
    });
    cx.simulate_event(MouseUpEvent {
        position,
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: 1,
    });
    cx.run_until_parked();
}

#[gpui::test]
fn a_zone_widget_covers_its_zone_and_clicks_below_it_hit_the_moved_rows(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|ab\ncd\nef");
    let probe = cx.update(|_, cx| cx.new(|_| Probe));
    let id = view.update(cx, |v, cx| {
        v.add_zone_widget(0, 2.0, probe.into(), None, cx)
    });
    cx.run_until_parked();
    let bounds = cx.debug_bounds("zone-probe").expect("the widget renders");
    assert_eq!((bounds.origin.x, bounds.origin.y), (px(0.0), px(18.0)));
    assert_eq!(bounds.size.height, px(36.0));
    // The window is wider than the text area by the vertical scrollbar (14px).
    let width = view.read_with(cx, |v, _| v.last_bounds().unwrap().size.width);
    assert_eq!(bounds.size.width, width - px(14.0));
    // Row 1 ("cd") is now at y 54.
    click(cx, point(px(66.0 + 7.2 + 1.0), px(54.0 + 5.0)));
    assert_eq!(view.read_with(cx, |v, _| marked(v.editor())), "ab\nc|d\nef");
    // A click on the widget stays there.
    click(cx, point(px(100.0), px(30.0)));
    assert_eq!(view.read_with(cx, |v, _| marked(v.editor())), "ab\nc|d\nef");
    view.update(cx, |v, cx| {
        assert_eq!(v.zone_widgets(), vec![id]);
        assert!(v.remove_zone_widget(id, cx));
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("zone-probe").is_none());
    click(cx, point(px(66.0 + 1.0), px(18.0 + 5.0)));
    assert_eq!(view.read_with(cx, |v, _| marked(v.editor())), "ab\n|cd\nef");
}

#[test]
fn a_zone_arrow_points_at_its_column_and_follows_edits() {
    let mut ed = editor("|abc\nd");
    let id = ed.add_zone(2, 1.0);
    ed.set_zone_arrow(id, Some(2));
    let snapshot = |ed: &mut nv_editor::Editor| {
        let lines = ed.display_lines(editor_visible_rows(ed, &M));
        build_plan(ed, &lines, &M, &MonoMeasure(7.2), &ViewState::default()).snapshot()
    };
    // 66 + round(2 × 7.2).
    assert!(snapshot(&mut ed).contains("Zone 1 y=18.0 h=18.0 arrow=80.0"));
    // An arrow at column 1 moves to column 2 (VS Code).
    ed.set_zone_arrow(id, Some(0));
    assert!(snapshot(&mut ed).contains("arrow=73.0"));
    ed.set_zone_arrow(id, Some(2));
    nv_editor::testing::type_into(&mut ed, "xy");
    // Typing before it moves it on: column 4, 66 + round(28.8).
    let after = snapshot(&mut ed);
    assert!(after.contains("arrow=95.0"), "{after}");
}

#[gpui::test]
fn the_ime_candidate_window_sits_below_a_zone_above_its_line(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "ab\ncd|");
    let probe = cx.update(|_, cx| cx.new(|_| Probe));
    view.update(cx, |v, cx| {
        v.add_zone_widget(0, 2.0, probe.into(), None, cx)
    });
    cx.run_until_parked();
    // "cd" is row 1, below the two zone rows: y 54.
    let bounds = view.update_in(cx, |v, window, cx| {
        v.bounds_for_range(3..4, Default::default(), window, cx)
    });
    assert_eq!(bounds.expect("laid out").origin.y, px(54.0));
}

#[gpui::test]
fn the_wheel_over_a_zone_still_scrolls_the_editor(cx: &mut TestAppContext) {
    let body: String = (0..200).map(|i| format!("{i}\n")).collect();
    let (view, cx) = open(cx, &format!("|{body}"));
    let probe = cx.update(|_, cx| cx.new(|_| Probe));
    view.update(cx, |v, cx| {
        v.add_zone_widget(0, 3.0, probe.into(), None, cx)
    });
    cx.run_until_parked();
    // The zone covers y 18..72; a click there stays on the zone.
    click(cx, point(px(100.0), px(30.0)));
    assert_eq!(
        view.read_with(cx, |v, _| marked(v.editor()).chars().next()),
        Some('|')
    );
    cx.simulate_event(ScrollWheelEvent {
        position: point(px(100.0), px(30.0)),
        delta: ScrollDelta::Lines(point(0., -3.)),
        ..Default::default()
    });
    assert_eq!(view.read_with(cx, |v, _| v.editor().scroll_row()), 3.0);
}

#[gpui::test]
fn a_zone_added_before_the_first_layout_renders(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(|window, cx| {
        let style = EditorStyle {
            minimap: None,
            ..EditorStyle::from_theme(&Theme::dark_2026())
        };
        let mut view = EditorView::new(editor("|ab\ncd\nef"), style, window, cx);
        let probe = cx.new(|_| Probe);
        view.add_zone_widget(0, 2.0, probe.into(), None, cx);
        view
    });
    let handle = view.read_with(cx, |v, cx| v.focus_handle(cx));
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&handle, cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("zone-probe").is_some(), "the zone renders");
}

#[gpui::test]
fn the_wheel_over_an_editor_in_a_zone_scrolls_only_that_editor(cx: &mut TestAppContext) {
    let body: String = (0..200).map(|i| format!("{i}\n")).collect();
    let (view, cx) = open(cx, &format!("|{body}"));
    // A peek's preview: an editor of its own inside the zone.
    let nested = cx.update(|window, cx| {
        cx.new(|cx| {
            let style = EditorStyle {
                minimap: None,
                ..EditorStyle::from_theme(&Theme::dark_2026())
            };
            EditorView::new(editor(&format!("|{body}")), style, window, cx)
        })
    });
    view.update(cx, |v, cx| {
        v.add_zone_widget(0, 5.0, nested.clone().into(), None, cx)
    });
    cx.run_until_parked();
    cx.simulate_event(ScrollWheelEvent {
        position: point(px(100.0), px(40.0)),
        delta: ScrollDelta::Lines(point(0., -3.)),
        ..Default::default()
    });
    assert_eq!(nested.read_with(cx, |v, _| v.editor().scroll_row()), 3.0);
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().scroll_row()),
        0.0,
        "the host does not follow"
    );
    // Beside the zone's editor (past it, on the host's own lines) the host scrolls.
    cx.simulate_event(ScrollWheelEvent {
        position: point(px(100.0), px(150.0)),
        delta: ScrollDelta::Lines(point(0., -2.)),
        ..Default::default()
    });
    assert_eq!(view.read_with(cx, |v, _| v.editor().scroll_row()), 2.0);
}

#[gpui::test]
fn a_minimap_click_centres_the_row_in_layout_rows(cx: &mut TestAppContext) {
    // The minimap draws display rows; the viewport is in layout rows, zones included.
    let body: String = (0..400).map(|i| format!("{i}\n")).collect();
    let (view, cx) = cx.add_window_view(|window, cx| {
        let style = EditorStyle::from_theme(&Theme::dark_2026());
        EditorView::new(editor(&format!("|{body}")), style, window, cx)
    });
    let handle = view.read_with(cx, |v, cx| v.focus_handle(cx));
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&handle, cx);
    });
    cx.run_until_parked();
    let probe = cx.update(|_, cx| cx.new(|_| Probe));
    // A zone of 20 rows below display row 85, between the clicked row and the viewport's
    // upper half.
    let anchor: usize = (0..85).map(|i| format!("{i}\n").len()).sum();
    view.update(cx, |v, cx| {
        v.add_zone_widget(anchor, 20.0, probe.into(), None, cx)
    });
    view.update(cx, |v, cx| v.update_editor(cx, |ed| ed.set_scroll_row(0.0)));
    cx.run_until_parked();
    let bounds = view.read_with(cx, |v, _| v.last_bounds().unwrap());
    let viewport = bounds.size.height.as_f32() / 18.0;
    // Minimap row 100 (2px a row, from the top: the whole file fits).
    let at = point(bounds.size.width - px(14.0 + 5.0), px(2.0 * 100.0 + 1.0));
    click(cx, at);
    let expected = view.read_with(cx, |v, _| {
        (v.editor().layout_scroll(100.5) - viewport / 2.0).floor()
    });
    let got = view.read_with(cx, |v, _| v.editor().scroll_row());
    assert!(
        expected > 80.0,
        "the zone is above the clicked row: {expected}"
    );
    assert_eq!(got, expected);
}

fn set_zoom(cx: &mut VisualTestContext, level: f64) {
    cx.update(|_, cx| {
        let mut zoom = *cx.default_global::<nv_editor_view::zoom::EditorZoom>();
        zoom.set(level);
        cx.set_global(zoom);
    });
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

#[gpui::test]
fn a_zone_widget_follows_the_zoomed_row_height(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|ab\ncd\nef");
    let probe = cx.update(|_, cx| cx.new(|_| Probe));
    view.update(cx, |v, cx| {
        v.add_zone_widget(0, 2.0, probe.into(), None, cx)
    });
    set_zoom(cx, 1.0);
    // Level 1: 12 x 1.1 px font, rows 19px. The zone is two rows below row 0.
    let bounds = cx.debug_bounds("zone-probe").expect("the widget renders");
    assert_eq!((bounds.origin.y, bounds.size.height), (px(19.0), px(38.0)));
    set_zoom(cx, 0.0);
}
