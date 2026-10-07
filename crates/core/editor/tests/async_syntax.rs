//! A big text parses in the background: typing never waits for the parser, and the editor
//! reports when a finished parse changes the tree.
use nv_editor::testing::{editor_with, type_into};
use nv_editor::{Editor, EditorOptions};
use std::time::{Duration, Instant};

/// About 1.2 MiB of Rust (over the 1 MiB that parses in place, under every large-file limit).
fn big_source() -> String {
    "fn f(a: u32) -> u32 { let x = [1, 2, 3]; if a > 2 { return a; } x[0] }\n".repeat(17_500)
}

fn idle(ed: &mut Editor) {
    let end = Instant::now() + Duration::from_secs(60);
    while ed.syntax_parsing() {
        assert!(Instant::now() < end, "the parse did not finish");
        ed.poll_syntax();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn typing_in_a_big_editor_does_not_parse_on_the_ui_thread() {
    let src = big_source();
    assert!(src.len() > 1024 * 1024);
    let mut ed = editor_with(&format!("|{src}"), Some("rust"), EditorOptions::default());
    // The first parse is already a job.
    assert!(ed.syntax_parsing());
    assert!(ed.highlights(0..200).is_empty());
    idle(&mut ed);
    assert!(!ed.highlights(0..200).is_empty());
    let started = ed.syntax().unwrap().parses_started();
    type_into(&mut ed, "x");
    assert!(ed.syntax_parsing(), "the edit waits for a job");
    // Highlighting uses the stale tree and does not wait: the job is still running after it.
    assert!(!ed.highlights(0..200).is_empty());
    assert!(ed.syntax_parsing());
    let mut changed = false;
    let end = Instant::now() + Duration::from_secs(60);
    while ed.syntax_parsing() {
        assert!(Instant::now() < end);
        changed |= ed.poll_syntax();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(changed, "poll_syntax reported the new tree");
    assert!(ed.syntax().unwrap().parses_started() > started);
    assert!(!ed.syntax_parsing());
}

#[test]
fn polling_derives_the_outline_again_from_the_new_tree() {
    let src = big_source();
    let mut ed = editor_with(&format!("|{src}"), Some("rust"), EditorOptions::default());
    // No tree yet: the outline is empty, and that is cached for this version.
    assert!(ed.document_symbols().is_empty());
    idle(&mut ed);
    assert!(!ed.document_symbols().is_empty());
}

#[test]
fn a_small_editor_never_reports_parsing() {
    let mut ed = editor_with("|fn a() {}\n", Some("rust"), EditorOptions::default());
    assert!(!ed.syntax_parsing());
    type_into(&mut ed, "x");
    assert!(
        !ed.syntax_parsing(),
        "an edit of a small text waits for no job"
    );
    assert!(!ed.highlights(0..10).is_empty());
    assert!(!ed.syntax_parsing());
    assert!(!ed.poll_syntax());
    let mut plain = editor_with("|plain\n", None, EditorOptions::default());
    assert!(!plain.syntax_parsing());
    assert!(!plain.poll_syntax());
}

#[test]
fn a_tree_installed_by_a_row_build_still_reaches_poll_syntax() {
    // Whoever takes in the finished parse (here the highlight query a frame makes), the
    // editor still reports it once, and drops what was derived from the old tree.
    let src = big_source();
    let mut ed = editor_with(&format!("|{src}"), Some("rust"), EditorOptions::default());
    assert!(ed.document_symbols().is_empty());
    let end = Instant::now() + Duration::from_secs(60);
    while ed.highlights(0..200).is_empty() {
        assert!(Instant::now() < end, "the parse did not finish");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(ed.poll_syntax(), "the new tree was not reported");
    assert!(
        !ed.document_symbols().is_empty(),
        "the outline was kept empty"
    );
    assert!(!ed.poll_syntax(), "reported once");
}

#[test]
fn a_tree_installed_by_wait_idle_still_reaches_poll_syntax() {
    let src = big_source();
    let mut ed = editor_with(&format!("|{src}"), Some("rust"), EditorOptions::default());
    assert!(ed.document_symbols().is_empty());
    assert!(ed.syntax().unwrap().wait_idle(Duration::from_secs(60)));
    assert!(ed.poll_syntax());
    assert!(!ed.document_symbols().is_empty());
}
