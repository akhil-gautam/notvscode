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
