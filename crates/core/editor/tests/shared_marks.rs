//! C-04: semantic tokens and diagnostic decorations are one shared copy per document
//! across its splits, moved once per edit, and right when splits close or open midway.
use nv_editor::{Diagnostic, Editor, EditorOptions, SemanticToken, Severity, TextEdit};
use nv_text::Buffer;

fn text_editor(text: &str) -> Editor {
    Editor::new(Buffer::new(text), None, EditorOptions::default())
}

fn tok(start: usize, end: usize, style: u32) -> SemanticToken {
    SemanticToken {
        range: start..end,
        style,
    }
}

fn diag(start: usize, end: usize, severity: Severity) -> Diagnostic {
    Diagnostic {
        range: start..end,
        severity,
        unnecessary: false,
        deprecated: false,
    }
}

fn insert(at: usize, s: &str) -> TextEdit {
    TextEdit {
        range: at..at,
        new_text: s.to_string(),
    }
}

#[test]
fn c04_splits_share_one_copy_of_tokens_and_diagnostics() {
    let mut a = text_editor("let value = other;\nlet second = thing;\n");
    let mut b = a.sibling();
    let tokens = vec![tok(4, 9, 1), tok(12, 17, 2)];
    let diags = vec![diag(4, 9, Severity::Error), diag(12, 17, Severity::Warning)];

    a.set_semantic_tokens(tokens.clone());
    a.set_diagnostics(&diags);
    assert_eq!(
        b.semantic_tokens().to_vec(),
        tokens,
        "tokens visible in sibling"
    );
    assert_eq!(b.diagnostics().len(), 2, "diagnostics visible in sibling");
    assert_eq!(
        a.semantic_tokens_storage_ptr(),
        b.semantic_tokens_storage_ptr(),
        "one token array for the document"
    );
    assert_eq!(
        a.diagnostics_storage_ptr(),
        b.diagnostics_storage_ptr(),
        "one diagnostics array for the document"
    );

    // Setting from another split updates the one shared store too.
    let tokens2 = vec![tok(1, 3, 7)];
    b.set_semantic_tokens(tokens2.clone());
    b.set_diagnostics(&[diag(0, 2, Severity::Info)]);
    assert_eq!(a.semantic_tokens().to_vec(), tokens2);
    assert_eq!(a.diagnostics().len(), 1);
}

#[test]
fn c04_edits_move_once_and_closed_or_midway_opened_splits_stay_right() {
    let src = "let value = other;\nlet second = thing;\nlet third = here;\n";
    let mut a = text_editor(src);
    let mut b = a.sibling();
    let mut reference = text_editor(src);
    let tokens = vec![tok(4, 9, 1), tok(24, 30, 2), tok(44, 49, 3)];
    let diags = vec![diag(4, 9, Severity::Error), diag(24, 30, Severity::Warning)];
    for ed in [&mut a, &mut b, &mut reference] {
        ed.set_semantic_tokens(tokens.clone());
        ed.set_diagnostics(&diags);
    }
    // Baseline after initial sets (the shared store starts empty of edit maps).
    let maps_base = a.local_marks_maps() + b.local_marks_maps();
    let mut maps_done = 0u64;

    // Three edits, made in either split, each caught up by the other once.
    for (who_a, at, s) in [(true, 0usize, "xy"), (false, 18, "zz"), (true, 35, "q")] {
        if who_a {
            a.apply_edits(&[insert(at, s)]).unwrap();
        } else {
            b.apply_edits(&[insert(at, s)]).unwrap();
        }
        reference.apply_edits(&[insert(at, s)]).unwrap();
        a.catch_up();
        b.catch_up();
    }
    maps_done += 3;
    let maps_now = a.local_marks_maps() + b.local_marks_maps() - maps_base;
    assert_eq!(maps_now, 3, "three edits mapped into the store once each");
    assert_eq!(
        a.semantic_tokens().to_vec(),
        reference.semantic_tokens().to_vec()
    );
    assert_eq!(a.diagnostics().to_vec(), reference.diagnostics().to_vec());

    // A split that catches up never opens and never reads the changes maps nothing; drop it.
    let mut c = a.sibling();
    a.apply_edits(&[insert(2, "w")]).unwrap();
    reference.apply_edits(&[insert(2, "w")]).unwrap();
    a.catch_up();
    b.catch_up();
    c.catch_up();
    maps_done += 1;
    let maps_after_c =
        a.local_marks_maps() + b.local_marks_maps() + c.local_marks_maps() - maps_base;
    assert_eq!(maps_after_c, maps_done);
    drop(c);

    // Opened midway: shares the already-moved store right away, without replaying edits.
    let d = a.sibling();
    assert_eq!(
        d.semantic_tokens().to_vec(),
        reference.semantic_tokens().to_vec()
    );
    assert_eq!(d.diagnostics().to_vec(), reference.diagnostics().to_vec());
    assert_eq!(
        d.semantic_tokens_storage_ptr(),
        a.semantic_tokens_storage_ptr()
    );
    assert_eq!(d.diagnostics_storage_ptr(), a.diagnostics_storage_ptr());

    // Another edit after d opened: still moved once, visible in d without catch_up too.
    a.apply_edits(&[insert(5, "mn")]).unwrap();
    reference.apply_edits(&[insert(5, "mn")]).unwrap();
    assert_eq!(
        d.semantic_tokens().to_vec(),
        reference.semantic_tokens().to_vec(),
        "shared store moved without d catching up"
    );
    b.catch_up();
    a.catch_up();
    assert_eq!(
        d.semantic_tokens().to_vec(),
        reference.semantic_tokens().to_vec()
    );
    assert_eq!(a.diagnostics().to_vec(), reference.diagnostics().to_vec());
    assert_eq!(
        a.local_marks_maps() + b.local_marks_maps() - maps_base - maps_done,
        1,
        "the last edit was mapped once"
    );
}
