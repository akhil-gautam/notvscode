//! One syntax state per document: every split of it shares the tree, and an edit parses once.
use nv_editor::EditorOptions;
use nv_editor::testing::{editor_with, type_into};

const SRC: &str = "fn f(a: u32) -> u32 { let x = [1, 2, 3]; if a > 2 { return a; } x[0] }\n";

#[test]
fn splits_of_a_document_share_one_tree_and_an_edit_parses_once() {
    let mut a = editor_with(&format!("|{SRC}"), Some("rust"), EditorOptions::default());
    let mut b = a.sibling();
    assert!(
        a.shares_syntax_with(&b),
        "the split reuses the document's state"
    );
    let c = b.sibling_here();
    assert!(a.shares_syntax_with(&c));
    // Highlights from the one tree, on both views.
    assert!(!a.highlights(0..20).is_empty());
    assert!(!b.highlights(0..20).is_empty());
    // Count the reparses: every parse of this state is a job from here on.
    a.syntax().unwrap().set_sync_parse_max_bytes(0);
    let started = a.syntax().unwrap().parses_started();
    type_into(&mut a, "// x\n");
    assert!(b.catch_up());
    let mut c = c;
    assert!(c.catch_up());
    assert!(
        a.syntax()
            .unwrap()
            .wait_idle(std::time::Duration::from_secs(30))
    );
    for ed in [&mut a, &mut b, &mut c] {
        ed.poll_syntax();
    }
    // Every view sees the edited text's highlights.
    assert!(!a.highlights(0..40).is_empty());
    assert!(!b.highlights(0..40).is_empty());
    assert!(!c.highlights(0..40).is_empty());
    let after = b.syntax().unwrap().parses_started();
    assert_eq!(after - started, 1, "three views, one reparse for one edit");
}

#[test]
fn the_view_that_did_not_edit_keeps_the_state_current_when_the_editor_is_gone() {
    let mut a = editor_with(&format!("|{SRC}"), Some("rust"), EditorOptions::default());
    let mut b = a.sibling();
    type_into(&mut a, "let y = 1;\n");
    drop(a);
    // `b` never read the change before `a` went; it parses the text it has.
    b.catch_up();
    let rope = b.rope();
    assert_eq!(b.syntax().unwrap().rope().to_string(), rope.to_string());
}
