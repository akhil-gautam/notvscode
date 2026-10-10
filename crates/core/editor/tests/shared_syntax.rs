//! One syntax state per document: every split of it shares the tree, and an edit parses once.
use nv_editor::testing::{editor_with, type_into};
use nv_editor::{Editor, EditorOptions};
use nv_text::{Buffer, SelRange, Selections, SharedBuffer, UndoGroup};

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
fn a_state_the_editor_holding_the_changes_left_behind_is_parsed_again() {
    let rust = nv_syntax::LanguageRegistry::builtin().by_id("rust");
    let shared = SharedBuffer::new(Buffer::new(SRC));
    let a = Editor::from_shared(shared.clone(), rust, EditorOptions::default());
    // Another party edits the text; `a` has not read the change yet.
    let sel = Selections::single(SelRange::cursor(0));
    shared
        .borrow_mut()
        .edit(&[(0..0, "let y = 1;\n")], &sel, UndoGroup::Break)
        .unwrap();
    // A split opened now never sees that change in its log, and `a` goes away unread.
    let mut b = a.sibling();
    drop(a);
    b.catch_up();
    let text = b.rope().to_string();
    assert_eq!(b.syntax().unwrap().rope().to_string(), text);
    // And it parses the text it has.
    assert!(!b.highlights(0..text.len()).is_empty());
}

#[test]
fn a_new_state_in_the_slot_reaches_the_views_that_followed_the_old_one() {
    let mut a = editor_with(&format!("|{SRC}"), Some("rust"), EditorOptions::default());
    let mut b = a.sibling();
    let old = b.syntax().unwrap().generation();
    // A rename: the document gets a new state, with a generation no state had before.
    a.set_language(nv_syntax::LanguageRegistry::builtin().by_id("json"));
    assert_ne!(a.syntax().unwrap().generation(), old);
    assert!(b.poll_syntax(), "the other view sees the change");
    assert!(!b.poll_syntax());
}
