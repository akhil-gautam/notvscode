//! Minimap layout (VS Code `EditorLayoutInfoComputer` and `MinimapLayout`, proportional
//! size): its width, the slider, the rows it shows, and char runs.
use nv_display::ColumnRun;
use nv_editor::{
    EditorOptions,
    testing::{editor, editor_with},
};
use nv_editor_view::cache::{MinimapRows, MinimapRowsKey};
use nv_editor_view::minimap::{
    MinimapDeco, MinimapDecoKind, MinimapOptions, MinimapSide, MinimapSize, visual_column,
};
use nv_editor_view::plan::{
    MINIMAP_GUTTER, MINIMAP_LINE_HEIGHT, Metrics, MinimapLayout, MinimapMarkKind, MonoMeasure,
    RectKind, ViewState, build_plan, visible_rows,
};
use std::time::Instant;

fn metrics(width: f32, height: f32) -> Metrics {
    Metrics {
        line_height: 18.0,
        digit_width: 7.2,
        width,
        height,
        cursor_width: 2.0,
        minimap_width: 0.0,
        minimap_left: false,
        folding: true,
        glyph_margin: true,
        line_numbers: true,
        line_decorations: 10.0,
    }
}

#[test]
fn the_minimap_takes_a_share_of_the_width_up_to_max_column() {
    let mm = MinimapLayout::new(
        &metrics(800.0, 540.0),
        60.0,
        10,
        0.0,
        &MinimapOptions::default(),
    );
    // floor((740 - 14 - 2) / (7.2 + 1)) + 8 gutter.
    assert_eq!(mm.width, 96.0);
    assert_eq!(mm.x, 800.0 - 14.0 - 96.0);
    let wide = MinimapLayout::new(
        &metrics(2000.0, 540.0),
        60.0,
        10,
        0.0,
        &MinimapOptions::default(),
    );
    assert_eq!(wide.width, 120.0);
    let capped = MinimapLayout::new(
        &metrics(2000.0, 540.0),
        60.0,
        10,
        0.0,
        &MinimapOptions::default().with_max_column(40),
    );
    assert_eq!(capped.width, 40.0);
    // VS Code `contentWidth = remainingWidth - minimapWidth`: the text area (and horizontal
    // scrolling) ends 14px right of the minimap's left edge; the text is clipped at it.
    let with = Metrics {
        minimap_width: mm.width,
        ..metrics(800.0, 540.0)
    };
    assert_eq!(with.content_width(10), with.width - with.text_x(10) - 96.0);
}

#[test]
fn the_slider_covers_the_viewport_and_moves_with_the_scroll() {
    let m = metrics(800.0, 540.0);
    // 30 visible rows → a 60px slider.
    let short = MinimapLayout::new(&m, 60.0, 50, 10.0, &MinimapOptions::default());
    assert!(short.fits);
    assert_eq!(
        (short.start_row, short.slider_top, short.slider_height),
        (0, 20.0, 60.0)
    );
    assert_eq!(short.scroll_for_slider_top(&m, 20.0), 10.0);
    // Too many rows to fit: the slider spans the height, the rows scroll under it.
    let long = MinimapLayout::new(&m, 60.0, 1000, 999.0, &MinimapOptions::default());
    assert!(!long.fits);
    assert_eq!(long.slider_top, 480.0);
    assert_eq!(long.start_row, 999 - 240);
    assert_eq!(long.scroll_for_slider_top(&m, 480.0), 999.0);
    assert_eq!(long.scroll_for_slider_top(&m, 0.0), 0.0);
    assert_eq!(long.rows(&m, 1000), 759..1000);
    let top = MinimapLayout::new(&m, 60.0, 1000, 0.0, &MinimapOptions::default());
    assert_eq!(top.rows(&m, 1000).start, 0);
    assert_eq!(top.row_at(4.0 * MINIMAP_LINE_HEIGHT), 4.0);
}

#[test]
fn char_runs_skip_whitespace_and_stop_at_the_minimap_edge() {
    let mut ed = editor("|ab  c\n\tx\n");
    let mm = MinimapLayout::new(
        &metrics(800.0, 540.0),
        60.0,
        2,
        0.0,
        &MinimapOptions::default(),
    );
    let rows = ed.column_runs(0..2, mm.columns());
    let runs: Vec<(f32, f32, f32)> = (0..)
        .zip(&rows)
        .flat_map(|(row, runs)| runs.iter().map(move |r| mm.place(row, r)))
        .map(|r| (r.x - mm.x - MINIMAP_GUTTER, r.y, r.w))
        .collect();
    // A tab renders as spaces (tab size 4).
    assert_eq!(runs, [(0.0, 0.0, 2.0), (4.0, 0.0, 1.0), (4.0, 2.0, 1.0)]);
    let narrow = MinimapLayout::new(
        &metrics(800.0, 540.0),
        60.0,
        2,
        0.0,
        &MinimapOptions::default().with_max_column(10),
    );
    assert_eq!(narrow.columns(), 2, "10 columns less the 8px gutter");
    let long: String = "x".repeat(50);
    let mut ed = editor(&format!("|{long}"));
    let rows = ed.column_runs(0..1, narrow.columns());
    assert_eq!(narrow.place(0, &rows[0][0]).w, 2.0);
}

#[test]
fn the_current_line_stops_at_the_minimap() {
    let mut ed = editor("a|b\n");
    let m = metrics(800.0, 540.0);
    let lines = ed.display_lines(visible_rows(0.0, &m, ed.display_row_count()));
    let state = ViewState {
        focused: true,
        cursor_visible: true,
        minimap: Some(nv_editor_view::minimap::MinimapOptions::default()),
        ..ViewState::default()
    };
    let plan = build_plan(&ed, &lines, &m, &MonoMeasure(7.2), &state);
    let mm = plan.minimap.expect("on");
    let line = plan
        .rects
        .iter()
        .find(|r| r.kind == RectKind::CurrentLine)
        .unwrap();
    assert_eq!(line.x + line.w, mm.x);
}

#[test]
fn a_minimap_scroll_step_builds_two_rows_inside_the_frame_budget() {
    // Spec: "No dropped frames scrolling" and "prepaint+paint < 4 ms for 100 visible rows".
    // The minimap shows about 540 rows of a 1080px editor; a scroll step must not highlight
    // them all again. The blocks close their braces: unclosed, each line nests the next and
    // a highlight query of two rows walks thousands of levels down (~4ms in release).
    let block = "impl<'a, T: Clone> Foo<'a, T> { pub fn bar(&mut self, x: &[u8]) -> Result<Vec<T>, \
                 Error> { let z = self.items.iter().map(|i| i.clone()).filter(|v| v.len() > 3 \
                 && \"str\" != v.name()).collect::<Vec<_>>(); } } // comment\n";
    let mut ed = editor_with(
        &format!("|{}", block.repeat(5000)),
        Some("rust"),
        EditorOptions::default(),
    );
    let m = metrics(1920.0, 1080.0);
    let total = ed.display_row_count();
    let mut cache = MinimapRows::new();
    // Each frame: the rows shown, the rows the cache built so far, and the ranges it asked
    // the editor to highlight.
    let mut frame = |scroll: f32| {
        let shown =
            MinimapLayout::new(&m, 66.0, total, scroll, &MinimapOptions::default()).rows(&m, total);
        let mm = MinimapLayout::new(&m, 66.0, total, scroll, &MinimapOptions::default());
        let key = MinimapRowsKey {
            version: ed.version(),
            tab_size: 4,
            columns: mm.columns(),
            display: ed.display_generation(),
        };
        let mut asked = Vec::new();
        let rows = cache.rows(key, mm.rows(&m, total), |r| {
            asked.push(r.clone());
            ed.column_runs(r, mm.columns())
        });
        assert!(rows.iter().all(|r| !r.is_empty()), "every row has text");
        assert_eq!(rows.len(), shown.len());
        (shown, cache.built(), asked)
    };
    let t = Instant::now();
    let (mut shown, first, asked) = frame(1000.0);
    let full = t.elapsed();
    assert_eq!(first, shown.len());
    assert_eq!(asked.len(), 1, "one highlight pass for the whole minimap");
    let steps = 200;
    let (mut built, mut moved) = (first, 0);
    let t = Instant::now();
    for s in 1..=steps {
        let (now_shown, now, asked) = frame(1000.0 + s as f32);
        // Exactly the rows the step brings into view (a 1px step: one row or none), in
        // at most one range.
        let fresh = now - built;
        let came_in = now_shown.clone().filter(|r| !shown.contains(r)).count();
        assert_eq!(fresh, came_in, "step {s}");
        assert!(fresh <= 2, "step {s} built {fresh} rows");
        assert!(asked.len() <= 1 && asked.iter().all(|r| r.len() == fresh));
        moved += fresh;
        built = now;
        shown = now_shown;
    }
    let step = t.elapsed() / steps;
    assert!(moved > 0, "the steps scroll new rows in");
    // Wall time only in an optimized build: a loaded debug run is no measure of a frame.
    #[cfg(not(debug_assertions))]
    {
        assert!(
            step < std::time::Duration::from_millis(2),
            "{step:?} a step"
        );
        assert!(
            step * 10 < full,
            "{step:?} a step vs {full:?} for every row"
        );
    }
    let _ = (step, full);
}

#[test]
fn a_zone_does_not_shift_the_slider() {
    let body: String = (0..60).map(|i| format!("{i}\n")).collect();
    let mut ed = editor(&format!("|{body}"));
    ed.set_viewport_rows(30);
    ed.add_zone(0, 10.0);
    // Layout row 11 is where display row 1 starts: the slider is 1 row down, not 11.
    ed.set_scroll_row(11.0);
    let m = metrics(800.0, 540.0);
    let lines = ed.display_lines(0..40);
    let state = ViewState {
        minimap: Some(nv_editor_view::minimap::MinimapOptions::default()),
        ..ViewState::default()
    };
    let plan = build_plan(&ed, &lines, &m, &MonoMeasure(7.2), &state);
    assert_eq!(plan.minimap.expect("on").slider_top, MINIMAP_LINE_HEIGHT);
    // And back: dragging the slider there scrolls to the same layout row.
    assert_eq!(ed.layout_scroll(ed.display_scroll(11.0)), 11.0);
    assert_eq!(ed.layout_scroll(1.0), 11.0);
    assert_eq!(
        ed.display_scroll(5.0),
        0.0 + 1.0,
        "inside the zone: the row above's end"
    );
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-2
}

#[test]
fn a_larger_scale_shows_fewer_rows_and_a_taller_slider() {
    let m = metrics(800.0, 540.0);
    let opts = MinimapOptions {
        scale: 2,
        ..MinimapOptions::default()
    };
    let short = MinimapLayout::new(&m, 60.0, 50, 10.0, &opts);
    assert!(short.fits);
    assert_eq!((short.slider_height, short.slider_top), (120.0, 40.0));
    let long = MinimapLayout::new(&m, 60.0, 1000, 999.0, &opts);
    assert!(!long.fits);
    assert_eq!((long.slider_height, long.slider_top), (120.0, 420.0));
    assert_eq!(long.start_row, 894);
    assert_eq!(long.rows(&m, 1000), 894..1000);
}

#[test]
fn fill_slider_is_scaled_to_the_editor_height() {
    let m = metrics(800.0, 540.0);
    let opts = MinimapOptions {
        size: MinimapSize::Fill,
        ..MinimapOptions::default()
    };
    let at = |scroll| MinimapLayout::new(&m, 60.0, 50, scroll, &opts);
    let top = at(0.0);
    assert!(close(top.slider_ratio, 335.0 / 882.0));
    assert_eq!(
        (top.slider_height, top.slider_top, top.start_row),
        (205.0, 0.0, 0)
    );
    assert!(close(at(10.0).slider_top, 68.367));
    assert!(close(at(49.0).slider_top, 335.0));
    assert!(close(top.scroll_for_slider_top(&m, 335.0), 49.0));
    assert_eq!(top.rows(&m, 50), 0..50);
}

#[test]
fn fit_slider_of_a_long_document() {
    let m = metrics(800.0, 540.0);
    let opts = MinimapOptions {
        size: MinimapSize::Fit,
        ..MinimapOptions::default()
    };
    let at = |scroll| MinimapLayout::new(&m, 60.0, 300, scroll, &opts);
    assert_eq!(at(0.0).slider_height, 49.0);
    assert!(close(at(299.0).slider_top, 491.0));
    assert!(close(at(100.0).slider_top, 164.214));
}

#[test]
fn a_sampled_minimap_maps_its_rows_back_to_display_rows() {
    let m = metrics(800.0, 540.0);
    let opts = MinimapOptions {
        size: MinimapSize::Fit,
        ..MinimapOptions::default()
    };
    let mm = MinimapLayout::new(&m, 60.0, 1000, 500.0, &opts);
    assert_eq!(mm.sample_lines, 524);
    assert_eq!(mm.slider_height, 15.0);
    assert!(close(mm.slider_top, 262.763));
    assert_eq!(mm.display_row(0, 1000), 0);
    assert_eq!(mm.display_row(1, 1000), 2, "view line 3");
    assert_eq!(mm.display_row(523, 1000), 999);
    assert_eq!(mm.rows(&m, 1000), 0..524);
    // And back: the first minimap row at or after a display row.
    assert_eq!(mm.minimap_row(2), 1);
    assert_eq!(mm.minimap_row(999), 523);
}

#[test]
fn runs_follow_the_scale_and_the_block_height() {
    let m = metrics(800.0, 540.0);
    let run = ColumnRun {
        start: 1,
        len: 2,
        highlight: None,
    };
    let scale2 = MinimapLayout::new(
        &m,
        60.0,
        50,
        0.0,
        &MinimapOptions {
            scale: 2,
            ..MinimapOptions::default()
        },
    );
    let r = scale2.place(0, &run);
    assert_eq!((r.x, r.y, r.w, r.h), (scale2.x + 8.0 + 2.0, 0.0, 4.0, 4.0));
    let blocks = MinimapLayout::new(
        &m,
        60.0,
        50,
        0.0,
        &MinimapOptions {
            render_characters: false,
            ..MinimapOptions::default()
        },
    );
    assert_eq!(blocks.place(0, &run).h, 2.0);
    assert_eq!(blocks.place(1, &run).y, 3.0);
}

#[test]
fn a_left_minimap_moves_the_gutter_and_the_text_right() {
    let right = metrics(800.0, 540.0);
    let left = Metrics {
        minimap_width: 96.0,
        minimap_left: true,
        ..right
    };
    let (gl, gr) = (left.gutter(10), right.gutter(10));
    assert_eq!(gl.glyph_margin_left, 96.0);
    assert_eq!(gl.line_numbers_left, 96.0 + gr.line_numbers_left);
    assert_eq!(gl.decorations_left, 96.0 + gr.decorations_left);
    assert_eq!(left.text_x(10), left.base_text_x(10) + 96.0);
    assert_eq!(left.base_text_x(10), right.text_x(10));
    let right_with = Metrics {
        minimap_width: 96.0,
        ..right
    };
    assert_eq!(left.content_width(10), right_with.content_width(10));
    assert_eq!(
        left.content_width(10),
        left.width - left.base_text_x(10) - 96.0
    );
}

#[test]
fn a_left_minimap_in_the_plan() {
    let mut ed = editor("a|b\n");
    let m = Metrics {
        minimap_width: 96.0,
        minimap_left: true,
        ..metrics(800.0, 540.0)
    };
    let lines = ed.display_lines(visible_rows(0.0, &m, ed.display_row_count()));
    let state = ViewState {
        focused: true,
        cursor_visible: true,
        minimap: Some(MinimapOptions {
            side: MinimapSide::Left,
            ..MinimapOptions::default()
        }),
        ..ViewState::default()
    };
    let plan = build_plan(&ed, &lines, &m, &MonoMeasure(7.2), &state);
    assert_eq!(plan.minimap.expect("on").x, 0.0);
    assert_eq!(plan.text_x, 66.0 + 96.0);
    let line = plan
        .rects
        .iter()
        .find(|r| r.kind == RectKind::CurrentLine)
        .unwrap();
    assert_eq!((line.x, line.x + line.w), (plan.text_x, m.width));
}

#[test]
fn rows_of_builds_each_run_of_consecutive_rows_once() {
    let key = MinimapRowsKey {
        version: 1,
        tab_size: 4,
        columns: 80,
        display: 0,
    };
    let mut cache = MinimapRows::new();
    let mut asked = Vec::new();
    let build = |asked: &mut Vec<std::ops::Range<u32>>, r: std::ops::Range<u32>| {
        asked.push(r.clone());
        r.map(|_| Default::default()).collect::<Vec<_>>()
    };
    let rows = [0, 2, 3, 4, 9];
    let out = cache.rows_of(key, &rows, |r| build(&mut asked, r));
    assert_eq!(out.len(), 5);
    assert_eq!(asked, [0..1, 2..5, 9..10]);
    // The same rows again: nothing is built; a changed key builds them all again.
    asked.clear();
    cache.rows_of(key, &rows, |r| build(&mut asked, r));
    assert!(asked.is_empty());
    cache.rows_of(MinimapRowsKey { version: 2, ..key }, &rows, |r| {
        build(&mut asked, r)
    });
    assert_eq!(asked.len(), 3);
}

// Task 23: the slider's need, the decorations.

fn mm_state() -> ViewState {
    ViewState {
        focused: true,
        cursor_visible: true,
        minimap: Some(MinimapOptions::default()),
        ..ViewState::default()
    }
}

fn plan_of(ed: &mut nv_editor::Editor, state: &ViewState) -> nv_editor_view::plan::RenderPlan {
    let m = metrics(800.0, 540.0);
    let lines = ed.display_lines(visible_rows(ed.scroll_row(), &m, ed.display_row_count()));
    build_plan(ed, &lines, &m, &MonoMeasure(7.2), state)
}

fn deco(kind: MinimapDecoKind, x: f32, y: f32, w: f32, h: f32) -> MinimapDeco {
    MinimapDeco { kind, x, y, w, h }
}

#[test]
fn the_slider_is_needed_only_when_the_document_can_scroll() {
    let m = metrics(800.0, 540.0);
    let needed = |rows: u32, opts: MinimapOptions| {
        MinimapLayout::new(&m, 60.0, rows, 0.0, &opts).slider_needed
    };
    let prop = MinimapOptions::default();
    assert!(!needed(1, prop));
    assert!(!needed(2, prop));
    assert!(needed(3, prop));
    assert!(needed(1000, prop));
    let fill = MinimapOptions {
        size: MinimapSize::Fill,
        ..prop
    };
    assert!(!needed(1, fill));
    assert!(needed(50, fill));
}

#[test]
fn visual_columns_follow_tabs_and_wide_chars() {
    assert_eq!(visual_column("a\tb", 2, 4), 4);
    assert_eq!(visual_column("\t\tx", 2, 4), 8);
    assert_eq!(visual_column("\u{65e5}x", 3, 4), 2);
    assert_eq!(visual_column("ab", 9, 4), 2);
    assert_eq!(visual_column("", 0, 4), 0);
}

#[test]
fn a_multi_row_selection_gets_a_line_highlight_that_stops_above_its_last_row() {
    use MinimapDecoKind::{Selection, SelectionLine};
    let mut ed = editor("a«bc\nde»f");
    let plan = plan_of(&mut ed, &mm_state());
    let mm = plan.minimap.expect("on");
    assert_eq!(
        &*plan.minimap_decos,
        [
            deco(SelectionLine, mm.x + 8.0, 0.0, mm.width - 8.0, 2.0),
            deco(Selection, mm.x + 9.0, 0.0, 2.0, 2.0),
            deco(Selection, mm.x + 8.0, 2.0, 2.0, 2.0),
        ]
    );
}

#[test]
fn a_single_row_selection_has_no_line_highlight() {
    let mut ed = editor("a«bc»d");
    let plan = plan_of(&mut ed, &mm_state());
    let mm = plan.minimap.expect("on");
    assert_eq!(
        &*plan.minimap_decos,
        [deco(MinimapDecoKind::Selection, mm.x + 9.0, 0.0, 2.0, 2.0)]
    );
}

#[test]
fn selections_that_share_a_row_merge_their_line_highlights() {
    let lines = |text: &str| {
        let mut ed = editor(text);
        plan_of(&mut ed, &mm_state())
            .minimap_decos
            .iter()
            .filter(|d| d.kind == MinimapDecoKind::SelectionLine)
            .map(|d| (d.y, d.h))
            .collect::<Vec<_>>()
    };
    assert_eq!(lines("«a\nb»\n«c\nd»"), [(0.0, 2.0), (4.0, 2.0)]);
    assert_eq!(lines("«x\na»b«c\nd\ne»"), [(0.0, 6.0)]);
}

#[test]
fn an_empty_selection_has_no_decoration() {
    let mut ed = editor("a|b");
    assert!(plan_of(&mut ed, &mm_state()).minimap_decos.is_empty());
}

#[test]
fn a_selection_scrolled_out_of_the_minimap_is_dropped() {
    let text = format!("{}«x»\n{}", "a\n".repeat(400), "b\n".repeat(599));
    let mut ed = editor(&text);
    ed.set_scroll_row(999.0);
    let plan = plan_of(&mut ed, &mm_state());
    assert_eq!(plan.minimap.expect("on").start_row, 759);
    assert!(plan.minimap_decos.is_empty(), "{:?}", plan.minimap_decos);
}

#[test]
fn marks_become_inline_character_ranges() {
    let mut ed = editor_with(
        "|fn a() {\n    x\n}\nlet y = 1;\n",
        None,
        EditorOptions::default(),
    );
    ed.refresh_folding();
    ed.fold_toggle(&[0]);
    let mut state = mm_state();
    state.fold_highlight = true;
    let plan = plan_of(&mut ed, &state);
    let mm = plan.minimap.expect("on");
    assert_eq!(
        &*plan.minimap_decos,
        [deco(
            MinimapDecoKind::Mark(MinimapMarkKind::Fold),
            mm.x + 8.0,
            0.0,
            8.0,
            2.0
        )]
    );
    // At scale 2 columns are two pixels and rows four.
    let mut scaled = state.clone();
    scaled.minimap = Some(MinimapOptions {
        scale: 2,
        ..MinimapOptions::default()
    });
    let plan = plan_of(&mut ed, &scaled);
    let mm = plan.minimap.expect("on");
    assert_eq!(
        &*plan.minimap_decos,
        [deco(
            MinimapDecoKind::Mark(MinimapMarkKind::Fold),
            mm.x + mm.geometry.gutter,
            0.0,
            8.0 * mm.geometry.char_width,
            mm.geometry.row_pitch
        )]
    );
}

#[test]
fn find_matches_and_word_highlights_are_marks() {
    use MinimapDecoKind::Mark;
    let mut ed = editor("|let abc = 1;\nabc");
    let mut state = mm_state();
    state.find_matches = std::sync::Arc::from(vec![4..7, 13..16]);
    let plan = plan_of(&mut ed, &state);
    let mm = plan.minimap.expect("on");
    assert_eq!(
        &*plan.minimap_decos,
        [
            deco(
                Mark(MinimapMarkKind::FindMatch),
                mm.x + 8.0 + 4.0,
                0.0,
                3.0,
                2.0
            ),
            deco(Mark(MinimapMarkKind::FindMatch), mm.x + 8.0, 2.0, 3.0, 2.0),
        ]
    );
    state.find_matches = std::sync::Arc::from(Vec::new());
    state.word_highlights = vec![
        (4..7, nv_editor_view::WordHighlight::Read),
        (13..16, nv_editor_view::WordHighlight::Read),
    ]
    .into();
    let plan = plan_of(&mut ed, &state);
    assert_eq!(
        &*plan.minimap_decos,
        [
            deco(
                Mark(MinimapMarkKind::WordHighlight),
                mm.x + 8.0 + 4.0,
                0.0,
                3.0,
                2.0
            ),
            deco(
                Mark(MinimapMarkKind::WordHighlight),
                mm.x + 8.0,
                2.0,
                3.0,
                2.0
            ),
        ]
    );
    // Matches below the minimap's last row are not listed.
    let text = format!("|{}abc\n", "x\n".repeat(2000));
    let mut ed = editor(&text);
    ed.set_scroll_row(0.0);
    let mut state = mm_state();
    let at = 2000 * 2;
    state.find_matches = std::iter::once(at..at + 3).collect();
    assert!(plan_of(&mut ed, &state).minimap_decos.is_empty());
}

#[test]
fn decorations_stop_at_the_minimap_edge() {
    let long = "x".repeat(300);
    let mut ed = editor(&format!("|{long}\n"));
    let mut state = mm_state();
    state.find_matches = std::iter::once(0..300).collect();
    let plan = plan_of(&mut ed, &state);
    let mm = plan.minimap.expect("on");
    let d = plan.minimap_decos[0];
    assert_eq!(d.x + d.w, mm.x + mm.width);
}
