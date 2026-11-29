//! The Problems view's filter box, its menu, copy commands, keys and auto reveal (P7D-T13).
use crate::support;

use gpui::TestAppContext;
use nv_shell::problems::ProblemRow;
use nv_widgets::context_menu::Entry;
use std::path::PathBuf;
use support::Harness;
use support::fake::{counts, setup, until};

const COPY: &str = "problems.action.copy";
const COPY_MESSAGE: &str = "problems.action.copyMessage";
const FOCUS_PROBLEMS: &str = "workbench.action.problems.focus";
const TOGGLE_ERRORS: &str = "workbench.actions.workbench.panel.markers.view.toggleErrors";
const TOGGLE_ACTIVE_FILE: &str = "workbench.actions.workbench.panel.markers.view.toggleActiveFile";

fn run(h: &Harness, cx: &mut TestAppContext, command: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(command, window, cx))
        .unwrap();
    cx.run_until_parked();
}

/// a.rs has an error and a warning, b.rs an info: three problems, the Problems view open.
fn problems(cx: &mut TestAppContext) -> (Harness, PathBuf, PathBuf) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "an error\nsome warning here\n");
    let b = h.file("b.rs", "info\n");
    h.open(cx, &a);
    h.open(cx, &b);
    until(cx, "diagnostics", |cx| counts(&h, cx).total() == 3);
    h.click(cx, "status-problems");
    (h, a, b)
}

fn rows(h: &Harness, cx: &mut TestAppContext) -> Vec<ProblemRow> {
    h.window.update(cx, |wb, _, _| wb.problem_rows()).unwrap()
}

fn stats(h: &Harness, cx: &mut TestAppContext) -> (usize, usize) {
    h.window
        .update(cx, |wb, _, _| wb.problem_filter_stats())
        .unwrap()
}

fn set_filter(h: &Harness, cx: &mut TestAppContext, text: &'static str) {
    h.window
        .update(cx, |wb, _, cx| wb.set_problem_filter_text(text, cx))
        .unwrap();
    cx.run_until_parked();
}

fn clipboard(cx: &mut TestAppContext) -> String {
    cx.read_from_clipboard()
        .and_then(|c| c.text())
        .unwrap_or_default()
}

#[gpui::test]
fn typing_in_the_filter_narrows_the_problems(cx: &mut TestAppContext) {
    let (h, a, _) = problems(cx);
    assert_eq!(stats(&h, cx), (3, 3));
    run(&h, cx, "problems.action.focusFilter");
    assert!(h.context_true(cx, "problemsFilterFocus"));
    cx.simulate_input(h.any, "warn");
    cx.run_until_parked();
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.problem_filter_text().to_string())
            .unwrap(),
        "warn"
    );
    assert_eq!(stats(&h, cx), (3, 1));
    assert_eq!(
        rows(&h, cx),
        vec![ProblemRow::File(a.clone()), ProblemRow::Marker(a, 1)],
        "the file that has the match, and the match"
    );
    assert!(
        h.bounds(cx, "problems-filter-badge").is_some(),
        "`Showing 1 of 3` is drawn while the filter hides problems"
    );
}

#[gpui::test]
fn escape_in_the_filter_clears_it(cx: &mut TestAppContext) {
    let (h, _, _) = problems(cx);
    run(&h, cx, "problems.action.focusFilter");
    set_filter(&h, cx, "warn");
    assert_eq!(stats(&h, cx).1, 1);
    assert_eq!(
        h.resolves(cx, "escape").as_deref(),
        Some("problems.action.clearFilterText")
    );
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert_eq!(stats(&h, cx), (3, 3));
    assert!(
        h.bounds(cx, "problems-filter-badge").is_none(),
        "nothing hidden, no badge"
    );
}

#[gpui::test]
fn an_empty_result_says_so_and_clear_filters_brings_everything_back(cx: &mut TestAppContext) {
    let (h, _, _) = problems(cx);
    run(&h, cx, TOGGLE_ERRORS);
    set_filter(&h, cx, "nothing like this");
    assert!(rows(&h, cx).is_empty());
    assert!(h.bounds(cx, "problems-message").is_some());
    assert!(h.bounds(cx, "problem-row-0").is_none());
    h.click(cx, "problems-clear-filters");
    assert_eq!(stats(&h, cx), (3, 3));
    assert!(
        h.context_true(cx, "problems.filter.errors"),
        "errors show again"
    );
    assert_eq!(rows(&h, cx).len(), 5);
    assert!(h.bounds(cx, "problems-message").is_none());
}

#[gpui::test]
fn the_filter_menu_lists_the_toggles_checked_by_their_state(cx: &mut TestAppContext) {
    let (h, _, _) = problems(cx);
    run(&h, cx, TOGGLE_ERRORS);
    assert!(!h.context_true(cx, "problems.filter.errors"));
    assert_eq!(stats(&h, cx), (3, 2), "the error is hidden");
    h.click(cx, "problems-filter-menu");
    let rows: Vec<(String, bool)> = h
        .window
        .update(cx, |wb, _, cx| wb.context_menu_entries(cx))
        .unwrap()
        .expect("the menu is open")
        .into_iter()
        .filter_map(|e| match e {
            Entry::Item(i) => Some((i.label.to_string(), i.checked)),
            _ => None,
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("Show Errors".to_string(), false),
            ("Show Warnings".to_string(), true),
            ("Show Infos".to_string(), true),
            ("Show Active File Only".to_string(), false),
            // Checked while `files.exclude` does not hide anything.
            ("Show Excluded Files".to_string(), true),
        ]
    );
}

#[gpui::test]
fn the_active_file_toggle_shows_the_active_editors_problems_only(cx: &mut TestAppContext) {
    let (h, a, b) = problems(cx);
    h.open(cx, &b);
    run(&h, cx, TOGGLE_ACTIVE_FILE);
    assert_eq!(
        rows(&h, cx),
        vec![
            ProblemRow::File(b.clone()),
            ProblemRow::Marker(b.clone(), 0)
        ]
    );
    h.open(cx, &a);
    assert_eq!(rows(&h, cx).len(), 3, "a.rs: the file and two problems");
    assert!(h.context_true(cx, "problems.filter.activeFile"));
    run(&h, cx, TOGGLE_ACTIVE_FILE);
    assert_eq!(rows(&h, cx).len(), 5);
}

#[gpui::test]
fn copy_writes_the_json_of_the_shown_problems_and_copy_message_their_messages(
    cx: &mut TestAppContext,
) {
    let (h, a, _) = problems(cx);
    set_filter(&h, cx, "warning");
    run(&h, cx, COPY);
    let text = clipboard(cx);
    let json: serde_json::Value = serde_json::from_str(&text).expect("a JSON array");
    let array = json.as_array().unwrap();
    assert_eq!(array.len(), 1, "only what the filter shows: {text}");
    assert_eq!(array[0]["message"], "found warning");
    assert_eq!(array[0]["severity"], 4);
    assert_eq!(array[0]["resource"], a.to_string_lossy().as_ref());
    assert_eq!(array[0]["startLineNumber"], 2);
    assert!(text.starts_with("[{\n\t\"resource\""), "{text}");
    // Nothing filtered: every problem; their messages one per line, in the view's order.
    set_filter(&h, cx, "");
    run(&h, cx, COPY_MESSAGE);
    assert_eq!(clipboard(cx), "found error\nfound warning\nfound info");
    // A selected problem alone.
    h.window
        .update(cx, |wb, _, _| {
            wb.problems.selected = Some((a.clone(), Some(1)))
        })
        .unwrap();
    run(&h, cx, COPY_MESSAGE);
    assert_eq!(clipboard(cx), "found warning");
    // A selected file: its problems.
    h.window
        .update(cx, |wb, _, _| wb.problems.selected = Some((a, None)))
        .unwrap();
    run(&h, cx, COPY_MESSAGE);
    assert_eq!(clipboard(cx), "found error\nfound warning");
}

#[gpui::test]
fn cmd_f_focuses_the_filter_only_while_the_problems_view_has_the_focus(cx: &mut TestAppContext) {
    let (h, a, _) = problems(cx);
    assert_ne!(
        h.resolves(cx, "cmd-f").as_deref(),
        Some("problems.action.focusFilter"),
        "the editor has the focus"
    );
    assert!(!h.context_true(cx, "problemsFilterFocus"));
    run(&h, cx, FOCUS_PROBLEMS);
    assert!(h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
    assert_eq!(
        h.resolves(cx, "cmd-f").as_deref(),
        Some("problems.action.focusFilter")
    );
    // A selected problem: Cmd+C copies it, Enter opens it.
    h.window
        .update(cx, |wb, _, _| wb.problems.selected = Some((a, Some(0))))
        .unwrap();
    assert!(h.context_true(cx, "problemFocus"));
    assert_eq!(h.resolves(cx, "cmd-c").as_deref(), Some(COPY));
    assert_eq!(
        h.resolves(cx, "enter").as_deref(),
        Some("problems.action.open")
    );
    // From the box, Cmd+Down goes back to the problems.
    run(&h, cx, "problems.action.focusFilter");
    assert_eq!(
        h.resolves(cx, "cmd-down").as_deref(),
        Some("problems.action.focusProblemsFromFilter")
    );
    run(&h, cx, "problems.action.focusProblemsFromFilter");
    assert!(!h.context_true(cx, "problemsFilterFocus"));
    assert!(h.context_true(cx, "problemFocus"));
}

#[gpui::test]
fn the_matcher_is_compiled_once_per_text_and_the_problems_are_not_copied(cx: &mut TestAppContext) {
    let (h, _, _) = problems(cx);
    let counters = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| {
                for _ in 0..5 {
                    wb.problem_rows();
                }
                (
                    wb.problems.compiles.get(),
                    wb.problems.filterings.get(),
                    wb.problems.sorts.get(),
                )
            })
            .unwrap()
    };
    let (compiles, filterings, sorts) = counters(cx);
    for text in ["w", "wa", "war", "warn"] {
        set_filter(&h, cx, text);
        // Frames and every other reader of the rows.
        let _ = h.bounds(cx, "panel-card");
        let _ = counters(cx);
    }
    let (c, f, s) = counters(cx);
    assert_eq!(c - compiles, 4, "one matcher per text, not one per frame");
    assert_eq!(f - filterings, 4);
    assert_eq!(s, sorts, "typing never copies the markers again");
    // The same text again, and only folding: nothing is compiled or worked out.
    h.window
        .update(cx, |wb, _, _| {
            let file = wb.problem_rows().into_iter().next().unwrap();
            if let ProblemRow::File(p) = file {
                wb.problems.collapsed.insert(p);
            }
        })
        .unwrap();
    assert_eq!(counters(cx), (c, f, s));
    // New diagnostics sort and filter again, with the matcher already compiled.
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    ed.apply_edits(&[nv_text::TextEdit {
                        range: 0..0,
                        new_text: "warn ".into(),
                    }])
                    .unwrap()
                })
            })
        })
        .unwrap();
    until(cx, "new diagnostics", |cx| counters(cx).2 > s);
    let (c2, f2, _) = counters(cx);
    assert_eq!(c2, c, "the same text, the same matcher");
    assert_eq!(f2, f + 1);
}

#[gpui::test]
fn auto_reveal_expands_the_active_files_row_unless_it_is_off(cx: &mut TestAppContext) {
    let (h, a, b) = problems(cx);
    let ws = h.dir.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(ws.clone(), window, cx))
        .unwrap();
    cx.run_until_parked();
    h.open(cx, &a);
    until(cx, "diagnostics", |cx| counts(&h, cx).total() == 3);
    let fold = |h: &Harness, cx: &mut TestAppContext, path: &PathBuf| {
        let path = path.clone();
        h.window
            .update(cx, |wb, _, _| {
                wb.problems.collapsed.insert(path);
            })
            .unwrap();
    };
    let collapsed = |h: &Harness, cx: &mut TestAppContext, path: &PathBuf| {
        h.window
            .update(cx, |wb, _, _| wb.problems.collapsed.contains(path))
            .unwrap()
    };
    // On (the default): the file the editor switches to is expanded, and nothing is selected.
    fold(&h, cx, &b);
    h.open(cx, &b);
    assert!(!collapsed(&h, cx, &b), "revealed");
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.problems.selected.is_none())
            .unwrap()
    );
    // Off: it is left alone.
    std::fs::create_dir_all(ws.join(".vscode")).unwrap();
    std::fs::write(
        ws.join(".vscode/settings.json"),
        r#"{ "problems.autoReveal": false }"#,
    )
    .unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.reload_workspace_settings(window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    h.open(cx, &a);
    fold(&h, cx, &b);
    h.open(cx, &b);
    assert!(
        collapsed(&h, cx, &b),
        "not revealed with problems.autoReveal off"
    );
}

/// A row finds its file and marker by lookup: the visible list is shorter than the file list
/// under a filter, and each path still gets its own markers.
#[gpui::test]
fn rows_find_their_file_and_marker_when_the_filter_hides_earlier_files(cx: &mut TestAppContext) {
    let (h, a, b) = problems(cx);
    let lookup = |h: &Harness, cx: &mut TestAppContext, path: &PathBuf, i: usize| {
        h.window
            .update(cx, |wb, _, _| wb.problem_lookup_for_test(path, i))
            .unwrap()
    };
    assert_eq!(lookup(&h, cx, &a, 1).0, 2);
    assert_eq!(lookup(&h, cx, &a, 1).1.as_deref(), Some("found warning"));
    // Only `info` matches: b.rs is the second file but the first (and only) visible one.
    set_filter(&h, cx, "info");
    assert_eq!(lookup(&h, cx, &b, 0).0, 1);
    assert!(lookup(&h, cx, &b, 0).1.is_some());
    assert_eq!(lookup(&h, cx, &a, 0).0, 0, "a.rs is hidden");
    assert!(
        lookup(&h, cx, &a, 0).1.is_some(),
        "its markers are still there"
    );
    assert_eq!(lookup(&h, cx, &b, 9).1, None);
}

/// Problems arriving for the open file leave the view alone. `onDidChangeModel` (1.143.0 WB
/// 17318256) runs `autoReveal` only when `isCurrentResourceGotAddedToMarkersData` (WB 17319308)
/// holds, and that reads the model after the change (`getResourceForCurrentActiveResource`,
/// WB 17322213): the file's new problems are already there, so it is false. It is true only
/// when the active file's problems all went, and then `revealMarkers(null, false)` does
/// nothing (WB 17325287). So the row is neither expanded nor scrolled to, nor selected.
#[gpui::test]
fn the_first_problems_of_the_active_file_do_not_reveal_it(cx: &mut TestAppContext) {
    let (h, _, _) = problems(cx);
    let c = h.file("c.rs", "clean\n");
    h.open(cx, &c);
    cx.run_until_parked();
    let collapsed = |h: &Harness, cx: &mut TestAppContext, path: &PathBuf| {
        h.window
            .update(cx, |wb, _, _| wb.problems.collapsed.contains(path))
            .unwrap()
    };
    let selected = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.problems.selected.clone())
            .unwrap()
    };
    // The row is collapsed (a reveal would expand it), and the file's first problem arrives.
    h.window
        .update(cx, |wb, _, _| {
            wb.problems.collapsed.insert(c.clone());
        })
        .unwrap();
    let before = selected(&h, cx);
    support::fake::set_text(&h, cx, "an error\n");
    until(cx, "c.rs's error", |cx| counts(&h, cx).total() == 4);
    assert!(
        collapsed(&h, cx, &c),
        "not revealed when its problems arrive"
    );
    assert_eq!(selected(&h, cx), before, "nothing selected");
    assert!(
        rows(&h, cx).contains(&ProblemRow::File(c.clone())),
        "its row is listed"
    );
}
