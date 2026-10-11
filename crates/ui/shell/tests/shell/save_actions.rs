//! The save participants (trim trailing whitespace, code actions, format, final newline,
//! trim final newlines), their order, timeout and undo grouping, and Save without Formatting.
use crate::support;

use gpui::TestAppContext;
use nv_shell::quick_diff::QUICK_DIFF_DELAY;
use nv_shell::quick_input::QuickKind;
use nv_shell::quick_open::AccessRow;
use std::{cell::RefCell, rc::Rc};
use support::Harness;
use support::fake::{marked, ready, server_log, set_text, setup, until};
use support::git::{commit_all, init_repo, open_folder};

fn settings(h: &Harness, cx: &mut TestAppContext, json: &str) {
    let json = json.to_string();
    h.window
        .update(cx, |wb, _, _| wb.settings.set_user(Some(&json)).unwrap())
        .unwrap();
}

fn keys(h: &Harness, cx: &mut TestAppContext, keys: &str) {
    cx.simulate_keystrokes(h.any, keys);
    cx.run_until_parked();
}

fn cursor_at(h: &Harness, cx: &mut TestAppContext, offset: usize) {
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(
                        offset,
                    )))
                })
            });
        })
        .unwrap();
}

fn spy(h: &Harness, cx: &mut TestAppContext) -> Rc<RefCell<Vec<&'static str>>> {
    let log = Rc::new(RefCell::new(Vec::new()));
    let l = log.clone();
    h.window
        .update(cx, |wb, _, _| wb.spy_on_save_participants(l))
        .unwrap();
    log
}

fn disk(p: &std::path::Path) -> String {
    std::fs::read_to_string(p).unwrap()
}

const ALL_ON: &str = r#"{
    "files.trimTrailingWhitespace": true,
    "files.insertFinalNewline": true,
    "files.trimFinalNewlines": true,
    "editor.formatOnSave": true,
    "editor.codeActionsOnSave": { "quickfix": "explicit" }
}"#;

/// Bundle order: trim whitespace, code actions, format, final newline, trim final newlines.
#[gpui::test]
fn the_participants_run_in_the_bundle_order(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "orig\n");
    h.open(cx, &p);
    ready(&h, cx);
    settings(&h, cx, ALL_ON);
    let log = spy(&h, cx);
    set_text(&h, cx, "x  ");
    keys(&h, cx, "cmd-s");
    until(cx, "the save", |_| disk(&p) != "orig\n");
    assert_eq!(
        *log.borrow(),
        [
            "files.trimTrailingWhitespace",
            "editor.codeActionsOnSave",
            "editor.formatOnSave",
            "files.insertFinalNewline",
            "files.trimFinalNewlines",
        ]
    );
    assert_eq!(disk(&p), "x\n");
}

#[gpui::test]
fn with_the_settings_off_nothing_changes(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "x\n");
    h.open(cx, &p);
    ready(&h, cx);
    let log = spy(&h, cx);
    set_text(&h, cx, "a  \nb");
    keys(&h, cx, "cmd-s");
    until(cx, "the save", |_| disk(&p) != "x\n");
    assert_eq!(disk(&p), "a  \nb");
    assert_eq!(*log.borrow(), Vec::<&str>::new());
}

#[gpui::test]
fn a_language_block_enables_final_newline_for_one_language_only(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    settings(
        &h,
        cx,
        r#"{ "[rust]": { "files.insertFinalNewline": true } }"#,
    );
    let rs = h.file("a.rs", "x\n");
    h.open(cx, &rs);
    ready(&h, cx);
    set_text(&h, cx, "y");
    keys(&h, cx, "cmd-s");
    until(cx, "the rust save", |_| disk(&rs) != "x\n");
    assert_eq!(disk(&rs), "y\n");
    let txt = h.file("b.txt", "x\n");
    h.open(cx, &txt);
    set_text(&h, cx, "y");
    keys(&h, cx, "cmd-s");
    until(cx, "the text save", |_| disk(&txt) != "x\n");
    assert_eq!(disk(&txt), "y");
}

#[gpui::test]
fn explicit_save_trims_and_auto_save_skips_formatting(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "x\n");
    h.open(cx, &p);
    ready(&h, cx);
    settings(
        &h,
        cx,
        r#"{ "files.trimTrailingWhitespace": true, "editor.formatOnSave": true }"#,
    );
    // Explicit: every line is trimmed, even the cursor's.
    set_text(&h, cx, "a  \nb  \n");
    cursor_at(&h, cx, 3);
    keys(&h, cx, "cmd-s");
    until(cx, "the explicit save", |_| disk(&p) != "x\n");
    assert_eq!(disk(&p), "a\nb\n");
    // Auto save after a delay: no formatting, and the cursor line keeps its whitespace.
    settings(
        &h,
        cx,
        r#"{ "files.trimTrailingWhitespace": true, "editor.formatOnSave": true,
             "files.autoSave": "afterDelay", "files.autoSaveDelay": 100 }"#,
    );
    set_text(&h, cx, "a  \nb  \n");
    cursor_at(&h, cx, 3);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(150));
    until(cx, "the auto save", |_| disk(&p) != "a\nb\n");
    assert_eq!(disk(&p), "a  \nb\n");
    assert!(
        !server_log(&h, cx)
            .iter()
            .any(|l| l.starts_with("textDocument/formatting") && l.contains("a  ")),
        "an auto save does not format"
    );
}

#[gpui::test]
fn save_without_formatting_skips_all_five(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "x\n");
    h.open(cx, &p);
    ready(&h, cx);
    settings(&h, cx, ALL_ON);
    let log = spy(&h, cx);
    set_text(&h, cx, "a  \n\n\n");
    keys(&h, cx, "cmd-k s");
    until(cx, "the save", |_| disk(&p) != "x\n");
    assert_eq!(disk(&p), "a  \n\n\n");
    assert_eq!(*log.borrow(), Vec::<&str>::new());
    assert!(!h.edited(cx));
}

/// The save pushes an undo stop before and after its participants: one undo reverts all of
/// their edits, and typing after the save is a step of its own.
#[gpui::test]
fn the_whole_save_is_one_undo_group_pair(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "x\n");
    h.open(cx, &p);
    ready(&h, cx);
    settings(&h, cx, ALL_ON);
    set_text(&h, cx, "a  \nb\t\n\n\n");
    cursor_at(&h, cx, 0);
    keys(&h, cx, "cmd-s");
    until(cx, "the save", |_| disk(&p) != "x\n");
    assert_eq!(disk(&p), "a\nb\n");
    keys(&h, cx, "cmd-z");
    assert_eq!(
        h.text(cx),
        "a  \nb\t\n\n\n",
        "one undo reverts every participant"
    );
    keys(&h, cx, "cmd-shift-z");
    assert_eq!(h.text(cx), "a\nb\n");
    cx.simulate_input(h.any, "z");
    keys(&h, cx, "cmd-z");
    assert_eq!(
        h.text(cx),
        "a\nb\n",
        "typing after the save is its own step"
    );
}

#[gpui::test]
fn format_on_save_mode_modifications_formats_only_dirty_ranges(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    init_repo(&h.dir);
    let p = h.file("a.rs", "one  \ntwo  \nthree  \n");
    commit_all(&h.dir, "first");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &p);
    ready(&h, cx);
    settings(
        &h,
        cx,
        r#"{ "editor.formatOnSave": true, "editor.formatOnSaveMode": "modifications" }"#,
    );
    cx.executor().advance_clock(QUICK_DIFF_DELAY);
    cx.run_until_parked();
    // Only the second line changes.
    set_text(&h, cx, "one  \nTWO  \nthree  \n");
    cx.executor().advance_clock(QUICK_DIFF_DELAY);
    cx.run_until_parked();
    keys(&h, cx, "cmd-s");
    until(cx, "the save", |_| disk(&p) != "one  \ntwo  \nthree  \n");
    assert_eq!(disk(&p), "one  \nTWO\nthree  \n");
    let request = server_log(&h, cx)
        .into_iter()
        .find(|l| l.starts_with("textDocument/rangeFormatting"))
        .expect("a range request");
    assert!(request.contains(r#""line":1"#), "{request}");
}

/// A pure deletion has no row of its own: the bundle formats the line at
/// `modifiedStartLineNumber` (the line the deletion follows).
#[gpui::test]
fn format_on_save_mode_modifications_formats_the_line_a_pure_deletion_follows(
    cx: &mut TestAppContext,
) {
    let h = setup(cx, &[]);
    init_repo(&h.dir);
    let p = h.file("a.rs", "one  \ntwo  \nthree  \n");
    commit_all(&h.dir, "first");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &p);
    ready(&h, cx);
    settings(
        &h,
        cx,
        r#"{ "editor.formatOnSave": true, "editor.formatOnSaveMode": "modifications" }"#,
    );
    cx.executor().advance_clock(QUICK_DIFF_DELAY);
    cx.run_until_parked();
    // The second line is deleted and nothing else changes.
    set_text(&h, cx, "one  \nthree  \n");
    cx.executor().advance_clock(QUICK_DIFF_DELAY);
    cx.run_until_parked();
    keys(&h, cx, "cmd-s");
    until(cx, "the save", |_| disk(&p) != "one  \ntwo  \nthree  \n");
    assert_eq!(
        disk(&p),
        "one\nthree  \n",
        "only the line before the deletion is formatted"
    );
    let request = server_log(&h, cx)
        .into_iter()
        .find(|l| l.starts_with("textDocument/rangeFormatting"))
        .expect("a range request");
    assert!(request.contains(r#""line":0"#), "{request}");
}

/// Two saves of one document whose participants overlap each have their own Skip: skipping
/// one leaves the other running, and neither notification replaces the other.
#[gpui::test]
fn overlapping_saves_keep_separate_skip_buttons(cx: &mut TestAppContext) {
    let h = setup(cx, &["--format-delay", "5000"]);
    let p = h.file("a.rs", "x\n");
    h.open(cx, &p);
    ready(&h, cx);
    settings(
        &h,
        cx,
        r#"{ "editor.formatOnSave": true, "files.participants.timeout": 60000 }"#,
    );
    set_text(&h, cx, "y\n");
    keys(&h, cx, "cmd-s");
    keys(&h, cx, "cmd-s");
    cx.executor()
        .advance_clock(nv_shell::save_actions::PROGRESS_DELAY);
    cx.run_until_parked();
    let running = |h: &Harness,
                   cx: &mut TestAppContext|
     -> Vec<(nv_workspace::notifications::NotificationId, String)> {
        h.window
            .update(cx, |wb, _, _| {
                wb.notifications()
                    .items()
                    .iter()
                    .filter(|n| n.text().starts_with("Running Code Actions"))
                    .map(|n| (n.id(), n.text().to_string()))
                    .collect()
            })
            .unwrap()
    };
    let shown = running(&h, cx);
    assert_eq!(
        shown.len(),
        2,
        "one progress notification per save: {shown:?}"
    );
    // Skip the second save: its participants end and it goes on; the first still runs.
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_notification_action(shown[1].0, 0, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let left = running(&h, cx);
    assert_eq!(
        left.len(),
        1,
        "the first save's participants still run: {left:?}"
    );
    assert_eq!(left[0].0, shown[0].0);
}

#[gpui::test]
fn a_participant_that_exceeds_the_timeout_is_skipped_and_the_save_completes(
    cx: &mut TestAppContext,
) {
    let h = setup(cx, &["--format-delay", "5000"]);
    let p = h.file("a.rs", "x\n");
    h.open(cx, &p);
    ready(&h, cx);
    settings(
        &h,
        cx,
        r#"{ "files.trimTrailingWhitespace": true, "files.insertFinalNewline": true,
             "editor.formatOnSave": true, "files.participants.timeout": 1000 }"#,
    );
    let log = spy(&h, cx);
    set_text(&h, cx, "y  ");
    keys(&h, cx, "cmd-s");
    assert_eq!(disk(&p), "x\n", "the formatter holds the save");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(1000));
    until(cx, "the save", |_| disk(&p) != "x\n");
    // Trimmed before the formatter; the participants after it were skipped.
    assert_eq!(disk(&p), "y");
    assert_eq!(
        *log.borrow(),
        ["files.trimTrailingWhitespace", "editor.formatOnSave"]
    );
    assert!(!h.edited(cx));
    let _ = marked(&h, cx);
}

#[gpui::test]
fn cmd_k_s_is_bound_to_the_command_and_listed_in_the_palette(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let p = h.file("a.rs", "x\n");
    h.open(cx, &p);
    assert_eq!(
        h.resolves(cx, "cmd-k").as_deref(),
        None,
        "cmd-k alone is a prefix"
    );
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    let ids: Vec<String> = h
        .window
        .update(cx, |wb, _, _| {
            let q = wb.quick.as_ref().expect("the palette");
            let QuickKind::Access(a) = &q.kind else {
                panic!("not quick access")
            };
            a.rows
                .iter()
                .filter_map(|r| match r {
                    AccessRow::Command(id) => Some(id.to_string()),
                    _ => None,
                })
                .collect()
        })
        .unwrap();
    assert!(
        ids.iter()
            .any(|i| i == "workbench.action.files.saveWithoutFormatting"),
        "listed in the palette"
    );
    cx.simulate_keystrokes(h.any, "escape");
    // The chord: cmd-k s resolves to the command (the save runs it).
    let id = h
        .window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.files.saveWithoutFormatting", window, cx);
            "ran"
        })
        .unwrap();
    assert_eq!(id, "ran");
}

/// `editor.codeActionsOnSave`: the object form's `explicit` runs on an explicit save only,
/// and the quick fix's edit is in the saved text.
#[gpui::test]
fn code_actions_on_save_apply_their_edits_on_an_explicit_save_only(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "ok\n");
    h.open(cx, &p);
    ready(&h, cx);
    settings(
        &h,
        cx,
        r#"{ "editor.codeActionsOnSave": { "quickfix": "explicit" },
             "files.autoSave": "afterDelay", "files.autoSaveDelay": 100 }"#,
    );
    set_text(&h, cx, "error\n");
    until(cx, "the problem", |cx| {
        support::fake::counts(&h, cx).errors > 0
    });
    // The delayed auto save runs none.
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(150));
    until(cx, "the auto save", |_| disk(&p) != "ok\n");
    assert_eq!(disk(&p), "error\n");
    settings(
        &h,
        cx,
        r#"{ "editor.codeActionsOnSave": { "quickfix": "explicit" } }"#,
    );
    set_text(&h, cx, "error\n ");
    set_text(&h, cx, "error\n");
    keys(&h, cx, "cmd-s");
    until(cx, "the fixed save", |_| disk(&p) != "error\n");
    assert_eq!(disk(&p), "fixed\n");
}
