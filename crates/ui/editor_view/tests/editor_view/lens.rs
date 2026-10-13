//! CodeLens zones in an EditorView (7.2px chars, 18px rows, text from x 66).
use gpui::{
    Entity, Focusable, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point,
    TestAppContext, VisualTestContext, point, px,
};
use nv_editor::testing::{editor, marked};
use nv_editor_view::{
    EditorStyle, EditorView, LensCell, LensLine, LensPiece, LensStyle, OnLensClick,
};
use nv_theme::Theme;
use std::{cell::RefCell, rc::Rc};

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

fn style() -> LensStyle {
    LensStyle {
        font_size: 12.0,
        font_family: None,
        height: 18.0,
        color: gpui::black(),
    }
}

fn line(line: u32, tag: u64, titles: &[&str]) -> LensLine {
    let mut cells = Vec::new();
    for (i, t) in titles.iter().enumerate() {
        cells.push(LensCell {
            pieces: vec![LensPiece::Text((*t).to_string().into())],
            action: Some(i),
        });
    }
    LensLine { line, tag, cells }
}

#[gpui::test]
fn lens_zones_above_a_line_shift_the_lines_below_and_scrolling_keeps_the_cursor_line_in_place(
    cx: &mut TestAppContext,
) {
    let (view, cx) = open(cx, "|fn a\nfn b\n  fn c\nd");
    view.update(cx, |v, cx| {
        v.set_lens_lines(
            vec![line(0, 1, &["x"]), line(2, 1, &["y"])],
            style(),
            None,
            cx,
        )
    });
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        let zones = v.lens_zone_lines();
        assert_eq!(zones.iter().map(|z| z.1).collect::<Vec<_>>(), [0, 2]);
        // Zone, row 0, row 1, zone, row 2.
        let ed = v.editor();
        assert_eq!(
            [
                ed.layout_row(0),
                ed.layout_row(1),
                ed.layout_row(2),
                ed.layout_row(3)
            ],
            [1.0, 2.0, 4.0, 5.0]
        );
    });
    // Row 1 is at y 36; a click there puts the cursor in "fn b", row 2 at y 72.
    click(cx, point(px(66.0 + 7.2 + 1.0), px(36.0 + 5.0)));
    assert_eq!(
        view.read_with(cx, |v, _| marked(v.editor())),
        "fn a\nf|n b\n  fn c\nd"
    );
    click(cx, point(px(66.0 + 7.2 * 3.0 + 1.0), px(72.0 + 5.0)));
    assert_eq!(
        view.read_with(cx, |v, _| marked(v.editor())),
        "fn a\nfn b\n  f|n c\nd"
    );
    // The lens text of line 2 starts at its first non-whitespace column.
    let b = cx.debug_bounds("lens-line-2").expect("the lens draws");
    assert_eq!(b.origin.y, px(54.0));
    assert!(
        (b.origin.x - px(66.0 + 7.2 * 2.0)).abs() < px(0.6),
        "{:?}",
        b.origin
    );
    let b0 = cx
        .debug_bounds("lens-line-0")
        .expect("the lens above row 0 draws");
    assert_eq!(b0.origin.y, px(0.0));
    assert!((b0.origin.x - px(66.0)).abs() < px(0.6), "{:?}", b0.origin);
}

#[gpui::test]
fn a_click_on_a_title_reports_the_line_tag_and_the_cell(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|fn a\nfn b");
    let got: Rc<RefCell<Vec<(u64, usize)>>> = Rc::default();
    let sink = got.clone();
    let on_click: OnLensClick =
        Rc::new(move |tag, action, _, _| sink.borrow_mut().push((tag, action)));
    view.update(cx, |v, cx| {
        v.set_lens_lines(
            vec![line(1, 7, &["one", "two"])],
            style(),
            Some(on_click),
            cx,
        )
    });
    cx.run_until_parked();
    let b = cx
        .debug_bounds("lens-cell-1-1")
        .expect("the second cell draws");
    click(cx, b.center());
    assert_eq!(*got.borrow(), [(7, 1)]);
    // The text under the click stayed where it was.
    assert_eq!(view.read_with(cx, |v, _| marked(v.editor())), "|fn a\nfn b");
}

#[gpui::test]
fn setting_the_same_lines_again_keeps_the_zones_and_a_dropped_line_loses_its_zone(
    cx: &mut TestAppContext,
) {
    let (view, cx) = open(cx, "|a\nb\nc");
    view.update(cx, |v, cx| {
        v.set_lens_lines(
            vec![line(0, 1, &["x"]), line(2, 1, &["y"])],
            style(),
            None,
            cx,
        )
    });
    let before = view.read_with(cx, |v, _| v.lens_zone_lines());
    view.update(cx, |v, cx| {
        v.set_lens_lines(
            vec![line(0, 2, &["x2"]), line(2, 2, &["y2"])],
            style(),
            None,
            cx,
        )
    });
    assert_eq!(view.read_with(cx, |v, _| v.lens_zone_lines()), before);
    view.update(cx, |v, cx| {
        v.set_lens_lines(vec![line(2, 3, &["y3"])], style(), None, cx)
    });
    let after = view.read_with(cx, |v, _| v.lens_zone_lines());
    assert_eq!(after, vec![before[1]]);
    view.update(cx, |v, cx| v.clear_lens_lines(cx));
    view.read_with(cx, |v, _| {
        assert_eq!(v.lens_zone_count(), 0);
        assert!(!v.editor().has_zones());
    });
}

#[gpui::test]
fn four_hundred_lens_zones_draw_without_walking_every_zone_per_row(cx: &mut TestAppContext) {
    let text: String = (0..400).map(|i| format!("fn f{i}()\n")).collect();
    let (view, cx) = open(cx, &format!("|{text}"));
    let lines: Vec<LensLine> = (0..400).map(|i| line(i, 1, &["x"])).collect();
    view.update(cx, |v, cx| {
        v.set_lens_lines(lines.clone(), style(), None, cx)
    });
    cx.run_until_parked();
    let built = |cx: &mut gpui::VisualTestContext| {
        view.read_with(cx, |v, _| v.editor().zone_indexes_built())
    };
    // Drawing frames and setting the same lines again builds the index once per change of
    // the zones, not once per row or per zone.
    let before = built(cx);
    for _ in 0..5 {
        view.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
    }
    assert_eq!(built(cx), before, "frames reuse the index");
    view.update(cx, |v, cx| {
        v.set_lens_lines(lines.clone(), style(), None, cx)
    });
    cx.run_until_parked();
    assert!(built(cx) - before <= 2, "{} builds", built(cx) - before);
}

#[gpui::test]
fn a_frame_lays_out_only_the_lens_zones_it_shows(cx: &mut TestAppContext) {
    let text: String = (0..400).map(|i| format!("fn f{i}()\n")).collect();
    let (view, cx) = open(cx, &format!("|{text}"));
    let lines: Vec<LensLine> = (0..400).map(|i| line(i, 1, &["x"])).collect();
    view.update(cx, |v, cx| {
        v.set_lens_lines(lines.clone(), style(), None, cx)
    });
    cx.run_until_parked();
    let laid =
        |cx: &mut gpui::VisualTestContext| view.read_with(cx, |v, _| v.editor().zones_laid_out());
    view.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    let before = laid(cx);
    for _ in 0..4 {
        view.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
    }
    let per_frame = (laid(cx) - before) / 4;
    assert!(per_frame > 0, "the lenses on screen are drawn");
    assert!(
        per_frame < 100,
        "{per_frame} zones laid out per frame of 400"
    );
    // Scrolled far down: still the same few.
    view.update(cx, |v, cx| {
        v.update_editor(cx, |e| e.set_scroll_row(500.0));
    });
    cx.run_until_parked();
    let before = laid(cx);
    view.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(laid(cx) - before < 100);
}
