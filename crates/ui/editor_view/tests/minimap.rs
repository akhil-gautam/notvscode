//! Minimap layout (VS Code `EditorLayoutInfoComputer` and `MinimapLayout`, proportional
//! size): its width, the slider, the rows it shows, and char runs.
use nv_editor::testing::editor;
use nv_editor_view::plan::{
    MINIMAP_GUTTER, MINIMAP_LINE_HEIGHT, Metrics, MinimapLayout, MonoMeasure, RectKind, ViewState,
    build_plan, minimap_runs, visible_rows,
};

fn metrics(width: f32, height: f32) -> Metrics {
    Metrics {
        line_height: 18.0,
        digit_width: 7.2,
        width,
        height,
        cursor_width: 2.0,
        minimap_width: 0.0,
    }
}

#[test]
fn the_minimap_takes_a_share_of_the_width_up_to_max_column() {
    let mm = MinimapLayout::new(&metrics(800.0, 540.0), 60.0, 10, 0.0, 120);
    // floor((740 - 14 - 2) / (7.2 + 1)) + 8 gutter.
    assert_eq!(mm.width, 96.0);
    assert_eq!(mm.x, 800.0 - 14.0 - 96.0);
    let wide = MinimapLayout::new(&metrics(2000.0, 540.0), 60.0, 10, 0.0, 120);
    assert_eq!(wide.width, 120.0);
    let capped = MinimapLayout::new(&metrics(2000.0, 540.0), 60.0, 10, 0.0, 40);
    assert_eq!(capped.width, 40.0);
    // VS Code `contentWidth = remainingWidth - minimapWidth`: the text area (and horizontal
    // scrolling) ends 14px past the minimap's left edge, under the vertical scrollbar.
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
    let short = MinimapLayout::new(&m, 60.0, 50, 10.0, 120);
    assert!(short.fits);
    assert_eq!(
        (short.start_row, short.slider_top, short.slider_height),
        (0, 20.0, 60.0)
    );
    assert_eq!(short.scroll_for_slider_top(&m, 20.0), 10.0);
    // Too many rows to fit: the slider spans the height, the rows scroll under it.
    let long = MinimapLayout::new(&m, 60.0, 1000, 999.0, 120);
    assert!(!long.fits);
    assert_eq!(long.slider_top, 480.0);
    assert_eq!(long.start_row, 999 - 240);
    assert_eq!(long.scroll_for_slider_top(&m, 480.0), 999.0);
    assert_eq!(long.scroll_for_slider_top(&m, 0.0), 0.0);
    assert_eq!(long.rows(&m, 1000), 759..1000);
    let top = MinimapLayout::new(&m, 60.0, 1000, 0.0, 120);
    assert_eq!(top.rows(&m, 1000).start, 0);
    assert_eq!(top.row_at(4.0 * MINIMAP_LINE_HEIGHT), 4.0);
}

#[test]
fn char_runs_skip_whitespace_and_stop_at_the_minimap_edge() {
    let mut ed = editor("|ab  c\n\tx\n");
    let lines = ed.display_lines(0..2);
    let mm = MinimapLayout::new(&metrics(800.0, 540.0), 60.0, 2, 0.0, 120);
    let runs: Vec<(f32, f32, f32)> = minimap_runs(&lines, &mm)
        .iter()
        .map(|r| (r.x - mm.x - MINIMAP_GUTTER, r.y, r.w))
        .collect();
    // A tab renders as spaces (tab size 4).
    assert_eq!(runs, [(0.0, 0.0, 2.0), (4.0, 0.0, 1.0), (4.0, 2.0, 1.0)]);
    let narrow = MinimapLayout::new(&metrics(800.0, 540.0), 60.0, 2, 0.0, 10);
    let long: String = "x".repeat(50);
    let mut ed = editor(&format!("|{long}"));
    let lines = ed.display_lines(0..1);
    let runs = minimap_runs(&lines, &narrow);
    assert_eq!(runs[0].w, 2.0, "10 columns less the 8px gutter");
}

#[test]
fn the_current_line_stops_at_the_minimap() {
    let mut ed = editor("a|b\n");
    let m = metrics(800.0, 540.0);
    let lines = ed.display_lines(visible_rows(0.0, &m, ed.display_row_count()));
    let state = ViewState {
        focused: true,
        cursor_visible: true,
        minimap_max_column: Some(120),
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
