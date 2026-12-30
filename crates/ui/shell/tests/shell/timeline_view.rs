//! The Timeline view and the git provider behind it: a file's history in pages, the entries
//! above the commits, the diff an item opens, and the states the pane says.
use crate::support;
use gpui::TestAppContext;
use nv_scm::timeline::{LogEntry, ShortStat};
use nv_shell::git_timeline::{
    Item, ItemKind, Settings, commit_page, first_page_extras, limit, max_entries, relative_times,
};
use support::{
    Harness,
    fake::until,
    git::{commit_all, git, init_repo, open_folder},
    setup,
};

fn entry(n: u32) -> LogEntry {
    LogEntry {
        hash: format!("{n:040x}"),
        author_name: format!("Author {n}"),
        author_email: format!("a{n}@example.com"),
        author_date: 1_000 + i64::from(n),
        commit_date: 2_000 + i64::from(n),
        parents: vec![],
        refs: String::new(),
        message: format!("subject {n}\n\nbody {n}"),
        short_stat: Some(ShortStat {
            files: 1,
            insertions: 2,
            deletions: 1,
        }),
    }
}

const EMPTY: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

// ---- the provider (pure) ----

#[test]
fn paging_asks_for_one_more_and_returns_the_cursor_of_the_extra() {
    let s = Settings {
        page_size: Some(3),
        ..Settings::default()
    };
    assert_eq!(max_entries(limit(&s, 0.)), 4);
    let full: Vec<_> = (1..=4).map(entry).collect();
    let page = commit_page(full.clone(), Some(4), EMPTY, &s, 0);
    assert_eq!(page.items.len(), 3, "the extra one is dropped");
    assert_eq!(page.cursor.as_deref(), Some(full[3].hash.as_str()));
    // A short page is the last one.
    let page = commit_page(full[..3].to_vec(), Some(4), EMPTY, &s, 0);
    assert_eq!(page.items.len(), 3);
    assert_eq!(page.cursor, None);
    assert_eq!(commit_page(vec![], Some(4), EMPTY, &s, 0).cursor, None);
}

#[test]
fn an_item_is_the_first_line_and_keeps_the_whole_message() {
    let page = commit_page(vec![entry(1)], Some(51), EMPTY, &Settings::default(), 0);
    let item = &page.items[0];
    assert_eq!(item.label, "subject 1");
    assert_eq!(item.message, "subject 1\n\nbody 1");
    assert_eq!(item.id, entry(1).hash);
    assert_eq!(item.kind.context_value(), "git:file:commit");
    assert!(
        item.tooltip.contains("Author 1 <a1@example.com>"),
        "{}",
        item.tooltip
    );
    assert!(
        item.tooltip
            .contains("1 file changed, 2 insertions(+), 1 deletion(-)")
    );
}

#[test]
fn date_authored_vs_committed() {
    let committed = commit_page(vec![entry(1)], None, EMPTY, &Settings::default(), 0);
    assert_eq!(committed.items[0].timestamp_ms, 2_001_000);
    let authored = commit_page(
        vec![entry(1)],
        None,
        EMPTY,
        &Settings {
            authored: true,
            ..Settings::default()
        },
        0,
    );
    assert_eq!(authored.items[0].timestamp_ms, 1_001_000);
}

#[test]
fn description_is_the_author_only_when_enabled() {
    let on = commit_page(vec![entry(1)], None, EMPTY, &Settings::default(), 0);
    assert_eq!(on.items[0].description, "Author 1");
    let off = commit_page(
        vec![entry(1)],
        None,
        EMPTY,
        &Settings {
            show_author: false,
            ..Settings::default()
        },
        0,
    );
    assert_eq!(off.items[0].description, "");
}

#[test]
fn the_open_comparison_parent_of_the_last_entry_is_the_empty_tree() {
    let page = commit_page(
        vec![entry(2), entry(1)],
        None,
        EMPTY,
        &Settings::default(),
        0,
    );
    assert_eq!(page.items[0].previous_ref, entry(1).hash);
    assert_eq!(page.items[1].previous_ref, EMPTY);
    let title = page.items[0].open_diff_title("a.txt");
    assert_eq!(
        title,
        format!(
            "a.txt ({}) \u{2194} a.txt ({})",
            &entry(1).hash[..8],
            &entry(2).hash[..8]
        )
    );
}

#[test]
fn page_size_null_uses_the_viewport() {
    let s = Settings {
        page_size: None,
        ..Settings::default()
    };
    // 22px rows: 880px is 40 rows, one more when paging on scroll.
    assert_eq!(limit(&s, 880.), 41);
    let off = Settings {
        page_on_scroll: false,
        ..s
    };
    assert_eq!(limit(&off, 880.), 39);
    assert_eq!(limit(&s, 100.), 20, "at least 20");
    assert_eq!(limit(&Settings::default(), 880.), 50);
}

#[test]
fn the_first_page_prepends_staged_and_uncommitted_when_enabled() {
    let s = Settings {
        show_uncommitted: true,
        ..Settings::default()
    };
    let extras = first_page_extras(Some("Index Modified"), Some("Modified"), &s, 5_000, 9_000);
    let names: Vec<_> = extras
        .iter()
        .map(|i| (i.label.as_str(), i.id.as_str(), i.kind))
        .collect();
    assert_eq!(
        names,
        [
            ("Uncommitted Changes", "", ItemKind::Uncommitted),
            ("Staged Changes", "~", ItemKind::Staged)
        ]
    );
    // The staged entry is compared with HEAD; the uncommitted one with the index, or HEAD.
    assert_eq!(extras[1].previous_ref, "HEAD");
    assert_eq!(extras[0].previous_ref, "~");
    assert_eq!(extras[1].timestamp_ms, 5_000, "the last operation's time");
    assert_eq!(extras[1].open_diff_title("a.txt"), "a.txt (Index)");
    assert_eq!(extras[0].open_diff_title("a.txt"), "a.txt (Working Tree)");
    // Off by default: no uncommitted entry; none without a status.
    let only_staged = first_page_extras(
        Some("Index Modified"),
        Some("Modified"),
        &Settings::default(),
        0,
        0,
    );
    assert_eq!(only_staged.len(), 1);
    assert!(first_page_extras(None, None, &s, 0, 0).is_empty());
    let lone = first_page_extras(None, Some("Modified"), &s, 0, 0);
    assert_eq!(lone[0].previous_ref, "HEAD");
}

#[test]
fn a_row_with_the_same_time_as_the_one_above_hides_it() {
    let mut items: Vec<Item> = (1..=3)
        .map(|n| {
            commit_page(vec![entry(n)], None, EMPTY, &Settings::default(), 0)
                .items
                .remove(0)
        })
        .collect();
    for (i, item) in items.iter_mut().enumerate() {
        item.timestamp_ms = if i < 2 {
            100_000_000
        } else {
            (100_000 - 4 * 3_600) * 1_000
        };
    }
    let now = 100_000;
    let times = relative_times(&items, now);
    assert!(!times[0].1);
    assert!(times[1].1, "the same words as the row above");
    assert!(!times[2].1);
    assert_eq!(times[2].0, "4 hrs");
}

// ---- the pane ----

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn items(h: &Harness, cx: &mut TestAppContext) -> Vec<Item> {
    h.window.update(cx, |wb, _, _| wb.timeline_items()).unwrap()
}

fn labels(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    items(h, cx).into_iter().map(|i| i.label).collect()
}

fn message(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    h.window
        .update(cx, |wb, _, _| wb.timeline_message_text())
        .unwrap()
}

/// The active diff tab's title and its panes' texts.
fn diff(h: &Harness, cx: &mut TestAppContext) -> Option<(String, String, String)> {
    h.window
        .update(cx, |wb, _, cx| {
            let doc = wb.active_document()?;
            let d = doc.diff.as_ref()?.editor.read(cx);
            Some((
                doc.file_name(),
                d.original.read(cx).editor().text(),
                d.modified.read(cx).editor().text(),
            ))
        })
        .unwrap()
}

fn set_settings(h: &Harness, cx: &mut TestAppContext, json: &str) {
    h.window
        .update(cx, |wb, window, cx| {
            wb.settings.set_user(Some(json)).unwrap();
            wb.apply_settings(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
}

/// A repository with `a.txt` (three commits) and `b.txt` (one), open, a.txt shown, and the
/// Timeline pane open and loaded.
fn open_timeline(cx: &mut TestAppContext) -> Harness {
    let h = collapsed_timeline(cx);
    run(&h, cx, "timeline.focus");
    until(cx, "the timeline", |cx| items(&h, cx).len() == 3);
    h
}

/// The same repository with a.txt shown and the Timeline pane still collapsed.
fn collapsed_timeline(cx: &mut TestAppContext) -> Harness {
    let h = setup(cx);
    init_repo(&h.dir);
    for n in 1..=3 {
        h.file("a.txt", &format!("version {n}\n"));
        commit_all(&h.dir, &format!("change a {n}"));
    }
    h.file("b.txt", "bee\n");
    commit_all(&h.dir, "add b");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    h
}

#[gpui::test]
fn clicking_the_collapsed_header_expands_the_pane_and_loads_it(cx: &mut TestAppContext) {
    let h = collapsed_timeline(cx);
    assert!(items(&h, cx).is_empty());
    h.click(cx, "timeline-header");
    until(cx, "the timeline", |cx| items(&h, cx).len() == 3);
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.timeline_pane_open())
            .unwrap()
    );
}

#[gpui::test]
fn the_timeline_lists_the_files_commits_newest_first(cx: &mut TestAppContext) {
    let h = open_timeline(cx);
    assert_eq!(labels(&h, cx), ["change a 3", "change a 2", "change a 1"]);
    assert_eq!(message(&h, cx), None);
    h.assert_row_fills(
        cx,
        "timeline-row-0",
        "timeline-body",
        nv_shell::layout::LIST_ROW_INSET,
    );
    assert!(h.bounds(cx, "timeline-row-0").is_some());
    assert!(
        h.bounds(cx, "timeline-description-0").is_some(),
        "the author shows"
    );
}

#[gpui::test]
fn the_relative_times_are_built_once_not_per_drawn_row(cx: &mut TestAppContext) {
    let h = open_timeline(cx);
    let builds = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.timeline_time_builds())
            .unwrap()
    };
    let before = builds(cx);
    assert!(before >= 1, "the first frame builds them");
    for _ in 0..5 {
        h.window.update(cx, |_, w, _| w.refresh()).unwrap();
        cx.run_until_parked();
    }
    assert_eq!(
        builds(cx),
        before,
        "five more frames of three rows rebuild nothing"
    );
    // The minute moving on rebuilds them once.
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(61));
    h.window.update(cx, |_, w, _| w.refresh()).unwrap();
    cx.run_until_parked();
    assert!(builds(cx) <= before + 1);
}

#[gpui::test]
fn focus_on_timeline_view_is_in_the_palette_without_a_provider(cx: &mut TestAppContext) {
    // 1.143.0's Timeline view descriptor (`nKo`, WB 19364594) has no `when` (1.141.0's had
    // `timelineHasProvider`), so its focus command is listed with or without one.
    let h = open_timeline(cx);
    let listed = |h: &Harness, cx: &mut TestAppContext, id: &str| {
        nv_shell::palette_commands::when_holds(id, &h.context(cx))
    };
    assert_eq!(nv_shell::palette_commands::when_of("timeline.focus"), None);
    assert!(listed(&h, cx, "timeline.focus"));
    set_settings(&h, cx, r#"{"git.enabled": false}"#);
    assert!(listed(&h, cx, "timeline.focus"));
    // The Outline's row has no clause either: always listed.
    assert_eq!(nv_shell::palette_commands::when_of("outline.focus"), None);
}

#[gpui::test]
fn the_timeline_follows_the_active_editor_and_pin_stops_it(cx: &mut TestAppContext) {
    let h = open_timeline(cx);
    h.open(cx, &h.dir.join("b.txt"));
    until(cx, "b's timeline", |cx| labels(&h, cx) == ["add b"]);
    // Pin the current timeline (b): the next editor does not change it.
    run(&h, cx, "timeline.toggleFollowActiveEditor");
    assert!(
        !h.window
            .update(cx, |wb, _, _| wb.timeline_following())
            .unwrap()
    );
    h.open(cx, &h.dir.join("a.txt"));
    cx.run_until_parked();
    assert_eq!(labels(&h, cx), ["add b"]);
    assert_eq!(
        h.window.update(cx, |wb, _, _| wb.timeline_file()).unwrap(),
        Some(h.dir.join("b.txt"))
    );
    // Unpinned, it follows again.
    run(&h, cx, "timeline.toggleFollowActiveEditor");
    until(cx, "a's timeline again", |cx| labels(&h, cx).len() == 3);
}

#[gpui::test]
fn clicking_an_item_opens_the_diff_of_that_commit_against_its_parent(cx: &mut TestAppContext) {
    let h = open_timeline(cx);
    let shown = items(&h, cx);
    h.click(cx, "timeline-row-1");
    until(cx, "the diff tab", |cx| diff(&h, cx).is_some());
    let expected = format!(
        "a.txt ({}) \u{2194} a.txt ({})",
        &shown[2].reference[..8],
        &shown[1].reference[..8]
    );
    let (title, left, right) = diff(&h, cx).unwrap();
    assert_eq!(title, expected);
    assert_eq!(
        (left.as_str(), right.as_str()),
        ("version 1\n", "version 2\n")
    );
    // The oldest commit is compared with the empty tree: nothing on the left.
    h.click(cx, "timeline-row-2");
    until(cx, "the first commit's diff", |cx| {
        diff(&h, cx).is_some_and(|(_, l, r)| l.trim().is_empty() && r == "version 1\n")
    });
}

#[gpui::test]
fn page_on_scroll_loads_the_next_page_at_the_end(cx: &mut TestAppContext) {
    let h = open_timeline(cx);
    let before = h
        .window
        .update(cx, |wb, _, _| wb.timeline_requests().len())
        .unwrap();
    set_settings(&h, cx, r#"{"timeline.pageSize": 2}"#);
    // The first page is two items (asked as three); drawing its last row asks for the next.
    until(cx, "the first page", |cx| {
        h.window
            .update(cx, |wb, _, _| wb.timeline_requests().len() > before)
            .unwrap()
    });
    h.bounds(cx, "timeline-row-1");
    until(cx, "the second page", |cx| items(&h, cx).len() == 3);
    let asked = h
        .window
        .update(cx, |wb, _, _| wb.timeline_requests())
        .unwrap();
    assert_eq!(
        &asked[before..],
        [3, 3],
        "one more than the page size, twice"
    );
    assert!(
        !h.window
            .update(cx, |wb, _, _| wb.timeline_has_more())
            .unwrap()
    );
    assert_eq!(labels(&h, cx), ["change a 3", "change a 2", "change a 1"]);
}

#[gpui::test]
fn without_page_on_scroll_a_load_more_row_pages(cx: &mut TestAppContext) {
    let h = open_timeline(cx);
    set_settings(
        &h,
        cx,
        r#"{"timeline.pageSize": 2, "timeline.pageOnScroll": false}"#,
    );
    until(cx, "a page of two", |cx| items(&h, cx).len() == 2);
    h.bounds(cx, "timeline-row-1");
    cx.run_until_parked();
    assert_eq!(items(&h, cx).len(), 2, "nothing loads by itself");
    h.click(cx, "timeline-row-2");
    until(cx, "the next page", |cx| items(&h, cx).len() == 3);
}

#[gpui::test]
fn copy_commit_hash_and_message(cx: &mut TestAppContext) {
    let h = open_timeline(cx);
    let shown = items(&h, cx);
    h.click(cx, "timeline-row-1");
    run(&h, cx, "git.timeline.copyCommitId");
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()),
        Some(shown[1].reference.clone())
    );
    run(&h, cx, "git.timeline.copyCommitMessage");
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()),
        Some("change a 2".to_string())
    );
}

#[gpui::test]
fn select_for_compare_then_compare_with_selected_opens_a_diff_of_the_two_commits(
    cx: &mut TestAppContext,
) {
    let h = open_timeline(cx);
    let shown = items(&h, cx);
    h.click(cx, "timeline-row-2");
    run(&h, cx, "git.timeline.selectForCompare");
    assert!(h.context_true(cx, "git.timeline.selectedForCompare"));
    h.click(cx, "timeline-row-0");
    run(&h, cx, "git.timeline.compareWithSelected");
    let expected = format!(
        "a.txt ({}) \u{2194} a.txt ({})",
        &shown[2].reference[..8],
        &shown[0].reference[..8]
    );
    until(cx, "the compare tab", |cx| {
        diff(&h, cx).is_some_and(|d| d.0 == expected)
    });
    let (_, left, right) = diff(&h, cx).unwrap();
    assert_eq!(
        (left.as_str(), right.as_str()),
        ("version 1\n", "version 3\n")
    );
}

#[gpui::test]
fn the_states_use_the_exact_strings(cx: &mut TestAppContext) {
    // No editor.
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "x\n");
    commit_all(&h.dir, "first");
    open_folder(&h, cx, &h.dir);
    run(&h, cx, "timeline.focus");
    assert_eq!(
        message(&h, cx).as_deref(),
        Some("The active editor cannot provide timeline information.")
    );
    // A file outside any repository, with one open: no information.
    let outside = tempfile::tempdir().unwrap();
    let f = outside.path().join("o.txt");
    std::fs::write(&f, "o\n").unwrap();
    h.open(cx, &f);
    until(cx, "the answer", |cx| {
        message(&h, cx).as_deref() == Some("No timeline information was provided.")
    });
    // Loading, while the log is read.
    h.open(cx, &h.dir.join("a.txt"));
    until(cx, "a's commits", |cx| items(&h, cx).len() == 1);
    assert_eq!(message(&h, cx), None);
    // Without a repository: Source Control has not been configured.
    let h2 = setup(cx);
    h2.file("n.txt", "n\n");
    open_folder(&h2, cx, &h2.dir);
    h2.open(cx, &h2.dir.join("n.txt"));
    run(&h2, cx, "timeline.focus");
    assert_eq!(
        message(&h2, cx).as_deref(),
        Some("No timeline information was provided. Source Control has not been configured.")
    );
}

#[gpui::test]
fn a_reply_for_an_older_active_file_is_dropped(cx: &mut TestAppContext) {
    let h = open_timeline(cx);
    // Two switches in one turn: the first request's answer must not land.
    let (a, b) = (h.dir.join("a.txt"), h.dir.join("b.txt"));
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_path_with(b.clone(), nv_workspace::OpenMode::Pinned, window, cx);
            wb.open_path_with(a.clone(), nv_workspace::OpenMode::Pinned, window, cx);
        })
        .unwrap();
    until(cx, "a's timeline", |cx| labels(&h, cx).len() == 3);
    cx.run_until_parked();
    assert_eq!(labels(&h, cx), ["change a 3", "change a 2", "change a 1"]);
}

#[gpui::test]
fn refresh_after_a_commit_shows_the_new_entry(cx: &mut TestAppContext) {
    let h = open_timeline(cx);
    h.file("a.txt", "version 4\n");
    commit_all(&h.dir, "change a 4");
    run(&h, cx, "git.refresh");
    until(cx, "the new commit", |cx| {
        labels(&h, cx).first().is_some_and(|l| l == "change a 4")
    });
    assert_eq!(labels(&h, cx).len(), 4);
}

#[gpui::test]
fn staged_changes_show_above_the_commits_and_uncommitted_when_enabled(cx: &mut TestAppContext) {
    let h = open_timeline(cx);
    h.file("a.txt", "staged\n");
    git(&h.dir, &["add", "a.txt"]);
    run(&h, cx, "git.refresh");
    until(cx, "the staged entry", |cx| {
        labels(&h, cx)
            .first()
            .is_some_and(|l| l == "Staged Changes")
    });
    h.file("a.txt", "working\n");
    set_settings(&h, cx, r#"{"git.timeline.showUncommitted": true}"#);
    run(&h, cx, "git.refresh");
    until(cx, "the uncommitted entry", |cx| {
        labels(&h, cx)
            .first()
            .is_some_and(|l| l == "Uncommitted Changes")
    });
    assert_eq!(&labels(&h, cx)[1], "Staged Changes");
}

#[gpui::test]
fn open_timeline_pins_the_pane_to_the_explorer_file(cx: &mut TestAppContext) {
    // From a collapsed pane: `setUri` opens the view (WB 18568031).
    let h = collapsed_timeline(cx);
    assert!(
        !h.window
            .update(cx, |wb, _, _| wb.timeline_pane_open())
            .unwrap()
    );
    let b = h.dir.join("b.txt");
    h.window
        .update(cx, |wb, window, cx| {
            wb.timeline_open_for(b.clone(), window, cx)
        })
        .unwrap();
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.timeline_pane_open())
            .unwrap()
    );
    until(cx, "b's timeline", |cx| labels(&h, cx) == ["add b"]);
    assert!(
        !h.window
            .update(cx, |wb, _, _| wb.timeline_following())
            .unwrap()
    );
}

#[test]
fn the_explorer_context_menu_has_open_timeline_for_files_only() {
    use nv_keymap::{ContextKeys, Keymap};
    use nv_shell::context_menus::{EXPLORER_CONTEXT, MENU_ITEMS, build_menu};
    use nv_widgets::context_menu::Entry;
    let rows = |folder: bool, provider: bool| {
        let mut k = ContextKeys::new();
        k.set_bool("explorerResourceIsFolder", folder);
        k.set_bool("isFileSystemResource", true);
        k.set_bool("explorerResourceIsRoot", false);
        k.set_bool("timelineHasProvider", provider);
        let mut r = nv_command::Registry::new();
        nv_shell::commands::register_workbench_commands(&mut r);
        build_menu(MENU_ITEMS, EXPLORER_CONTEXT, &k, &r, &Keymap::new())
            .into_iter()
            .filter_map(|e| match e {
                Entry::Item(i) => Some(i.label.to_string()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert!(rows(false, true).contains(&"Open Timeline".to_string()));
    assert!(!rows(true, true).contains(&"Open Timeline".to_string()));
    // No timeline provider (WB 19365472: `... && timelineHasProvider`).
    assert!(!rows(false, false).contains(&"Open Timeline".to_string()));
}

#[gpui::test]
fn the_item_menu_has_the_bundle_rows(cx: &mut TestAppContext) {
    use nv_keymap::{ContextKeys, Keymap};
    use nv_shell::context_menus::{MENU_ITEMS, TIMELINE_ITEM_CONTEXT, build_menu};
    use nv_widgets::context_menu::Entry;
    let _ = cx;
    let rows = |value: &str, selected: bool| {
        let mut k = ContextKeys::new();
        k.set("timelineItem", value);
        k.set_bool("git.timeline.selectedForCompare", selected);
        let mut r = nv_command::Registry::new();
        nv_shell::commands::register_workbench_commands(&mut r);
        build_menu(MENU_ITEMS, TIMELINE_ITEM_CONTEXT, &k, &r, &Keymap::new())
            .into_iter()
            .map(|e| match e {
                Entry::Item(i) => i.label.to_string(),
                _ => "|".to_string(),
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        rows("git:file:commit", false),
        [
            "Open Changes",
            "Open Commit",
            "|",
            "Select for Compare",
            "|",
            "Copy Commit Hash",
            "Copy Commit Message"
        ]
    );
    assert_eq!(
        rows("git:file:commit", true),
        [
            "Open Changes",
            "Open Commit",
            "|",
            "Compare with Selected",
            "Select for Compare",
            "|",
            "Copy Commit Hash",
            "Copy Commit Message"
        ]
    );
    assert_eq!(
        rows("git:file:index", false),
        ["Open Changes", "|", "Select for Compare"]
    );
}
