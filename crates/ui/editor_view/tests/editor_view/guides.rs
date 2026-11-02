//! Indent guides in the RenderPlan and the style.
use gpui::{Hsla, Rgba};
use nv_editor::{Editor, EditorOptions, testing::editor_with};
use nv_editor_view::{
    EditorStyle,
    plan::visible_rows,
    plan::{GuideOptions, Metrics, MonoMeasure, RectKind, RenderPlan, ViewState, build_plan},
};
use nv_theme::Theme;

const M: Metrics = Metrics {
    line_height: 18.0,
    digit_width: 7.2,
    width: 400.0,
    height: 108.0,
    cursor_width: 2.0,
    minimap_width: 0.0,
    minimap_left: false,
    folding: true,
    glyph_margin: true,
    line_numbers: true,
    line_decorations: 10.0,
};

const CODE: &str = "fn a() {\n    if x {\n        y();\n        z();\n    }\n}";

fn hex(rgba: u32) -> Hsla {
    Hsla::from(Rgba {
        r: (rgba >> 24) as f32 / 255.0,
        g: ((rgba >> 16) & 0xff) as f32 / 255.0,
        b: ((rgba >> 8) & 0xff) as f32 / 255.0,
        a: (rgba & 0xff) as f32 / 255.0,
    })
}

fn rust(marked: &str) -> Editor {
    editor_with(marked, Some("rust"), EditorOptions::default())
}

fn on() -> GuideOptions {
    GuideOptions {
        indentation: true,
        highlight_active: true,
        space_width: 7.2,
        scale: 1.0,
    }
}

fn plan(ed: &mut Editor, state: &ViewState) -> RenderPlan {
    let rows = visible_rows(ed.scroll_row(), &M, ed.display_row_count());
    let lines = ed.display_lines(rows);
    build_plan(ed, &lines, &M, &MonoMeasure(7.2), state)
}

fn with_guides(guides: GuideOptions) -> ViewState {
    ViewState {
        guides,
        ..ViewState::default()
    }
}

/// The guide lines of a snapshot.
fn guide_lines(snap: &str) -> Vec<&str> {
    snap.lines()
        .filter(|l| l.starts_with("IndentGuide"))
        .collect()
}

#[test]
fn a_snapshot_of_nested_code_with_the_cursor_in_the_inner_block() {
    let mut ed = rust(&CODE.replace("y();", "|y();"));
    let snap = plan(&mut ed, &with_guides(on())).snapshot();
    let expected = "\
text_x=66.0 numbers_right=40.0
row 0 y=0.0 n=1 \"fn a() {\" [2:keyword 1:- 1:function 2:punctuation.bracket 1:- 1:punctuation.bracket]
row 1 y=18.0 n=2 \"    if x {\" [4:- 2:keyword.control 3:- 1:punctuation.bracket]
row 2 y=36.0 n=3* \"        y();\" [8:- 1:function 2:punctuation.bracket 1:punctuation.delimiter]
row 3 y=54.0 n=4 \"        z();\" [8:- 1:function 2:punctuation.bracket 1:punctuation.delimiter]
row 4 y=72.0 n=5 \"    }\" [4:- 1:punctuation.bracket]
row 5 y=90.0 n=6 \"}\" [1:punctuation.bracket]
CurrentLine x=66.0 y=36.0 w=334.0 h=18.0
IndentGuide { level: 0, active: false } x=66.0 y=18.0 w=1.0 h=18.0
IndentGuide { level: 0, active: false } x=66.0 y=36.0 w=1.0 h=18.0
IndentGuide { level: 1, active: true } x=95.0 y=36.0 w=1.0 h=18.0
IndentGuide { level: 0, active: false } x=66.0 y=54.0 w=1.0 h=18.0
IndentGuide { level: 1, active: true } x=95.0 y=54.0 w=1.0 h=18.0
IndentGuide { level: 0, active: false } x=66.0 y=72.0 w=1.0 h=18.0
ScrollbarThumb x=386.0 y=0.0 w=14.0 h=58.0 r=4/4/4/4
";
    assert_eq!(snap, expected);
}

#[test]
fn nothing_is_drawn_unless_the_view_turns_guides_on() {
    let mut ed = rust(&CODE.replace("y();", "|y();"));
    let snap = plan(&mut ed, &ViewState::default()).snapshot();
    assert!(guide_lines(&snap).is_empty(), "{snap}");
    let off = GuideOptions {
        indentation: false,
        ..on()
    };
    let snap = plan(&mut ed, &with_guides(off)).snapshot();
    assert!(guide_lines(&snap).is_empty(), "{snap}");
}

#[test]
fn without_highlighting_no_guide_is_active() {
    let mut ed = rust(&CODE.replace("y();", "|y();"));
    let quiet = GuideOptions {
        highlight_active: false,
        ..on()
    };
    let snap = plan(&mut ed, &with_guides(quiet)).snapshot();
    assert_eq!(guide_lines(&snap).len(), 6, "{snap}");
    assert!(!snap.contains("active: true"), "{snap}");
}

#[test]
fn the_active_guide_follows_the_primary_cursor() {
    let mut ed = rust(&CODE.replace("fn a", "|fn a"));
    let snap = plan(&mut ed, &with_guides(on())).snapshot();
    // On `fn a() {` the level-1 guide of the block it opens is the active one.
    let active: Vec<_> = guide_lines(&snap)
        .into_iter()
        .filter(|l| l.contains("active: true"))
        .collect();
    assert_eq!(active.len(), 4, "{snap}");
    assert!(active.iter().all(|l| l.contains("level: 0")), "{snap}");
    // Every row from the line after the cursor to the block's closing brace's row has one.
    for y in [18.0, 36.0, 54.0, 72.0] {
        assert!(
            active.iter().any(|l| l.contains(&format!(" y={y:.1} "))),
            "{y} {snap}"
        );
    }
}

#[test]
fn a_cursor_on_a_blank_line_highlights_the_guide_the_line_has() {
    let mut ed = rust("a\n    b\n|\n    c");
    let snap = plan(&mut ed, &with_guides(on())).snapshot();
    let lines = guide_lines(&snap);
    // Rows 1, 2 (blank, inheriting) and 3, all active at level 0.
    assert_eq!(lines.len(), 3, "{snap}");
    assert!(lines.iter().all(|l| l.contains("active: true")), "{snap}");
}

#[test]
fn guides_move_with_the_horizontal_scroll_and_stop_at_the_right_edge() {
    let mut ed = rust(&format!("{}x|", "\t".repeat(20)));
    let step = 4.0 * 7.2;
    let state = ViewState {
        scroll_x: 10.0,
        ..with_guides(on())
    };
    let snap = plan(&mut ed, &state).snapshot();
    let lines = guide_lines(&snap);
    assert!(
        lines[0].contains(&format!("x={:.1} ", 66.0 - 10.0)),
        "{snap}"
    );
    assert!(
        lines[1].contains(&format!("x={:.1} ", (66.0f32 - 10.0 + step).round())),
        "{snap}"
    );
    // 20 levels of 28.8px would reach 576px: the guides stop with the width (400px).
    assert!(lines.len() < 20 && lines.len() > 10, "{}", lines.len());
}

#[test]
fn a_guide_is_one_pixel_wide_and_as_high_as_its_row() {
    let mut ed = rust("a\n    b|");
    let snap = plan(&mut ed, &with_guides(on())).snapshot();
    let line = guide_lines(&snap)[0];
    assert!(line.ends_with("w=1.0 h=18.0"), "{line}");
}

#[test]
fn guides_come_after_the_selection_and_before_the_find_decorations() {
    let mut ed = rust("a\n    «b\n    c»|");
    ed.set_viewport_rows(6);
    let ranges = ed
        .text()
        .find('b')
        .map(|b| b..b + 1)
        .into_iter()
        .collect::<Vec<_>>();
    let state = ViewState {
        find_matches: ranges.into(),
        ..with_guides(on())
    };
    let snap = plan(&mut ed, &state).snapshot();
    let at = |prefix: &str| {
        snap.lines()
            .position(|l| l.starts_with(prefix))
            .expect(prefix)
    };
    assert!(at("Selection") < at("IndentGuide"), "{snap}");
    assert!(at("IndentGuide") < at("FindMatch"), "{snap}");
}

#[test]
fn rect_kinds_name_their_level_and_activity() {
    let mut ed = rust("a\n    b|");
    let p = plan(&mut ed, &with_guides(on()));
    let kinds: Vec<_> = p.rects.iter().map(|r| r.kind).collect();
    assert!(kinds.contains(&RectKind::IndentGuide {
        level: 0,
        active: true
    }));
}

#[test]
fn the_guide_work_of_a_hundred_rows_fits_the_frame_budget() {
    // Spec: "prepaint+paint < 4 ms for 100 visible rows"; a cursor 4000 lines above the rows
    // shown still has its guide looked for.
    let body: String = (0..6000)
        .map(|i| format!("{}x\n", " ".repeat(4 * (i / 10 % 6))))
        .collect();
    let mut ed = rust(&format!("|{body}"));
    let metrics = Metrics {
        height: 100.0 * 18.0,
        ..M
    };
    ed.set_viewport_rows(100);
    ed.set_scroll_row(5000.0);
    let state = with_guides(on());
    let mut frame = || {
        let rows = visible_rows(ed.scroll_row(), &metrics, ed.display_row_count());
        let lines = ed.display_lines(rows);
        build_plan(&ed, &lines, &metrics, &MonoMeasure(7.2), &state)
    };
    frame();
    let t = std::time::Instant::now();
    let frames = 20;
    let mut guides = 0;
    for _ in 0..frames {
        guides += guide_lines(&frame().snapshot()).len();
    }
    let each = t.elapsed() / frames;
    assert!(guides > 0);
    #[cfg(not(debug_assertions))]
    assert!(
        each < std::time::Duration::from_millis(4),
        "{each:?} a frame"
    );
    let _ = each;
}

#[test]
fn guides_sit_on_whole_device_pixels() {
    // VS Code places a guide at `left: Npx` and the browser snaps it to the pixel grid; a
    // quad at a fractional x would blur across two device pixels.
    let ed_for = |scale| {
        let mut ed = rust("a\n    b\n        c|");
        let state = ViewState {
            scroll_x: 10.3,
            guides: GuideOptions {
                space_width: 7.1,
                scale,
                ..on()
            },
            ..ViewState::default()
        };
        let snap = plan(&mut ed, &state).snapshot();
        guide_lines(&snap)
            .iter()
            .map(|l| {
                let x = l.split("x=").nth(1).unwrap().split(' ').next().unwrap();
                x.parse::<f32>().unwrap()
            })
            .collect::<Vec<_>>()
    };
    // text_x 66 - 10.3 scroll = 55.7; a level is 4 x 7.1 = 28.4 further.
    assert_eq!(ed_for(1.0), [56.0, 56.0, 84.0]);
    // At 2x a device pixel is half a logical one.
    assert_eq!(ed_for(2.0), [55.5, 55.5, 84.0]);
}

#[test]
fn the_active_guide_reaches_rows_below_the_view() {
    // Only the first two rows are shown; the block the cursor's line opens runs below them.
    let mut ed = rust(&CODE.replace("fn a", "|fn a"));
    let metrics = Metrics { height: 36.0, ..M };
    let rows = visible_rows(ed.scroll_row(), &metrics, ed.display_row_count());
    let lines = ed.display_lines(rows);
    let snap = build_plan(&ed, &lines, &metrics, &MonoMeasure(7.2), &with_guides(on())).snapshot();
    let guides = guide_lines(&snap);
    assert_eq!(guides.len(), 1, "{snap}");
    assert!(guides[0].contains("level: 0, active: true"), "{snap}");
}

mod style {
    use super::*;

    #[test]
    fn dark_modern_has_one_colour_pair() {
        // `editorIndentGuide.background1` / `activeBackground1`; the other levels are
        // transparent in the theme and VS Code leaves them out of the cycle.
        let style = EditorStyle::from_theme(&Theme::builtin("Dark Modern").expect("theme"));
        assert_eq!(style.guides.colors.len(), 1, "{:?}", style.guides.colors);
        assert_eq!(style.guides.color(0, false), Some(hex(0x404040ff)));
        assert_eq!(style.guides.color(0, true), Some(hex(0x707070ff)));
        // The cycle wraps: every level has the one pair.
        assert_eq!(style.guides.color(7, false), Some(hex(0x404040ff)));
        assert!(style.guides.indentation && style.guides.highlight_active);
    }

    #[test]
    fn the_light_theme_colours_come_from_its_registry_defaults() {
        let style = EditorStyle::from_theme(&Theme::builtin("Light Modern").expect("theme"));
        assert_eq!(style.guides.colors.len(), 1);
        assert_eq!(style.guides.color(0, false), Some(hex(0xd3d3d3ff)));
    }

    #[test]
    fn a_theme_that_sets_only_the_legacy_keys_gets_them_through_the_registry() {
        // Monokai sets `editorIndentGuide.background` / `activeBackground`; the numbered
        // keys default to those (`background1` is registered with the legacy key as its
        // default).
        let theme = Theme::from_json(
            "Monokai",
            include_str!("../../../../core/theme/tests/fixtures/monokai-color-theme.json"),
            &|_| None,
        )
        .expect("theme");
        assert!(!theme.defines("editorIndentGuide.background1"));
        let style = EditorStyle::from_theme(&theme);
        assert_eq!(style.guides.colors, [(hex(0x464741ff), hex(0x767771ff))]);
        assert_eq!(style.guides.color(0, true), Some(hex(0x767771ff)));
    }

    #[test]
    fn a_theme_without_guide_colours_leaves_guides_uncoloured() {
        let mut style = EditorStyle::from_theme(&Theme::dark_2026());
        style.guides.colors.clear();
        assert_eq!(style.guides.color(1, true), None);
    }
}
