//! Bracket pair colours in the RenderPlan and the style.
use gpui::{Hsla, Rgba};
use nv_editor::{BracketClass, Editor, EditorOptions, testing::editor_with};
use nv_editor_view::{
    EditorStyle,
    plan::{Metrics, MonoMeasure, RenderPlan, ViewState, build_plan, visible_rows},
};
use nv_theme::Theme;

const M: Metrics = Metrics {
    line_height: 18.0,
    digit_width: 7.2,
    width: 400.0,
    height: 72.0,
    cursor_width: 2.0,
    minimap_width: 0.0,
    minimap_left: false,
    folding: true,
    glyph_margin: true,
    line_numbers: true,
    line_decorations: 10.0,
};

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

fn plan_with_brackets(ed: &mut Editor, independent: bool) -> RenderPlan {
    let len = ed.text().len();
    let state = ViewState {
        brackets: ed.bracket_marks(0..len, independent).into(),
        ..ViewState::default()
    };
    let rows = visible_rows(ed.scroll_row(), &M, ed.display_row_count());
    let lines = ed.display_lines(rows);
    build_plan(ed, &lines, &M, &MonoMeasure(7.2), &state)
}

#[test]
fn a_bracket_is_a_run_of_its_own_with_its_class() {
    let mut ed = rust("|f(a[1], {b})");
    let snap = plan_with_brackets(&mut ed, false).snapshot();
    has_line(
        &snap,
        "row 0 y=0.0 n=1* \"f(a[1], {b})\" [1:function 1:punctuation.bracket#0 1:- 1:punctuation.bracket#1 1:number 1:punctuation.bracket#1 1:punctuation.delimiter 1:- 1:punctuation.bracket#1 1:- 1:punctuation.bracket#1 1:punctuation.bracket#0]",
    );
}

#[test]
fn unmatched_brackets_are_marked_unexpected() {
    let mut ed = rust("|a) (b");
    let snap = plan_with_brackets(&mut ed, false).snapshot();
    assert!(snap.contains("#!"), "{snap}");
    assert_eq!(snap.matches("#!").count(), 2, "{snap}");
}

#[test]
fn the_independent_pool_changes_the_classes_in_the_plan() {
    let mut ed = rust("|([a])");
    let shared = plan_with_brackets(&mut ed, false).snapshot();
    let own = plan_with_brackets(&mut ed, true).snapshot();
    assert!(shared.contains("punctuation.bracket#1"), "{shared}");
    assert!(!own.contains("punctuation.bracket#1"), "{own}");
}

#[test]
fn no_marks_leave_the_runs_alone() {
    let mut ed = rust("|f(a)");
    let rows = visible_rows(ed.scroll_row(), &M, ed.display_row_count());
    let lines = ed.display_lines(rows);
    let snap = build_plan(&ed, &lines, &M, &MonoMeasure(7.2), &ViewState::default()).snapshot();
    assert!(!snap.contains('#'), "{snap}");
}

/// The first line of `snap` after the header that starts like `want`'s row line.
fn has_line(snap: &str, want: &str) {
    assert!(
        snap.lines().any(|l| l == want),
        "no line `{want}` in:\n{snap}"
    );
}

#[test]
fn the_theme_defines_the_colours_brackets_cycle_through() {
    // Dark Modern: three defined colours, the other three foregrounds are transparent and
    // VS Code leaves them out of the cycle.
    let style = EditorStyle::from_theme(&Theme::builtin("Dark Modern").expect("theme"));
    let colors = &style.brackets.colors;
    assert_eq!(colors.len(), 3, "{colors:?}");
    assert_eq!(colors[0], hex(0xffd700ff));
    assert_eq!(colors[1], hex(0xda70d6ff));
    assert_eq!(colors[2], hex(0x179fffff));
    let color = |n| style.brackets.color(BracketClass::Level(n));
    assert_eq!(color(0), Some(colors[0]));
    assert_eq!(color(3), Some(colors[0]));
    assert_eq!(color(4), Some(colors[1]));
    // The class wraps at 30 before the cycle: 30 % 3 is 0, but with 4 colours 30 would be 2.
    assert_eq!(color(29), Some(colors[29 % 3]));
    assert_eq!(
        style.brackets.color(BracketClass::Unexpected),
        Some(hex(0xff1212cc))
    );
    assert!(style.brackets.enabled && !style.brackets.independent_color_pool);
}

#[test]
fn a_theme_with_no_defined_colour_leaves_brackets_uncoloured() {
    let mut style = EditorStyle::from_theme(&Theme::dark_2026());
    style.brackets.colors.clear();
    assert_eq!(style.brackets.color(BracketClass::Level(2)), None);
}

mod in_a_window {
    use super::*;
    use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};
    use nv_editor_view::EditorView;
    use std::time::Duration;

    fn open<'a>(
        cx: &'a mut TestAppContext,
        text: &str,
    ) -> (Entity<EditorView>, &'a mut VisualTestContext) {
        let text = text.to_string();
        let (view, cx) = cx.add_window_view(move |window, cx| {
            EditorView::new(
                rust(&text),
                EditorStyle::from_theme(&Theme::dark_2026()),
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

    fn first_row(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        view.read_with(cx, |v, _| {
            v.last_plan()
                .expect("painted")
                .snapshot()
                .lines()
                .find(|l| l.starts_with("row 0 "))
                .expect("a first row")
                .to_string()
        })
    }

    #[gpui::test]
    fn the_view_colours_brackets_and_a_blink_keeps_them(cx: &mut TestAppContext) {
        let (view, cx) = open(cx, "|f([x])");
        let row = first_row(&view, cx);
        assert!(row.contains("#0") && row.contains("#1"), "{row}");
        let built = view.read_with(cx, |v, _| v.row_builds());
        cx.executor().advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
        assert_eq!(first_row(&view, cx), row, "a blink frame");
        assert_eq!(view.read_with(cx, |v, _| v.row_builds()), built);
    }

    #[gpui::test]
    fn typing_recolours_and_a_style_change_turns_the_colours_off(cx: &mut TestAppContext) {
        let (view, cx) = open(cx, "|f(x)");
        cx.simulate_input("(");
        let row = first_row(&view, cx);
        // No auto-close before `f`: the new `(` is unclosed (red) and `f(x)` is inside it.
        assert!(row.contains("#!") && row.contains("#1"), "{row}");
        assert!(!row.contains("#0"), "{row}");
        view.update(cx, |v, cx| {
            let mut style = v.style().clone();
            style.brackets.enabled = false;
            v.set_style(style, cx);
        });
        let row = first_row(&view, cx);
        assert!(!row.contains('#'), "{row}");
    }
}
