//! The line-number modes (`lineNumbers`) and `renderFinalNewline`. Metrics match the test
//! platform: 7.2px per char, 18px rows, a 3-digit column (18 + 22 + 26 = 66px of gutter).
#![allow(clippy::single_range_in_vec_init)]
use nv_display::{WordBreak, WrapIndent, WrapSpec};
use nv_editor::{
    Editor, EditorOptions,
    testing::{editor, editor_with},
};
use nv_editor_view::{
    EditorStyle,
    plan::{
        Decorations, Metrics, MonoMeasure, NumberLabel, RenderPlan, ViewState, build_plan,
        number_label, visible_rows,
    },
};
use nv_settings::{LineNumbers, RenderFinalNewline};
use nv_theme::Theme;
use std::rc::Rc;

const M: Metrics = Metrics {
    line_height: 18.0,
    digit_width: 7.2,
    width: 400.0,
    height: 540.0,
    cursor_width: 2.0,
    minimap_width: 0.0,
    minimap_left: false,
    folding: true,
    glyph_margin: true,
    line_numbers: true,
    line_decorations: 10.0,
};

fn state(mode: LineNumbers) -> ViewState {
    ViewState {
        focused: true,
        cursor_visible: true,
        line_numbers: mode,
        ..ViewState::default()
    }
}

fn plan_with(ed: &mut Editor, m: &Metrics, state: &ViewState) -> RenderPlan {
    let rows = visible_rows(ed.scroll_row(), m, ed.display_row_count());
    let lines = ed.display_lines(rows);
    build_plan(ed, &lines, m, &MonoMeasure(7.2), state)
}

fn plan(ed: &mut Editor, state: &ViewState) -> RenderPlan {
    plan_with(ed, &M, state)
}

fn numbers(p: &RenderPlan) -> Vec<Option<u32>> {
    p.rows.iter().map(|r| r.number).collect()
}

fn lines(n: usize) -> String {
    (0..n)
        .map(|i| format!("l{i}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn number_label_follows_the_three_modes() {
    use NumberLabel::*;
    assert_eq!(number_label(LineNumbers::On, 7, 3, 20), Some(Plain(7)));
    let rel = |line| number_label(LineNumbers::Relative, line, 3, 20);
    assert_eq!(rel(5), Some(Plain(2)));
    assert_eq!(rel(3), Some(CurrentRelative(3)));
    assert_eq!(rel(1), Some(Plain(2)));
    let int = |line| number_label(LineNumbers::Interval, line, 13, 25);
    for line in [10, 13, 20, 25] {
        assert_eq!(int(line), Some(Plain(line)), "line {line}");
    }
    assert_eq!(int(11), None);
    assert_eq!(int(24), None);
    assert_eq!(number_label(LineNumbers::Off, 1, 1, 1), None);
}

#[test]
fn off_removes_the_numbers_and_the_column() {
    let m = Metrics {
        line_numbers: false,
        ..M
    };
    assert_eq!(m.gutter(10).line_numbers_width, 0.0);
    assert_eq!(m.text_x(10), 18.0 + 26.0);
    let mut ed = editor("a\nb|");
    let p = plan_with(&mut ed, &m, &state(LineNumbers::On));
    assert!(numbers(&p).iter().all(Option::is_none));
    let mut custom = state(LineNumbers::On);
    custom.decorations = Rc::new(Decorations {
        numbers: Some(vec![Some(10), Some(20)]),
        ..Decorations::default()
    });
    let p = plan_with(&mut ed, &m, &custom);
    assert!(numbers(&p).iter().all(Option::is_none));
}

#[test]
fn relative_shows_the_distance_and_left_aligns_the_current_line() {
    let mut ed = editor("a\nb\nc|\nd\ne");
    let p = plan(&mut ed, &state(LineNumbers::Relative));
    assert_eq!(numbers(&p), [Some(2), Some(1), Some(3), Some(1), Some(2)]);
    let left: Vec<bool> = p.rows.iter().map(|r| r.number_left).collect();
    assert_eq!(left, [false, false, true, false, false]);
}

#[test]
fn relative_follows_the_primary_cursor() {
    let mut ed = editor("|a\nb\nc\nd\ne‖");
    let p = plan(&mut ed, &state(LineNumbers::Relative));
    assert_eq!(numbers(&p), [Some(4), Some(3), Some(2), Some(1), Some(5)]);
}

#[test]
fn interval_shows_every_tenth_the_current_and_the_last_line() {
    let mut ed = editor(&format!("{}\n|", lines(24)));
    // 25 lines, cursor on the last-but-nothing line 25 would be the last; put it on 13.
    let at = ed.rope().line_to_byte(12);
    ed.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(at)));
    let p = plan(&mut ed, &state(LineNumbers::Interval));
    let shown: Vec<u32> = numbers(&p).into_iter().flatten().collect();
    assert_eq!(shown, [10, 13, 20, 25]);
}

#[test]
fn a_wrapped_line_has_one_number_in_relative_mode_too() {
    let mut ed = editor_with("|aaaa bbbb cccc\nxy", None, EditorOptions::default());
    ed.set_wrap(Some(WrapSpec {
        column: 5,
        indent: WrapIndent::None,
        word_break: WordBreak::Normal,
        tab_size: 4,
    }));
    let p = plan(&mut ed, &state(LineNumbers::Relative));
    assert!(p.rows.len() > 2);
    assert_eq!(p.rows[0].number, Some(1));
    assert!(p.rows[0].number_left);
    assert_eq!(p.rows[1].number, None);
    assert_eq!(p.rows.last().and_then(|r| r.number), Some(1));
}

#[test]
fn the_gutter_width_does_not_depend_on_the_mode() {
    let widths: Vec<f32> = [
        LineNumbers::On,
        LineNumbers::Relative,
        LineNumbers::Interval,
    ]
    .into_iter()
    .map(|mode| {
        let mut ed = editor("a|");
        plan(&mut ed, &state(mode)).number_right
    })
    .collect();
    assert!(widths.windows(2).all(|w| w[0] == w[1]));
    assert_eq!(M.number_right(1000), 18.0 + 29.0);
}

#[test]
fn the_final_empty_line_is_dimmed_by_default_hidden_with_off_and_plain_with_on() {
    let run = |mode: RenderFinalNewline| {
        let mut ed = editor("a\n|");
        let mut s = state(LineNumbers::On);
        s.render_final_newline = mode;
        let p = plan(&mut ed, &s);
        (
            p.rows.iter().map(|r| r.number).collect::<Vec<_>>(),
            p.rows.iter().map(|r| r.dimmed).collect::<Vec<_>>(),
        )
    };
    assert_eq!(
        run(RenderFinalNewline::Dimmed),
        (vec![Some(1), Some(2)], vec![false, true])
    );
    assert_eq!(
        run(RenderFinalNewline::Off),
        (vec![Some(1), None], vec![false, false])
    );
    assert_eq!(
        run(RenderFinalNewline::On),
        (vec![Some(1), Some(2)], vec![false, false])
    );
    // The default is dimmed, as on macOS.
    assert_eq!(
        ViewState::default().render_final_newline,
        RenderFinalNewline::Dimmed
    );
    // A last line with text is no final newline.
    let mut ed = editor("a\nb|");
    assert!(
        plan(&mut ed, &state(LineNumbers::On))
            .rows
            .iter()
            .all(|r| !r.dimmed)
    );
}

#[test]
fn the_dimmed_colour_is_the_themes_or_the_line_number_colour_at_alpha_0_4() {
    let rgba = |c: gpui::Hsla| {
        let c: gpui::Rgba = c.into();
        let b = |v: f32| (v * 255.0).round() as u32;
        b(c.r) << 24 | b(c.g) << 16 | b(c.b) << 8 | b(c.a)
    };
    let style = EditorStyle::from_theme(&Theme::dark_modern());
    assert_eq!(rgba(style.line_number_dimmed), 0x6e768166);
    assert_eq!(style.number_color(true, true), style.line_number_dimmed);
    assert_eq!(style.number_color(true, false), style.active_line_number);
    assert_eq!(style.number_color(false, false), style.line_number);
    let theme = Theme::from_json(
        "dimmed",
        r##"{ "type": "dark", "colors": { "editorLineNumber.dimmedForeground": "#123456" } }"##,
        &|_| None,
    )
    .expect("theme");
    let style = EditorStyle::from_theme(&theme);
    assert_eq!(rgba(style.line_number_dimmed), 0x123456ff);
}

#[test]
fn custom_numbers_beat_the_mode_but_not_off() {
    let mut ed = editor("a\nb|");
    let mut s = state(LineNumbers::Relative);
    s.decorations = Rc::new(Decorations {
        numbers: Some(vec![Some(10), Some(20)]),
        ..Decorations::default()
    });
    assert_eq!(numbers(&plan(&mut ed, &s)), [Some(10), Some(20)]);
    s.line_numbers = LineNumbers::Off;
    assert!(numbers(&plan(&mut ed, &s)).iter().all(Option::is_none));
}
