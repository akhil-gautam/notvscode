//! Rows past a big fold keep their highlights and brackets: the editor reads them per run of
//! visible rows, not across the hidden text.
use nv_editor::EditorOptions;
use nv_editor::testing::editor_with;

/// A rust function whose body is more than 2 MiB of indented comments, then more code.
fn big() -> String {
    let body = "    // padding padding padding padding padding\n".repeat(50_000);
    format!("fn a() {{\n{body}}}\nlet y = (1);\n")
}

fn folded() -> nv_editor::Editor {
    let mut ed = editor_with(
        &format!("|{}", big()),
        Some("rust"),
        EditorOptions::default(),
    );
    ed.refresh_folding();
    ed.fold_set_collapsed(&[0], true);
    ed
}

#[test]
fn a_row_after_a_fold_over_a_mebibyte_is_still_highlighted() {
    let mut ed = folded();
    assert!(ed.rope().len_bytes() > 2 * 1024 * 1024);
    // Display rows: the folded header, the closing brace, `let y = (1);`.
    assert_eq!(ed.display_row_count(), 4);
    let lines = ed.display_lines(0..3);
    let last = &lines[2];
    assert_eq!(last.text, "let y = (1);");
    assert!(
        last.chunks.iter().any(|c| c.highlight.is_some()),
        "the keyword after the fold has a highlight: {:?}",
        last.chunks
    );
}

#[test]
fn brackets_after_a_fold_over_a_mebibyte_are_coloured() {
    let mut ed = folded();
    let marks = ed.bracket_marks_in_rows(0..3, false);
    let paren = ed.rope().to_string().find("(1)").unwrap();
    assert!(marks.iter().any(|m| m.range.start == paren), "{marks:?}");
}

#[test]
fn the_minimap_columns_after_a_big_fold_are_highlighted() {
    let mut ed = folded();
    let runs = ed.column_runs(0..3, 80);
    assert_eq!(runs.len(), 3);
    assert!(
        runs[2].iter().any(|r| r.highlight.is_some()),
        "{:?}",
        runs[2]
    );
}
