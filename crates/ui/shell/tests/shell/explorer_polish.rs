//! Explorer polish: compact folders, the sort orders, the confirmation and copy-path
//! settings, and file decorations for Git and problems.
use crate::support;

use gpui::TestAppContext;
use nv_shell::tab_decorations::Badge;
use std::path::{Path, PathBuf};
use support::Harness;
use support::fake::{setup as fake_setup, until};
use support::git::{commit_all, init_repo, open_folder};

fn set_settings(h: &Harness, cx: &mut TestAppContext, json: &str) {
    h.window
        .update(cx, |wb, window, cx| {
            wb.settings.set_user(Some(json)).unwrap();
            wb.apply_settings(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn open_dir(h: &Harness, cx: &mut TestAppContext, dir: &Path) {
    let dir = dir.to_path_buf();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn reveal(h: &Harness, cx: &mut TestAppContext, path: PathBuf) {
    h.window
        .update(cx, |wb, window, cx| wb.reveal_in_explorer(path, window, cx))
        .unwrap();
    cx.run_until_parked();
}

/// The visible rows' names, `/` after folders.
fn names(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, _| {
            wb.explorer
                .as_ref()
                .unwrap()
                .tree
                .rows()
                .iter()
                .map(|r| {
                    let slash = if r.kind == nv_workspace::EntryKind::Dir {
                        "/"
                    } else {
                        ""
                    };
                    format!("{}{}", r.name, slash)
                })
                .collect()
        })
        .unwrap()
}

fn selected(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    h.window
        .update(cx, |wb, _, _| {
            let e = wb.explorer.as_ref()?;
            let sel = e.tree.selected()?;
            Some(sel.strip_prefix(e.tree.root()).ok()?.display().to_string())
        })
        .unwrap()
}

fn nested(h: &Harness) -> PathBuf {
    let ws = h.dir.join("ws");
    std::fs::create_dir_all(ws.join("a/b/c")).unwrap();
    std::fs::create_dir_all(ws.join("x/y")).unwrap();
    std::fs::write(ws.join("a/b/c/f.txt"), "f").unwrap();
    std::fs::write(ws.join("x/g.txt"), "g").unwrap();
    std::fs::write(ws.join("x/y/h.txt"), "h").unwrap();
    ws
}

#[gpui::test]
fn a_chain_of_single_folders_is_one_row(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let ws = nested(&h);
    open_dir(&h, cx, &ws);
    reveal(&h, cx, ws.join("a/b/c/f.txt"));
    assert_eq!(names(&h, cx), ["a/b/c/", "f.txt", "x/"]);
}

#[gpui::test]
fn a_folder_with_a_file_is_not_compressed(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let ws = nested(&h);
    open_dir(&h, cx, &ws);
    reveal(&h, cx, ws.join("x/y/h.txt"));
    assert_eq!(names(&h, cx), ["a/", "x/", "y/", "h.txt", "g.txt"]);
}

#[gpui::test]
fn clicking_a_part_selects_that_folder_and_toggles_the_chain(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let ws = nested(&h);
    open_dir(&h, cx, &ws);
    reveal(&h, cx, ws.join("a/b/c/f.txt"));
    h.click(cx, "explorer-part-0-1");
    assert_eq!(selected(&h, cx).as_deref(), Some("a/b"));
    // The chain's last folder closed with the click.
    assert_eq!(names(&h, cx), ["a/b/c/", "x/"]);
    h.click(cx, "explorer-part-0-0");
    assert_eq!(selected(&h, cx).as_deref(), Some("a"));
    assert_eq!(names(&h, cx), ["a/b/c/", "f.txt", "x/"]);
}

#[gpui::test]
fn compact_folders_off_shows_every_folder(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let ws = nested(&h);
    open_dir(&h, cx, &ws);
    reveal(&h, cx, ws.join("a/b/c/f.txt"));
    set_settings(&h, cx, r#"{"explorer.compactFolders": false}"#);
    assert_eq!(names(&h, cx), ["a/", "b/", "c/", "f.txt", "x/"]);
    set_settings(&h, cx, "{}");
    assert_eq!(names(&h, cx), ["a/b/c/", "f.txt", "x/"]);
}

fn sorted_dir(h: &Harness) -> PathBuf {
    let ws = h.dir.join("ws");
    std::fs::create_dir_all(ws.join("dir")).unwrap();
    for (name, age) in [("old.txt", 300), ("mid.rs", 200), ("new.md", 100)] {
        let f = std::fs::File::create(ws.join(name)).unwrap();
        f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(age))
            .unwrap();
    }
    ws
}

#[gpui::test]
fn the_sort_order_setting_reorders_the_loaded_folders(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let ws = sorted_dir(&h);
    open_dir(&h, cx, &ws);
    assert_eq!(names(&h, cx), ["dir/", "mid.rs", "new.md", "old.txt"]);
    set_settings(&h, cx, r#"{"explorer.sortOrder": "type"}"#);
    assert_eq!(names(&h, cx), ["dir/", "new.md", "mid.rs", "old.txt"]);
    set_settings(&h, cx, r#"{"explorer.sortOrder": "filesFirst"}"#);
    assert_eq!(names(&h, cx), ["mid.rs", "new.md", "old.txt", "dir/"]);
    set_settings(&h, cx, r#"{"explorer.sortOrderReverse": true}"#);
    assert_eq!(names(&h, cx), ["old.txt", "new.md", "mid.rs", "dir/"]);
}

#[gpui::test]
fn sorting_by_modified_reads_the_times_and_puts_the_newest_first(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let ws = sorted_dir(&h);
    open_dir(&h, cx, &ws);
    set_settings(&h, cx, r#"{"explorer.sortOrder": "modified"}"#);
    // The listing was read again with the times.
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(50));
    cx.run_until_parked();
    assert_eq!(names(&h, cx), ["dir/", "new.md", "mid.rs", "old.txt"]);
}

#[gpui::test]
fn confirm_delete_off_spares_the_trash_the_question_only(cx: &mut TestAppContext) {
    use nv_shell::explorer_ops::delete_needs_confirmation as asks;
    assert!(asks(true, false, true));
    assert!(!asks(true, false, false));
    // A permanent delete and unsaved changes ask whatever the setting says.
    assert!(asks(false, false, false));
    assert!(asks(true, true, false));

    let h = support::setup(cx);
    let ws = nested(&h);
    open_dir(&h, cx, &ws);
    set_settings(&h, cx, r#"{"explorer.confirmDelete": false}"#);
    h.window
        .update(cx, |wb, _, _| {
            let e = wb.explorer.as_mut().unwrap();
            let p = e.tree.root().join("x");
            e.tree.select(&p);
        })
        .unwrap();
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    cx.simulate_keystrokes(h.any, "alt-cmd-backspace");
    assert_eq!(
        cx.pending_prompt().map(|p| p.0),
        Some("Are you sure you want to permanently delete 'x' and its contents?".to_string())
    );
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(ws.join("x").exists());
}

#[gpui::test]
fn confirm_drag_and_drop_off_moves_without_asking(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let ws = h.dir.join("ws");
    std::fs::create_dir_all(ws.join("docs")).unwrap();
    std::fs::write(ws.join("b.txt"), "b").unwrap();
    open_dir(&h, cx, &ws);
    set_settings(&h, cx, r#"{"explorer.confirmDragAndDrop": false}"#);
    h.bounds(cx, "explorer");
    let from = h.bounds(cx, "explorer-row-1").unwrap();
    let to = h.bounds(cx, "explorer-row-0").unwrap();
    let vcx = &mut gpui::VisualTestContext::from_window(h.any, cx);
    let none = gpui::Modifiers::none();
    vcx.simulate_mouse_down(from.center(), gpui::MouseButton::Left, none);
    vcx.simulate_mouse_move(to.center(), Some(gpui::MouseButton::Left), none);
    vcx.simulate_mouse_move(to.center(), Some(gpui::MouseButton::Left), none);
    vcx.simulate_mouse_up(to.center(), gpui::MouseButton::Left, none);
    cx.run_until_parked();
    assert!(cx.pending_prompt().is_none());
    assert!(ws.join("docs/b.txt").is_file() && !ws.join("b.txt").exists());
}

fn clipboard(cx: &mut TestAppContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|c| c.text())
}

#[gpui::test]
fn the_copy_path_separators_follow_the_settings(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let ws = nested(&h);
    open_dir(&h, cx, &ws);
    reveal(&h, cx, ws.join("x/y/h.txt"));
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    let run = |h: &Harness, cx: &mut TestAppContext, id: &'static str| {
        h.window
            .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
            .unwrap();
        cx.run_until_parked();
    };
    run(&h, cx, "copyRelativeFilePath");
    assert_eq!(clipboard(cx).as_deref(), Some("x/y/h.txt"));
    set_settings(
        &h,
        cx,
        r#"{"explorer.copyRelativePathSeparator": "\\", "explorer.copyPathSeparator": "\\"}"#,
    );
    run(&h, cx, "copyRelativeFilePath");
    assert_eq!(clipboard(cx).as_deref(), Some("x\\y\\h.txt"));
    run(&h, cx, "copyFilePath");
    let abs = clipboard(cx).unwrap();
    assert!(!abs.contains('/') && abs.ends_with("x\\y\\h.txt"), "{abs}");
}

// Decorations.

/// A repository with `a.rs`, `t.rs` and `sub/x.rs`, `sub/y.rs` committed, open with the
/// Explorer shown (rows: `sub/`, `a.rs`, `t.rs`).
fn repo(cx: &mut TestAppContext) -> Harness {
    let h = fake_setup(cx, &[]);
    init_repo(&h.dir);
    for (f, text) in [
        ("a.rs", "ok\n"),
        ("t.rs", "tracked\n"),
        ("sub/x.rs", "ok\n"),
        ("sub/y.rs", "ok\n"),
    ] {
        std::fs::create_dir_all(h.dir.join(f).parent().unwrap()).unwrap();
        h.file(f, text);
    }
    commit_all(&h.dir, "first");
    open_folder(&h, cx, &h.dir);
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    h
}

fn refresh(h: &Harness, cx: &mut TestAppContext, changes: usize) {
    h.window
        .update(cx, |wb, window, cx| wb.refresh_scm(window, cx))
        .unwrap();
    until(cx, "the repository's status", |cx| {
        h.window
            .update(cx, |wb, _, _| {
                wb.scm.state().is_some_and(|s| {
                    s.index.len() + s.working_tree.len() + s.merge.len() == changes
                })
            })
            .unwrap()
    });
}

fn deco(
    h: &Harness,
    cx: &mut TestAppContext,
    rel: &str,
) -> Option<nv_shell::tab_decorations::TabDecoration> {
    let p = h.dir.join(rel);
    h.window
        .update(cx, |wb, _, _| wb.explorer_row_decoration(&p))
        .unwrap()
}

#[gpui::test]
fn a_modified_file_has_its_letter_and_colour(cx: &mut TestAppContext) {
    let h = repo(cx);
    h.file("a.rs", "changed\n");
    refresh(&h, cx, 1);
    let d = deco(&h, cx, "a.rs").unwrap();
    assert_eq!(d.badge, Some(Badge::Text("M".into())));
    assert_eq!(d.color, Some("gitDecoration.modifiedResourceForeground"));
    // The row draws a badge; a clean file has none.
    assert!(h.bounds(cx, "explorer-badge-1").is_some());
    assert!(h.bounds(cx, "explorer-badge-2").is_none());
    assert_eq!(deco(&h, cx, "t.rs"), None);
}

#[gpui::test]
fn a_folder_shows_a_dot_for_changes_below_it(cx: &mut TestAppContext) {
    let h = repo(cx);
    h.file("sub/x.rs", "changed\n");
    refresh(&h, cx, 1);
    let d = deco(&h, cx, "sub").unwrap();
    assert_eq!(d.badge, Some(Badge::Icon("circle-filled")));
    assert_eq!(d.tooltip.as_deref(), Some("Contains emphasized items"));
    assert_eq!(d.color, Some("gitDecoration.modifiedResourceForeground"));
    assert!(h.bounds(cx, "explorer-badge-0").is_some());
}

#[gpui::test]
fn a_deleted_file_does_not_bubble_up(cx: &mut TestAppContext) {
    let h = repo(cx);
    std::fs::remove_file(h.dir.join("sub/y.rs")).unwrap();
    refresh(&h, cx, 1);
    assert_eq!(deco(&h, cx, "sub"), None);
    let d = deco(&h, cx, "sub/y.rs").unwrap();
    assert_eq!(d.badge, Some(Badge::Text("D".into())));
    assert!(d.strikethrough);
}

#[gpui::test]
fn errors_count_on_the_file_and_bubble_to_the_folder(cx: &mut TestAppContext) {
    let h = repo(cx);
    let p = h.file("sub/x.rs", "error\n");
    h.open(&mut *cx, &p);
    until(cx, "diagnostics", |cx| {
        support::fake::counts(&h, cx).total() == 1
    });
    refresh(&h, cx, 1);
    let d = deco(&h, cx, "sub/x.rs").unwrap();
    assert_eq!(d.badge, Some(Badge::Text("1, M".into())));
    assert_eq!(d.color, Some("list.errorForeground"));
    let folder = deco(&h, cx, "sub").unwrap();
    assert_eq!(folder.badge, Some(Badge::Icon("circle-filled")));
    assert_eq!(folder.color, Some("list.errorForeground"));
    // The problems clear: the file keeps its Git letter only.
    support::fake::set_text(&h, cx, "fine\n");
    until(cx, "the diagnostics to clear", |cx| {
        support::fake::counts(&h, cx).total() == 0
    });
    let d = deco(&h, cx, "sub/x.rs").unwrap();
    assert_eq!(d.badge, Some(Badge::Text("M".into())));
}

#[gpui::test]
fn the_badges_setting_hides_the_badge_and_keeps_the_decoration(cx: &mut TestAppContext) {
    let h = repo(cx);
    h.file("a.rs", "changed\n");
    refresh(&h, cx, 1);
    assert!(h.bounds(cx, "explorer-badge-1").is_some());
    set_settings(&h, cx, r#"{"explorer.decorations.badges": false}"#);
    assert!(h.bounds(cx, "explorer-badge-1").is_none());
    assert!(deco(&h, cx, "a.rs").is_some());
}

#[gpui::test]
fn decorations_are_rebuilt_only_when_their_inputs_change(cx: &mut TestAppContext) {
    let h = repo(cx);
    h.file("a.rs", "changed\n");
    refresh(&h, cx, 1);
    let rebuilds = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.explorer_decoration_rebuilds())
            .unwrap()
    };
    deco(&h, cx, "a.rs");
    let before = rebuilds(&h, cx);
    // Frames and repeated lookups take what is cached.
    for _ in 0..5 {
        h.bounds(cx, "explorer-row-1");
        deco(&h, cx, "a.rs");
        deco(&h, cx, "sub");
    }
    assert_eq!(rebuilds(&h, cx), before);
    // A new change in the repository makes one rebuild.
    h.file("t.rs", "changed\n");
    refresh(&h, cx, 2);
    deco(&h, cx, "a.rs");
    h.bounds(cx, "explorer-row-1");
    assert_eq!(rebuilds(&h, cx), before + 1);
    assert!(deco(&h, cx, "t.rs").is_some());
}

/// One click on a collapsed compact folder opens the whole chain (`autoExpandCompressedChildren`),
/// loading each level, not one level per click.
#[gpui::test]
fn clicking_a_collapsed_chain_row_expands_the_whole_chain(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let ws = nested(&h);
    open_dir(&h, cx, &ws);
    assert_eq!(names(&h, cx), ["a/", "x/"]);
    h.click(cx, "explorer-row-0");
    support::fake::until(cx, "the chain", |cx| {
        names(&h, cx) == ["a/b/c/", "f.txt", "x/"]
    });
}
