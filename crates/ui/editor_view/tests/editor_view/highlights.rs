//! The matching-bracket and selection highlights as the plan, the overview ruler and the view
//! frame carry them. Metrics match the test platform: 7.2px per char, 18px rows, text at 66.
#![allow(clippy::single_range_in_vec_init)]
use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};
use nv_editor::{
    Editor, EditorOptions,
    testing::{editor, editor_with, type_into},
};
use nv_editor_view::{
    EditorStyle, EditorView,
    overview::{Lane, build_overview},
    plan::{
        Metrics, MinimapMark, MinimapMarkKind, MonoMeasure, RectKind, RenderPlan, ViewState,
        build_plan, refresh_highlights, visible_rows,
    },
    style::rgba_u32,
};
use nv_settings::DisplaySettings;
use nv_text::{SelRange, Selections};
use nv_theme::Theme;
use std::{rc::Rc, time::Duration};

const M: Metrics = Metrics {
    line_height: 18.0,
    digit_width: 7.2,
    width: 400.0,
    height: 400.0,
    cursor_width: 2.0,
    minimap_width: 0.0,
    minimap_left: false,
    folding: true,
    glyph_margin: true,
    line_numbers: true,
    line_decorations: 10.0,
};

fn focused() -> ViewState {
    ViewState {
        focused: true,
        cursor_visible: true,
        ..ViewState::default()
    }
}

fn plan(ed: &mut Editor, state: &ViewState) -> RenderPlan {
    let rows = visible_rows(ed.scroll_row(), &M, ed.display_row_count());
    let lines = ed.display_lines(rows);
    build_plan(ed, &lines, &M, &MonoMeasure(7.2), state)
}

fn display() -> DisplaySettings {
    DisplaySettings::default()
}

/// The state a focused editor's frame would build, through `refresh_highlights`.
fn with_highlights(ed: &mut Editor) -> ViewState {
    let h = refresh_highlights(ed, &display(), true, true, &Rc::from([]));
    ViewState {
        bracket_match: h.brackets,
        selection_highlights: h.selection,
        ..focused()
    }
}

fn of_kind(plan: &RenderPlan, kind: RectKind) -> Vec<(f32, f32, f32, f32)> {
    plan.rects
        .iter()
        .filter(|r| r.kind == kind)
        .map(|r| (r.x, r.y, r.w, r.h))
        .collect()
}

fn u32_of(c: gpui::Hsla) -> u32 {
    let c: gpui::Rgba = c.into();
    rgba_u32(nv_theme::Rgba {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    })
}

#[test]
fn an_unfocused_editor_highlights_no_brackets() {
    let mut ed = editor("(a b)|");
    let h = refresh_highlights(&mut ed, &display(), false, false, &Rc::from([]));
    assert!(h.brackets.is_empty());
    // The plan paints exactly what its state lists.
    let p = plan(&mut ed, &ViewState::default());
    assert!(of_kind(&p, RectKind::BracketMatch).is_empty());
    // The find input has focus: the editor's widget does, its text does not.
    let h = refresh_highlights(&mut ed, &display(), false, true, &Rc::from([]));
    assert_eq!(h.brackets.len(), 1);
}

#[test]
fn a_pair_is_painted_as_two_boxes() {
    let mut ed = editor("(a b)|");
    let mut state = with_highlights(&mut ed);
    state.find_matches = Rc::<[_]>::from(vec![1..2]).as_ref().to_vec().into();
    let p = plan(&mut ed, &state);
    let boxes = of_kind(&p, RectKind::BracketMatch);
    let close = |a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)| {
        [a.0 - b.0, a.1 - b.1, a.2 - b.2, a.3 - b.3]
            .iter()
            .all(|d| d.abs() < 1e-3)
    };
    assert_eq!(boxes.len(), 2);
    assert!(close(boxes[0], (66.0, 0.0, 7.2, 18.0)), "{boxes:?}");
    assert!(
        close(boxes[1], (66.0 + 4.0 * 7.2, 0.0, 7.2, 18.0)),
        "{boxes:?}"
    );
    let first_bracket = p
        .rects
        .iter()
        .position(|r| r.kind == RectKind::BracketMatch)
        .expect("a bracket box");
    let last_find = p
        .rects
        .iter()
        .rposition(|r| r.kind == RectKind::FindMatch)
        .expect("a find match");
    assert!(last_find < first_bracket);
}

#[test]
fn the_bracket_colours_come_from_the_theme() {
    let style = EditorStyle::from_theme(&Theme::dark_modern());
    let h = &style.highlights;
    assert_eq!(u32_of(h.bracket_background), 0x0064001a);
    assert_eq!(h.bracket_border.map(u32_of), Some(0x888888ff));
    assert_eq!(h.bracket_foreground, None);
    // A foreground marks the two brackets' runs.
    let mut ed = editor("a(b)|");
    let mut state = with_highlights(&mut ed);
    state.bracket_match_foreground = true;
    let p = plan(&mut ed, &state);
    let marked: Vec<(usize, bool)> = {
        let mut at = 0;
        p.rows[0]
            .runs
            .iter()
            .map(|r| {
                let out = (at, r.match_foreground);
                at += r.len;
                out
            })
            .collect()
    };
    assert_eq!(
        marked
            .iter()
            .filter(|(_, m)| *m)
            .map(|(at, _)| *at)
            .collect::<Vec<_>>(),
        [1, 3]
    );
    state.bracket_match_foreground = false;
    assert!(
        plan(&mut ed, &state).rows[0]
            .runs
            .iter()
            .all(|r| !r.match_foreground)
    );
}

#[test]
fn a_matched_pair_gets_overview_marks_and_an_enclosing_one_does_not() {
    let style = EditorStyle::from_theme(&Theme::dark_modern());
    let m = Metrics {
        line_height: 20.0,
        digit_width: 8.0,
        width: 800.0,
        height: 400.0,
        ..M
    };
    let far = format!("(a{}b)|", "\n".repeat(60));
    let mut ed = editor(&far);
    let state = with_highlights(&mut ed);
    let ruler = build_overview(&ed, &state, &m, &style).expect("a ruler");
    let marks: Vec<_> = ruler
        .marks
        .iter()
        .filter(|k| k.lane == Lane::Center)
        .collect();
    assert_eq!(marks.len(), 2);
    assert!(marks.iter().all(|k| k.rgba == 0xa0a0a0ff));
    // Both brackets on one row are one range of the collector.
    let mut ed = editor("(a b)|");
    let state = with_highlights(&mut ed);
    let ruler = build_overview(&ed, &state, &m, &style).expect("a ruler");
    assert_eq!(
        ruler
            .marks
            .iter()
            .filter(|k| k.lane == Lane::Center)
            .count(),
        1
    );
    // Inside a pair, not touching a bracket: no mark.
    let mut ed = editor("(a |b)");
    let state = with_highlights(&mut ed);
    assert_eq!(state.bracket_match.len(), 1);
    let ruler = build_overview(&ed, &state, &m, &style).expect("a ruler");
    assert!(ruler.marks.iter().all(|k| k.lane != Lane::Center));
}

#[test]
fn the_selection_highlight_is_a_rect_a_minimap_mark_and_an_overview_mark() {
    let style = EditorStyle::from_theme(&Theme::dark_modern());
    let mut ed = editor("foo\n«foo»");
    let mut state = with_highlights(&mut ed);
    state.minimap = Some(nv_editor_view::minimap::MinimapOptions::default());
    let p = plan(&mut ed, &state);
    let found = of_kind(&p, RectKind::SelectionHighlight);
    assert_eq!(found.len(), 1);
    let (x, y, w, h) = found[0];
    assert_eq!((x, y, h), (66.0, 0.0, 18.0));
    assert!((w - 21.6).abs() < 1e-3, "{w}");
    assert_eq!(
        &*p.minimap_marks,
        [MinimapMark {
            row: 0,
            kind: MinimapMarkKind::SelectionHighlight,
            start_col: 0,
            end_col: 3
        }]
    );
    let ruler = build_overview(&ed, &state, &M, &style).expect("a ruler");
    let centre: Vec<_> = ruler
        .marks
        .iter()
        .filter(|k| k.lane == Lane::Center)
        .collect();
    assert_eq!(centre.len(), 1);
    assert_eq!(centre[0].rgba, 0xa0a0a0cc);
}

#[test]
fn the_selection_highlight_background_has_half_the_theme_alpha() {
    // Dark Modern's `#add6ff26` has alpha 38; the theme participant's `.transparent(0.5)`.
    let style = EditorStyle::from_theme(&Theme::dark_modern());
    assert_eq!(u32_of(style.highlights.selection_background), 0xadd6ff13);
    assert_eq!(u32_of(style.highlights.minimap_selection), 0xadd6ff26);
    assert_eq!(style.highlights.selection_border, None);
}

#[test]
fn a_document_highlight_provider_hides_the_overview_and_minimap_marks_but_not_the_rect() {
    let style = EditorStyle::from_theme(&Theme::dark_modern());
    let mut ed = editor("foo\n«foo»");
    let mut state = with_highlights(&mut ed);
    state.minimap = Some(nv_editor_view::minimap::MinimapOptions::default());
    state.document_highlights_active = true;
    let p = plan(&mut ed, &state);
    assert_eq!(of_kind(&p, RectKind::SelectionHighlight).len(), 1);
    assert!(p.minimap_marks.is_empty());
    let ruler = build_overview(&ed, &state, &M, &style).expect("a ruler");
    assert!(ruler.marks.iter().all(|k| k.lane != Lane::Center));
}

// ---- the view -----------------------------------------------------------------------------

fn open<'a>(
    cx: &'a mut TestAppContext,
    marked: &str,
) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    let marked = marked.to_string();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let style = EditorStyle {
            minimap: None,
            ..EditorStyle::from_theme(&Theme::dark_2026())
        };
        EditorView::new(
            editor_with(&marked, None, EditorOptions::default()),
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

fn repaint(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

fn advance(cx: &mut VisualTestContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
    repaint(cx);
}

fn rects(view: &Entity<EditorView>, cx: &mut VisualTestContext, kind: RectKind) -> Vec<(f32, f32)> {
    view.read_with(cx, |v, _| {
        v.last_plan()
            .expect("a frame")
            .rects
            .iter()
            .filter(|r| r.kind == kind)
            .map(|r| (r.x, r.y))
            .collect()
    })
}

fn select(view: &Entity<EditorView>, cx: &mut VisualTestContext, from: usize, to: usize) {
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            ed.set_selections(Selections::single(SelRange::new(from, to)))
        })
    });
}

#[gpui::test]
fn a_selection_change_updates_at_once_and_an_edit_waits_300ms(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "foo bar foo\nfoo\n|");
    repaint(cx);
    assert!(rects(&view, cx, RectKind::SelectionHighlight).is_empty());
    // Selecting `foo` shows the other two in the next frame.
    select(&view, cx, 0, 3);
    repaint(cx);
    assert_eq!(rects(&view, cx, RectKind::SelectionHighlight).len(), 2);
    // An edit elsewhere clears them, and they wait.
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            let end = ed.rope().len_bytes();
            let sel = ed.selections().clone();
            ed.set_selections(Selections::single(SelRange::cursor(end)));
            type_into(ed, "x");
            ed.set_selections(sel);
        })
    });
    repaint(cx);
    assert!(rects(&view, cx, RectKind::SelectionHighlight).is_empty());
    advance(cx, 299);
    assert!(rects(&view, cx, RectKind::SelectionHighlight).is_empty());
    advance(cx, 1);
    assert_eq!(rects(&view, cx, RectKind::SelectionHighlight).len(), 2);
    // Collapsing the selection clears them without waiting.
    select(&view, cx, 0, 0);
    repaint(cx);
    assert!(rects(&view, cx, RectKind::SelectionHighlight).is_empty());
    // A change of the find widget's options is a find-state change: searched at once.
    select(&view, cx, 0, 3);
    repaint(cx);
    assert_eq!(rects(&view, cx, RectKind::SelectionHighlight).len(), 2);
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| ed.set_find_options(false, true, true))
    });
    repaint(cx);
    assert_eq!(rects(&view, cx, RectKind::SelectionHighlight).len(), 2);
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| ed.set_find_options(false, false, true))
    });
    repaint(cx);
    assert_eq!(rects(&view, cx, RectKind::SelectionHighlight).len(), 2);
}

#[gpui::test]
fn brackets_update_after_a_cursor_move_without_waiting_for_a_frame_timer(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "(a)\n[b]\n|");
    repaint(cx);
    assert!(rects(&view, cx, RectKind::BracketMatch).is_empty());
    select(&view, cx, 1, 1);
    repaint(cx);
    let first = rects(&view, cx, RectKind::BracketMatch);
    assert_eq!(first.len(), 2);
    assert!(first.iter().all(|&(_, y)| y == 0.0));
    // From `(a)` to inside `[b]`: the next frame already shows the other pair.
    select(&view, cx, 5, 5);
    repaint(cx);
    let second = rects(&view, cx, RectKind::BracketMatch);
    assert_eq!(second.len(), 2);
    assert!(second.iter().all(|&(_, y)| y == 18.0));
}
