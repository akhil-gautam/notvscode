//! RenderPlan snapshots. Metrics match the test platform: 7.2px per char at 12px, 18px rows.
use nv_editor::{
    Editor, EditorOptions,
    testing::{editor, editor_with},
};
use nv_editor_view::plan::{
    Metrics, MonoMeasure, RenderPlan, ViewState, build_plan, marked_in_line, runs_for, visible_rows,
};

const M: Metrics = Metrics {
    line_height: 18.0,
    digit_width: 7.2,
    width: 400.0,
    height: 54.0,
    cursor_width: 2.0,
};

fn focused() -> ViewState {
    ViewState {
        focused: true,
        cursor_visible: true,
        marked: None,
    }
}

fn plan(ed: &mut Editor, state: &ViewState) -> RenderPlan {
    let rows = visible_rows(ed.scroll_row(), &M, ed.display_row_count());
    let lines = ed.display_lines(rows);
    build_plan(ed, &lines, &M, &MonoMeasure(7.2), state)
}

#[test]
fn gutter_uses_five_digit_minimum_and_text_starts_after_decorations() {
    assert_eq!(M.number_right(3), 18.0 + 5.0 * 7.2);
    assert_eq!(M.number_right(123_456), 18.0 + 6.0 * 7.2);
    assert_eq!(M.text_x(3), 18.0 + 36.0 + 26.0);
    assert_eq!(M.full_rows(), 3);
}

#[test]
fn visible_rows_cover_partial_rows_and_clamp() {
    assert_eq!(visible_rows(0.0, &M, 100), 0..4);
    assert_eq!(visible_rows(2.5, &M, 100), 2..6);
    assert_eq!(visible_rows(0.0, &M, 2), 0..2);
    assert_eq!(visible_rows(5.0, &M, 2), 2..2);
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
text_x=80.0 numbers_right=54.0
row 0 y=0.0 n=1 \"fn main() {\" [2:keyword 1:- 4:function 2:punctuation.bracket 1:- 1:punctuation.bracket]
row 1 y=18.0 n=2* \"    let x = 1;\" [4:- 3:keyword.storage.type 5:- 1:number 1:punctuation.delimiter]
row 2 y=36.0 n=3 \"}\" [1:punctuation.bracket]
CurrentLine x=80.0 y=18.0 w=320.0 h=18.0
Cursor x=108.8 y=18.0 w=2.0 h=18.0
ScrollbarThumb x=386.0 y=0.0 w=14.0 h=32.4
";
    assert_eq!(snap, expected);
}

#[test]
fn selection_across_lines_adds_an_eol_sliver_and_hides_the_line_highlight() {
    let mut ed = editor("a«b\ncd|»e");
    let snap = plan(&mut ed, &focused()).snapshot();
    let expected = "\
text_x=80.0 numbers_right=54.0
row 0 y=0.0 n=1 \"ab\" [2:-]
row 1 y=18.0 n=2* \"cde\" [3:-]
Selection x=87.2 y=0.0 w=14.4 h=18.0
Selection x=80.0 y=18.0 w=14.4 h=18.0
Cursor x=94.4 y=18.0 w=2.0 h=18.0
ScrollbarThumb x=386.0 y=0.0 w=14.0 h=40.5
";
    assert_eq!(snap, expected);
}

#[test]
fn tabs_expand_and_cursors_sit_at_visual_columns() {
    let mut ed = editor("\t|x");
    let snap = plan(&mut ed, &focused()).snapshot();
    assert!(snap.contains("row 0 y=0.0 n=1* \"    x\""), "{snap}");
    assert!(snap.contains("Cursor x=108.8"), "{snap}");
}

#[test]
fn unfocused_or_blinked_off_draws_no_cursor() {
    let mut ed = editor("a|b");
    for state in [
        ViewState::default(),
        ViewState {
            focused: true,
            cursor_visible: false,
            marked: None,
        },
    ] {
        let snap = plan(&mut ed, &state).snapshot();
        assert!(!snap.contains("Cursor"), "{snap}");
        assert!(snap.contains("CurrentLine"), "{snap}");
    }
}

#[test]
fn every_cursor_is_drawn_and_active_rows_are_marked() {
    let mut ed = editor("a|\nb|\nc");
    let snap = plan(&mut ed, &focused()).snapshot();
    assert_eq!(snap.matches("Cursor").count(), 2, "{snap}");
    assert!(
        snap.contains("n=1*") && snap.contains("n=2*") && snap.contains("n=3 "),
        "{snap}"
    );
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
