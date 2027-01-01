//! `editor.largeFileOptimizations`: what a file over 20 MiB or 300 000 lines turns off.
use nv_display::{WordBreak, WrapIndent, WrapSpec};
use nv_editor::large_file::{
    LARGE_FILE_LINE_COUNT_THRESHOLD, LARGE_FILE_SIZE_THRESHOLD, too_large_for_heap_operation,
    too_large_for_tokenization,
};
use nv_editor::testing::{exec, type_into};
use nv_editor::{Editor, EditorOptions, SelectionHighlightOptions};
use nv_settings::{MatchBrackets, SelectedTextMatchMode, StickyModel};
use nv_syntax::LanguageRegistry;
use nv_text::{Buffer, SelRange, Selections};

const HEAD: &str = "fn a() {\n    x;\n}\n";

fn rust() -> Option<std::sync::Arc<nv_syntax::Language>> {
    LanguageRegistry::builtin().by_id("rust")
}

/// The Rust head plus `lines` lines of `aaaa`.
fn text(lines: usize) -> String {
    format!("{HEAD}{}", "aaaa\n".repeat(lines))
}

fn editor_of(text: &str, optimizations: bool) -> Editor {
    Editor::new(
        Buffer::new(text),
        rust(),
        EditorOptions {
            large_file_optimizations: optimizations,
            ..EditorOptions::default()
        },
    )
}

fn plain(text: &str) -> Editor {
    Editor::new(Buffer::new(text), None, EditorOptions::default())
}

fn wrap2() -> Option<WrapSpec> {
    Some(WrapSpec {
        column: 2,
        indent: WrapIndent::None,
        word_break: WordBreak::Normal,
        tab_size: 4,
    })
}

fn sel_opts() -> SelectionHighlightOptions {
    SelectionHighlightOptions {
        enabled: true,
        max_length: 200,
        multiline: false,
        match_mode: SelectedTextMatchMode::FindOptions,
    }
}

fn select(ed: &mut Editor, range: std::ops::Range<usize>) {
    ed.set_selections(Selections::single(SelRange::new(range.start, range.end)));
}

#[test]
fn a_file_over_20_mib_turns_the_display_features_off_and_the_setting_keeps_them_on() {
    // 300 003 lines: the head's three plus 300 000 (the last is empty, so 300 004 rows).
    let big = text(300_000);
    assert_eq!(big.lines().count(), 300_003);
    let mut off = editor_of(&big, true);
    off.set_viewport_rows(40);
    assert!(off.is_large_file());
    assert!(!off.set_wrap(wrap2()));
    assert_eq!(off.display_row_count(), off.line_count());
    off.refresh_folding();
    assert!(off.folding().regions().is_empty());
    assert!(!off.folding_enabled());
    off.set_scroll_row(200_000.0);
    assert!(
        off.sticky_state(StickyModel::Indentation, 5)
            .start_rows
            .is_empty()
    );
    let aaaa = HEAD.len()..HEAD.len() + 4;
    select(&mut off, aaaa.clone());
    assert!(off.selection_highlights(&sel_opts(), true).is_empty());
    assert!(off.highlights(0..40).is_empty());

    let mut on = editor_of(&big, false);
    on.set_viewport_rows(40);
    assert!(!on.is_large_file());
    assert!(on.set_wrap(wrap2()));
    assert!(on.display_row_count() > 300_003);
    let mut on = editor_of(&big, false);
    on.set_folding_options(on.folding_options());
    assert_eq!(on.folding().regions().len(), 1);
    select(&mut on, aaaa);
    assert!(!on.selection_highlights(&sel_opts(), true).is_empty());
    assert!(!on.highlights(0..40).is_empty());
}

#[test]
fn the_line_count_threshold_is_exclusive() {
    // `aaaa\n` repeated n times has n + 1 lines.
    assert_eq!(LARGE_FILE_LINE_COUNT_THRESHOLD, 300_000);
    let not = plain(&"a\n".repeat(299_999));
    assert!(!not.is_large_file());
    let large = plain(&"a\n".repeat(300_000));
    assert!(large.is_large_file());
    assert_eq!(not.line_count(), 300_000);
    assert_eq!(large.line_count(), 300_001);
    assert!(too_large_for_tokenization(true, 0, 300_001));
    assert!(!too_large_for_tokenization(true, 0, 300_000));
    assert!(!too_large_for_tokenization(false, usize::MAX, usize::MAX));
}

#[test]
fn the_size_threshold_is_exclusive_and_counts_utf16_units() {
    assert_eq!(LARGE_FILE_SIZE_THRESHOLD, 20 * 1024 * 1024);
    assert!(!plain(&"a".repeat(20 * 1024 * 1024)).is_large_file());
    assert!(plain(&"a".repeat(20 * 1024 * 1024 + 1)).is_large_file());
    // 22 000 000 bytes, 11 000 000 units.
    assert!(!plain(&"é".repeat(11_000_000)).is_large_file());
    // 21 000 000 units (surrogate pairs).
    assert!(plain(&"😀".repeat(10_500_000)).is_large_file());
}

#[test]
fn too_large_for_heap_operation_uses_256_mib() {
    let limit = 256 * 1024 * 1024;
    assert!(!too_large_for_heap_operation(true, limit));
    assert!(too_large_for_heap_operation(true, limit + 1));
    assert!(!too_large_for_heap_operation(false, usize::MAX));
    assert!(!plain("a").is_too_large_for_heap_operation());
}

#[test]
fn edits_do_not_change_the_decision() {
    let mut large = plain(&"a\n".repeat(300_000));
    assert!(large.is_large_file());
    exec(&mut large, "editor.action.selectAll");
    exec(&mut large, "deleteLeft");
    assert_eq!(large.line_count(), 1);
    assert!(large.is_large_file());
    let mut small = plain("a");
    type_into(&mut small, &"x\n".repeat(300_100));
    assert!(!small.is_large_file());
}

#[test]
fn reevaluate_and_set_large_file() {
    let mut ed = plain(&"a\n".repeat(300_000));
    exec(&mut ed, "editor.action.selectAll");
    exec(&mut ed, "deleteLeft");
    assert!(ed.is_large_file());
    ed.reevaluate_large_file();
    assert!(!ed.is_large_file());
    let mut small = plain("a");
    small.set_large_file(true);
    assert!(small.is_large_file());
    small.set_large_file(false);
    assert!(!small.is_large_file());
    small.set_large_file(true);
    small.reevaluate_large_file();
    assert!(!small.is_large_file());
}

#[test]
fn a_wrap_asked_for_while_large_applies_when_the_file_stops_being_large() {
    let mut ed = editor_of("aaaa bbbb cccc\n", true);
    ed.set_large_file(true);
    assert!(!ed.set_wrap(wrap2()));
    assert_eq!(ed.display_row_count(), 2);
    ed.set_large_file(false);
    assert!(ed.display_row_count() > 2);
    ed.set_large_file(true);
    assert_eq!(ed.display_row_count(), 2);
}

#[test]
fn no_syntax_tree_is_built_for_a_large_file() {
    let big = text(300_000);
    let mut large = editor_of(&big, true);
    assert!(large.document_symbols().is_empty());
    assert!(large.highlights(0..HEAD.len()).is_empty());
    assert!(large.syntax().is_none());
    let mut small = editor_of(HEAD, true);
    assert!(!small.document_symbols().is_empty());
    assert!(!small.highlights(0..HEAD.len()).is_empty());
}

#[test]
fn a_sibling_of_a_large_editor_is_large_too() {
    let mut ed = editor_of("fn a() {}\n", true);
    ed.set_large_file(true);
    assert!(ed.sibling().is_large_file());
    assert!(ed.sibling().syntax().is_none());
}

#[test]
fn brackets_still_match_in_a_large_file() {
    let big = format!("(ab){}", "aaaa\n".repeat(300_001));
    let mut ed = plain(&big);
    assert!(ed.is_large_file());
    ed.set_selections(Selections::single(SelRange::cursor(2)));
    let pairs = ed.bracket_highlights(MatchBrackets::Always, true);
    assert_eq!(pairs.len(), 1);
    assert_eq!(
        (pairs[0].open.clone(), pairs[0].close.clone()),
        (0..1, 3..4)
    );
}

#[test]
fn the_toggle_word_wrap_command_changes_the_override_but_not_the_display() {
    let mut ed = plain(&"a\n".repeat(300_000));
    let rows = ed.display_row_count();
    assert_eq!(ed.word_wrap_override(), None);
    ed.toggle_word_wrap();
    assert_eq!(ed.word_wrap_override(), Some(true));
    assert_eq!(ed.display_row_count(), rows);
}

#[test]
fn an_edit_in_a_large_editor_does_not_panic_or_rebuild_features() {
    let big = text(300_000);
    let mut ed = editor_of(&big, true);
    ed.set_viewport_rows(40);
    ed.set_selections(Selections::single(SelRange::cursor(0)));
    type_into(&mut ed, "x");
    exec(&mut ed, "undo");
    assert!(ed.folding().regions().is_empty());
    ed.set_scroll_row(100.0);
    ed.sticky_state(StickyModel::Indentation, 5);
    assert_eq!(ed.sticky_model_builds(), 0);
    assert_eq!(ed.folding_refreshes(), 0);
}

fn heap_editor(text: &str) -> Editor {
    Editor::new(
        Buffer::new(text),
        None,
        EditorOptions {
            heap_operation_threshold: 100,
            ..EditorOptions::default()
        },
    )
}

#[test]
fn the_heap_operation_flag_is_fixed_when_the_editor_is_made() {
    // `_isTooLargeForHeapOperation` is set in the model's constructor and never again.
    let mut small = heap_editor(&"a".repeat(50));
    assert!(!small.is_too_large_for_heap_operation());
    let end = small.rope().len_bytes();
    small.set_selections(Selections::single(SelRange::cursor(end)));
    type_into(&mut small, &"b".repeat(100));
    assert!(
        small.rope().len_utf16() > 100,
        "the text crossed the threshold"
    );
    assert!(
        !small.is_too_large_for_heap_operation(),
        "an edit does not flip it"
    );
    let mut big = heap_editor(&"a".repeat(150));
    assert!(big.is_too_large_for_heap_operation());
    exec(&mut big, "deleteAllLeft");
    big.set_selections(Selections::single(SelRange::new(0, 140)));
    exec(&mut big, "deleteLeft");
    assert!(big.rope().len_utf16() < 100);
    assert!(big.is_too_large_for_heap_operation(), "nor does a deletion");
    assert!(
        big.sibling().is_too_large_for_heap_operation(),
        "a view of it agrees"
    );
    // A streamed open decides again when its text is complete.
    big.reevaluate_large_file();
    assert!(!big.is_too_large_for_heap_operation());
}

/// With the optimizations off, a file that is still loading wraps, folds and has colours: all
/// of it must come out as if the file had been opened whole.
#[test]
fn a_text_that_grows_ends_like_one_opened_whole() {
    let whole = format!("{}{HEAD}", text(40));
    let mut ed = editor_of(HEAD, false);
    let mut other = ed.sibling();
    for e in [&mut ed, &mut other] {
        e.set_viewport_rows(40);
        assert!(e.set_wrap(wrap2()));
        e.refresh_folding();
    }
    ed.apply_folded_ranges(&[(0, 1)]);
    let folded = ed.folded_ranges();
    assert_eq!(folded.len(), 1);
    select(&mut ed, 3..4);
    for end in [HEAD.len() + 50, whole.len()] {
        ed.grow_buffer_to(nv_text::Rope::from_str(&whole[..end]))
            .unwrap();
        assert!(ed.catch_up());
        assert!(other.catch_up());
    }
    assert_eq!(ed.text(), whole);
    assert_eq!(ed.selections().primary().range(), 3..4);
    assert_eq!(ed.folded_ranges(), folded);

    let mut fresh = editor_of(&whole, false);
    fresh.set_viewport_rows(40);
    fresh.set_wrap(wrap2());
    fresh.refresh_folding();
    other.refresh_folding();
    assert_eq!(other.display_row_count(), fresh.display_row_count());
    assert_eq!(
        other.folding().regions().len(),
        fresh.folding().regions().len()
    );
    assert_eq!(other.highlights(0..50), fresh.highlights(0..50));
}
