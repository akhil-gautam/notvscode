//! The Search view: search as you type over the folder and open editors, the option
//! toggles, result rows that open the match, F4 stepping, and Replace All.
use crate::support;

use gpui::TestAppContext;
use nv_shell::search_view::{SEARCH_ON_TYPE_DELAY, SidebarView};
use support::{Harness, setup};

fn workspace(h: &Harness, cx: &mut TestAppContext) -> std::path::PathBuf {
    let ws = h.dir.join("ws");
    std::fs::create_dir_all(ws.join("src")).unwrap();
    for (f, text) in [
        ("src/main.rs", "fn main() {\n    let needle = 1;\n}\n"),
        ("notes.md", "Needle in a haystack, needle again\n"),
        ("b.txt", "nothing here\n"),
    ] {
        std::fs::write(ws.join(f), text).unwrap();
    }
    let dir = ws.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
    ws
}

/// Type `query` into the focused search input and wait out the search-on-type delay.
fn search_for(h: &Harness, cx: &mut TestAppContext, query: &str) {
    cx.simulate_input(h.any, query);
    cx.executor().advance_clock(SEARCH_ON_TYPE_DELAY);
    cx.run_until_parked();
}

/// Result rows as `"name (count)"` for files and `"  line: text"` for matches.
fn results(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, _| {
            let Some(s) = &wb.search else {
                return Vec::new();
            };
            let mut rows = Vec::new();
            for f in &s.results {
                let n: usize = f.matches.iter().map(|m| m.ranges.len()).sum();
                let name = f.path.file_name().unwrap().to_string_lossy().to_string();
                rows.push(format!("{name} ({n})"));
                for m in &f.matches {
                    for r in &m.ranges {
                        rows.push(format!("  {}: {}", m.line + 1, &m.text[r.clone()]));
                    }
                }
            }
            rows
        })
        .unwrap()
}

fn summary(h: &Harness, cx: &mut TestAppContext) -> Option<(usize, usize)> {
    h.window
        .update(cx, |wb, _, _| {
            let s = wb.search.as_ref()?.summary?;
            Some((s.matches, s.files))
        })
        .unwrap()
}

#[gpui::test]
fn find_in_files_searches_as_you_type(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    assert_eq!(
        h.window.update(cx, |wb, _, _| wb.sidebar_view).unwrap(),
        SidebarView::Search
    );
    assert!(h.context_true(cx, "searchViewletVisible"));
    assert!(h.context_true(cx, "searchViewletFocus"));
    assert!(!h.context_true(cx, "foldersViewVisible"));
    let input = h.bounds(cx, "search-input").expect("drawn");
    assert_eq!(input.size.height, gpui::px(26.));
    let toggle = h.bounds(cx, "search-match-case").expect("drawn");
    assert_eq!(toggle.size.width, gpui::px(20.));
    // Nothing is searched until typing pauses.
    cx.simulate_input(h.any, "needle");
    cx.run_until_parked();
    assert_eq!(summary(&h, cx), None);
    cx.executor().advance_clock(SEARCH_ON_TYPE_DELAY);
    cx.run_until_parked();
    assert_eq!(summary(&h, cx), Some((3, 2)));
    assert_eq!(
        results(&h, cx),
        [
            "notes.md (2)",
            "  1: Needle",
            "  1: needle",
            "main.rs (1)",
            "  2: needle"
        ]
    );
    assert!(h.context_true(cx, "hasSearchResult"));
    assert_eq!(
        nv_shell::search_view::results_message(3, 2),
        "3 results in 2 files"
    );
    assert_eq!(
        nv_shell::search_view::results_message(1, 1),
        "1 result in 1 file"
    );
    h.bounds(cx, "search-message").expect("the count is shown");
    // Match Case narrows the results immediately.
    h.click(cx, "search-match-case");
    assert_eq!(summary(&h, cx), Some((2, 2)));
    cx.simulate_keystrokes(h.any, "alt-cmd-c");
    cx.run_until_parked();
    assert_eq!(summary(&h, cx), Some((3, 2)), "alt+cmd+c toggles it back");
}

#[gpui::test]
fn open_editors_are_searched_with_their_unsaved_text(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.open(cx, &ws.join("b.txt"));
    cx.simulate_input(h.any, "needle ");
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    search_for(&h, cx, "needle");
    assert_eq!(summary(&h, cx), Some((4, 3)));
    assert_eq!(results(&h, cx)[0], "b.txt (1)");
}

#[gpui::test]
fn without_a_folder_only_open_files_are_searched(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "one needle\n");
    h.file("other.txt", "needle not open\n");
    h.open(cx, &a);
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    search_for(&h, cx, "needle");
    assert_eq!(results(&h, cx), ["a.txt (1)", "  1: needle"]);
    search_for(&h, cx, "zzz");
    assert_eq!(summary(&h, cx), Some((0, 0)));
    h.bounds(cx, "search-message").expect("no results message");
    assert!(nv_shell::search_view::NO_FOLDER_MESSAGE.starts_with("You have not opened"));
}

#[gpui::test]
fn a_bad_regex_reports_instead_of_searching(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    search_for(&h, cx, "need(le");
    assert_eq!(summary(&h, cx), Some((0, 0)), "a plain search for the text");
    h.click(cx, "search-regex");
    let error = h
        .window
        .update(cx, |wb, _, _| wb.search.as_ref()?.error.clone())
        .unwrap();
    assert!(error.is_some());
    assert!(results(&h, cx).is_empty());
    h.window
        .update(cx, |wb, _, cx| {
            let q = wb.search.as_ref().unwrap().query.clone();
            q.update(cx, |i, cx| i.set_text("need(le)", cx));
        })
        .unwrap();
    cx.executor().advance_clock(SEARCH_ON_TYPE_DELAY);
    cx.run_until_parked();
    assert_eq!(summary(&h, cx), Some((3, 2)));
}

/// A file whose regex backtracks too much is left out and the view says so, instead of
/// silently showing fewer matches (or "No results").
#[gpui::test]
fn a_regex_that_gives_up_on_a_file_is_reported(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    std::fs::write(
        ws.join("aaa.txt"),
        format!("{}\n", vec!["a".repeat(40); 200].join("\n")),
    )
    .unwrap();
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    search_for(&h, cx, "(a|a)*\\1b|needle");
    h.click(cx, "search-regex");
    cx.run_until_parked();
    let too_expensive = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| {
                wb.search.as_ref()?.summary.map(|s| s.too_expensive)
            })
            .unwrap()
    };
    assert_eq!(too_expensive(&h, cx), Some(1));
    assert_eq!(
        summary(&h, cx),
        Some((3, 2)),
        "the other files are searched"
    );
    assert!(h.bounds(cx, "search-message").is_some());
    // Nothing else matches: the message replaces "No results".
    h.window
        .update(cx, |wb, _, cx| {
            let q = wb.search.as_ref().unwrap().query.clone();
            q.update(cx, |i, cx| i.set_text("(a|a)*\\1b", cx));
        })
        .unwrap();
    cx.executor().advance_clock(SEARCH_ON_TYPE_DELAY);
    cx.run_until_parked();
    assert_eq!(too_expensive(&h, cx), Some(1));
    assert_eq!(summary(&h, cx), Some((0, 0)));
    assert!(h.bounds(cx, "search-message").is_some());
}

/// Lines too long for the backtracking engine are skipped, in files and open editors
/// alike, and the view says how many next to the count.
#[gpui::test]
fn long_lines_skipped_by_a_look_ahead_are_reported(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    let minified = format!("{}\n", "a".repeat(20_000));
    std::fs::write(ws.join("min.js"), &minified).unwrap();
    std::fs::write(ws.join("open.js"), &minified).unwrap();
    h.open(cx, &ws.join("open.js"));
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    search_for(&h, cx, "needle(?= )");
    h.click(cx, "search-regex");
    cx.run_until_parked();
    let skipped = h
        .window
        .update(cx, |wb, _, _| {
            wb.search.as_ref()?.summary.map(|s| s.long_lines_skipped)
        })
        .unwrap();
    assert_eq!(skipped, Some(2), "the file on disk and the open editor");
    assert_eq!(summary(&h, cx), Some((3, 2)));
    h.bounds(cx, "search-message")
        .expect("the count and the skip are shown");
    assert_eq!(
        nv_workspace::search::long_lines_message(2),
        "2 long lines were skipped"
    );
}

#[gpui::test]
fn a_click_on_a_match_previews_it_selected_and_f4_steps(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    search_for(&h, cx, "needle");
    h.assert_row_fills(
        cx,
        "search-row-2",
        "search-view",
        nv_shell::layout::LIST_ROW_INSET,
    );
    h.click(cx, "search-row-2");
    cx.run_until_parked();
    let (name, preview, sel) = h
        .window
        .update(cx, |wb, _, cx| {
            let group = wb.groups.active_group();
            let tab = &group.tabs()[group.active_index().unwrap()];
            let doc = wb.doc(tab.doc).unwrap();
            let ed = doc.primary_view().read(cx).editor();
            let r = ed.selections().primary().range();
            (doc.file_name(), tab.preview, r)
        })
        .unwrap();
    assert_eq!((name.as_str(), preview), ("notes.md", true));
    assert_eq!(sel, 22..28, "the second match on the line");
    assert!(h.context_true(cx, "searchViewletFocus"), "focus stays");
    cx.simulate_keystrokes(h.any, "f4");
    cx.run_until_parked();
    let (name, sel) = h
        .window
        .update(cx, |wb, _, cx| {
            let doc = wb.active_document().unwrap();
            let r = doc
                .primary_view()
                .read(cx)
                .editor()
                .selections()
                .primary()
                .range();
            (doc.file_name(), r)
        })
        .unwrap();
    assert_eq!(name, "main.rs");
    assert_eq!(sel, 20..26);
    // A file row collapses and expands its matches.
    h.click(cx, "search-row-0");
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.search.as_ref().unwrap().collapsed.len())
            .unwrap(),
        1
    );
}

#[gpui::test]
fn replace_all_asks_then_edits_open_editors_and_files(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.open(cx, &ws.join("notes.md"));
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    search_for(&h, cx, "needle");
    h.click(cx, "search-toggle-replace");
    assert!(h.context_true(cx, "replaceActive"));
    h.window
        .update(cx, |wb, _, cx| {
            let r = wb.search.as_ref().unwrap().replace.clone();
            r.update(cx, |i, cx| i.set_text("pin", cx));
        })
        .unwrap();
    h.click(cx, "search-preserve-case");
    cx.simulate_keystrokes(h.any, "alt-cmd-enter");
    cx.run_until_parked();
    assert_eq!(
        cx.pending_prompt().map(|p| p.0),
        Some("Replace 3 occurrences across 2 files with 'pin'?".to_string())
    );
    cx.simulate_prompt_answer("Replace");
    cx.run_until_parked();
    // The open editor is edited in its buffer (and left unsaved); others on disk.
    assert_eq!(h.text(cx), "Pin in a haystack, pin again\n");
    assert_eq!(
        std::fs::read_to_string(ws.join("notes.md")).unwrap(),
        "Needle in a haystack, needle again\n"
    );
    assert_eq!(
        std::fs::read_to_string(ws.join("src/main.rs")).unwrap(),
        "fn main() {\n    let pin = 1;\n}\n"
    );
    let notice = h
        .window
        .update(cx, |wb, _, _| wb.search.as_ref()?.notice.clone())
        .unwrap();
    assert_eq!(
        notice.as_deref(),
        Some("Replaced 3 occurrences across 2 files with 'pin'.")
    );
    assert!(results(&h, cx).is_empty());
    // One undo step puts the editor's text back.
    h.window
        .update(cx, |wb, window, cx| wb.focus_active_editor(window, cx))
        .unwrap();
    cx.simulate_keystrokes(h.any, "cmd-z");
    cx.run_until_parked();
    assert_eq!(h.text(cx), "Needle in a haystack, needle again\n");
    assert_eq!(
        nv_shell::search_view::replace_messages(1, 1, "").0,
        "Replace 1 occurrence across 1 file?"
    );
}

#[gpui::test]
fn includes_and_excludes_filter_files(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    search_for(&h, cx, "needle");
    h.click(cx, "search-toggle-details");
    h.window
        .update(cx, |wb, _, cx| {
            let i = wb.search.as_ref().unwrap().include.clone();
            i.update(cx, |i, cx| i.set_text("*.rs", cx));
        })
        .unwrap();
    cx.executor().advance_clock(SEARCH_ON_TYPE_DELAY);
    cx.run_until_parked();
    assert_eq!(results(&h, cx), ["main.rs (1)", "  2: needle"]);
    h.window
        .update(cx, |wb, _, cx| {
            let s = wb.search.as_ref().unwrap();
            let (i, e) = (s.include.clone(), s.exclude.clone());
            i.update(cx, |i, cx| i.set_text("", cx));
            e.update(cx, |i, cx| i.set_text("src", cx));
        })
        .unwrap();
    cx.executor().advance_clock(SEARCH_ON_TYPE_DELAY);
    cx.run_until_parked();
    assert_eq!(summary(&h, cx), Some((2, 1)));
}

/// An open editor outside "files to include", or under an exclude, is not a result, so
/// Replace All leaves it alone too.
#[gpui::test]
fn open_editors_follow_includes_and_excludes(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    std::fs::create_dir_all(ws.join("node_modules")).unwrap();
    std::fs::write(ws.join("node_modules/dep.js"), "needle\n").unwrap();
    h.open(cx, &ws.join("notes.md"));
    h.open(cx, &ws.join("node_modules/dep.js"));
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    search_for(&h, cx, "needle");
    // `search.exclude` has `**/node_modules`.
    assert_eq!(summary(&h, cx), Some((3, 2)));
    h.click(cx, "search-toggle-details");
    set_input(&h, cx, "include", "*.rs");
    cx.executor().advance_clock(SEARCH_ON_TYPE_DELAY);
    cx.run_until_parked();
    assert_eq!(results(&h, cx), ["main.rs (1)", "  2: needle"]);
    set_input(&h, cx, "include", "");
    set_input(&h, cx, "exclude", "*.md");
    cx.executor().advance_clock(SEARCH_ON_TYPE_DELAY);
    cx.run_until_parked();
    assert_eq!(results(&h, cx), ["main.rs (1)", "  2: needle"]);
}

#[gpui::test]
fn the_activity_bar_switches_views_and_hides_the_active_one(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    let view = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| (wb.sidebar_visible, wb.sidebar_view))
            .unwrap()
    };
    h.click(cx, "activity-search");
    assert_eq!(view(&h, cx), (true, SidebarView::Search));
    h.bounds(cx, "search-view").expect("drawn");
    h.click(cx, "activity-search");
    assert_eq!(view(&h, cx), (false, SidebarView::Search));
    h.click(cx, "activity-files");
    assert_eq!(view(&h, cx), (true, SidebarView::Explorer));
    assert!(h.context_true(cx, "foldersViewVisible"));
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    cx.run_until_parked();
    assert_eq!(view(&h, cx), (true, SidebarView::Explorer));
}

fn insert_at_start(h: &Harness, cx: &mut TestAppContext, name: &str, text: &str) {
    let (name, text) = (name.to_string(), text.to_string());
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb
                .documents
                .iter()
                .find(|d| d.file_name() == name)
                .map(|d| d.primary_view().clone())
                .unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |e| e.apply_replacements(&[(0..0, text)]).unwrap())
            });
        })
        .unwrap();
    cx.run_until_parked();
}

fn set_input(h: &Harness, cx: &mut TestAppContext, which: &str, text: &str) {
    let (which, text) = (which.to_string(), text.to_string());
    h.window
        .update(cx, |wb, _, cx| {
            let s = wb.search.as_ref().unwrap();
            let input = match which.as_str() {
                "query" => s.query.clone(),
                "replace" => s.replace.clone(),
                "include" => s.include.clone(),
                _ => s.exclude.clone(),
            };
            input.update(cx, |i, cx| i.set_text(text, cx));
        })
        .unwrap();
}

/// Replace All replaces the results the user saw and confirmed. A query changed since
/// the search (still waiting for its debounce, or still searching) is searched first
/// instead of replacing what it would match unseen.
#[gpui::test]
fn replace_all_replaces_the_shown_results_not_a_changed_query(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    std::fs::write(ws.join("hay.txt"), "needle hay hay hay\n").unwrap();
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    search_for(&h, cx, "needle");
    assert_eq!(summary(&h, cx), Some((4, 3)));
    h.click(cx, "search-toggle-replace");
    set_input(&h, cx, "replace", "X");
    // The query changes to `hay`; Replace All comes before its search.
    set_input(&h, cx, "query", "hay");
    cx.simulate_keystrokes(h.any, "alt-cmd-enter");
    cx.run_until_parked();
    assert_eq!(
        cx.pending_prompt().map(|p| p.0),
        None,
        "nothing to confirm yet"
    );
    assert_eq!(
        std::fs::read_to_string(ws.join("hay.txt")).unwrap(),
        "needle hay hay hay\n"
    );
    // It searched instead: the next Replace All replaces what is shown now.
    assert_eq!(summary(&h, cx), Some((4, 2)));
    cx.simulate_keystrokes(h.any, "alt-cmd-enter");
    cx.run_until_parked();
    assert_eq!(
        cx.pending_prompt().map(|p| p.0),
        Some("Replace 4 occurrences across 2 files with 'X'?".to_string())
    );
    // A search finishing while the question is up does not change what is replaced.
    set_input(&h, cx, "query", "needle");
    cx.executor().advance_clock(SEARCH_ON_TYPE_DELAY);
    cx.run_until_parked();
    cx.simulate_prompt_answer("Replace");
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(ws.join("hay.txt")).unwrap(),
        "needle X X X\n"
    );
    assert_eq!(
        std::fs::read_to_string(ws.join("notes.md")).unwrap(),
        "Needle in a Xstack, needle again\n"
    );
}

/// An open editor edited since the search is searched again before anything is replaced,
/// and edits made while the question is up keep what was not shown.
#[gpui::test]
fn replace_all_after_an_edit_replaces_only_shown_matches(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.open(cx, &ws.join("b.txt"));
    cx.simulate_input(h.any, "needle ");
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    search_for(&h, cx, "needle");
    assert_eq!(summary(&h, cx), Some((4, 3)));
    h.click(cx, "search-toggle-replace");
    set_input(&h, cx, "replace", "pin");
    // Edit the open file: a new match nobody has seen.
    insert_at_start(&h, cx, "b.txt", "needle ");
    cx.simulate_keystrokes(h.any, "alt-cmd-enter");
    cx.run_until_parked();
    assert_eq!(
        cx.pending_prompt().map(|p| p.0),
        None,
        "searched again first"
    );
    assert_eq!(summary(&h, cx), Some((5, 3)));
    cx.simulate_keystrokes(h.any, "alt-cmd-enter");
    cx.run_until_parked();
    assert_eq!(
        cx.pending_prompt().map(|p| p.0),
        Some("Replace 5 occurrences across 3 files with 'pin'?".to_string())
    );
    // Typed while the question is up: moves nothing that was shown, adds one more.
    insert_at_start(&h, cx, "b.txt", "needle ");
    cx.simulate_prompt_answer("Replace");
    cx.run_until_parked();
    let b = h
        .window
        .update(cx, |wb, _, cx| {
            wb.documents
                .iter()
                .find(|d| d.file_name() == "b.txt")
                .map(|d| d.primary_view().read(cx).editor().text())
        })
        .unwrap();
    assert_eq!(b.as_deref(), Some("pin pin needle nothing here\n"));
}

/// With the result limit hit, Replace All replaces only the results shown, and says so
/// when it asks.
#[gpui::test]
fn replace_all_at_the_result_limit_replaces_only_what_is_shown(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    let many = "needle ".repeat(nv_workspace::search::MAX_RESULTS + 5);
    std::fs::write(ws.join("many.txt"), format!("{many}\n")).unwrap();
    std::fs::remove_file(ws.join("notes.md")).unwrap();
    std::fs::remove_file(ws.join("src/main.rs")).unwrap();
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    search_for(&h, cx, "needle");
    let limit_hit = h
        .window
        .update(cx, |wb, _, _| {
            wb.search.as_ref()?.summary.map(|s| s.limit_hit)
        })
        .unwrap();
    assert_eq!(limit_hit, Some(true));
    h.click(cx, "search-toggle-replace");
    set_input(&h, cx, "replace", "x");
    cx.simulate_keystrokes(h.any, "alt-cmd-enter");
    cx.run_until_parked();
    let (question, detail) = cx.pending_prompt().unwrap();
    assert_eq!(
        question,
        format!(
            "Replace {} occurrences across 1 file with 'x'?",
            nv_workspace::search::MAX_RESULTS
        )
    );
    assert!(detail.contains("The result set only contains a subset of all matches."));
    cx.simulate_prompt_answer("Replace");
    cx.run_until_parked();
    let text = std::fs::read_to_string(ws.join("many.txt")).unwrap();
    assert_eq!(text.matches("needle").count(), 5);
    assert_eq!(
        text.matches("x ").count(),
        nv_workspace::search::MAX_RESULTS
    );
}

/// Untitled editors are searched too (VS Code's local results), and their results open
/// and replace in the editor.
#[gpui::test]
fn untitled_editors_are_searched(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-n");
    cx.run_until_parked();
    cx.simulate_input(h.any, "a needle here\n");
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    search_for(&h, cx, "needle");
    assert_eq!(results(&h, cx), ["Untitled-1 (1)", "  1: needle"]);
    h.click(cx, "search-row-1");
    cx.run_until_parked();
    let sel = h
        .window
        .update(cx, |wb, _, cx| {
            let doc = wb.active_document()?;
            Some((
                doc.untitled,
                doc.primary_view()
                    .read(cx)
                    .editor()
                    .selections()
                    .primary()
                    .range(),
            ))
        })
        .unwrap();
    assert_eq!(sel, Some((Some(1), 2..8)));
    h.click(cx, "search-toggle-replace");
    set_input(&h, cx, "replace", "pin");
    cx.simulate_keystrokes(h.any, "alt-cmd-enter");
    cx.run_until_parked();
    cx.simulate_prompt_answer("Replace");
    cx.run_until_parked();
    assert_eq!(h.text(cx), "a pin here\n");
}

/// Results are in VS Code's `comparePaths` order: case-insensitive names, a folder's files
/// before its subfolders.
#[gpui::test]
fn results_sort_like_vs_code_paths(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    std::fs::write(ws.join("C.txt"), "needle\n").unwrap();
    std::fs::write(ws.join("a.txt"), "needle\n").unwrap();
    std::fs::write(ws.join("src/Z.rs"), "needle\n").unwrap();
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    search_for(&h, cx, "needle");
    let files: Vec<String> = results(&h, cx)
        .into_iter()
        .filter(|r| !r.starts_with(' '))
        .collect();
    assert_eq!(
        files,
        [
            "a.txt (1)",
            "C.txt (1)",
            "notes.md (2)",
            "main.rs (1)",
            "Z.rs (1)"
        ]
    );
}

/// The option toggles work before the view was ever shown.
#[gpui::test]
fn search_toggles_work_before_the_view_is_shown(cx: &mut TestAppContext) {
    let h = setup(cx);
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("toggleSearchRegex", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let regex = h
        .window
        .update(cx, |wb, _, _| wb.search.as_ref().map(|s| s.regex))
        .unwrap();
    assert_eq!(regex, Some(true));
}

/// A result whose untitled editor was closed opens nothing, and leaves the next editor to
/// take focus as usual.
#[gpui::test]
fn a_result_of_a_closed_untitled_editor_leaves_focus_alone(cx: &mut TestAppContext) {
    let h = setup(cx);
    let file = h.file("a.txt", "a\n");
    cx.simulate_keystrokes(h.any, "cmd-n");
    cx.run_until_parked();
    cx.simulate_input(h.any, "a needle here\n");
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    search_for(&h, cx, "needle");
    assert_eq!(results(&h, cx), ["Untitled-1 (1)", "  1: needle"]);
    cx.simulate_keystrokes(h.any, "cmd-w");
    cx.run_until_parked();
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    h.click(cx, "search-row-1");
    cx.run_until_parked();
    h.open(cx, &file);
    assert!(h.context_true(cx, "editorTextFocus"));
}

/// A selected result row takes the list's active selection colours only while the results
/// have focus, not while the query input has it (VS Code's tree).
#[gpui::test]
fn results_are_active_only_while_they_have_focus(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    search_for(&h, cx, "needle");
    let active = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, window, _| wb.search_results_focused(window))
            .unwrap()
    };
    assert!(!active(&h, cx), "the query input has focus");
    h.click(cx, "search-row-1");
    cx.run_until_parked();
    assert!(active(&h, cx));
}

/// Files that are not open are rewritten off the UI thread: when the disk has changed,
/// the results are still shown (the UI thread clears them when it applies the outcome).
#[gpui::test]
fn replace_all_writes_files_off_the_ui_thread(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    search_for(&h, cx, "needle");
    h.click(cx, "search-toggle-replace");
    h.window
        .update(cx, |wb, _, cx| {
            let r = wb.search.as_ref().unwrap().replace.clone();
            r.update(cx, |i, cx| i.set_text("pin", cx));
        })
        .unwrap();
    cx.simulate_keystrokes(h.any, "alt-cmd-enter");
    cx.run_until_parked();
    cx.simulate_prompt_answer("Replace");
    let main = ws.join("src/main.rs");
    while std::fs::read_to_string(&main).unwrap().contains("needle") && cx.executor().tick() {}
    assert!(!std::fs::read_to_string(&main).unwrap().contains("needle"));
    assert!(!results(&h, cx).is_empty(), "not applied yet");
    cx.run_until_parked();
    assert!(results(&h, cx).is_empty());
}

/// A file the user may not write is not replaced into by renaming over it: it keeps its text,
/// the error is shown, and the other files are still replaced.
#[gpui::test]
fn replace_all_does_not_get_round_a_read_only_file(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt;
    let h = setup(cx);
    let ws = workspace(&h, cx);
    let locked = ws.join("notes.md");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o444)).unwrap();
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    search_for(&h, cx, "needle");
    h.click(cx, "search-toggle-replace");
    h.window
        .update(cx, |wb, _, cx| {
            let r = wb.search.as_ref().unwrap().replace.clone();
            r.update(cx, |i, cx| i.set_text("pin", cx));
        })
        .unwrap();
    cx.simulate_keystrokes(h.any, "alt-cmd-enter");
    cx.run_until_parked();
    cx.simulate_prompt_answer("Replace");
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(&locked).unwrap(),
        "Needle in a haystack, needle again\n"
    );
    assert_eq!(
        std::fs::read_to_string(ws.join("src/main.rs")).unwrap(),
        "fn main() {\n    let pin = 1;\n}\n"
    );
    let error = h
        .window
        .update(cx, |wb, _, _| wb.search.as_ref()?.error.clone())
        .unwrap();
    assert!(
        error.is_some_and(|e| e.contains("ermission denied")),
        "the refusal is shown"
    );
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o644)).unwrap();
}

/// A search sees the open editors as they were when it started, even if they are edited
/// before its background work runs (the editors' ropes are snapshotted, not read later).
#[gpui::test]
fn a_search_reads_an_editor_as_it_was_when_it_started(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.open(cx, &ws.join("notes.md"));
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    cx.simulate_input(h.any, "needle");
    cx.executor().advance_clock(SEARCH_ON_TYPE_DELAY);
    // Not parked: the search task has not run. Edit the editor now.
    h.window
        .update(cx, |wb, window, cx| {
            wb.focus_active_editor(window, cx);
        })
        .unwrap();
    cx.simulate_input(h.any, "x");
    cx.run_until_parked();
    let rows = results(&h, cx);
    assert!(
        rows.iter().any(|r| r.starts_with("notes.md (2)")),
        "{rows:?}"
    );
}

/// `search.searchOnTypeDebouncePeriod` sets how long typing waits before searching.
#[gpui::test]
fn the_search_on_type_delay_is_a_setting(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    std::fs::create_dir_all(ws.join(".vscode")).unwrap();
    std::fs::write(
        ws.join(".vscode/settings.json"),
        r#"{ "search.searchOnTypeDebouncePeriod": 1000 }"#,
    )
    .unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.reload_workspace_settings(window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    cx.simulate_input(h.any, "needle");
    cx.executor().advance_clock(SEARCH_ON_TYPE_DELAY);
    cx.run_until_parked();
    assert!(results(&h, cx).is_empty(), "300ms is not enough now");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(800));
    cx.run_until_parked();
    assert!(!results(&h, cx).is_empty());
}

#[gpui::test]
fn enter_in_the_replace_input_does_not_search_again(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    search_for(&h, cx, "needle");
    let before = results(&h, cx);
    assert!(!before.is_empty());
    // A change on disk shows only if the search runs again.
    std::fs::write(ws.join("notes.md"), "nothing\n").unwrap();
    h.click(cx, "search-toggle-replace");
    h.window
        .update(cx, |wb, window, cx| {
            let replace = wb.search.as_ref().unwrap().replace.clone();
            window.focus(&gpui::Focusable::focus_handle(&replace, cx), cx);
        })
        .unwrap();
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(results(&h, cx), before, "Enter in Replace is not a search");
    // Enter in the query input still searches.
    h.window
        .update(cx, |wb, window, cx| {
            let q = wb.search.as_ref().unwrap().query.clone();
            window.focus(&gpui::Focusable::focus_handle(&q, cx), cx);
        })
        .unwrap();
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_ne!(results(&h, cx), before);
}

#[gpui::test]
fn switching_folders_searches_the_new_folder(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    search_for(&h, cx, "needle");
    assert_eq!(results(&h, cx).len(), 5);
    let other = h.dir.join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("only.txt"), "one needle\n").unwrap();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(other, window, cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        results(&h, cx),
        ["only.txt (1)", "  1: needle"],
        "the old folder's rows are gone"
    );
}

#[gpui::test]
fn a_click_on_a_row_of_an_edited_editor_searches_again_instead_of_selecting_a_stale_span(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    workspace(&h, cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    search_for(&h, cx, "needle");
    h.click(cx, "search-row-2");
    cx.run_until_parked();
    insert_at_start(&h, cx, "notes.md", "XXXXXXXXXXXXXXXXXXXX ");
    h.click(cx, "search-row-2");
    cx.run_until_parked();
    let rows = results(&h, cx);
    assert_eq!(rows[0], "notes.md (2)");
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb
                .search
                .as_ref()
                .unwrap()
                .results
                .iter()
                .find(|f| f.path.ends_with("notes.md"))
                .map(|f| f.matches[0].text.clone()))
            .unwrap()
            .unwrap(),
        "XXXXXXXXXXXXXXXXXXXX Needle in a haystack, needle again",
        "the results reflect the edited text"
    );
}

/// A file whose path is in the middle of an Explorer move is not written by Replace All
/// (the write could land at the old name, or in a copy the move deletes): it is skipped
/// with a message, the others are replaced.
#[gpui::test]
fn replace_all_skips_a_file_that_is_being_moved(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    search_for(&h, cx, "needle");
    h.click(cx, "search-toggle-replace");
    h.window
        .update(cx, |wb, _, cx| {
            let r = wb.search.as_ref().unwrap().replace.clone();
            r.update(cx, |i, cx| i.set_text("pin", cx));
        })
        .unwrap();
    cx.simulate_keystrokes(h.any, "alt-cmd-enter");
    cx.run_until_parked();
    // The move of src/ begins while the question is up.
    let src = ws.join("src");
    let key = src.canonicalize().unwrap();
    let before = h
        .window
        .update(cx, |wb, _, _| wb.begin_move_for_test(&src, &key))
        .unwrap();
    cx.simulate_prompt_answer("Replace");
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(ws.join("src/main.rs")).unwrap(),
        "fn main() {\n    let needle = 1;\n}\n",
        "the file in the moving folder was not written"
    );
    assert_eq!(
        std::fs::read_to_string(ws.join("notes.md")).unwrap(),
        "pin in a haystack, pin again\n"
    );
    let error = h
        .window
        .update(cx, |wb, _, _| wb.search.as_ref()?.error.clone())
        .unwrap();
    assert_eq!(
        error.as_deref(),
        Some("'main.rs' is being moved, so it was not changed.")
    );
    h.window
        .update(cx, |wb, window, cx| {
            wb.end_move_for_test(&src, &before, window, cx)
        })
        .unwrap();
}

#[gpui::test]
fn replace_all_at_the_result_limit_does_not_report_an_unqualified_success(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    let many = "needle ".repeat(nv_workspace::search::MAX_RESULTS + 5);
    std::fs::write(ws.join("many.txt"), format!("{many}\n")).unwrap();
    std::fs::remove_file(ws.join("notes.md")).unwrap();
    std::fs::remove_file(ws.join("src/main.rs")).unwrap();
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    search_for(&h, cx, "needle");
    h.click(cx, "search-toggle-replace");
    set_input(&h, cx, "replace", "x");
    cx.simulate_keystrokes(h.any, "alt-cmd-enter");
    cx.run_until_parked();
    cx.simulate_prompt_answer("Replace");
    cx.run_until_parked();

    let text = std::fs::read_to_string(ws.join("many.txt")).unwrap();
    assert_eq!(text.matches("needle").count(), 5, "unlisted matches remain");
    let notice = h
        .window
        .update(cx, |wb, _, _| wb.search.as_ref()?.notice.clone())
        .unwrap()
        .expect("a replace notice");
    assert!(
        notice.contains("Replaced 20000 occurrences across 1 file"),
        "states how many occurrences changed: {notice}"
    );
    assert!(
        notice.contains("The result set only contains a subset of all matches"),
        "must not read as a clean full replacement of the file: {notice}"
    );
}
