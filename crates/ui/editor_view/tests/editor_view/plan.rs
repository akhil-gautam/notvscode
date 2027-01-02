//! RenderPlan snapshots. Metrics match the test platform: 7.2px per char at 12px, 18px rows.
use nv_editor::{
    Editor, EditorOptions,
    testing::{editor, editor_with},
};
use nv_editor_view::plan::{
    Decorations, LineKind, LineMeasure, Metrics, MonoMeasure, QuickDiffKind, QuickDiffMark,
    RectKind, RenderPlan, TextKind, ViewState, WordHighlight, build_plan, marked_in_line,
    rows_to_shape, runs_for, visible_rows,
};
use std::rc::Rc;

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

#[test]
fn gutter_uses_the_workbench_three_digit_minimum_and_text_starts_after_decorations() {
    assert_eq!(M.number_right(3), 18.0 + 22.0);
    // VS Code rounds the digit column: `Math.round(max(digits, minChars) * maxDigitWidth)`.
    assert_eq!(M.number_right(1_000), 18.0 + 29.0);
    assert_eq!(M.number_right(123_456), 18.0 + 43.0);
    assert_eq!(M.text_x(3), 18.0 + 22.0 + 26.0);
    assert_eq!(M.full_rows(), 3);
}

#[test]
fn a_four_line_document_at_12pt_menlo_lays_out_like_vs_code() {
    // Menlo 12: 18px lines, maxDigitWidth 7.224609375 (1479/2048 em).
    let menlo = Metrics {
        line_height: 18.0,
        digit_width: 7.224_609_4,
        width: 786.0,
        height: 800.0,
        cursor_width: 2.0,
        minimap_width: 0.0,
        minimap_left: false,
        folding: true,
        glyph_margin: true,
        line_numbers: true,
        line_decorations: 10.0,
    };
    // glyph margin 18 (lineHeight x 1 lane), numbers round(3 x 7.22) = 22, decorations
    // 10 + 16 (folding): contentLeft 66.
    assert_eq!(menlo.number_right(4), 40.0);
    assert_eq!(menlo.text_x(4), 66.0);
    assert_eq!(menlo.content_width(4), 786.0 - 66.0);
    let g = menlo.gutter(4);
    assert_eq!(
        (g.glyph_margin_left, g.glyph_margin_width),
        (0.0, 18.0),
        "glyph margin"
    );
    assert_eq!((g.line_numbers_left, g.line_numbers_width), (18.0, 22.0));
    assert_eq!((g.decorations_left, g.decorations_width), (40.0, 26.0));
    assert_eq!(g.content_left, 66.0);
}

#[test]
fn visible_rows_cover_partial_rows_and_clamp() {
    assert_eq!(visible_rows(0.0, &M, 100), 0..4);
    assert_eq!(visible_rows(2.5, &M, 100), 2..6);
    assert_eq!(visible_rows(0.0, &M, 2), 0..2);
    assert_eq!(visible_rows(5.0, &M, 2), 2..2);
    let flat = Metrics {
        line_height: 0.0,
        ..M
    };
    assert!(visible_rows(0.0, &flat, 100).end <= 100);
    assert!(visible_rows(f32::INFINITY, &M, 100).end <= 100);
}

#[test]
fn mono_measure_clips_inside_a_char() {
    let mut ed = editor("é|");
    let lines = ed.display_lines(0..1);
    assert_eq!(MonoMeasure(7.2).x_for_index(&lines[0], 1), 0.0);
}

#[test]
fn snapshot_of_a_highlighted_rust_file_with_a_cursor() {
    let mut ed = editor_with(
        "fn main() {\n    |let x = 1;\n}",
        Some("rust"),
        EditorOptions::default(),
    );
    let snap = plan(&mut ed, &focused()).snapshot();
    let expected = "\
text_x=66.0 numbers_right=40.0
row 0 y=0.0 n=1 \"fn main() {\" [2:keyword 1:- 4:function 2:punctuation.bracket 1:- 1:punctuation.bracket]
row 1 y=18.0 n=2* \"    let x = 1;\" [4:- 3:keyword.storage.type 5:- 1:number 1:punctuation.delimiter]
row 2 y=36.0 n=3 \"}\" [1:punctuation.bracket]
CurrentLine x=66.0 y=18.0 w=334.0 h=18.0
Cursor x=94.0 y=18.0 w=2.0 h=18.0
ScrollbarThumb x=386.0 y=0.0 w=14.0 h=32.0 r=4/4/4/4
";
    assert_eq!(snap, expected);
}

#[test]
fn selection_across_lines_adds_an_eol_sliver_and_hides_the_line_highlight() {
    // VS Code rounds each range's left and width (`HorizontalRange`), rounds the corners that
    // stick out (3px) and joins inner corners with a 10px selection piece under an
    // editor-background piece rounded the other way (`SelectionsOverlay`).
    let mut ed = editor("a«b\ncd|»e");
    let snap = plan(&mut ed, &focused()).snapshot();
    let expected = "\
text_x=66.0 numbers_right=40.0
row 0 y=0.0 n=1 \"ab\" [2:-]
row 1 y=18.0 n=2* \"cde\" [3:-]
Selection x=63.0 y=0.0 w=10.0 h=18.0
SelectionCutout x=63.0 y=0.0 w=10.0 h=18.0 r=0/0/3/0
Selection x=80.0 y=18.0 w=10.0 h=18.0
SelectionCutout x=80.0 y=18.0 w=10.0 h=18.0 r=3/0/0/0
Selection x=73.0 y=0.0 w=14.0 h=18.0 r=3/3/3/0
Selection x=66.0 y=18.0 w=14.0 h=18.0 r=3/0/3/3
Cursor x=79.0 y=18.0 w=2.0 h=18.0
ScrollbarThumb x=386.0 y=0.0 w=14.0 h=40.0 r=4/4/4/4
";
    assert_eq!(snap, expected);
}

#[test]
fn aligned_edges_stay_square_and_a_selection_ending_at_a_line_start_squares_the_corner() {
    // The last line holds a zero-width range at column 1 (VS Code reads one), so the corner
    // above it is flush on the left; the empty middle line is the newline sliver only.
    let mut ed = editor("«ab\n\n|»c");
    let snap = plan(&mut ed, &focused()).snapshot();
    let rects: Vec<&str> = snap.lines().filter(|l| !l.starts_with("row")).collect();
    assert_eq!(
        rects,
        [
            "text_x=66.0 numbers_right=40.0",
            "Selection x=73.0 y=18.0 w=10.0 h=18.0",
            "SelectionCutout x=73.0 y=18.0 w=10.0 h=18.0 r=3/0/0/0",
            "Selection x=66.0 y=0.0 w=22.0 h=18.0 r=3/3/3/0",
            "Selection x=66.0 y=18.0 w=7.0 h=18.0 r=0/0/3/0",
            "Cursor x=66.0 y=36.0 w=2.0 h=18.0",
            "ScrollbarThumb x=386.0 y=0.0 w=14.0 h=32.0 r=4/4/4/4",
        ]
    );
}

#[test]
fn with_several_selections_each_is_inset_a_pixel_top_and_bottom() {
    // `_actualRenderOneSelection`: top 1px on its first line, bottom 1px on its last line.
    let mut ed = editor("«ab\nc|»d|");
    let snap = plan(&mut ed, &focused()).snapshot();
    assert!(
        snap.contains("Selection x=66.0 y=1.0 w=22.0 h=17.0 r=3/3/3/0"),
        "{snap}"
    );
    assert!(
        snap.contains("Selection x=66.0 y=18.0 w=7.0 h=17.0 r=0/0/3/3"),
        "{snap}"
    );
    let mut ed = editor("«a|» «b|»");
    let snap = plan(&mut ed, &focused()).snapshot();
    assert!(
        snap.contains("Selection x=66.0 y=1.0 w=7.0 h=17.0 r=3/3/3/3"),
        "{snap}"
    );
    assert!(
        snap.contains("Selection x=80.0 y=1.0 w=7.0 h=17.0 r=3/3/3/3"),
        "{snap}"
    );
}

#[test]
fn neighbour_rows_outside_the_viewport_shape_the_corners() {
    let text: String = (0..10).map(|_| "xx\n").collect();
    let mut ed = editor(&format!("«{text}|»"));
    ed.set_scroll_row(2.0);
    let total = ed.display_row_count();
    let rows = rows_to_shape(ed.scroll_row(), &M, total);
    assert_eq!(rows, 1..7);
    let lines = ed.display_lines(rows);
    let p = build_plan(&ed, &lines, &M, &MonoMeasure(7.2), &focused());
    // Only rows in the viewport are planned.
    let planned: Vec<u32> = p.rows.iter().map(|r| r.row).collect();
    assert_eq!(planned, [2, 3, 4]);
    let snap = p.snapshot();
    // Row 2 continues the row above: its top corners are flush.
    assert!(
        snap.contains("Selection x=66.0 y=0.0 w=22.0 h=18.0\n"),
        "{snap}"
    );
    assert!(!snap.contains("y=-18.0"), "{snap}");
}

#[test]
fn tabs_expand_and_cursors_sit_at_visual_columns() {
    let mut ed = editor("\t|x");
    let snap = plan(&mut ed, &focused()).snapshot();
    assert!(snap.contains("row 0 y=0.0 n=1* \"    x\""), "{snap}");
    assert!(snap.contains("Cursor x=94.0"), "{snap}");
}

#[test]
fn unfocused_or_blinked_off_draws_no_cursor() {
    let mut ed = editor("a|b");
    for state in [
        ViewState::default(),
        ViewState {
            focused: true,
            cursor_visible: false,
            ..ViewState::default()
        },
    ] {
        let snap = plan(&mut ed, &state).snapshot();
        assert!(!snap.contains("Cursor"), "{snap}");
        assert!(snap.contains("CurrentLine"), "{snap}");
    }
}

#[test]
fn every_cursor_is_drawn_but_only_the_primary_row_number_is_active() {
    // VS Code `LineNumbersOverlay`: `active-line-number` follows `selections[0]`.
    let mut ed = editor("a|\nb|\nc");
    let snap = plan(&mut ed, &focused()).snapshot();
    assert_eq!(snap.matches("Cursor").count(), 2, "{snap}");
    assert_eq!(snap.matches("CurrentLine").count(), 2, "{snap}");
    assert!(
        snap.contains("n=1 ") && snap.contains("n=2*") && snap.contains("n=3 "),
        "{snap}"
    );
    let mut ed = editor("a‖\nb|\nc");
    let snap = plan(&mut ed, &focused()).snapshot();
    assert!(snap.contains("n=1*") && snap.contains("n=2 "), "{snap}");
}

#[test]
fn any_non_empty_selection_hides_every_current_line_highlight() {
    // `_selectionIsEmpty = selections.every(isEmpty)`.
    let mut ed = editor("a|\n«b|»\nc");
    let snap = plan(&mut ed, &focused()).snapshot();
    assert!(!snap.contains("CurrentLine"), "{snap}");
    // Two cursors on one row give one highlight.
    let mut ed = editor("a|b|");
    let snap = plan(&mut ed, &focused()).snapshot();
    assert_eq!(snap.matches("CurrentLine").count(), 1, "{snap}");
}

#[test]
fn fractional_scroll_offsets_rows_and_moves_the_thumb() {
    let text: String = (0..20).map(|i| format!("{i}\n")).collect();
    let mut ed = editor(&format!("|{text}"));
    ed.set_scroll_row(2.5);
    let p = plan(&mut ed, &ViewState::default());
    assert_eq!(p.rows[0].row, 2);
    assert_eq!(p.rows[0].y, -9.0);
    let thumb = p
        .rects
        .iter()
        .find(|r| r.kind == nv_editor_view::plan::RectKind::ScrollbarThumb)
        .unwrap();
    assert_eq!(thumb.x, 400.0 - 14.0);
    assert_eq!(thumb.h, 20.0);
    assert!(thumb.y > 0.0);
}

#[test]
fn short_documents_have_no_scrollbar() {
    let mut ed = editor("|a");
    let snap = plan(&mut ed, &focused()).snapshot();
    assert!(!snap.contains("ScrollbarThumb"), "{snap}");
}

#[test]
fn marked_text_is_underlined() {
    let mut ed = editor("ab|");
    let lines = ed.display_lines(0..1);
    let m = marked_in_line(&lines[0], Some(&(1..2)));
    assert_eq!(m, Some(1..2));
    let runs = runs_for(&lines[0], m);
    assert_eq!(runs.len(), 2);
    assert!(!runs[0].underline && runs[1].underline);
    let state = ViewState {
        marked: Some(1..2),
        ..focused()
    };
    assert!(plan(&mut ed, &state).snapshot().contains("[1:- 1:-_]"));
}

#[test]
fn control_characters_render_as_pictures() {
    let mut ed = editor("a\u{1}|b");
    let snap = plan(&mut ed, &focused()).snapshot();
    assert!(snap.contains("\"a\u{2401}b\""), "{snap}");
}

#[test]
fn horizontal_scroll_shifts_the_text_and_sizes_a_12px_scrollbar() {
    let mut ed = editor(&format!("xxxxx|{}", "x".repeat(55)));
    let state = ViewState {
        scroll_x: 20.0,
        max_line_width: 432.0,
        ..focused()
    };
    let snap = plan(&mut ed, &state).snapshot();
    // Text area 334 wide; scroll width 432 + 4 x 7.2 + 14 = 474.8. VS Code ScrollbarState:
    // available 334 - 14 = 320, slider round(max(20, floor(334 x 320 / 474.8))) = 225 at
    // round(20 x (320 - 225) / (474.8 - 334)) = 13.
    assert!(
        snap.starts_with("text_x=66.0 numbers_right=40.0 scroll_x=20.0\n"),
        "{snap}"
    );
    assert!(snap.contains("Cursor x=81.0 y=0.0"), "{snap}");
    assert!(snap.contains("CurrentLine x=66.0 y=0.0 w=334.0"), "{snap}");
    assert!(
        snap.contains("HorizontalScrollbarThumb x=79.0 y=42.0 w=225.0 h=12.0 r=4/4/4/4"),
        "{snap}"
    );
}

#[test]
fn find_matches_scope_and_current_match_are_painted_over_selections() {
    let mut ed = editor("|ab ab\ncd ab");
    let state = ViewState {
        find_matches: vec![0..2, 3..5, 10..12].into(),
        current_match: Some(3..5),
        find_scope: std::iter::once(7..12).collect(),
        ..focused()
    };
    let snap = plan(&mut ed, &state).snapshot();
    let kinds: Vec<&str> = snap
        .lines()
        .filter_map(|l| l.split(' ').next())
        .filter(|k| k.starts_with("Find") || k.starts_with("CurrentFind"))
        .collect();
    assert_eq!(
        kinds,
        ["FindScope", "FindMatch", "CurrentFindMatch", "FindMatch"],
        "{snap}"
    );
    assert!(snap.contains("CurrentFindMatch x="), "{snap}");
}

#[test]
fn a_range_highlight_paints_its_whole_lines_under_the_find_decorations() {
    // The outline preview's `rangeHighlight` decoration (`isWholeLine`).
    let mut ed = editor("|ab\ncd\nef");
    let state = ViewState {
        range_highlight: Some(1..4),
        find_matches: std::iter::once(0..2).collect(),
        ..focused()
    };
    let snap = plan(&mut ed, &state).snapshot();
    let kinds: Vec<&str> = snap
        .lines()
        .filter_map(|l| l.split(' ').next())
        .filter(|k| k.starts_with("RangeHighlight") || k.starts_with("Find"))
        .collect();
    assert_eq!(
        kinds,
        ["RangeHighlight", "RangeHighlight", "FindMatch"],
        "{snap}"
    );
    let rows: Vec<&str> = snap
        .lines()
        .filter(|l| l.starts_with("RangeHighlight"))
        .collect();
    assert!(rows[1].contains("y=18"), "the second line: {snap}");
}

fn decorated(decorations: Decorations) -> ViewState {
    ViewState {
        decorations: Rc::new(decorations),
        ..ViewState::default()
    }
}

#[test]
fn quick_diff_marks_sit_in_the_line_decorations_lane() {
    let mut ed = editor("|one\ntwo\nthree\nfour\nfive");
    let mark = |kind, rows, secondary| QuickDiffMark {
        kind,
        rows,
        secondary,
    };
    let state = decorated(Decorations {
        marks: vec![
            mark(QuickDiffKind::Added, 0..1, false),
            mark(QuickDiffKind::Deleted, 0..1, false),
            mark(QuickDiffKind::Modified, 1..3, true),
            // Below the viewport, and past the end of the buffer (marks from before an edit).
            mark(QuickDiffKind::Modified, 3..4, false),
            mark(QuickDiffKind::Added, 40..50, false),
        ],
        ..Decorations::default()
    });
    let p = plan(&mut ed, &state);
    let marks: Vec<(RectKind, f32, f32, f32, f32)> = p
        .rects
        .iter()
        .filter(|r| matches!(r.kind, RectKind::QuickDiff { .. }))
        .map(|r| (r.kind, r.x, r.y, r.w, r.h))
        .collect();
    let kind = |kind, secondary| RectKind::QuickDiff { kind, secondary };
    // The lane starts at 40 (glyph margin 18, numbers 22); marks are 5px in and 3px wide, a
    // deletion a 4 x 8 triangle on the row's bottom edge.
    assert_eq!(
        marks,
        [
            (kind(QuickDiffKind::Added, false), 45.0, 0.0, 3.0, 18.0),
            (kind(QuickDiffKind::Deleted, false), 45.0, 14.0, 4.0, 8.0),
            (kind(QuickDiffKind::Modified, true), 45.0, 18.0, 3.0, 18.0),
            (kind(QuickDiffKind::Modified, true), 45.0, 36.0, 3.0, 18.0),
        ]
    );
}

#[test]
fn diff_line_bands_stay_inside_the_editor_when_scrolled_mid_line() {
    // Scrolled half a row: the first and last rows stick out of the 54px view; their
    // bands are cut at its edges instead of painting over what is above and below.
    let mut ed = editor("|a\nb\nc\nd\ne\nf\ng\nh");
    ed.set_scroll_row(0.5);
    let state = decorated(Decorations {
        lines: vec![(0..4, LineKind::Inserted), (4..8, LineKind::Removed)],
        ..Decorations::default()
    });
    let p = plan(&mut ed, &state);
    let bands: Vec<(f32, f32)> = p
        .rects
        .iter()
        .filter(|r| matches!(r.kind, RectKind::Line(_)))
        .map(|r| (r.y, r.h))
        .collect();
    assert_eq!(bands, [(0.0, 9.0), (9.0, 18.0), (27.0, 18.0), (45.0, 9.0)]);
}

#[test]
fn a_diff_pane_paints_line_and_char_backgrounds_and_its_own_numbers() {
    let mut ed = editor("|same\nnew line\n\nend");
    let state = decorated(Decorations {
        lines: vec![(1..2, LineKind::Inserted), (2..3, LineKind::Padding)],
        text: vec![(5..8, TextKind::Inserted)],
        // Shorter than the buffer: the rest have no number.
        numbers: Some(vec![Some(1), Some(2), None]),
        ..Decorations::default()
    });
    let p = plan(&mut ed, &state);
    assert_eq!(
        p.rows.iter().map(|r| r.number).collect::<Vec<_>>(),
        [Some(1), Some(2), None]
    );
    let rects: Vec<(RectKind, f32, f32, f32)> = p
        .rects
        .iter()
        .filter(|r| matches!(r.kind, RectKind::Line(_) | RectKind::Text(_)))
        .map(|r| (r.kind, r.x, r.y, r.w))
        .collect();
    // An inserted line spans the gutter and the text; padding only the text area.
    assert_eq!(
        rects,
        [
            (RectKind::Line(LineKind::Inserted), 0.0, 18.0, 400.0),
            (RectKind::Line(LineKind::Padding), 66.0, 36.0, 334.0),
            (RectKind::Text(TextKind::Inserted), 66.0, 18.0, 3.0 * 7.2),
        ]
    );
    assert_eq!(
        p.rects[0].kind,
        RectKind::Line(LineKind::Inserted),
        "line backgrounds paint first"
    );
}

#[test]
fn diff_panes_drop_the_folding_lane_and_sign_their_changed_lines() {
    let pane = Metrics {
        folding: false,
        ..M
    };
    assert_eq!(pane.text_x(3), 18.0 + 22.0 + 10.0);
    // The inline diff editor has no glyph margin either.
    let inline = Metrics {
        folding: false,
        glyph_margin: false,
        line_numbers: true,
        ..M
    };
    assert_eq!(inline.gutter(3).line_numbers_left, 0.0);
    assert_eq!(inline.text_x(3), 22.0 + 10.0);
    let mut ed = editor("|kept\nadded\ngone");
    let state = decorated(Decorations {
        lines: vec![(1..2, LineKind::Inserted), (2..3, LineKind::Removed)],
        signs: true,
        ..Decorations::default()
    });
    let rows = visible_rows(ed.scroll_row(), &pane, ed.display_row_count());
    let lines = ed.display_lines(rows);
    let p = build_plan(&ed, &lines, &pane, &MonoMeasure(7.2), &state);
    let signs: Vec<(RectKind, f32, f32, f32)> = p
        .rects
        .iter()
        .filter(|r| matches!(r.kind, RectKind::Sign(_)))
        .map(|r| (r.kind, r.x, r.y, r.w))
        .collect();
    assert_eq!(
        signs,
        [
            (RectKind::Sign(LineKind::Inserted), 40.0, 18.0, 10.0),
            (RectKind::Sign(LineKind::Removed), 40.0, 36.0, 10.0),
        ]
    );
    assert_eq!(p.text_x, 50.0);
}

#[test]
fn snippet_placeholders_are_painted_at_least_two_pixels_wide() {
    let mut ed = editor("|");
    let cursor = 0..0;
    ed.insert_snippet("f(${1:ab}, $2)", &[cursor], &|_| None)
        .unwrap();
    let p = plan(&mut ed, &focused());
    let rects: Vec<(nv_editor_view::plan::RectKind, f32, f32)> = p
        .rects
        .iter()
        .filter(|r| {
            matches!(
                r.kind,
                nv_editor_view::plan::RectKind::SnippetTabstop
                    | nv_editor_view::plan::RectKind::SnippetFinalTabstop
            )
        })
        .map(|r| (r.kind, ((r.x - p.text_x) * 10.0).round() / 10.0, r.w))
        .collect();
    use nv_editor_view::plan::RectKind::{SnippetFinalTabstop, SnippetTabstop};
    // `f(ab, )`: `ab` at column 2, the empty `$2` at 6 and `$0` at 7 (7.2px columns).
    assert_eq!(
        rects,
        vec![
            (SnippetTabstop, 14.4, 14.4),
            (SnippetTabstop, 43.2, 2.0),
            (SnippetFinalTabstop, 50.4, 2.0),
        ]
    );
}

#[test]
fn word_highlights_are_painted_by_kind_under_the_find_matches() {
    let mut ed = editor("|ab ab\ncd ab");
    let state = ViewState {
        find_matches: std::iter::once(3..5).collect(),
        word_highlights: vec![
            (0..2, WordHighlight::Write),
            (3..5, WordHighlight::Read),
            (9..11, WordHighlight::Text),
        ]
        .into(),
        ..focused()
    };
    let snap = plan(&mut ed, &state).snapshot();
    let kinds: Vec<&str> = snap
        .lines()
        .filter_map(|l| l.split(' ').next())
        .filter(|k| k.starts_with("Word") || k.starts_with("Find"))
        .collect();
    assert_eq!(
        kinds,
        [
            "WordHighlightStrong",
            "WordHighlight",
            "WordHighlightText",
            "FindMatch"
        ],
        "{snap}"
    );
    assert!(
        snap.contains("WordHighlightText x=87.6 y=18.0 w=14.4"),
        "{snap}"
    );
}

#[test]
fn semantic_tokens_split_the_syntax_runs() {
    let mut ed = editor_with(
        "fn main() {\n    |let x = 1;\n}",
        Some("rust"),
        EditorOptions::default(),
    );
    // `main` and `x`; the style numbers are the view's palette.
    ed.set_semantic_tokens(vec![
        nv_editor::SemanticToken {
            range: 4..6,
            style: 7,
        },
        nv_editor::SemanticToken {
            range: 20..21,
            style: 2,
        },
    ]);
    let snap = plan(&mut ed, &focused()).snapshot();
    assert!(
        snap.contains("[2:keyword 1:- 1:function 2:function$7 1:function 2:punctuation.bracket"),
        "{snap}"
    );
    assert!(
        snap.contains("3:keyword.storage.type 1:- 1:-$2 3:- 1:number"),
        "{snap}"
    );
}

/// `runs_with` as it was written first: each cut window scans every mark.
fn runs_with_reference(
    line: &nv_display::DisplayLine,
    marked: Option<std::ops::Range<usize>>,
    inline: &[(std::ops::Range<usize>, nv_editor::InlineStyle)],
) -> Vec<nv_editor_view::plan::Run> {
    use nv_editor::InlineStyle;
    use nv_editor_view::plan::Run;
    let mut spans: Vec<(std::ops::Range<usize>, Option<nv_syntax::HighlightId>)> = Vec::new();
    let mut at = 0;
    for c in &line.chunks {
        if c.range.start > at {
            spans.push((at..c.range.start, None));
        }
        if c.range.end > c.range.start.max(at) {
            spans.push((c.range.start.max(at)..c.range.end, c.highlight));
        }
        at = at.max(c.range.end);
    }
    if at < line.text.len() {
        spans.push((at..line.text.len(), None));
    }
    let mut runs = Vec::new();
    for (r, highlight) in spans {
        let mut cuts = vec![r.start, r.end];
        for m in marked.iter().chain(inline.iter().map(|(m, _)| m)) {
            cuts.push(m.start.clamp(r.start, r.end));
            cuts.push(m.end.clamp(r.start, r.end));
        }
        cuts.sort_unstable();
        cuts.dedup();
        for w in cuts.windows(2) {
            let within = |m: &std::ops::Range<usize>| w[0] >= m.start && w[1] <= m.end;
            let styled = |s: InlineStyle| inline.iter().any(|(m, st)| *st == s && within(m));
            runs.push(Run {
                len: w[1] - w[0],
                highlight,
                underline: marked.as_ref().is_some_and(within),
                faded: styled(InlineStyle::Unnecessary),
                struck: styled(InlineStyle::Deprecated),
                link: styled(InlineStyle::Link),
                semantic: inline.iter().find_map(|(m, st)| match st {
                    InlineStyle::Semantic(n) if within(m) => Some(*n),
                    _ => None,
                }),
                painted: inline.iter().rev().find_map(|(m, st)| match st {
                    InlineStyle::Painted(n) if within(m) => Some(*n),
                    _ => None,
                }),
                bracket: inline.iter().find_map(|(m, st)| match st {
                    InlineStyle::Bracket(c) if within(m) => Some(*c),
                    _ => None,
                }),
                inject: None,
                control: styled(InlineStyle::Control),
                match_foreground: styled(InlineStyle::BracketMatch),
                find_text: None,
            });
        }
    }
    runs
}

fn marks(
    seed: &mut u64,
    len: usize,
    count: usize,
) -> Vec<(std::ops::Range<usize>, nv_editor::InlineStyle)> {
    use nv_editor::InlineStyle;
    let mut next = move |bound: usize| {
        *seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((*seed >> 33) as usize) % bound.max(1)
    };
    (0..count)
        .map(|_| {
            let start = next(len + 3);
            let end = start + next(12);
            let style = match next(7) {
                0 => InlineStyle::Unnecessary,
                1 => InlineStyle::Deprecated,
                2 => InlineStyle::Link,
                6 => InlineStyle::Painted(next(3) as u32),
                5 => InlineStyle::Bracket(nv_editor::BracketClass::Level(next(30) as u8)),
                n => InlineStyle::Semantic(n as u32),
            };
            (start..end, style)
        })
        .collect()
}

#[test]
fn runs_with_agrees_with_the_straightforward_version() {
    let mut ed = editor("|let value = compute(other_value) + 42; // trailing words");
    let lines = ed.display_lines(0..1);
    let len = lines[0].text.len();
    let mut seed = 7;
    for round in 0..300 {
        let inline = marks(&mut seed, len, round % 12);
        let marked = (round % 3 == 0).then(|| round % len..(round % len + 5).min(len));
        assert_eq!(
            nv_editor_view::plan::runs_with(&lines[0], marked.clone(), &inline, &[]),
            runs_with_reference(&lines[0], marked, &inline),
            "round {round}: {inline:?}"
        );
    }
}

#[test]
fn runs_with_is_linear_in_the_marks_of_a_long_line() {
    let text = "ab ".repeat(100_000);
    let mut ed = editor(&format!("|{text}"));
    let lines = ed.display_lines(0..1);
    let len = lines[0].text.len();
    let mut seed = 99;
    let inline = marks(&mut seed, len, 200_000);
    let start = std::time::Instant::now();
    let runs = nv_editor_view::plan::runs_with(&lines[0], None, &inline, &[]);
    let took = start.elapsed();
    assert_eq!(runs.iter().map(|r| r.len).sum::<usize>(), len);
    assert!(took < std::time::Duration::from_secs(2), "{took:?}");
}

#[test]
fn find_text_in_line_and_runs_split_matches_into_current_and_other() {
    use nv_editor_view::plan::{FindMatchText, find_text_in_line, runs_with};
    let mut ed = editor("|let needle = needle + needle;");
    let lines = ed.display_lines(0..1);
    let line = &lines[0];
    // "needle" at byte 4..10, 14..20, 23..29 in the line text.
    let matches = vec![4..10, 14..20, 23..29];
    let current = 14..20;
    let spans = find_text_in_line(line, &matches, Some(&current));
    assert_eq!(
        spans,
        vec![
            (4..10, FindMatchText::Highlight),
            (14..20, FindMatchText::Current),
            (23..29, FindMatchText::Highlight),
        ]
    );
    let runs = runs_with(line, None, &[], &spans);
    assert_eq!(runs.iter().map(|r| r.len).sum::<usize>(), line.text.len());
    let mut at = 0;
    let mut found = Vec::new();
    for r in &runs {
        found.push((at..at + r.len, r.find_text));
        at += r.len;
    }
    for (range, kind) in spans {
        assert!(
            found.iter().any(|(r, k)| *r == range && *k == Some(kind)),
            "{range:?} in {found:?}"
        );
    }

    // Overlap: current wins over highlight. Empty and off-line matches make no spans.
    let overlap = [
        (4..20, FindMatchText::Highlight),
        (14..20, FindMatchText::Current),
    ];
    let r2 = runs_with(line, None, &[], &overlap);
    let text_at = |idx: usize| {
        let mut at = 0;
        for r in &r2 {
            if at <= idx && idx < at + r.len {
                return r.find_text;
            }
            at += r.len;
        }
        None
    };
    assert_eq!(text_at(6), Some(FindMatchText::Highlight));
    assert_eq!(text_at(16), Some(FindMatchText::Current));
    assert_eq!(text_at(19), Some(FindMatchText::Current));
    assert_eq!(text_at(20), None);
    assert!(find_text_in_line(line, &[10..10, 500..510], None).is_empty());
}
