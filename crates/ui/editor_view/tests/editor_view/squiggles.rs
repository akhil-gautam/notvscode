//! Diagnostic squiggles and inline styles in the RenderPlan (7.2px chars, 18px rows).
use nv_editor::{Diagnostic, Editor, Severity, Squiggle, testing::editor};
use nv_editor_view::plan::{
    Metrics, MonoMeasure, RenderPlan, SquiggleMark, ViewState, build_plan, visible_rows,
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

fn plan(ed: &mut Editor) -> RenderPlan {
    let rows = visible_rows(ed.scroll_row(), &M, ed.display_row_count());
    let lines = ed.display_lines(rows);
    build_plan(ed, &lines, &M, &MonoMeasure(7.2), &ViewState::default())
}

fn d(range: std::ops::Range<usize>, severity: Severity) -> Diagnostic {
    Diagnostic {
        range,
        severity,
        unnecessary: false,
        deprecated: false,
    }
}

fn squiggles(p: &RenderPlan) -> String {
    p.snapshot()
        .lines()
        .filter(|l| l.starts_with("Squiggle"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn squiggles_sit_on_the_row_bottom_errors_painted_last() {
    let mut ed = editor("|let x = bad;\nnext");
    ed.set_diagnostics(&[
        d(8..11, Severity::Error),
        d(4..5, Severity::Warning),
        d(13..17, Severity::Info),
    ]);
    // Text starts at 66; the row's bottom 3px are 15..18. One char rounds to 7px, less
    // than a typical half-width char (7.2), so it grows to 7.2 around its centre.
    assert_eq!(
        squiggles(&plan(&mut ed)),
        "Squiggle Info x=66.0 y=33.0 w=29.0\n\
         Squiggle Warning x=95.0 y=15.0 w=7.2\n\
         Squiggle Error x=124.0 y=15.0 w=22.0"
    );
}

#[test]
fn a_diagnostic_over_a_line_break_squiggles_each_row_part() {
    let mut ed = editor("|ab\ncd\nef");
    ed.set_diagnostics(&[d(1..7, Severity::Error)]);
    // Row 0 from "b" to its end; row 1 whole; row 2 ends one char in (7.0 <
    // 7.2), narrower than half a char, so it grows to one, centred.
    assert_eq!(
        squiggles(&plan(&mut ed)),
        "Squiggle Error x=73.0 y=15.0 w=7.2\n\
         Squiggle Error x=66.0 y=33.0 w=14.0\n\
         Squiggle Error x=66.0 y=51.0 w=7.2"
    );
}

#[test]
fn an_empty_diagnostic_at_a_line_end_shows_half_a_char_centred() {
    let mut ed = editor("|abc");
    ed.set_diagnostics(&[d(3..3, Severity::Warning)]);
    // Centre 88 (3 chars in, rounded), half a char either side, rounded.
    assert_eq!(
        squiggles(&plan(&mut ed)),
        "Squiggle Warning x=84.0 y=15.0 w=7.2"
    );
}

#[test]
fn off_screen_rows_get_no_squiggles_and_deprecated_hints_none() {
    let mut ed = editor("|a\nb\nc\nd\ne\nf");
    let mut deprecated = d(0..1, Severity::Hint);
    deprecated.deprecated = true;
    ed.set_diagnostics(&[d(10..11, Severity::Error), deprecated]);
    assert_eq!(squiggles(&plan(&mut ed)), "");
}

#[test]
fn unnecessary_code_fades_and_deprecated_code_is_struck() {
    let mut ed = editor("|use old;");
    let mut unused = d(0..3, Severity::Hint);
    unused.unnecessary = true;
    let mut old = d(4..7, Severity::Warning);
    old.deprecated = true;
    ed.set_diagnostics(&[unused, old]);
    let snap = plan(&mut ed).snapshot();
    let row = snap.lines().find(|l| l.starts_with("row 0")).unwrap();
    assert!(row.ends_with("[3:-~ 1:- 3:-/ 1:-]"), "{row}");
    assert!(snap.contains("Squiggle Unnecessary x=66.0"));
    assert!(snap.contains("Squiggle Warning x=95.0"));
}

#[test]
fn the_zigzag_repeats_six_pixel_tiles_from_the_left() {
    let mark = SquiggleMark {
        kind: Squiggle::Error,
        x: 10.0,
        y: 15.0,
        w: 7.0,
    };
    let polys = mark.polygons();
    assert_eq!(polys.len(), 6, "two tiles of three polygons");
    assert_eq!(
        polys[0],
        vec![(15.5, 15.0), (12.5, 18.0), (11.1, 18.0), (14.1, 15.0)]
    );
    assert_eq!(polys[3][0], (21.5, 15.0), "the second tile starts 6px on");
    let hint = SquiggleMark {
        kind: Squiggle::Hint,
        x: 10.0,
        y: 15.0,
        w: 7.0,
    };
    assert_eq!(
        hint.dots(),
        vec![(11.0, 16.0), (15.0, 16.0)],
        "the image is not repeated"
    );
}

#[test]
fn a_range_ending_at_the_start_of_a_later_line_leaves_that_line_alone() {
    // VS Code cuts a collapsible range that ends at column 1 of a later line back to the
    // previous line's end: no phantom squiggle on "cd".
    let mut ed = editor("|ab\ncd");
    ed.set_diagnostics(&[d(0..3, Severity::Error)]);
    assert_eq!(
        squiggles(&plan(&mut ed)),
        "Squiggle Error x=66.0 y=15.0 w=14.0"
    );
}

#[test]
fn squiggles_are_culled_to_the_visible_width() {
    let long = "x".repeat(5000);
    let mut ed = editor(&format!("|{long}"));
    ed.set_diagnostics(&[d(0..5000, Severity::Error)]);
    let state = ViewState {
        scroll_x: 2000.0,
        ..ViewState::default()
    };
    let rows = visible_rows(ed.scroll_row(), &M, ed.display_row_count());
    let lines = ed.display_lines(rows);
    let p = build_plan(&ed, &lines, &M, &MonoMeasure(7.2), &state);
    let [mark]: [SquiggleMark; 1] = p.squiggles.clone().try_into().unwrap();
    // The text area is `width - text_x` wide; the mark may overshoot by one repeat period.
    assert!(mark.w <= M.width + 12.0, "w = {}", mark.w);
    assert!(mark.polygons().len() <= 3 * (M.width as usize / 6 + 3));
    // It still covers the visible part, and starts on a tile boundary of the full mark.
    let origin = p.text_x - 2000.0;
    assert!(mark.x <= p.text_x && mark.x + mark.w >= M.width - 1.0);
    assert_eq!((mark.x - origin) % 12.0, 0.0);
    // A mark entirely off to the left is dropped.
    let state = ViewState {
        scroll_x: 4000.0,
        ..ViewState::default()
    };
    ed.set_diagnostics(&[d(0..100, Severity::Error)]);
    let p = build_plan(&ed, &lines, &M, &MonoMeasure(7.2), &state);
    assert!(p.squiggles.is_empty());
}
