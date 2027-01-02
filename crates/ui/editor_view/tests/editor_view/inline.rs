//! Inline decorations (inlay hints): in the row text, flagged runs, the caret and selections
//! around them, colours by kind, padding, hover and click. The test platform's text system
//! advances every char by 0.6 × 12px = 7.2px, so the gutter is 66px wide and rows are 18px.
use gpui::{
    Entity, Focusable, Hsla, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point,
    Rgba, TestAppContext, VisualTestContext, point, px,
};
use nv_display::{InjectSide, InjectStyle, InlayKind};
use nv_editor::{
    Editor, InjectOwner,
    testing::{editor, marked},
};
use nv_editor_view::{
    DecorationOwner, EditorEvent, EditorStyle, EditorView, InlineDecoration,
    plan::{Metrics, MonoMeasure, RectKind, RenderPlan, ViewState, build_plan, visible_rows},
};
use nv_theme::Theme;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

const M: Metrics = Metrics {
    line_height: 18.0,
    digit_width: 7.2,
    width: 400.0,
    height: 54.0,
    cursor_width: 2.0,
    minimap_width: 0.0,
    minimap_left: false,
    folding: true,
    glyph_margin: true,
    line_numbers: true,
    line_decorations: 10.0,
};
const TEXT_X: f32 = 66.0;
const CHAR: f32 = 7.2;

fn hex(rgba: u32) -> Hsla {
    Hsla::from(Rgba {
        r: (rgba >> 24) as f32 / 255.0,
        g: ((rgba >> 16) & 0xff) as f32 / 255.0,
        b: ((rgba >> 8) & 0xff) as f32 / 255.0,
        a: (rgba & 0xff) as f32 / 255.0,
    })
}

fn hint(offset: usize, side: InjectSide, text: &str, style: InjectStyle) -> nv_display::Injection {
    nv_display::Injection {
        offset,
        text: text.into(),
        side,
        style,
        id: 1,
    }
}

fn parameter(padding: bool) -> InjectStyle {
    InjectStyle::Inlay {
        kind: InlayKind::Parameter,
        padding,
        first: true,
        last: true,
    }
}

fn plan(ed: &mut Editor, state: &ViewState) -> RenderPlan {
    let rows = visible_rows(ed.scroll_row(), &M, ed.display_row_count());
    let lines = ed.display_lines(rows);
    build_plan(ed, &lines, &M, &MonoMeasure(7.2), state)
}

fn focused() -> ViewState {
    ViewState {
        focused: true,
        cursor_visible: true,
        inlay_font_size: 12.0,
        ..ViewState::default()
    }
}

#[test]
fn a_painted_range_has_its_box_on_each_row_and_grows_with_its_text() {
    let mut ed = editor("|one two\nthree\n");
    let painted = |range, paint| nv_editor::Painted {
        range,
        paint,
        note: None,
    };
    // Out of order, over one another, and one past the end.
    ed.set_painted(vec![
        painted(4..13, 1),
        painted(0..3, 0),
        painted(90..99, 0),
    ]);
    let paints = [
        nv_editor_view::Paint {
            background: Some(hex(0xff0000ff)),
            whole_line: true,
            ..Default::default()
        },
        nv_editor_view::Paint {
            border: Some((hex(0x00ff00ff), [1.0; 4])),
            opacity: Some(0.5),
            ..Default::default()
        },
    ];
    let state = ViewState {
        paints: paints.into(),
        ..focused()
    };
    let boxes = |plan: &RenderPlan| -> Vec<(u32, f32, f32, f32)> {
        let all = plan.rects.iter().filter_map(|r| match r.kind {
            RectKind::Painted(n) => Some((
                n,
                ((r.x - TEXT_X) / CHAR).round(),
                r.y,
                (r.w / CHAR).round(),
            )),
            _ => None,
        });
        all.collect()
    };
    let first = plan(&mut ed, &state);
    let now = boxes(&first);
    assert_eq!((now[0].0, now[0].1, now[0].2), (0, 0.0, 0.0));
    assert!(now[0].3 > 40.0, "the whole line: {now:?}");
    // The line break it covers is a sliver more.
    assert_eq!(now[1], (1, 4.0, 0.0, 4.0));
    assert_eq!(now[2], (1, 0.0, 18.0, 5.0));
    let of: Vec<_> = first.rows[0].runs.iter().map(|r| r.painted).collect();
    assert_eq!(of, [Some(0), None, Some(1)]);

    // Typing at its start makes it longer.
    let typed = nv_editor::TextEdit {
        range: 4..4,
        new_text: "x".into(),
    };
    ed.apply_edits(&[typed]).unwrap();
    assert_eq!(ed.painted()[1].range, 4..14);
    assert_eq!(boxes(&plan(&mut ed, &state))[1].3, 5.0);
}

#[test]
fn an_inlay_hint_is_in_the_row_text_and_its_run_is_flagged() {
    let mut ed = editor("f(1, 2)|");
    ed.set_injections(
        InjectOwner::INLAY_HINTS,
        vec![hint(2, InjectSide::Before, "a: ", parameter(false))],
    );
    let plan = plan(&mut ed, &focused());
    assert_eq!(&*plan.rows[0].text, "f(a: 1, 2)");
    let flagged: Vec<_> = plan.rows[0]
        .runs
        .iter()
        .filter(|r| r.inject.is_some())
        .collect();
    assert_eq!(flagged.len(), 1);
    assert_eq!(flagged[0].inject, Some(parameter(false)));
    assert_eq!(flagged[0].len, 3);
    assert_eq!(
        plan.rows[0].runs.iter().map(|r| r.len).sum::<usize>(),
        plan.rows[0].text.len()
    );
}

#[test]
fn a_hint_widens_the_row_but_not_the_buffer_columns() {
    let mut ed = editor("f(1|, 2)");
    ed.set_injections(
        InjectOwner::INLAY_HINTS,
        vec![hint(2, InjectSide::Before, "a: ", parameter(false))],
    );
    let plan = plan(&mut ed, &focused());
    let cursor = plan
        .rects
        .iter()
        .find(|r| r.kind == RectKind::Cursor)
        .expect("a cursor");
    // "f(a: 1" is six chars before the cursor.
    // A bar of 2px starts a pixel left of its character.
    assert_eq!(cursor.x, TEXT_X + (CHAR * 6.0).round() - 1.0);
    assert_eq!(ed.display_point(3).column, 3);
}

#[test]
fn the_caret_is_drawn_after_a_before_hint_and_before_an_after_hint() {
    let cursor_x = |side| {
        let mut ed = editor("f(|1, 2)");
        ed.set_injections(
            InjectOwner::INLAY_HINTS,
            vec![hint(2, side, "a: ", parameter(false))],
        );
        let plan = plan(&mut ed, &focused());
        plan.rects
            .iter()
            .find(|r| r.kind == RectKind::Cursor)
            .expect("a cursor")
            .x
    };
    assert_eq!(
        cursor_x(InjectSide::Before),
        TEXT_X + (CHAR * 5.0).round() - 1.0
    );
    assert_eq!(
        cursor_x(InjectSide::After),
        TEXT_X + (CHAR * 2.0).round() - 1.0
    );
}

#[test]
fn a_selection_across_a_hint_includes_the_hints_width() {
    let mut ed = editor("f«(1|», 2)");
    ed.set_injections(
        InjectOwner::INLAY_HINTS,
        vec![hint(2, InjectSide::Before, "a: ", parameter(false))],
    );
    let plan = plan(&mut ed, &focused());
    let selections: Vec<_> = plan
        .rects
        .iter()
        .filter(|r| r.kind == RectKind::Selection)
        .collect();
    assert_eq!(selections.len(), 1);
    assert_eq!(selections[0].w, (CHAR * (2.0 + 3.0)).round());
}

#[test]
fn inlay_colours_follow_the_kind() {
    let theme = Theme::dark_2026();
    let style = EditorStyle::from_theme(&theme);
    let color = |key: &str| theme.color(key).map(nv_editor_view::style::hsla);
    let p = style.inlay_paint(InlayKind::Parameter);
    assert_eq!(
        Some(p.foreground),
        color("editorInlayHint.parameterForeground")
    );
    assert_eq!(p.background, color("editorInlayHint.parameterBackground"));
    let t = style.inlay_paint(InlayKind::Type);
    assert_eq!(Some(t.foreground), color("editorInlayHint.typeForeground"));
    assert_eq!(t.background, color("editorInlayHint.typeBackground"));
    let o = style.inlay_paint(InlayKind::Other);
    assert_eq!(Some(o.foreground), color("editorInlayHint.foreground"));
    assert_eq!(o.background, color("editorInlayHint.background"));
    assert_eq!(o.foreground, hex(0x969696ff));
    // The plan's rect for a hint takes its kind's background.
    assert_eq!(
        style.rect_color(RectKind::InlayBackground(InlayKind::Type), true),
        t.background
    );
}

#[test]
fn the_hint_font_size_is_the_editor_size_unless_the_setting_is_between_5_and_the_editor_size() {
    let mut style = EditorStyle::from_theme(&Theme::dark_2026());
    style.font_size = px(12.0);
    let size = |style: &mut EditorStyle, n: f32| {
        style.inlay.font_size = Some(n);
        style.inlay_paint(InlayKind::Other).font_size
    };
    assert_eq!(size(&mut style, 0.0), 12.0);
    assert_eq!(size(&mut style, 4.0), 12.0);
    assert_eq!(size(&mut style, 13.0), 12.0);
    assert_eq!(size(&mut style, 9.0), 9.0);
    assert_eq!(size(&mut style, 5.0), 5.0);
    style.inlay.font_size = None;
    assert_eq!(style.inlay_paint(InlayKind::Other).font_size, 12.0);
}

#[test]
fn padding_adds_a_quarter_em_on_each_side_of_a_single_label() {
    let width = |padding| {
        let mut ed = editor("f(1|, 2)");
        ed.set_injections(
            InjectOwner::INLAY_HINTS,
            vec![hint(2, InjectSide::Before, "a: ", parameter(padding))],
        );
        let plan = plan(&mut ed, &focused());
        let backgrounds: Vec<_> = plan
            .rects
            .iter()
            .filter(|r| matches!(r.kind, RectKind::InlayBackground(_)))
            .collect();
        assert_eq!(backgrounds.len(), 1);
        (
            backgrounds[0].x,
            backgrounds[0].w,
            backgrounds[0].radii.top_left,
        )
    };
    let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
    let (x, w, radius) = width(false);
    assert!(near(x, TEXT_X + CHAR * 2.0) && near(w, CHAR * 3.0) && radius == 0.0);
    let (x, w, radius) = width(true);
    // max(1, 12 / 4) = 3 px inside on both sides, border-radius 12 / 4.
    assert!(near(x, TEXT_X + CHAR * 2.0 - 3.0), "{x}");
    assert!(near(w, CHAR * 3.0 + 6.0), "{w}");
    assert_eq!(radius, 3.0);
}

#[test]
fn with_padding_only_the_first_part_is_padded_and_rounded_on_the_left_and_the_last_on_the_right() {
    let part = |first, last| InjectStyle::Inlay {
        kind: InlayKind::Parameter,
        padding: true,
        first,
        last,
    };
    let mut ed = editor("f(1|, 2)");
    // Three parts of one hint, `a`, `b`, `c`, one char each, side by side.
    ed.set_injections(
        InjectOwner::INLAY_HINTS,
        vec![
            hint(2, InjectSide::Before, "a", part(true, false)),
            hint(2, InjectSide::Before, "b", part(false, false)),
            hint(2, InjectSide::Before, "c", part(false, true)),
        ],
    );
    let plan = plan(&mut ed, &focused());
    let rects: Vec<_> = plan
        .rects
        .iter()
        .filter(|r| matches!(r.kind, RectKind::InlayBackground(_)))
        .collect();
    assert_eq!(rects.len(), 3);
    let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
    let x0 = TEXT_X + CHAR * 2.0;
    // `a`: 3px on its left, rounded there only.
    assert!(near(rects[0].x, x0 - 3.0) && near(rects[0].w, CHAR + 3.0));
    assert_eq!(
        (rects[0].radii.top_left, rects[0].radii.top_right),
        (3.0, 0.0)
    );
    // `b`: no horizontal padding, square.
    assert!(near(rects[1].x, x0 + CHAR) && near(rects[1].w, CHAR));
    assert_eq!(
        (rects[1].radii.top_left, rects[1].radii.top_right),
        (0.0, 0.0)
    );
    // `c`: 3px on its right, rounded there only.
    assert!(near(rects[2].x, x0 + CHAR * 2.0) && near(rects[2].w, CHAR + 3.0));
    assert_eq!(
        (rects[2].radii.top_left, rects[2].radii.top_right),
        (0.0, 3.0)
    );
}

#[test]
fn the_fold_placeholder_uses_the_fold_placeholder_colour() {
    let style = EditorStyle::from_theme(&Theme::dark_2026());
    assert_eq!(style.fold_placeholder, hex(0x808080ff));
    assert_eq!(
        style.inject_color(InjectStyle::FoldPlaceholder),
        style.fold_placeholder
    );
    assert_eq!(style.inject_color(InjectStyle::Plain), style.foreground);
    // The placeholder's run is flagged in the plan.
    let mut ed = editor("ab|");
    ed.set_injections(
        InjectOwner::FOLDING,
        vec![hint(
            2,
            InjectSide::After,
            "\u{22ef}",
            InjectStyle::FoldPlaceholder,
        )],
    );
    let plan = plan(&mut ed, &focused());
    assert_eq!(&*plan.rows[0].text, "ab\u{22ef}");
    assert_eq!(
        plan.rows[0].runs.last().and_then(|r| r.inject),
        Some(InjectStyle::FoldPlaceholder)
    );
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

fn at(row: u32, col: f32) -> Point<Pixels> {
    point(px(TEXT_X + col * CHAR + 1.0), px(row as f32 * 18.0 + 5.0))
}

fn decoration(offset: usize, text: &str) -> InlineDecoration {
    InlineDecoration {
        offset,
        side: InjectSide::Before,
        text: text.to_string().into(),
        style: parameter(false),
        tooltip: None,
        on_click: None,
    }
}

fn repaint(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

#[gpui::test]
fn set_inline_decorations_replaces_only_that_owners_items(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "f(1|, 2)");
    view.update(cx, |v, cx| {
        v.set_inline_decorations(DecorationOwner::INLAY_HINTS, vec![decoration(2, "a: ")], cx);
        v.set_inline_decorations(
            DecorationOwner(7),
            vec![decoration(5, "b: "), decoration(6, "c")],
            cx,
        );
    });
    let count = |view: &Entity<EditorView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| v.editor().injections().len())
    };
    assert_eq!(count(&view, cx), 3);
    view.update(cx, |v, cx| {
        v.set_inline_decorations(DecorationOwner(7), vec![], cx)
    });
    assert_eq!(count(&view, cx), 1);
    repaint(cx);
    let text = view.read_with(cx, |v, _| {
        v.last_plan().expect("painted").rows[0].text.clone()
    });
    assert_eq!(&*text, "f(a: 1, 2)");
}

#[gpui::test]
fn clicking_a_hint_runs_its_on_click_and_does_not_move_the_cursor(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "f(1, 2)|");
    let clicks = Rc::new(Cell::new(0));
    let counter = clicks.clone();
    view.update(cx, |v, cx| {
        let mut d = decoration(2, "a: ");
        d.on_click = Some(Rc::new(move |_, _, _| {
            counter.set(counter.get() + 1);
            true
        }));
        v.set_inline_decorations(DecorationOwner::INLAY_HINTS, vec![d], cx);
    });
    repaint(cx);
    let before = view.read_with(cx, |v, _| marked(v.editor()));
    // "f(a: 1, 2)": the hint covers chars 2..5.
    let position = at(0, 3.0);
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
    assert_eq!(clicks.get(), 1);
    assert_eq!(view.read_with(cx, |v, _| marked(v.editor())), before);
    // A click on the text beside it moves the cursor as usual and runs nothing.
    cx.simulate_event(MouseDownEvent {
        position: at(0, 6.0),
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: 1,
        first_mouse: false,
    });
    assert_eq!(clicks.get(), 1);
    assert_ne!(view.read_with(cx, |v, _| marked(v.editor())), before);
}

#[gpui::test]
fn a_press_on_a_hint_carries_its_modifiers_and_click_count_and_may_decline(
    cx: &mut TestAppContext,
) {
    let (view, cx) = open(cx, "f(1, 2)|");
    let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = seen.clone();
    view.update(cx, |v, cx| {
        let mut d = decoration(2, "a: ");
        // Takes only a double click.
        d.on_click = Some(Rc::new(move |click, _, _| {
            log.borrow_mut()
                .push((click.modifiers.platform, click.click_count));
            click.click_count == 2
        }));
        v.set_inline_decorations(DecorationOwner::INLAY_HINTS, vec![d], cx);
    });
    repaint(cx);
    let before = view.read_with(cx, |v, _| marked(v.editor()));
    let press = |cx: &mut gpui::VisualTestContext, platform: bool, click_count: usize| {
        cx.simulate_event(MouseDownEvent {
            position: at(0, 3.0),
            modifiers: Modifiers {
                platform,
                ..Modifiers::default()
            },
            button: MouseButton::Left,
            click_count,
            first_mouse: false,
        });
    };
    press(cx, true, 1);
    assert_eq!(*seen.borrow(), vec![(true, 1)]);
    // Declined: the press went on to the text and moved the cursor.
    assert_ne!(view.read_with(cx, |v, _| marked(v.editor())), before);
    press(cx, false, 2);
    assert_eq!(*seen.borrow(), vec![(true, 1), (false, 2)]);
}

#[gpui::test]
fn the_view_reports_the_lines_it_shows_when_they_change(cx: &mut TestAppContext) {
    let text: String = (0..200).map(|i| format!("line {i}\n")).collect();
    let (view, cx) = open(cx, &format!("|{text}"));
    let events = Rc::new(Cell::new(0));
    let counter = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &nv_editor_view::EditorEvent, _| {
            if *ev == nv_editor_view::EditorEvent::Scrolled {
                counter.set(counter.get() + 1);
            }
        })
        .detach();
    });
    repaint(cx);
    let first = view.read_with(cx, |v, _| v.visible_lines());
    assert_eq!(first.start, 0);
    assert!(first.end > 3 && first.end < 100, "{first:?}");
    let before = events.get();
    repaint(cx);
    assert_eq!(
        events.get(),
        before,
        "a repaint of the same lines is silent"
    );
    view.update(cx, |v, cx| v.set_scroll_position((50.0, 0.0), cx));
    repaint(cx);
    assert_eq!(events.get(), before + 1);
    let second = view.read_with(cx, |v, _| v.visible_lines());
    assert_eq!(second.start, 50);
}

#[gpui::test]
fn hovering_a_hint_reports_its_tooltip_and_leaving_clears_it(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "f(1, 2)|");
    view.update(cx, |v, cx| {
        let mut d = decoration(2, "a: ");
        d.tooltip = Some("x".into());
        v.set_inline_decorations(DecorationOwner::INLAY_HINTS, vec![d], cx);
    });
    repaint(cx);
    type Seen = Vec<Option<(gpui::SharedString, usize)>>;
    let events: Rc<RefCell<Seen>> = Default::default();
    let sink = events.clone();
    let hovers: Rc<RefCell<Vec<Option<usize>>>> = Default::default();
    let hovered = hovers.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &EditorEvent, _| match ev {
            EditorEvent::InlineHover {
                tooltip, offset, ..
            } => sink
                .borrow_mut()
                .push(tooltip.clone().map(|t| (t, *offset))),
            EditorEvent::MouseHover(h) => hovered.borrow_mut().push(*h),
            _ => {}
        })
        .detach()
    });
    cx.simulate_mouse_move(at(0, 3.0), None, Modifiers::default());
    cx.simulate_mouse_move(at(0, 4.0), None, Modifiers::default());
    // The tooltip, with the offset the hint is attached to.
    assert_eq!(events.borrow().as_slice(), [Some(("x".into(), 2))]);
    // The text under a hint has no hover of its own.
    assert!(
        hovers.borrow().iter().all(Option::is_none),
        "{:?}",
        hovers.borrow()
    );
    cx.simulate_mouse_move(at(0, 8.0), None, Modifiers::default());
    assert_eq!(events.borrow().as_slice(), [Some(("x".into(), 2)), None]);
    assert!(
        hovers.borrow().iter().any(Option::is_some),
        "the text beside it does"
    );
}

// ---- caches keyed on the injections --------------------------------------------------------

fn open_view<'a>(
    cx: &'a mut TestAppContext,
    text: &str,
    whitespace: nv_settings::RenderWhitespace,
) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    let text = text.to_string();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut style = EditorStyle {
            render_whitespace: whitespace,
            minimap: None,
            ..EditorStyle::from_theme(&Theme::dark_2026())
        };
        style.display.sticky_scroll.default_model = nv_settings::StickyModel::Indentation;
        EditorView::new(
            nv_editor::testing::editor_with(&text, None, nv_editor::EditorOptions::default()),
            style,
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

#[gpui::test]
fn inline_decorations_arriving_without_an_edit_move_the_whitespace_marks(cx: &mut TestAppContext) {
    let (view, cx) = open_view(cx, "|a b c\n", nv_settings::RenderWhitespace::All);
    repaint(cx);
    let builds = |view: &Entity<EditorView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| v.whitespace_builds())
    };
    let first = builds(&view, cx);
    repaint(cx);
    assert_eq!(builds(&view, cx), first, "a repaint reuses the marks");
    let marks_x = |view: &Entity<EditorView>, cx: &mut VisualTestContext| -> Vec<f32> {
        view.read_with(cx, |v, _| {
            v.last_plan()
                .unwrap()
                .whitespace
                .iter()
                .flat_map(|r| r.glyphs.iter().map(|g| g.x))
                .collect()
        })
    };
    let before = marks_x(&view, cx);
    // A hint before the first space: no edit, so no version change.
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            ed.set_injections(
                InjectOwner::INLAY_HINTS,
                vec![hint(1, InjectSide::Before, "xyz: ", parameter(false))],
            )
        })
    });
    repaint(cx);
    assert_eq!(builds(&view, cx), first + 1, "the marks are built again");
    assert_ne!(marks_x(&view, cx), before, "and sit right of the hint");
}

#[gpui::test]
fn inline_decorations_arriving_without_an_edit_refresh_the_sticky_lines(cx: &mut TestAppContext) {
    let text = "|fn main() {\n    a\n    b\n    c\n    d\n    e\n    f\n    g\n}\n";
    let (view, cx) = open_view(cx, text, nv_settings::RenderWhitespace::None);
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            ed.set_viewport_rows(4);
            ed.set_scroll_row(3.0)
        })
    });
    repaint(cx);
    let builds = |view: &Entity<EditorView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| v.sticky_builds())
    };
    let first = builds(&view, cx);
    assert!(first >= 1);
    repaint(cx);
    assert_eq!(builds(&view, cx), first, "a repaint reuses the widget");
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            ed.set_injections(
                InjectOwner::INLAY_HINTS,
                vec![hint(3, InjectSide::Before, "xyz: ", parameter(false))],
            )
        })
    });
    repaint(cx);
    assert_eq!(builds(&view, cx), first + 1, "the widget is built again");
}

#[gpui::test]
fn a_decoration_on_one_row_shapes_only_that_row_again(cx: &mut TestAppContext) {
    let text: String = (0..12).map(|i| format!("let a{i} = 1;\n")).collect();
    let (view, cx) = open_view(cx, &format!("|{text}"), nv_settings::RenderWhitespace::None);
    // Hints on every row, as a server's reply puts them.
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            let starts: Vec<usize> = std::iter::once(0)
                .chain(text.match_indices('\n').map(|(i, _)| i + 1))
                .take(12)
                .collect();
            let hints = starts
                .iter()
                .map(|s| hint(s + 5, InjectSide::After, ": Num", parameter(false)))
                .collect();
            ed.set_injections(InjectOwner::INLAY_HINTS, hints)
        })
    });
    repaint(cx);
    let shaped = |view: &Entity<EditorView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| v.shaped_rows())
    };
    let rows = shaped(&view, cx);
    assert!(rows >= 8, "{rows} rows are on screen");
    repaint(cx);
    assert_eq!(shaped(&view, cx), rows, "a repaint shapes nothing");
    // The cursor line's annotation (blame) comes in: one row changes, the rest keep their shaping.
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            ed.set_injections(
                InjectOwner::GIT_BLAME,
                vec![hint(
                    13,
                    InjectSide::After,
                    "  you, now",
                    InjectStyle::Annotation,
                )],
            )
        })
    });
    repaint(cx);
    assert_eq!(
        shaped(&view, cx),
        rows + 1,
        "only the annotated row is shaped again"
    );
    // And it moves to another row with the cursor: the old row and the new one.
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            ed.set_injections(
                InjectOwner::GIT_BLAME,
                vec![hint(
                    27,
                    InjectSide::After,
                    "  you, now",
                    InjectStyle::Annotation,
                )],
            )
        })
    });
    repaint(cx);
    assert_eq!(
        shaped(&view, cx),
        rows + 3,
        "the row it left and the row it reached"
    );
}
