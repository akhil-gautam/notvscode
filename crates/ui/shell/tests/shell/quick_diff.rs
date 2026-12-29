//! Quick diff: open files mark their changes against the index (and staged changes against
//! HEAD) in the gutter, after each status refresh and once edits pause for 200ms.
use crate::support;

use gpui::TestAppContext;
use nv_editor_view::plan::QuickDiffKind::{self, *};
use nv_shell::quick_diff::QUICK_DIFF_DELAY;
use std::ops::Range;
use support::{
    Harness,
    git::{commit_all, git, init_repo, open_folder},
    setup,
};

/// The active editor's marks: (kind, rows, secondary).
fn marks(h: &Harness, cx: &mut TestAppContext) -> Vec<(QuickDiffKind, Range<u32>, bool)> {
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().expect("an editor");
            view.read(cx)
                .decorations()
                .marks
                .iter()
                .map(|m| (m.kind, m.rows.clone(), m.secondary))
                .collect()
        })
        .unwrap()
}

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn pause(cx: &mut TestAppContext) {
    cx.executor().advance_clock(QUICK_DIFF_DELAY);
    cx.run_until_parked();
}

#[gpui::test]
fn a_symbolic_link_has_no_quick_diff(cx: &mut TestAppContext) {
    // VS Code's `provideOriginalResource` skips symbolic links (and files inside `.git`).
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("target.txt", "one\n");
    std::os::unix::fs::symlink("target.txt", h.dir.join("link.txt")).unwrap();
    commit_all(&h.dir, "first");
    h.file("target.txt", "two\n");
    open_folder(&h, cx, &h.dir);
    // Opened through the link (the tab is the target's once both are open).
    h.open(cx, &h.dir.join("link.txt"));
    pause(cx);
    assert_eq!(h.text(cx), "two\n");
    assert_eq!(marks(&h, cx), []);
}

#[gpui::test]
fn staged_and_unstaged_changes_mark_the_gutter(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\nthree\nfour\n");
    commit_all(&h.dir, "first");
    // Line 1 changed and staged; line 3 changed on top of that; b.txt untracked.
    h.file("a.txt", "ONE\ntwo\nthree\nfour\n");
    git(&h.dir, &["add", "a.txt"]);
    h.file("a.txt", "ONE\ntwo\nTHREE\nfour\n");
    h.file("b.txt", "new\n");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    pause(cx);
    assert_eq!(
        marks(&h, cx),
        [(Modified, 0..1, true), (Modified, 2..3, false)]
    );
    h.open(cx, &h.dir.join("b.txt"));
    pause(cx);
    assert!(
        marks(&h, cx).is_empty(),
        "untracked files have no quick diff"
    );
}

#[gpui::test]
fn edits_are_diffed_once_they_pause(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "a\nb\nc\nd\n");
    commit_all(&h.dir, "first");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    pause(cx);
    assert!(marks(&h, cx).is_empty());
    cx.simulate_keystrokes(h.any, "down down end enter");
    cx.simulate_input(h.any, "new");
    cx.executor()
        .advance_clock(QUICK_DIFF_DELAY - std::time::Duration::from_millis(1));
    cx.run_until_parked();
    assert!(marks(&h, cx).is_empty(), "not before the pause");
    pause(cx);
    assert_eq!(marks(&h, cx), [(Added, 3..4, false)]);
    // Deleting the first line marks a deletion at the top.
    cx.simulate_keystrokes(h.any, "cmd-up cmd-shift-k");
    pause(cx);
    assert_eq!(
        marks(&h, cx),
        [(Deleted, 0..1, false), (Added, 2..3, false)]
    );
    // Saved and staged, the changes are against HEAD only: secondary marks.
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    git(&h.dir, &["add", "a.txt"]);
    run(&h, cx, "git.refresh");
    assert_eq!(marks(&h, cx), [(Deleted, 0..1, true), (Added, 2..3, true)]);
    // Committed, nothing is left.
    commit_all(&h.dir, "second");
    run(&h, cx, "git.refresh");
    assert!(marks(&h, cx).is_empty());
}

#[gpui::test]
fn a_view_split_off_after_the_marks_arrived_shows_them_too(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\nthree\n");
    commit_all(&h.dir, "first");
    h.file("a.txt", "one\nTWO\nthree\n");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    pause(cx);
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.run_until_parked();
    let per_view: Vec<usize> = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_document()
                .unwrap()
                .views()
                .map(|(_, v)| v.read(cx).decorations().marks.len())
                .collect()
        })
        .unwrap();
    assert_eq!(per_view, [1, 1]);
}

#[gpui::test]
fn an_unchanged_committed_file_with_a_bom_has_no_change_on_line_1(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    std::fs::write(h.dir.join("a.txt"), b"\xef\xbb\xbfone\ntwo\n").unwrap();
    commit_all(&h.dir, "first");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    pause(cx);
    assert_eq!(marks(&h, cx), [], "the BOM is not text");
}

#[gpui::test]
fn closing_a_tab_releases_its_quick_diff_caches(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\n");
    commit_all(&h.dir, "first");
    h.file("a.txt", "one\nchanged\n");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    pause(cx);
    assert!(!marks(&h, cx).is_empty(), "the open tab has marks");
    let id = h
        .window
        .update(cx, |wb, _, _| wb.active_document().unwrap().id)
        .unwrap();
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.quick_diffs.cached_for_test(id))
            .unwrap(),
        (true, true, true)
    );

    h.window
        .update(cx, |wb, _, _| wb.forget_document(id))
        .unwrap();
    cx.run_until_parked();
    h.window
        .update(cx, |wb, _, _| assert!(wb.doc(id).is_none()))
        .unwrap();
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.quick_diffs.cached_for_test(id))
            .unwrap(),
        (false, false, false),
        "originals, epochs and changes are released on close"
    );
}

#[gpui::test]
fn a_quick_diff_finishing_after_close_does_not_put_caches_back(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\n");
    commit_all(&h.dir, "first");
    h.file("a.txt", "one\nchanged\n");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    pause(cx);
    assert!(!marks(&h, cx).is_empty());
    let id = h
        .window
        .update(cx, |wb, _, _| wb.active_document().unwrap().id)
        .unwrap();

    // Start a fresh background read and close the tab in the same turn, before its reply can
    // come back; the reply must find no epoch and put nothing back.
    h.window
        .update(cx, |wb, window, cx| {
            wb.refresh_quick_diffs_for_test(window, cx);
            wb.forget_document(id);
        })
        .unwrap();
    cx.run_until_parked();
    std::thread::sleep(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.quick_diffs.cached_for_test(id))
            .unwrap(),
        (false, false, false)
    );
}
