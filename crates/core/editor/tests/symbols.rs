use nv_editor::testing::{editor, editor_with, type_into};

#[test]
fn document_symbols_follow_edits() {
    let mut ed = editor_with("fn a() {}|", Some("rust"), Default::default());
    assert_eq!(ed.document_symbols().len(), 1);
    type_into(&mut ed, "\nfn b() {}");
    let names: Vec<String> = ed
        .document_symbols()
        .iter()
        .map(|s| s.name.clone())
        .collect();
    assert_eq!(names, ["a", "b"]);
    assert!(editor("|plain").document_symbols().is_empty());
}

#[test]
fn reveal_range_in_center_if_outside_viewport() {
    // VS Code `revealRangeInCenterIfOutsideViewport`: a range in view stays, one outside
    // is centred, one taller than the viewport goes to its top.
    let text: String = (0..100).map(|i| format!("line {i}\n")).collect();
    let mut ed = editor(&format!("|{text}"));
    ed.set_viewport_rows(10);
    let line = |n: usize| {
        text.match_indices('\n')
            .nth(n.wrapping_sub(1))
            .map_or(0, |(i, _)| i + 1)
    };
    ed.reveal_range_center_if_outside(line(2)..line(4));
    assert_eq!(ed.scroll_row(), 0.0, "in view");
    ed.reveal_range_center_if_outside(line(40)..line(42));
    // Rows 40..43 centred in 10 rows: (40 + 43) / 2 - 5.
    assert_eq!(ed.scroll_row(), 36.5);
    ed.reveal_range_center_if_outside(line(60)..line(80));
    assert_eq!(ed.scroll_row(), 60.0, "taller than the viewport");
    ed.reveal_range_center_if_outside(line(60)..text.len() + 50);
    assert_eq!(ed.scroll_row(), 60.0, "a range past the end is clipped");
}
