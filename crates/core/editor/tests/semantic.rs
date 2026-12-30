use nv_editor::SemanticToken;
use nv_editor::testing::{editor, exec, type_into};

fn t(range: std::ops::Range<usize>, style: u32) -> SemanticToken {
    SemanticToken { range, style }
}

#[test]
fn tokens_are_kept_sorted_without_overlaps_or_empties() {
    let mut ed = editor("|let value = other;");
    let before = ed.semantic_generation();
    ed.set_semantic_tokens(vec![
        t(12..17, 2),
        t(4..9, 1),
        t(6..8, 3),
        t(3..3, 4),
        t(15..99, 5),
    ]);
    assert_eq!(
        ed.semantic_tokens().to_vec(),
        vec![t(4..9, 1), t(12..17, 2)]
    );
    assert!(ed.semantic_generation() > before);
}

#[test]
fn edits_move_tokens_and_do_not_grow_them_at_their_edges() {
    let mut ed = editor("let |value = other;");
    ed.set_semantic_tokens(vec![t(4..9, 1), t(12..17, 2)]);
    type_into(&mut ed, "x");
    assert_eq!(
        ed.semantic_tokens().to_vec(),
        vec![t(5..10, 1), t(13..18, 2)]
    );
    // Deleting a whole token drops it.
    let mut ed = editor("let «value» = other;");
    ed.set_semantic_tokens(vec![t(4..9, 1), t(12..17, 2)]);
    exec(&mut ed, "deleteLeft");
    assert_eq!(ed.semantic_tokens().to_vec(), vec![t(7..12, 2)]);
}
