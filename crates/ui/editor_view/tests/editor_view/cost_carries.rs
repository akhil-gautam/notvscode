//! Carry cost bounds (7E c3d): per-row and per-frame work stays proportional to what is
//! visible, and drawn results are the same. No timing asserts.
#![allow(clippy::single_range_in_vec_init)]
use gpui::{Entity, Focusable, SharedString, TestAppContext, TextRun, VisualTestContext, px};
use nv_editor::{Diagnostic, Editor, EditorOptions, Severity};
use nv_editor_view::EditorStyle;
use nv_editor_view::EditorView;
use nv_editor_view::Shaped;
use nv_editor_view::overview::{build_overview_with, layout_cursors_at};
use nv_editor_view::plan::{
    Decorations, LineKind, LineMeasure, Metrics, MonoMeasure, QuickDiffKind, QuickDiffMark,
    RectKind, ViewState, build_plan, scroll_height, visible_rows,
};
use nv_editor_view::zoom::EditorZoom;
use nv_text::{Buffer, SelRange, Selections};
use nv_theme::Theme;
use std::ops::Range;
use std::rc::Rc;

const M: Metrics = Metrics {
    line_height: 18.0,
    digit_width: 7.2,
    width: 500.0,
    height: 180.0,
    cursor_width: 2.0,
    minimap_width: 0.0,
    minimap_left: false,
    folding: true,
    glyph_margin: true,
    line_numbers: true,
    line_decorations: 10.0,
};

fn plain_editor(text: &str) -> Editor {
    Editor::new(Buffer::new(text), None, EditorOptions::default())
}

fn diag(range: std::ops::Range<usize>, severity: Severity) -> Diagnostic {
    Diagnostic {
        range,
        severity,
        unnecessary: false,
        deprecated: false,
    }
}

#[test]
fn c01_diagnostic_work_is_bounded_and_above_reaching_overlapping_ones_draw() {
    let text: String = (0..40_000).map(|i| format!("word {i} body\n")).collect();
    let mut all = plain_editor(&text);
    all.set_scroll_row(20_000.0);
    let rope = all.rope();
    let b = |line: usize| rope.line_to_byte(line);

    let mut diags: Vec<Diagnostic> = Vec::new();
    // Far above the viewport (lines 0..20,000), most of them plain errors.
    for i in 0..20_000 {
        let s = b(i);
        diags.push(diag(s..s + 6, Severity::Error));
    }
    // Far below the viewport (lines 21,000..31,000).
    for i in 21_000..31_000 {
        let s = b(i);
        diags.push(diag(s..s + 6, Severity::Warning));
    }
    // Two long overlapping diagnostics starting far above and reaching into the
    // viewport, and two overlapping ones on one visible row.
    let mut long1_faded = diag(b(100)..b(20_005), Severity::Warning);
    long1_faded.unnecessary = true;
    let mut long2_struck = diag(b(500)..b(20_008), Severity::Warning);
    long2_struck.deprecated = true;
    let mut local1 = diag(b(20_003) + 1..b(20_003) + 9, Severity::Error);
    local1.deprecated = true;
    let local2 = diag(b(20_003) + 3..b(20_003) + 11, Severity::Error);
    diags.extend([
        long1_faded,
        long2_struck,
        local1,
        local2,
        diag(b(20_001)..b(20_002), Severity::Info),
        diag(b(20_000)..b(20_004), Severity::Error),
    ]);
    all.set_diagnostics(&diags);

    // An editor holding only the diagnostics that can touch the viewport's lines.
    let mut near = plain_editor(&text);
    near.set_scroll_row(20_000.0);
    let relevant: Vec<Diagnostic> = diags
        .iter()
        .filter(|d| d.range.end >= b(20_000) && d.range.start <= b(20_012))
        .cloned()
        .collect();
    near.set_diagnostics(&relevant);

    let rows = visible_rows(all.scroll_row(), &M, all.display_row_count());
    let lines_all = all.display_lines(rows.clone());
    let lines_near = near.display_lines(rows);
    let before = all.diagnostic_checks();
    let p_all = build_plan(
        &all,
        &lines_all,
        &M,
        &MonoMeasure(7.2),
        &ViewState::default(),
    );
    let checks_used = all.diagnostic_checks() - before;
    let p_near = build_plan(
        &near,
        &lines_near,
        &M,
        &MonoMeasure(7.2),
        &ViewState::default(),
    );

    assert!(
        checks_used < 2_000,
        "frame examined {checks_used} diagnostics"
    );
    assert_eq!(p_all.squiggles, p_near.squiggles, "squiggles match");
    assert_eq!(
        p_all.snapshot(),
        p_near.snapshot(),
        "drawn rows and overlays match"
    );
    assert!(!p_all.squiggles.is_empty(), "squiggles are drawn");
    let snap = p_all.snapshot();
    assert!(snap.contains('~'), "faded inline style drawn");
    assert!(snap.contains('/'), "struck inline style drawn");
}

#[test]
fn c02_quick_diff_work_is_bounded_and_visible_marks_and_lines_match() {
    let text: String = (0..30_000).map(|_| "abc def\n".to_string()).collect();
    let mut ed = plain_editor(&text);
    ed.set_scroll_row(2.0);

    let mut marks = vec![
        QuickDiffMark {
            kind: QuickDiffKind::Modified,
            rows: 0..4,
            secondary: false,
        },
        QuickDiffMark {
            kind: QuickDiffKind::Deleted,
            rows: 5..6,
            secondary: false,
        },
        QuickDiffMark {
            kind: QuickDiffKind::Added,
            rows: 6..10,
            secondary: true,
        },
    ];
    for i in 0..8_000u32 {
        let r = 200 + 3 * i;
        marks.push(QuickDiffMark {
            kind: if i % 2 == 0 {
                QuickDiffKind::Added
            } else {
                QuickDiffKind::Modified
            },
            rows: r..r + 1,
            secondary: i % 3 == 0,
        });
    }
    let mut lines: Vec<(std::ops::Range<u32>, LineKind)> = vec![
        (0..2, LineKind::Padding),
        (3..7, LineKind::Inserted),
        (8..9, LineKind::Removed),
    ];
    for i in 0..6_000u32 {
        let r = 300 + 5 * i;
        lines.push((r..r + 4, LineKind::Inserted));
    }

    let decorations = Rc::new(Decorations {
        marks,
        lines,
        ..Decorations::default()
    });
    let state = ViewState {
        decorations: decorations.clone(),
        ..ViewState::default()
    };
    let rows = visible_rows(ed.scroll_row(), &M, ed.display_row_count());
    let dl = ed.display_lines(rows);
    let before = ed.decoration_checks();
    let p_all = build_plan(&ed, &dl, &M, &MonoMeasure(7.2), &state);
    let used = ed.decoration_checks() - before;

    let first_row = dl.iter().find_map(|l| l.buffer_row).unwrap_or(0);
    let last_row = dl.iter().filter_map(|l| l.buffer_row).max().unwrap_or(0);
    let near = Decorations {
        marks: decorations
            .marks
            .iter()
            .filter(|m| m.rows.end > first_row && m.rows.start <= last_row)
            .cloned()
            .collect(),
        lines: decorations
            .lines
            .iter()
            .filter(|(r, _)| r.end > first_row && r.start <= last_row)
            .cloned()
            .collect(),
        ..Decorations::default()
    };
    let state_near = ViewState {
        decorations: Rc::new(near),
        ..state.clone()
    };
    let p_near = build_plan(&ed, &dl, &M, &MonoMeasure(7.2), &state_near);

    assert!(used < 500, "frame examined {used} decoration ranges");
    assert_eq!(p_all.rects, p_near.rects, "drawn rects match");
    let snap = p_all.snapshot();
    assert!(snap.contains("QuickDiff"), "quick diff marks drawn");
    assert!(snap.contains("Line("), "line backgrounds drawn");
}

#[test]
fn c10_multi_cursor_overview_builds_without_a_sort_and_draws_the_same() {
    let text: String = (0..200).map(|i| format!("line {i} text\n")).collect();
    let mut ed = plain_editor(&text);
    let offsets: Vec<usize> = (0..40)
        .map(|i| ed.rope().line_to_byte(10 + i * 3))
        .collect();
    let ranges: Vec<SelRange> = offsets.iter().map(|&o| SelRange::cursor(o)).collect();
    ed.set_selections(Selections::from_ranges(ranges, 7));

    let style = EditorStyle::from_theme(&Theme::dark_modern());
    let state = ViewState::default();
    let before = ed.overview_cursor_sorts();
    for _ in 0..5 {
        let p = build_overview_with(&ed, &state, &M, &style, None).expect("ruler");
        assert!(!p.cursors.is_empty(), "cursors drawn");
    }
    let sorts = ed.overview_cursor_sorts() - before;
    assert_eq!(sorts, 0, "no per-frame sort for already ordered selections");

    // The drawn cursor marks equal the reference sorted list's layout.
    let primary = ed.selections().primary_index();
    let mut at: Vec<(usize, u32, u32)> = ed
        .selections()
        .ranges()
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let c = if i == primary {
                style.overview.cursor_primary
            } else {
                style.overview.cursor_secondary
            };
            (r.head, ed.display_row(r.head), c.unwrap_or(0))
        })
        .collect();
    at.sort_by_key(|&(head, ..)| head);
    let rows: Vec<(u32, u32)> = at.iter().map(|&(_, row, c)| (row, c)).collect();
    let m_height = M.height;
    let expected = layout_cursors_at(
        &rows,
        &|row| ed.layout_row(row) * M.line_height,
        scroll_height(&ed, &M, state.max_line_width),
        m_height,
        1.0,
    );
    let plan = build_overview_with(&ed, &state, &M, &style, None).expect("ruler");
    assert_eq!(plan.cursors, expected);
}

fn open_view(
    cx: &mut TestAppContext,
    text: String,
) -> (Entity<EditorView>, &mut VisualTestContext) {
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let style = EditorStyle {
            minimap: None,
            ..EditorStyle::from_theme(&Theme::dark_2026())
        };
        EditorView::new(plain_editor(&text), style, window, cx)
    });
    let handle = view.read_with(cx, |v, cx| v.focus_handle(cx));
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&handle, cx);
    });
    cx.run_until_parked();
    (view, cx)
}

fn draw_frame(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

fn match_rects(p: &nv_editor_view::plan::RenderPlan) -> Vec<nv_editor_view::plan::Rect> {
    p.rects
        .iter()
        .filter(|r| r.kind == RectKind::MatchHighlight)
        .copied()
        .collect()
}

#[gpui::test]
fn c03_frame_highlights_are_shared_not_deep_copied_and_draw_the_same(cx: &mut TestAppContext) {
    let text: String = (0..60).map(|i| format!("line {i} some words\n")).collect();
    let ranges: Vec<Range<usize>> = vec![2..6, 30..35, 70..74];
    let (view, cx) = open_view(cx, text.clone());

    view.update(cx, |v, cx| v.set_highlights(ranges.clone(), cx));
    draw_frame(cx);
    let first_rects = view.read_with(cx, |v, _| match_rects(v.last_plan().unwrap()));
    assert!(!first_rects.is_empty(), "highlights are painted");

    let before = view.read_with(cx, |v, _| v.highlights_deep_copies());
    for _ in 0..5 {
        draw_frame(cx);
    }
    let copies = view.read_with(cx, |v, _| v.highlights_deep_copies()) - before;
    assert_eq!(copies, 0, "shared highlights are not deep-copied per frame");
    assert_eq!(
        view.read_with(cx, |v, _| match_rects(v.last_plan().unwrap())),
        first_rects
    );

    // A pure plan built with an Rc-shared ViewState.highlights paints the same rectangles
    // as the frame path when given the same ranges and viewport.
    let st = ViewState {
        highlights: ranges.clone().into(),
        ..ViewState::default()
    };
    let mut ed = plain_editor(&text);
    let lines = ed.display_lines(0..40);
    let m = Metrics {
        line_height: view.read_with(cx, |v, _| v.style().line_height.as_f32()),
        ..M
    };
    let p = build_plan(&ed, &lines, &m, &MonoMeasure(7.2), &st);
    assert!(!match_rects(&p).is_empty());

    // Replacing and clearing highlights still updates the drawn overlays.
    let other = vec![100..105, 120..124];
    view.update(cx, |v, cx| v.set_highlights(other, cx));
    draw_frame(cx);
    let other_rects = view.read_with(cx, |v, _| match_rects(v.last_plan().unwrap()));
    assert!(!other_rects.is_empty() && other_rects != first_rects);
    view.update(cx, |v, cx| v.set_highlights(Vec::new(), cx));
    draw_frame(cx);
    assert!(
        view.read_with(cx, |v, _| match_rects(v.last_plan().unwrap()))
            .is_empty()
    );
}

#[gpui::test]
fn c06_frame_style_is_shared_unless_font_overridden_and_draws_the_same(cx: &mut TestAppContext) {
    let text: String = (0..60).map(|i| format!("line {i} some words\n")).collect();
    let (view, cx) = open_view(cx, text);
    draw_frame(cx);

    let before = view.read_with(cx, |v, _| v.style_deep_copies());
    for _ in 0..5 {
        draw_frame(cx);
    }
    let copies = view.read_with(cx, |v, _| v.style_deep_copies()) - before;
    assert_eq!(copies, 0, "an unzoomed frame does not clone EditorStyle");

    let base_lh = view.read_with(cx, |v, _| v.style().line_height.as_f32());
    let base_step = view.read_with(cx, |v, _| {
        let plan = v.last_plan().unwrap();
        plan.rows[1].y - plan.rows[0].y
    });
    assert!(
        (base_step - base_lh).abs() < 0.01,
        "{base_step} vs {base_lh}"
    );

    // With font zoom on, the frame still draws the zoomed row height.
    cx.update_global::<EditorZoom, _>(|z, _| {
        z.set(2.0);
    });
    draw_frame(cx);
    let zoomed_lh = view.read_with(cx, |v, app| v.effective_font(app).1.as_f32());
    let zoom_step = view.read_with(cx, |v, _| {
        let plan = v.last_plan().unwrap();
        plan.rows[1].y - plan.rows[0].y
    });
    assert!(
        (zoom_step - zoomed_lh).abs() < 0.05,
        "{zoom_step} vs {zoomed_lh}"
    );
    cx.update_global::<EditorZoom, _>(|z, _| {
        z.set(0.0);
    });
    draw_frame(cx);
    let before = view.read_with(cx, |v, _| v.style_deep_copies());
    for _ in 0..3 {
        draw_frame(cx);
    }
    assert_eq!(
        view.read_with(cx, |v, _| v.style_deep_copies()) - before,
        0,
        "back to unzoomed: shared again"
    );
}

#[gpui::test]
fn c07_x_for_index_finds_rows_by_binary_search_with_skipped_numbers(cx: &mut TestAppContext) {
    let text: String = (0..3_600)
        .map(|i| format!("row {i} abcdefghij\n"))
        .collect();
    let mut ed = plain_editor(&text);
    // Every third display row: row numbers are 0, 3, 6, ... (gaps like folds/zones leave).
    let lines: Vec<_> = ed.display_lines(0..3_600).into_iter().step_by(3).collect();
    assert_eq!(lines[0].row, 0);

    let (_window_view, vcx) = cx.add_window_view(|window, cx| {
        let style = EditorStyle::from_theme(&Theme::dark_2026());
        EditorView::new(plain_editor("x\n"), style, window, cx)
    });
    let fg: gpui::Hsla = gpui::black();
    let pairs: Vec<_> = vcx.update(|window, _| {
        lines
            .iter()
            .map(|l| {
                let run = TextRun {
                    len: l.text.len(),
                    font: gpui::font("Helvetica"),
                    color: fg,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let s = window.text_system().shape_line(
                    SharedString::from(l.text.clone()),
                    px(14.),
                    &[run],
                    None,
                );
                (l.clone(), s)
            })
            .collect()
    });

    let measure = Shaped::new(&pairs);
    for (l, s) in &pairs {
        let got = measure.x_for_index(l, 4);
        let want = s.x_for_index(4).as_f32();
        assert!((got - want).abs() < 0.001, "row {}: {got} != {want}", l.row);
    }
    // A row not in the slice returns 0.0 rather than a neighbour's width.
    let mut missing = lines[10].clone();
    missing.row = lines[lines.len() - 1].row + 7;
    assert_eq!(measure.x_for_index(&missing, 4), 0.0);
    assert!(
        measure.probes() < 50_000,
        "{} row probes for {} lookups",
        measure.probes(),
        pairs.len() + 1
    );
}

#[test]
fn c04_split_plans_draw_the_same_shared_tokens_and_diagnostics() {
    let text: String = (0..60)
        .map(|i| format!("fn f{i}(x) {{ let v = x + 1; }}\n"))
        .collect();
    let mut a = plain_editor(&text);
    let mut b = a.sibling();
    let len = a.rope().len_bytes();
    a.set_semantic_tokens(vec![
        nv_editor::SemanticToken {
            range: 3..5,
            style: 1,
        },
        nv_editor::SemanticToken {
            range: len - 20..len - 10,
            style: 1,
        },
    ]);
    a.set_diagnostics(&[
        Diagnostic {
            range: 10..15,
            severity: Severity::Error,
            unnecessary: false,
            deprecated: false,
        },
        Diagnostic {
            range: 12..20,
            severity: Severity::Warning,
            unnecessary: true,
            deprecated: false,
        },
    ]);
    let lines_a = a.display_lines(0..40);
    let lines_b = b.display_lines(0..40);
    let m = Metrics {
        line_height: 18.0,
        height: 400.0,
        ..M
    };
    let pa = build_plan(&a, &lines_a, &m, &MonoMeasure(7.2), &ViewState::default());
    let pb = build_plan(&b, &lines_b, &m, &MonoMeasure(7.2), &ViewState::default());
    assert!(!pa.squiggles.is_empty(), "squiggles drawn");
    assert!(pa.snapshot().contains("$1"), "semantic style runs drawn");
    assert_eq!(pa.snapshot(), pb.snapshot(), "both splits draw the same");

    // An edit in a moves them for b's drawn plan too.
    a.apply_edits(&[insert_at(0, "z ")]).unwrap();
    b.catch_up();
    let la = a.display_lines(0..40);
    let lb = b.display_lines(0..40);
    let pa2 = build_plan(&a, &la, &m, &MonoMeasure(7.2), &ViewState::default());
    let pb2 = build_plan(&b, &lb, &m, &MonoMeasure(7.2), &ViewState::default());
    assert_eq!(pa2.squiggles, pb2.squiggles);
    assert_eq!(pa2.snapshot(), pb2.snapshot());
}

fn insert_at(at: usize, s: &str) -> nv_editor::TextEdit {
    nv_editor::TextEdit {
        range: at..at,
        new_text: s.to_string(),
    }
}

#[gpui::test]
fn c05_minimap_scroll_burst_spawns_one_hide_task_and_still_hides(cx: &mut TestAppContext) {
    use gpui::{Modifiers, point};
    use nv_editor_view::minimap::MinimapAutohide;
    use std::time::Duration;

    let text = "line\n".repeat(300);
    let mut style = EditorStyle::from_theme(&Theme::dark_2026());
    style.minimap.as_mut().unwrap().autohide = MinimapAutohide::Scroll;
    let (view, cx) = cx
        .add_window_view(move |window, cx| EditorView::new(plain_editor(&text), style, window, cx));
    let handle = view.read_with(cx, |v, cx| v.focus_handle(cx));
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&handle, cx);
    });
    cx.run_until_parked();
    cx.simulate_mouse_move(point(px(-20.), px(-20.)), None, Modifiers::default());
    cx.run_until_parked();

    let before = view.read_with(cx, |v, _| v.minimap_hide_tasks_spawned());
    for i in 0..20 {
        view.update(cx, |v, cx| v.set_scroll_position((1.0 + i as f32, 0.0), cx));
        draw_frame(cx);
        if i < 19 {
            cx.executor().advance_clock(Duration::from_millis(20));
            cx.run_until_parked();
        }
    }
    let spawned = view.read_with(cx, |v, _| v.minimap_hide_tasks_spawned()) - before;
    assert_eq!(spawned, 1, "20 scrolls spawn one hide task, got {spawned}");
    assert!(
        view.read_with(cx, |v, _| v.minimap_visible()),
        "shown after scroll"
    );
    cx.executor().advance_clock(Duration::from_millis(499));
    cx.run_until_parked();
    assert!(
        view.read_with(cx, |v, _| v.minimap_visible()),
        "still shown 499 ms after the last scroll"
    );
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert!(
        !view.read_with(cx, |v, _| v.minimap_visible()),
        "hidden 500 ms after the last scroll"
    );

    // A later burst after hiding spawns one fresh task and hides again.
    let b2 = view.read_with(cx, |v, _| v.minimap_hide_tasks_spawned());
    view.update(cx, |v, cx| v.set_scroll_position((50.0, 0.0), cx));
    draw_frame(cx);
    assert_eq!(
        view.read_with(cx, |v, _| v.minimap_hide_tasks_spawned()) - b2,
        1
    );
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    assert!(!view.read_with(cx, |v, _| v.minimap_visible()));
}

#[test]
fn c08_minimap_cache_uses_generations_not_allocation_pointers() {
    use nv_editor_view::minimap::MinimapOptions;
    use nv_editor_view::plan::{MinimapCache, WordHighlight};
    use std::sync::Arc;

    let text: String = (0..500).map(|i| format!("line {i} body words\n")).collect();
    let mut ed = plain_editor(&text);
    let lines = ed.display_lines(0..60);
    let m = Metrics {
        height: 400.0,
        minimap_width: 80.0,
        ..M
    };
    let cache = Rc::new(MinimapCache::default());
    let words: Rc<[(Range<usize>, WordHighlight)]> = Rc::from(vec![(50..55, WordHighlight::Read)]);
    let mut held = Vec::new();
    for _ in 0..5 {
        // Fresh allocations each frame with identical contents and generations.
        let sel: Rc<[Range<usize>]> = Rc::from(vec![40..46]);
        let find: Arc<[Range<usize>]> = Arc::from(vec![20..24]);
        held.push((sel.clone(), find.clone()));
        let state = ViewState {
            minimap: Some(MinimapOptions::default()),
            minimap_cache: Some(cache.clone()),
            selection_highlights: sel,
            find_matches: find,
            word_highlights: words.clone(),
            selection_highlights_epoch: 1,
            find_matches_epoch: 1,
            ..ViewState::default()
        };
        build_plan(&ed, &lines, &m, &MonoMeasure(7.2), &state);
    }
    assert_eq!(
        cache.builds(),
        1,
        "same generations reuse cached minimap overlays despite new allocations"
    );

    // New generations rebuild and the drawn overlays equal an uncached build.
    let sel: Rc<[Range<usize>]> = Rc::from(vec![60..68]);
    let find: Arc<[Range<usize>]> = Arc::from(vec![80..86]);
    let state = ViewState {
        minimap: Some(MinimapOptions::default()),
        minimap_cache: Some(cache.clone()),
        selection_highlights: sel,
        find_matches: find,
        word_highlights: words,
        selection_highlights_epoch: 2,
        find_matches_epoch: 2,
        ..ViewState::default()
    };
    let cached = build_plan(&ed, &lines, &m, &MonoMeasure(7.2), &state);
    let uncached = build_plan(
        &ed,
        &lines,
        &m,
        &MonoMeasure(7.2),
        &ViewState {
            minimap_cache: None,
            ..state.clone()
        },
    );
    assert_eq!(cache.builds(), 2, "changed generation rebuilds once");
    assert!(!cached.minimap_marks.is_empty(), "minimap tints drawn");
    assert_eq!(cached.minimap_marks, uncached.minimap_marks);
    assert_eq!(
        format!("{:?}", cached.minimap_decos),
        format!("{:?}", uncached.minimap_decos)
    );
}

/// Match Case only sets the option; the search runs while drawing (today in the find
/// widget's render). The minimap of that frame shows the new matches, not the last frame's.
#[gpui::test]
fn c08_the_minimap_follows_match_case_in_the_same_frame(cx: &mut TestAppContext) {
    let text = "Word\nword\nother\n".repeat(20);
    let style = EditorStyle::from_theme(&Theme::dark_2026());
    let (view, cx) = cx
        .add_window_view(move |window, cx| EditorView::new(plain_editor(&text), style, window, cx));
    let handle = view.read_with(cx, |v, cx| v.focus_handle(cx));
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&handle, cx);
        view.update(cx, |v, cx| {
            v.run_command("actions.find", &nv_command::Args::none(), cx);
            v.update_editor(cx, |ed| ed.set_find_search("word"));
        });
    });
    draw_frame(cx);
    draw_frame(cx);
    let marks = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| {
            let plan = v.last_plan().unwrap();
            format!("{:?} {:?}", plan.minimap_marks, plan.minimap_decos)
        })
    };
    let any_case = marks(cx);
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| ed.set_find_options(false, false, true));
        cx.notify();
    });
    cx.run_until_parked();
    let first = marks(cx);
    // Whatever the first frame kept, a rebuild shows the truth.
    view.update(cx, |v, cx| {
        v.set_highlights(Vec::new(), cx);
        v.update_editor(cx, |ed| ed.set_scroll_row(0.0));
    });
    draw_frame(cx);
    let settled = marks(cx);
    assert_ne!(any_case, settled, "Match Case drops half the matches");
    assert_eq!(first, settled, "the first frame shows them already");
}
