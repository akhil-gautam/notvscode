//! A big text parses in the background: typing never waits for the parser, and the editor
//! reports when a finished parse changes the tree.
use nv_editor::testing::{editor_with, type_into};
use nv_editor::{Editor, EditorOptions};
use std::time::{Duration, Instant};

/// About 1.2 MiB of Rust (over what parses in place, under every large-file limit).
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

/// I-2: a Markdown buffer whose first fence always exceeds the frame slice must reach
/// `syntax_parsing() == false` under `Editor::poll_syntax` within a bounded number of polls,
/// without starving later fences.
#[test]
fn poll_syntax_finishes_parked_injection_layers_within_bounded_polls() {
    use nv_syntax::{
        MAX_LAYER_TIMEOUT_ATTEMPTS, advance_visibility_epoch, allocate_frame_clock,
        release_frame_clock,
    };
    use std::sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    };

    let slow_inner = format!("fn slow_fn() {{}}\n{}", "fn filler() {}\n".repeat(200));
    let later = "```rust\nfn later_one() {}\n```\n\n```rust\nfn later_two() {}\n```\n";
    let src = format!("```rust\n{slow_inner}```\n\n{later}");
    let slow_kw = src.find("fn slow_fn").unwrap();
    let mut ed = editor_with(
        &format!("|{src}"),
        Some("markdown"),
        EditorOptions::default(),
    );

    let base = Instant::now();
    let nanos = Arc::new(AtomicU64::new(0));
    let slow_ticks = Arc::new(AtomicUsize::new(0));
    let clock_nanos = nanos.clone();
    let clock: Arc<dyn Fn() -> Instant + Send + Sync> =
        Arc::new(move || base + Duration::from_nanos(clock_nanos.load(Ordering::SeqCst)));
    let tick_nanos = nanos;
    let tick_count = slow_ticks.clone();
    let tick_advance: Arc<dyn Fn(usize) + Send + Sync> = Arc::new(move |region_start| {
        if region_start == slow_kw {
            tick_count.fetch_add(1, Ordering::SeqCst);
            tick_nanos.fetch_add(50_000_000, Ordering::SeqCst);
        }
    });
    ed.syntax()
        .unwrap()
        .set_injection_test_clock(clock, tick_advance);

    let slot = allocate_frame_clock().unwrap_or(0);
    let mut polls = 0usize;
    let len = ed.rope().len_bytes();
    let last_spans = loop {
        advance_visibility_epoch(slot);
        ed.mark_painted(slot);
        let spans = ed.highlights(0..len);
        if !ed.syntax_parsing() {
            assert!(!ed.poll_syntax(), "final paint needed no poll");
            break spans;
        }
        polls += 1;
        assert!(polls <= 30, "syntax_parsing did not clear within 30 polls");
        let _ = ed.poll_syntax();
    };
    release_frame_clock(slot);

    assert!(
        slow_ticks.load(Ordering::SeqCst) <= MAX_LAYER_TIMEOUT_ATTEMPTS as usize,
        "slow layer tried {} times, cap {MAX_LAYER_TIMEOUT_ATTEMPTS}",
        slow_ticks.load(Ordering::SeqCst)
    );
    let has_kw = |off: usize| {
        last_spans
            .iter()
            .any(|(r, id)| r.start == off && id.name() == "keyword")
    };
    assert!(
        has_kw(src.find("fn later_one").unwrap()),
        "later fence 1 coloured"
    );
    assert!(
        has_kw(src.find("fn later_two").unwrap()),
        "later fence 2 coloured"
    );
    assert!(!has_kw(slow_kw), "parked slow layer has no injected tree");
}

#[test]
fn a_new_tree_leaves_the_last_outline_and_scopes_until_they_are_asked_for() {
    let src = big_source();
    let mut ed = editor_with(&format!("|{src}"), Some("rust"), EditorOptions::default());
    ed.set_viewport_rows(40);
    idle(&mut ed);
    let model = nv_settings::StickyModel::Outline;
    assert!(!ed.document_symbols().is_empty());
    ed.sticky_model(model);
    let builds = ed.sticky_model_builds();
    let outline = ed.last_document_symbols_build();

    type_into(&mut ed, "x");
    idle(&mut ed);

    // Rebuilding either walks the whole file: not in the frame the tree arrives in.
    let (symbols, fresh) = ed.last_document_symbols().expect("the old outline");
    assert!(!symbols.is_empty() && !fresh, "kept, and known to be old");
    ed.sticky_state_stale(model, 5);
    assert_eq!(
        ed.sticky_model_builds(),
        builds,
        "a stale read builds nothing"
    );
    // Asked for the current ones, both are built from the new tree.
    ed.document_symbols();
    assert!(ed.last_document_symbols().is_some_and(|(_, fresh)| fresh));
    assert_ne!(ed.last_document_symbols_build(), outline);
    ed.sticky_model(model);
    assert_eq!(ed.sticky_model_builds(), builds + 1);
}

#[test]
fn an_outline_built_before_the_first_tree_is_not_kept() {
    let src = big_source();
    let mut ed = editor_with(&format!("|{src}"), Some("rust"), EditorOptions::default());
    assert!(ed.document_symbols().is_empty());
    let before = ed.last_document_symbols_build();
    idle(&mut ed);
    // Nothing worth showing meanwhile: the breadcrumbs build it at once.
    assert!(ed.last_document_symbols().is_none());
    assert!(!ed.document_symbols().is_empty());
    // The text did not change, the outline did.
    assert_ne!(ed.last_document_symbols_build(), before);
}

/// Walking the tree of a big text takes longer than a frame: it happens on another thread, and
/// the last outline stands until the new one is taken in.
#[test]
fn the_outline_of_a_big_text_is_built_in_the_background() {
    let wait = |ed: &mut Editor| {
        let start = Instant::now();
        while !ed.poll_outline() {
            assert!(ed.syntax_parsing(), "the view stopped polling too early");
            assert!(start.elapsed() < Duration::from_secs(60), "no outline");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let src = big_source();
    let mut ed = editor_with(&format!("|{src}"), Some("rust"), EditorOptions::default());
    ed.set_viewport_rows(40);
    idle(&mut ed);
    assert!(!ed.refresh_document_symbols(), "not built here");
    assert!(ed.last_document_symbols().is_none());
    assert!(
        !ed.refresh_document_symbols(),
        "asked again: still on its way"
    );
    // The sticky lines wait for it too, and build nothing meanwhile.
    let model = nv_settings::StickyModel::Outline;
    assert!(ed.sticky_model(model).is_empty());
    assert_eq!(ed.sticky_model_builds(), 0);
    wait(&mut ed);
    assert!(!ed.syntax_parsing());
    assert!(ed.refresh_document_symbols(), "it is here");
    let (built, fresh) = ed.last_document_symbols().unwrap();
    assert!(fresh);
    let built = built.to_vec();
    let mut same = editor_with(&format!("|{src}"), Some("rust"), EditorOptions::default());
    idle(&mut same);
    assert_eq!(built, same.document_symbols());
    assert!(!ed.sticky_model(model).is_empty());

    // An edit while the next one is built: what arrives is shown, and known to be old.
    type_into(&mut ed, "\n");
    idle(&mut ed);
    assert!(!ed.refresh_document_symbols());
    type_into(&mut ed, " ");
    assert_eq!(ed.last_document_symbols(), Some((&built[..], false)));
    wait(&mut ed);
    let (list, fresh) = ed.last_document_symbols().unwrap();
    assert!(!list.is_empty() && !fresh);

    // A tree taken in meanwhile makes it useless: it is dropped, not shown as current.
    idle(&mut ed);
    assert!(!ed.refresh_document_symbols());
    type_into(&mut ed, "\n");
    idle(&mut ed);
    assert!(!ed.poll_outline());
    assert!(!ed.last_document_symbols().is_some_and(|(_, fresh)| fresh));
}
