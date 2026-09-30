//! The diff editor: Source Control rows and `git.openChange` open a change side by side,
//! read-only, rows aligned, scrolled together, and refreshed with the status.
mod support;

use gpui::{ScrollDelta, ScrollWheelEvent, TestAppContext, VisualTestContext, point, px};
use nv_editor_view::plan::LineKind;
use support::{
    Harness,
    git::{changed_repo, commit_all, init_repo, open_folder},
    setup,
};

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

/// The active diff tab's title and its panes' texts.
fn diff(h: &Harness, cx: &mut TestAppContext) -> (String, String, String) {
    h.window
        .update(cx, |wb, _, cx| {
            let doc = wb.active_document().expect("a tab");
            let d = doc.diff.as_ref().expect("a diff tab").editor.read(cx);
            (
                doc.file_name(),
                d.original.read(cx).editor().text(),
                d.modified.read(cx).editor().text(),
            )
        })
        .unwrap()
}

/// Each pane's line backgrounds, numbers, and whether it is read-only.
type PaneLines = (
    Vec<(std::ops::Range<u32>, LineKind)>,
    Vec<Option<u32>>,
    bool,
);

fn panes(h: &Harness, cx: &mut TestAppContext) -> [PaneLines; 2] {
    h.window
        .update(cx, |wb, _, cx| {
            let d = wb.active_document().unwrap().diff.as_ref().unwrap();
            let d = d.editor.read(cx);
            [&d.original, &d.modified].map(|v| {
                let v = v.read(cx);
                let decorations = v.decorations();
                (
                    decorations.lines.clone(),
                    decorations.numbers.clone().unwrap_or_default(),
                    v.editor().options.read_only,
                )
            })
        })
        .unwrap()
}

fn scroll_rows(h: &Harness, cx: &mut TestAppContext) -> [f32; 2] {
    h.window
        .update(cx, |_, window, _| window.refresh())
        .unwrap();
    cx.run_until_parked();
    h.window
        .update(cx, |wb, _, cx| {
            let d = wb.active_document().unwrap().diff.as_ref().unwrap();
            let d = d.editor.read(cx);
            [&d.original, &d.modified].map(|v| v.read(cx).editor().scroll_row())
        })
        .unwrap()
}

#[gpui::test]
fn a_row_opens_its_change_side_by_side(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed_repo(&h, cx);
    // Rows: 0 Staged Changes, 1 c.txt, 2 Changes, 3 a.txt, 4 b.txt, 5 d/e.txt.
    h.click(cx, "scm-row-3");
    assert_eq!(
        diff(&h, cx),
        (
            "a.txt (Working Tree)".into(),
            "one\n".into(),
            "two\n".into()
        )
    );
    let [original, modified] = panes(&h, cx);
    assert_eq!(
        original,
        (
            vec![(0..1, LineKind::Removed)],
            vec![Some(1), Some(2)],
            true
        )
    );
    assert_eq!(
        modified,
        (
            vec![(0..1, LineKind::Inserted)],
            vec![Some(1), Some(2)],
            true
        )
    );
    // Half the width on the left; the right less the 30px overview ruler.
    let body = h.bounds(cx, "editor-text").unwrap();
    let left = h.bounds(cx, "diff-original").unwrap();
    let right = h.bounds(cx, "diff-modified").unwrap();
    assert_eq!(left.size.width, body.size.width * 0.5);
    assert_eq!(
        right.size.width,
        body.size.width - left.size.width - px(30.)
    );
    // The file changes on disk: the diff follows the status.
    h.file("a.txt", "three\n");
    run(&h, cx, "git.refresh");
    assert_eq!(diff(&h, cx).2, "three\n");
    // A deleted file compares with nothing (a padding row faces the removed line); the
    // preview tab is reused.
    h.click(cx, "scm-row-4");
    assert_eq!(
        diff(&h, cx),
        ("b.txt (Deleted)".into(), "bee\n".into(), "\n".into())
    );
    assert_eq!(panes(&h, cx)[1].0, [(0..1, LineKind::Padding)]);
    assert_eq!(panes(&h, cx)[1].1, [None, Some(1)]);
    assert_eq!(h.tabs(cx), 1);
    // An untracked (or added) file opens itself.
    h.click(cx, "scm-row-5");
    let (path, is_diff) = h
        .window
        .update(cx, |wb, _, _| {
            let doc = wb.active_document().unwrap();
            (doc.path.clone(), doc.diff.is_some())
        })
        .unwrap();
    assert_eq!(path, Some(h.dir.join("d/e.txt")));
    assert!(!is_diff);
}

#[gpui::test]
fn open_changes_from_the_editor_and_scroll_both_panes(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    let body: String = (0..200).map(|i| format!("{i}\n")).collect();
    h.file("long.txt", &body);
    commit_all(&h.dir, "first");
    h.file("long.txt", &body.replace("100\n", "changed\n"));
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("long.txt"));
    run(&h, cx, "git.openChange");
    assert_eq!(diff(&h, cx).0, "long.txt (Working Tree)");
    assert_eq!(h.tabs(cx), 2);
    // From the diff tab, the same change is the same tab.
    run(&h, cx, "git.openChange");
    assert_eq!(h.tabs(cx), 2);
    // The wheel over either pane scrolls both.
    let left = h.bounds(cx, "diff-original").unwrap();
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_event(ScrollWheelEvent {
        position: left.center(),
        delta: ScrollDelta::Lines(point(0., -3.)),
        ..Default::default()
    });
    assert_eq!(scroll_rows(&h, cx), [3.0, 3.0]);
    let right = h.bounds(cx, "diff-modified").unwrap();
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_event(ScrollWheelEvent {
        position: right.center(),
        delta: ScrollDelta::Lines(point(0., 2.)),
        ..Default::default()
    });
    assert_eq!(scroll_rows(&h, cx), [1.0, 1.0]);
    // A diff tab is never dirty and Save does nothing.
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert!(cx.pending_prompt().is_none());
    assert!(!h.edited(cx));
}
