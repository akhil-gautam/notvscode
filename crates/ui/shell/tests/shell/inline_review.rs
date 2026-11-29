//! Inline review of agent edits in the editor: diff zones with Keep/Undo, navigation across
//! hunks and files, per-file accept/reject, `chatEdits.*` context keys, non-scrolling zone add,
//! and quick-diff coexistence (P7E-T20, AM-7E-C2-1 R2).
use crate::support;

use gpui::{Modifiers, TestAppContext, VisualTestContext};
use nv_agent_host::ReviewDecision;
use nv_agent_panel::AgentPanel;
use nv_editor_view::plan::{LineKind, QuickDiffKind, QuickDiffMark};
use nv_shell::Commands;
use nv_shell::inline_review::REMOVED_HEADER_ROWS;
use nv_text::{SelRange, Selections};
use serde_json::json;
use std::path::PathBuf;
use support::fake::ready;
use support::git::{commit_all, init_repo};

const BEFORE: &str = "one\ntwo\nthree\n";
const AFTER: &str = "ONE\ntwo\nthree\n";

fn pending(p: &AgentPanel) -> usize {
    p.session().map_or(0, |s| s.review().pending().count())
}

fn send(h: &support::Harness, cx: &mut TestAppContext, text: &str) {
    cx.simulate_keystrokes(h.any, "ctrl-cmd-i");
    cx.simulate_input(h.any, text);
    cx.simulate_keystrokes(h.any, "enter");
}

fn focus_editor(h: &support::Harness, cx: &mut TestAppContext) {
    h.window
        .update(cx, |wb, window, cx| wb.focus_active_editor(window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn run(h: &support::Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn set_cursor_row(h: &support::Harness, cx: &mut TestAppContext, row: usize) {
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().expect("active editor");
            view.update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    let at = ed.rope().line_to_byte(row);
                    ed.set_selections(Selections::single(SelRange::cursor(at)));
                });
            });
        })
        .unwrap();
    cx.run_until_parked();
}

fn cursor_row(h: &support::Harness, cx: &mut TestAppContext) -> usize {
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().expect("active editor");
            let ed = view.read(cx).editor();
            let offset = ed.selections().primary().head;
            ed.rope().byte_to_line(offset)
        })
        .unwrap()
}

fn active_path(h: &support::Harness, cx: &mut TestAppContext) -> Option<PathBuf> {
    h.window
        .update(cx, |wb, _, _| {
            wb.active_document().and_then(|d| d.path.clone())
        })
        .unwrap()
}

fn agent_single(cx: &mut TestAppContext, before: &str, after: &str) -> (support::Harness, PathBuf) {
    let after_owned = after.to_string();
    let h = support::fake::setup_chat(cx, move |dir| {
        support::steps(json!([
            {"do": "write", "path": dir.join("a.rs"), "content": after_owned},
            {"do": "text", "text": "edited"}
        ]))
    });
    init_repo(&h.dir);
    let file = h.file("a.rs", before);
    commit_all(&h.dir, "init");
    let folder = h.dir.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(folder, window, cx))
        .unwrap();
    cx.run_until_parked();
    h.open(cx, &file);
    ready(&h, cx);
    send(&h, cx, "go");
    h.until(cx, "the agent edits a.rs", |p, _| {
        !p.is_busy() && !p.session().is_some_and(|s| s.turn_diff_pending()) && pending(p) == 1
    });
    cx.run_until_parked();
    (h, file)
}

fn agent_two_files(
    cx: &mut TestAppContext,
    a_before: &str,
    a_after: &str,
    b_before: &str,
    b_after: &str,
) -> (support::Harness, PathBuf, PathBuf) {
    let a_after = a_after.to_string();
    let b_after = b_after.to_string();
    let h = support::fake::setup_chat(cx, move |dir| {
        support::steps(json!([
            {"do": "write", "path": dir.join("a.rs"), "content": a_after},
            {"do": "write", "path": dir.join("b.rs"), "content": b_after},
            {"do": "text", "text": "edited both"}
        ]))
    });
    init_repo(&h.dir);
    let a = h.file("a.rs", a_before);
    let b = h.file("b.rs", b_before);
    commit_all(&h.dir, "init");
    let folder = h.dir.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(folder, window, cx))
        .unwrap();
    cx.run_until_parked();
    h.open(cx, &b);
    h.open(cx, &a);
    ready(&h, cx);
    send(&h, cx, "go");
    h.until(cx, "the agent edits a.rs and b.rs", |p, _| {
        !p.is_busy() && !p.session().is_some_and(|s| s.turn_diff_pending()) && pending(p) == 2
    });
    cx.run_until_parked();
    (h, a, b)
}

#[gpui::test]
fn an_agent_edit_shows_an_inline_hunk(cx: &mut TestAppContext) {
    let (h, _file) = agent_single(cx, BEFORE, AFTER);
    let (zone_count, zone_rows, lines) = h
        .window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().expect("active editor");
            let v = view.read(cx);
            let ids = v.zone_widgets();
            let rows = v.editor().zones().first().map(|z| z.rows).unwrap_or(0.0);
            (ids.len(), rows, v.decorations().lines.clone())
        })
        .unwrap();
    assert_eq!(zone_count, 1);
    assert_eq!(zone_rows, REMOVED_HEADER_ROWS + 1.0);
    assert_eq!(lines, vec![(0..1, LineKind::Inserted)]);
}

#[gpui::test]
fn zone_buttons_show_bundle_tooltips_on_hover(cx: &mut TestAppContext) {
    let (h, _file) = agent_single(cx, BEFORE, AFTER);
    let wb = h.window.entity(cx).unwrap();

    for (selector, expected) in [
        ("inline-hunk-keep-0", "Keep this Change"),
        ("inline-hunk-undo-0", "Undo this Change"),
    ] {
        let bounds = h
            .bounds(cx, selector)
            .unwrap_or_else(|| panic!("{selector} button drawn in zone"));
        let mut vcx = VisualTestContext::from_window(h.any, cx);
        vcx.simulate_mouse_move(bounds.center(), None, Modifiers::none());
        vcx.run_until_parked();
        drop(vcx);
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(700));
        cx.run_until_parked();

        assert!(
            h.bounds(cx, "reason-tip").is_some(),
            "hovering {selector} must draw a tooltip"
        );
        let tip = cx.read(|cx| nv_shell::inline_review::last_tooltip_for_workbench(&wb, cx));
        assert_eq!(
            tip.as_deref(),
            Some(expected),
            "hovering {selector} must show bundle title"
        );
    }
}

#[gpui::test]
fn keep_settles_the_hunk(cx: &mut TestAppContext) {
    let (h, _file) = agent_single(cx, BEFORE, AFTER);
    h.click(cx, "inline-hunk-keep-0");
    assert_eq!(h.panel(cx).read_with(cx, |p, _| pending(p)), 0);
    assert_eq!(h.text(cx), AFTER);
    let (zones, lines) = h
        .window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap().read(cx);
            (v.zone_widgets().len(), v.decorations().lines.clone())
        })
        .unwrap();
    assert_eq!(zones, 0);
    assert!(lines.is_empty());
}

#[gpui::test]
fn undo_restores_the_baseline_in_the_editor(cx: &mut TestAppContext) {
    let (h, _file) = agent_single(cx, BEFORE, AFTER);
    h.click(cx, "inline-hunk-undo-0");
    assert_eq!(h.panel(cx).read_with(cx, |p, _| pending(p)), 0);
    assert_eq!(h.text(cx), BEFORE);
    let zones = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().read(cx).zone_widgets().len()
        })
        .unwrap();
    assert_eq!(zones, 0);
    // One undo step: Cmd+Z restores the agent's text.
    focus_editor(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-z");
    assert_eq!(h.text(cx), AFTER);
}

#[gpui::test]
fn inline_undo_over_user_edit_is_refused(cx: &mut TestAppContext) {
    let (h, _file) = agent_single(cx, BEFORE, AFTER);
    // User types `X` at the end of row 0 ("ONE" -> "ONEX").
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    ed.apply_edits(&[nv_text::TextEdit {
                        range: 3..3,
                        new_text: "X".into(),
                    }])
                    .unwrap();
                });
            });
        })
        .unwrap();
    cx.run_until_parked();
    assert!(h.text(cx).starts_with("ONEX\n"));

    // The inline layout drops the user-edited hunk (no zone/decoration on it).
    let (zones, lines) = h
        .window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap().read(cx);
            (v.zone_widgets().len(), v.decorations().lines.clone())
        })
        .unwrap();
    assert_eq!(zones, 0);
    assert!(lines.is_empty());

    // Inline undoHunk is a no-op: user's typing is untouched and the hunk stays pending.
    focus_editor(&h, cx);
    set_cursor_row(&h, cx, 0);
    run(&h, cx, "chatEditor.action.undoHunk");
    assert!(
        h.text(cx).starts_with("ONEX\n"),
        "inline undo over edited hunk must not overwrite user's typing"
    );
    assert_eq!(h.panel(cx).read_with(cx, |p, _| pending(p)), 1);
}

#[gpui::test]
fn working_set_undo_over_conflicting_user_edit_records_error_notice(cx: &mut TestAppContext) {
    // Two hunks separated by one line; user rewrites across the boundary so `into_live_text`
    // refuses the multi-hunk undo safely with an Error notice and leaves user text intact.
    let before = "a\nb\nc\nd\ne\n";
    let after = "a\nB\nc\nD\ne\n";
    let (h, file) = agent_single(cx, before, after);
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    let len = ed.rope().len_bytes();
                    ed.apply_edits(&[nv_text::TextEdit {
                        range: 0..len,
                        new_text: "a\nUSER_MERGED\ne\n".into(),
                    }])
                    .unwrap();
                });
            });
        })
        .unwrap();
    cx.run_until_parked();

    h.panel(cx).update(cx, |p, cx| {
        p.review(ReviewDecision::UndoFile(file.clone()), cx)
    });
    cx.run_until_parked();
    assert_eq!(h.text(cx), "a\nUSER_MERGED\ne\n");
    assert_eq!(h.panel(cx).read_with(cx, |p, _| pending(p)), 1);
    let has_err = h.panel(cx).read_with(cx, |p, _| {
        p.notices()
            .iter()
            .any(|n| n.level == nv_threads::NoticeLevel::Error)
    });
    assert!(has_err, "safe refusal must record an Error notice");
}

#[gpui::test]
fn user_edits_elsewhere_shift_the_zone(cx: &mut TestAppContext) {
    let before = "one\ntwo\nthree\n";
    let after = "one\nTWO\nthree\n";
    let (h, _file) = agent_single(cx, before, after);
    let top_before = h
        .window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap().read(cx);
            assert_eq!(v.zone_widgets().len(), 1);
            assert_eq!(v.decorations().lines, vec![(1..2, LineKind::Inserted)]);
            v.editor().zones()[0].top
        })
        .unwrap();

    // User inserts two lines at the top of the document.
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    ed.apply_edits(&[nv_text::TextEdit {
                        range: 0..0,
                        new_text: "x\ny\n".into(),
                    }])
                    .unwrap();
                });
            });
        })
        .unwrap();
    cx.run_until_parked();

    let (count, top_after, lines_after) = h
        .window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap().read(cx);
            (
                v.zone_widgets().len(),
                v.editor().zones()[0].top,
                v.decorations().lines.clone(),
            )
        })
        .unwrap();
    assert_eq!(count, 1);
    assert_eq!(top_after, top_before + 2.0);
    assert_eq!(lines_after, vec![(3..4, LineKind::Inserted)]);
}

#[gpui::test]
fn quick_diff_refresh_keeps_review_lines(cx: &mut TestAppContext) {
    let (h, _file) = agent_single(cx, BEFORE, AFTER);
    // Trigger quick diff refresh (marks update site in quick_diff.rs).
    h.window
        .update(cx, |wb, window, cx| {
            wb.refresh_quick_diffs_for_test(window, cx)
        })
        .unwrap();
    cx.executor()
        .advance_clock(nv_shell::quick_diff::QUICK_DIFF_DELAY);
    cx.run_until_parked();

    let lines = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_view()
                .unwrap()
                .read(cx)
                .decorations()
                .lines
                .clone()
        })
        .unwrap();
    assert_eq!(lines, vec![(0..1, LineKind::Inserted)]);
}

#[gpui::test]
fn quick_diff_clear_site_keeps_review_lines(cx: &mut TestAppContext) {
    // Non-git folder: `quick_diff.rs` takes the no-repo clear branch (lines 312-319), which must
    // clear quick-diff `marks` while preserving inline review `lines`.
    let h = support::fake::setup_chat(cx, move |dir| {
        support::steps(json!([
            {"do": "write", "path": dir.join("a.rs"), "content": AFTER},
            {"do": "text", "text": "edited"}
        ]))
    });
    let file = h.file("a.rs", BEFORE);
    let folder = h.dir.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(folder, window, cx))
        .unwrap();
    cx.run_until_parked();
    h.open(cx, &file);
    ready(&h, cx);
    send(&h, cx, "go");
    h.until(cx, "the agent edits a.rs in a non-git folder", |p, _| {
        !p.is_busy() && !p.session().is_some_and(|s| s.turn_diff_pending()) && pending(p) == 1
    });
    cx.run_until_parked();

    // Seed a quick-diff mark alongside the inline review line decoration.
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                let mut dec = v.decorations().clone();
                assert_eq!(dec.lines, vec![(0..1, LineKind::Inserted)]);
                dec.marks.push(QuickDiffMark {
                    kind: QuickDiffKind::Added,
                    rows: 0..1,
                    secondary: false,
                });
                v.set_decorations(dec, cx);
            });
        })
        .unwrap();

    // Trigger quick diff refresh: with no git repo, the clear branch runs synchronously.
    h.window
        .update(cx, |wb, window, cx| {
            wb.refresh_quick_diffs_for_test(window, cx);
        })
        .unwrap();
    cx.run_until_parked();

    let (marks, lines) = h
        .window
        .update(cx, |wb, _, cx| {
            let dec = wb.active_view().unwrap().read(cx).decorations();
            (dec.marks.clone(), dec.lines.clone())
        })
        .unwrap();
    assert!(
        marks.is_empty(),
        "quick_diff clear site must clear quick-diff marks"
    );
    assert_eq!(
        lines,
        vec![(0..1, LineKind::Inserted)],
        "quick_diff clear site must preserve inline review lines"
    );
}

#[gpui::test]
fn navigate_next_moves_to_the_next_file(cx: &mut TestAppContext) {
    let a_before = "0\n1\n2\n3\n4\n5\n6\n";
    let a_after = "0\nONE\n2\n3\n4\nFIVE\n6\n";
    let b_before = "0\n1\n2\n3\n";
    let b_after = "0\n1\nTWO\n3\n";
    let (h, a, b) = agent_two_files(cx, a_before, a_after, b_before, b_after);
    assert_eq!(active_path(&h, cx).as_deref(), Some(a.as_path()));

    focus_editor(&h, cx);
    set_cursor_row(&h, cx, 5);
    run(&h, cx, "chatEditor.action.navigateNext");
    assert_eq!(active_path(&h, cx).as_deref(), Some(b.as_path()));
    assert_eq!(cursor_row(&h, cx), 2);

    // Next again wraps back to a.rs row 1.
    run(&h, cx, "chatEditor.action.navigateNext");
    assert_eq!(active_path(&h, cx).as_deref(), Some(a.as_path()));
    assert_eq!(cursor_row(&h, cx), 1);

    // Previous from a.rs row 1 goes back to b.rs row 2 (T19-05).
    run(&h, cx, "chatEditor.action.navigatePrevious");
    assert_eq!(active_path(&h, cx).as_deref(), Some(b.as_path()));
    assert_eq!(cursor_row(&h, cx), 2);
}

#[gpui::test]
fn accepting_the_last_hunk_jumps_to_the_next_file(cx: &mut TestAppContext) {
    let (h, a, b) = agent_two_files(cx, BEFORE, AFTER, "x\ny\n", "x\nY\n");
    assert_eq!(active_path(&h, cx).as_deref(), Some(a.as_path()));
    focus_editor(&h, cx);
    set_cursor_row(&h, cx, 0);
    run(&h, cx, "chatEditor.action.acceptHunk");
    assert_eq!(active_path(&h, cx).as_deref(), Some(b.as_path()));
    assert_eq!(cursor_row(&h, cx), 1);
}

#[gpui::test]
fn accept_and_reject_act_on_active_file_only_while_accept_all_keeps_all(cx: &mut TestAppContext) {
    // T20-01 (R2): accept = KeepFile(active), reject = UndoFile(active) without confirmation,
    // acceptAllEdits = KeepAll.
    let (h, a, b) = agent_two_files(cx, BEFORE, AFTER, "x\ny\n", "x\nY\n");
    assert_eq!(active_path(&h, cx).as_deref(), Some(a.as_path()));
    focus_editor(&h, cx);

    // Reject active file a.rs only: no confirmation dialog, a.rs restored, b.rs still pending & active.
    run(&h, cx, "chatEditor.action.reject");
    assert!(!cx.has_pending_prompt(), "UndoFile must not prompt");
    assert_eq!(h.panel(cx).read_with(cx, |p, _| pending(p)), 1);
    assert_eq!(active_path(&h, cx).as_deref(), Some(b.as_path()));
    assert_eq!(std::fs::read_to_string(&a).unwrap(), BEFORE);

    // Accept active file b.rs only.
    run(&h, cx, "chatEditor.action.accept");
    assert_eq!(h.panel(cx).read_with(cx, |p, _| pending(p)), 0);
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "x\nY\n");
}

#[gpui::test]
fn settled_files_have_no_zones_after_keep_all(cx: &mut TestAppContext) {
    let (h, _a, _b) = agent_two_files(cx, BEFORE, AFTER, "x\ny\n", "x\nY\n");
    focus_editor(&h, cx);
    run(&h, cx, "chatEditor.action.acceptAllEdits");
    assert_eq!(h.panel(cx).read_with(cx, |p, _| pending(p)), 0);
    let total_zones: usize = h
        .window
        .update(cx, |wb, _, cx| {
            wb.documents
                .iter()
                .flat_map(|d| d.views().map(|(_, v)| v.read(cx).zone_widgets().len()))
                .sum()
        })
        .unwrap();
    assert_eq!(total_zones, 0);
}

#[gpui::test]
fn chat_edits_context_keys_gate_bindings_and_do_not_steal_cmd_n(cx: &mut TestAppContext) {
    // T20-02 (R2): chatEdits.* context keys reflect editor file, cursor range, and busy state.
    let (h, _file) = agent_single(cx, BEFORE, AFTER);
    focus_editor(&h, cx);

    // Cursor inside hunk (row 0).
    set_cursor_row(&h, cx, 0);
    let ctx_in = h.context(cx);
    assert!(ctx_in.is_true("chatEdits.hasEditorModifications"));
    assert!(ctx_in.is_true("chatEdits.cursorInChangeRange"));
    assert!(!ctx_in.is_true("chatEdits.isCurrentlyBeingModified"));
    assert!(!ctx_in.is_true("chatEdits.isRequestInProgress"));

    // Cursor outside hunk (row 2): cursorInChangeRange is false, so Cmd+N opens New File
    // instead of stealing it for undoHunk.
    set_cursor_row(&h, cx, 2);
    let ctx_out = h.context(cx);
    assert!(ctx_out.is_true("chatEdits.hasEditorModifications"));
    assert!(!ctx_out.is_true("chatEdits.cursorInChangeRange"));
    let docs_before = h.window.update(cx, |wb, _, _| wb.documents.len()).unwrap();
    cx.simulate_keystrokes(h.any, "cmd-n");
    cx.run_until_parked();
    let docs_after = h.window.update(cx, |wb, _, _| wb.documents.len()).unwrap();
    assert_eq!(
        docs_after,
        docs_before + 1,
        "Cmd+N outside a hunk must open a new file, not undoHunk"
    );
    assert_eq!(h.panel(cx).read_with(cx, |p, _| pending(p)), 1);
    // The newly opened untitled tab is not in the review set.
    let ctx_untitled = h.context(cx);
    assert!(!ctx_untitled.is_true("chatEdits.hasEditorModifications"));
    assert!(!ctx_untitled.is_true("chatEdits.cursorInChangeRange"));

    // Close the untitled tab, return to a.rs row 0, and press Cmd+Y -> accepts hunk!
    cx.simulate_keystrokes(h.any, "cmd-w");
    cx.run_until_parked();
    focus_editor(&h, cx);
    set_cursor_row(&h, cx, 0);
    cx.simulate_keystrokes(h.any, "cmd-y");
    cx.run_until_parked();
    assert_eq!(h.panel(cx).read_with(cx, |p, _| pending(p)), 0);
}

#[gpui::test]
fn adding_inline_zone_does_not_scroll_viewport(cx: &mut TestAppContext) {
    // T20-03 (R2): inline review zones must never jump the editor's scroll position.
    let mut lines: Vec<String> = (0..120).map(|i| format!("line {i}")).collect();
    let before = format!("{}\n", lines.join("\n"));
    lines[0] = "LINE 0 CHANGED".into();
    let after = format!("{}\n", lines.join("\n"));

    let h = support::fake::setup_chat(cx, move |dir| {
        support::steps(json!([
            {"do": "write", "path": dir.join("a.rs"), "content": after},
            {"do": "text", "text": "edited"}
        ]))
    });
    init_repo(&h.dir);
    let file = h.file("a.rs", &before);
    commit_all(&h.dir, "init");
    let folder = h.dir.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(folder, window, cx))
        .unwrap();
    cx.run_until_parked();
    h.open(cx, &file);
    ready(&h, cx);

    // Scroll far away from line 0 before the agent edits line 0.
    let _ = h.bounds(cx, "editor");
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    ed.set_scroll_row(80.0);
                });
            });
        })
        .unwrap();
    cx.run_until_parked();
    let scroll_before = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().read(cx).editor().scroll_row()
        })
        .unwrap();
    assert!(
        scroll_before >= 50.0,
        "expected scrolled down, got {scroll_before}"
    );

    send(&h, cx, "go");
    h.until(cx, "the agent edits a.rs", |p, _| {
        !p.is_busy() && !p.session().is_some_and(|s| s.turn_diff_pending()) && pending(p) == 1
    });
    cx.run_until_parked();

    let (zones, scroll_after) = h
        .window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap().read(cx);
            (v.zone_widgets().len(), v.editor().scroll_row())
        })
        .unwrap();
    assert_eq!(zones, 1);
    assert!(
        (scroll_after - scroll_before).abs() < 10.0,
        "adding an inline zone jumped scroll from {scroll_before} to {scroll_after}"
    );
}

#[gpui::test]
fn accept_hunk_picks_nearest_hunk_above_cursor(cx: &mut TestAppContext) {
    // T19-03: Keep/Undo picks the nearest hunk (even above cursor) and moves cursor to next hunk.
    let before = "0\n1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n13\n";
    let after = "0\nONE\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\nTWELVE\n13\n";
    let (h, _file) = agent_single(cx, before, after);
    focus_editor(&h, cx);
    // Row 3 is 2 rows below hunk 0 (row 1) and 9 rows above hunk 1 (row 12) -> nearest is hunk 0!
    set_cursor_row(&h, cx, 3);
    run(&h, cx, "chatEditor.action.acceptHunk");
    let lines = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_view()
                .unwrap()
                .read(cx)
                .decorations()
                .lines
                .clone()
        })
        .unwrap();
    assert_eq!(
        lines,
        vec![(12..13, LineKind::Inserted)],
        "hunk 0 (above cursor) must be kept, leaving hunk at row 12"
    );
    assert_eq!(
        cursor_row(&h, cx),
        12,
        "cursor moves to the next remaining hunk"
    );
}

#[gpui::test]
fn toggle_diff_opens_diff_editor_for_active_file(cx: &mut TestAppContext) {
    let (h, _file) = agent_single(cx, BEFORE, AFTER);
    focus_editor(&h, cx);
    run(&h, cx, "chatEditor.action.toggleDiff");
    let is_diff = h
        .window
        .update(cx, |wb, _, _| {
            wb.active_document().is_some_and(|d| d.diff.is_some())
        })
        .unwrap();
    assert!(
        is_diff,
        "toggleDiff must open a diff editor for the active file"
    );
}

#[gpui::test]
fn commands_are_registered_with_bundle_titles(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    cx.update(|cx| {
        let reg = &cx.global::<Commands>().0;
        for (id, title) in [
            ("chatEditor.action.acceptHunk", "Keep this Change"),
            ("chatEditor.action.undoHunk", "Undo this Change"),
            ("chatEditor.action.navigateNext", "Go to Next Chat Edit"),
            (
                "chatEditor.action.navigatePrevious",
                "Go to Previous Chat Edit",
            ),
            ("chatEditor.action.acceptAllEdits", "Keep All Chat Edits"),
            ("chatEditor.action.accept", "Keep Chat Edits"),
            ("chatEditor.action.reject", "Undo Chat Edits"),
            (
                "chatEditor.action.toggleDiff",
                "Toggle Diff Editor for Chat Edits",
            ),
        ] {
            let entry = reg
                .get(id)
                .unwrap_or_else(|| panic!("command {id} not registered"));
            assert_eq!(entry.meta.title, title, "title mismatch for {id}");
        }
    });
}

#[gpui::test]
fn refresh_is_idempotent(cx: &mut TestAppContext) {
    let (h, _file) = agent_single(cx, BEFORE, AFTER);
    let _ = h.bounds(cx, "inline-hunk-keep-0");
    let (ids_before, renders_before) = h
        .window
        .update(cx, |wb, _, cx| {
            (
                wb.active_view().unwrap().read(cx).zone_widgets(),
                wb.render_count(),
            )
        })
        .unwrap();
    assert_eq!(ids_before.len(), 1);

    h.window
        .update(cx, |wb, window, cx| {
            nv_shell::inline_review::refresh_for_workbench(wb, window, cx);
            nv_shell::inline_review::refresh_for_workbench(wb, window, cx);
        })
        .unwrap();
    cx.run_until_parked();

    let (ids_after, renders_after) = h
        .window
        .update(cx, |wb, _, cx| {
            (
                wb.active_view().unwrap().read(cx).zone_widgets(),
                wb.render_count(),
            )
        })
        .unwrap();
    assert_eq!(ids_after, ids_before, "zone ids must stay stable");
    assert_eq!(
        renders_after, renders_before,
        "idempotent refresh must not trigger notify/render"
    );
}

#[gpui::test]
fn busy_ticker_and_streamed_chunks_do_not_rediff_unchanged_files(cx: &mut TestAppContext) {
    // I3 / T20-07: cheap signature prevents cloning or re-diffing unchanged files during busy
    // ticks, streamed text chunks, cursor moves, or edits to unrelated files.
    let h = support::fake::setup_chat(cx, move |dir| {
        serde_json::from_value(json!({
            "turns": [
                {
                    "when": "edit",
                    "steps": [
                        {"do": "write", "path": dir.join("a.rs"), "content": AFTER},
                        {"do": "text", "text": "edited"}
                    ]
                },
                {
                    "when": "stream",
                    "steps": [
                        {"do": "text", "text": "chunk 1 "},
                        {"do": "text", "text": "chunk 2 "},
                        {"do": "text", "text": "chunk 3 "},
                        {"do": "permission", "tool": "t1", "title": "pause"}
                    ]
                }
            ]
        }))
        .unwrap()
    });
    init_repo(&h.dir);
    let a = h.file("a.rs", BEFORE);
    let b = h.file("b.rs", "unrelated\n");
    commit_all(&h.dir, "init");
    let folder = h.dir.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(folder, window, cx))
        .unwrap();
    cx.run_until_parked();
    h.open(cx, &b);
    h.open(cx, &a);
    ready(&h, cx);

    // Turn 1: agent edits a.rs -> initial inline review layout runs.
    send(&h, cx, "edit");
    h.until(cx, "the agent edits a.rs", |p, _| {
        !p.is_busy() && !p.session().is_some_and(|s| s.turn_diff_pending()) && pending(p) == 1
    });
    cx.run_until_parked();

    let wb = h.window.entity(cx).unwrap();
    let count_after_turn1 =
        cx.read(|cx| nv_shell::inline_review::layout_count_for_workbench(&wb, cx));
    assert!(
        count_after_turn1 >= 1,
        "initial review must have laid out a.rs at least once"
    );

    // Turn 2: stream chunks and hold busy at a permission prompt while the 500ms ticker fires.
    send(&h, cx, "stream");
    h.until(cx, "permission prompt while busy", |p, _| {
        p.is_busy() && p.session().is_some_and(|s| !s.permissions().is_empty())
    });
    cx.run_until_parked();

    for _ in 0..3 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(600));
        cx.run_until_parked();
    }

    // Move cursor in a.rs without editing it; also verify busy chatEdits.* keys while paused.
    focus_editor(&h, cx);
    set_cursor_row(&h, cx, 1);
    let busy_ctx = h.context(cx);
    assert!(busy_ctx.is_true("chatEdits.isRequestInProgress"));
    assert!(busy_ctx.is_true("chatEdits.isCurrentlyBeingModified"));

    // Edit unrelated file b.rs (not in review).
    h.open(cx, &b);
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    ed.apply_edits(&[nv_text::TextEdit {
                        range: 0..0,
                        new_text: "note\n".into(),
                    }])
                    .unwrap();
                });
            });
        })
        .unwrap();
    cx.run_until_parked();

    let count_after_noise =
        cx.read(|cx| nv_shell::inline_review::layout_count_for_workbench(&wb, cx));
    assert_eq!(
        count_after_noise, count_after_turn1,
        "busy ticks, streamed chunks, cursor moves, and edits to other files must not re-diff a.rs"
    );

    // Editing a.rs itself DOES trigger exactly one re-diff.
    h.open(cx, &a);
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    ed.apply_edits(&[nv_text::TextEdit {
                        range: 0..0,
                        new_text: "prefix\n".into(),
                    }])
                    .unwrap();
                });
            });
        })
        .unwrap();
    cx.run_until_parked();

    let count_after_edit =
        cx.read(|cx| nv_shell::inline_review::layout_count_for_workbench(&wb, cx));
    assert_eq!(
        count_after_edit,
        count_after_turn1 + 1,
        "editing the reviewed file must trigger exactly one re-diff"
    );
}
