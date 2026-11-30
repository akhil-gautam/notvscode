//! The history commands: stash, merge, rebase, tags, undo, amend, cherry-pick and branch
//! deletion and renaming, against real repositories (remote deletes against local bare ones).
use crate::support;

use gpui::TestAppContext;
use nv_keymap::ContextKeys;
use nv_shell::git_history::{palette_lists, sanitize_tag_name};
use std::path::Path;
use support::{
    Harness,
    git::{commit_all, git, init_repo, open_folder},
    setup,
};

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn until(
    h: &Harness,
    cx: &mut TestAppContext,
    what: &str,
    f: impl Fn(&Harness, &mut TestAppContext) -> bool,
) {
    for _ in 0..200 {
        cx.run_until_parked();
        if f(h, cx) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    panic!("timed out: {what}");
}

/// The open picker's placeholder and rows: (label, description, separator).
fn picker(h: &Harness, cx: &mut TestAppContext) -> (String, Vec<(String, String, Option<String>)>) {
    h.window
        .update(cx, |wb, _, cx| {
            let p = wb.quick.as_ref().expect("a picker is open").picker.read(cx);
            let rows = p
                .items()
                .iter()
                .map(|i| {
                    (
                        i.label.clone(),
                        i.description.clone().unwrap_or_default(),
                        i.separator.clone(),
                    )
                })
                .collect();
            (p.placeholder(cx).to_string(), rows)
        })
        .unwrap()
}

fn labels(rows: &[(String, String, Option<String>)]) -> Vec<&str> {
    rows.iter().map(|r| r.0.as_str()).collect()
}

fn notes(h: &Harness, cx: &mut TestAppContext) -> Vec<(String, Vec<String>)> {
    h.window
        .update(cx, |wb, _, _| {
            wb.notifications()
                .items()
                .iter()
                .map(|n| {
                    (
                        n.raw_message().to_string(),
                        n.actions()
                            .primary
                            .iter()
                            .map(|a| a.label.clone())
                            .collect(),
                    )
                })
                .collect()
        })
        .unwrap()
}

fn note_messages(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    notes(h, cx).into_iter().map(|n| n.0).collect()
}

fn input_text(h: &Harness, cx: &mut TestAppContext) -> String {
    h.window
        .update(cx, |wb, _, cx| wb.scm_input_text(cx))
        .unwrap()
}

/// Text in the commit input as typing leaves it (a transient value).
fn set_input(h: &Harness, cx: &mut TestAppContext, text: &str) {
    h.window
        .update(cx, |wb, _, cx| {
            wb.scm_input_set_value(text, true, nv_shell::scm_input::SetReason::Other, cx)
        })
        .unwrap();
}

/// `main` with one commit (`a.txt` = "one"), open, with the Source Control view shown.
fn repo(h: &Harness, cx: &mut TestAppContext) {
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_all(&h.dir, "first");
    open_folder(h, cx, &h.dir);
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
}

fn last(dir: &Path) -> String {
    git(dir, &["log", "-1", "--format=%s"]).trim().to_string()
}

fn stash_count(dir: &Path) -> usize {
    git(dir, &["stash", "list"]).lines().count()
}

/// `main` and `topic` both changed `a.txt`: a merge or rebase conflicts.
fn diverge(dir: &Path) {
    git(dir, &["checkout", "-q", "-b", "topic"]);
    std::fs::write(dir.join("a.txt"), "topic\n").unwrap();
    commit_all(dir, "topic change");
    git(dir, &["checkout", "-q", "main"]);
    std::fs::write(dir.join("a.txt"), "main\n").unwrap();
    commit_all(dir, "main change");
}

/// Whether the context key `key` holds in the window's menu context.
fn key_on(h: &Harness, cx: &mut TestAppContext, key: &str) -> bool {
    h.window
        .update(cx, |wb, _, cx| {
            let ctx = wb.menu_context(cx);
            nv_keymap::WhenExpr::parse(key).unwrap().eval(&ctx)
        })
        .unwrap()
}

fn refresh(h: &Harness, cx: &mut TestAppContext) {
    h.window
        .update(cx, |wb, window, cx| wb.refresh_scm(window, cx))
        .unwrap();
    cx.run_until_parked();
}

// ---- stash ----

#[gpui::test]
fn stash_with_no_changes_says_so_for_both_variants(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    run(&h, cx, "git.stash");
    assert_eq!(note_messages(&h, cx), ["There are no changes to stash."]);
    run(&h, cx, "git.stashStaged");
    assert_eq!(
        note_messages(&h, cx),
        [
            "There are no staged changes to stash.",
            "There are no changes to stash."
        ]
    );
    // Something changed but not staged: Stash Staged still has nothing.
    h.file("a.txt", "changed\n");
    refresh(&h, cx);
    run(&h, cx, "git.stashStaged");
    assert_eq!(note_messages(&h, cx).len(), 2, "the same message is one");
    assert!(!h.window.update(cx, |wb, _, _| wb.quick.is_some()).unwrap());
}

#[gpui::test]
fn stash_asks_for_a_message_and_uses_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    h.file("a.txt", "changed\n");
    refresh(&h, cx);
    run(&h, cx, "git.stash");
    let placeholder = h
        .window
        .update(cx, |wb, _, cx| {
            wb.quick
                .as_ref()
                .unwrap()
                .picker
                .read(cx)
                .placeholder(cx)
                .to_string()
        })
        .unwrap();
    assert_eq!(placeholder, "Stash message");
    cx.simulate_input(h.any, "my note");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    until(&h, cx, "the stash", |h, _| stash_count(&h.dir) == 1);
    assert!(git(&h.dir, &["stash", "list"]).contains("my note"));
    assert_eq!(
        std::fs::read_to_string(h.dir.join("a.txt")).unwrap(),
        "one\n"
    );
}

#[gpui::test]
fn an_empty_message_stashes_without_one_and_include_untracked_takes_new_files(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    repo(&h, cx);
    h.file("new.txt", "untracked\n");
    refresh(&h, cx);
    run(&h, cx, "git.stashIncludeUntracked");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    until(&h, cx, "the stash", |h, _| stash_count(&h.dir) == 1);
    assert!(!h.dir.join("new.txt").exists());
    assert!(git(&h.dir, &["stash", "list"]).contains("WIP on main"));
}

#[gpui::test]
fn stashing_before_the_first_commit_explains(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "x\n");
    git(&h.dir, &["add", "a.txt"]);
    open_folder(&h, cx, &h.dir);
    run(&h, cx, "git.stash");
    cx.simulate_keystrokes(h.any, "enter");
    until(&h, cx, "the message", |h, cx| {
        note_messages(h, cx)
            .iter()
            .any(|m| m.starts_with("The repository does not have any commits."))
    });
    assert_eq!(
        note_messages(&h, cx),
        [
            "The repository does not have any commits. Please make an initial commit before creating a stash."
        ]
    );
}

#[gpui::test]
fn unsaved_files_are_asked_about_before_a_stash(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    h.file("a.txt", "changed\n");
    refresh(&h, cx);
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_path(h.dir.join("a.txt"), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_input(h.any, "typed ");
    run(&h, cx, "git.stash");
    let prompt = cx.pending_prompt().expect("the unsaved question");
    assert_eq!(
        prompt.0,
        "The following file has unsaved changes which won't be included in the stash if you proceed: a.txt.\n\nWould you like to save it before stashing?"
    );
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(!h.window.update(cx, |wb, _, _| wb.quick.is_some()).unwrap());
    assert_eq!(stash_count(&h.dir), 0);
}

#[gpui::test]
fn stash_pop_latest_with_no_stashes_says_so(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    run(&h, cx, "git.stashPopLatest");
    run(&h, cx, "git.stashApplyLatest");
    run(&h, cx, "git.stashDropAll");
    assert_eq!(
        note_messages(&h, cx),
        ["There are no stashes in the repository."]
    );
}

#[gpui::test]
fn the_stash_picker_lists_stashes_or_a_no_stashes_row(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    run(&h, cx, "git.stashPop");
    let (placeholder, rows) = picker(&h, cx);
    assert_eq!(placeholder, "Pick a stash to pop");
    assert_eq!(labels(&rows), ["$(info) This repository has no stashes."]);
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert!(!h.window.update(cx, |wb, _, _| wb.quick.is_some()).unwrap());

    h.file("a.txt", "changed\n");
    git(&h.dir, &["stash", "push", "-m", "first note"]);
    h.file("a.txt", "again\n");
    git(&h.dir, &["stash", "push", "-m", "second note"]);
    run(&h, cx, "git.stashApply");
    let (placeholder, rows) = picker(&h, cx);
    assert_eq!(placeholder, "Pick a stash to apply");
    assert_eq!(labels(&rows), ["#0: second note", "#1: first note"]);
    cx.simulate_keystrokes(h.any, "down enter");
    cx.run_until_parked();
    until(&h, cx, "applied", |h, _| {
        std::fs::read_to_string(h.dir.join("a.txt")).unwrap() == "changed\n"
    });
    assert_eq!(stash_count(&h.dir), 2, "apply keeps the stash");

    git(&h.dir, &["checkout", "--", "a.txt"]);
    refresh(&h, cx);
    run(&h, cx, "git.stashPop");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    cx.run_until_parked();
    std::thread::sleep(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    until(&h, cx, "popped", |h, _| stash_count(&h.dir) == 1);
}

#[gpui::test]
fn dropping_stashes_and_undoing_a_merge_commit_ask_first(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    h.file("a.txt", "one more\n");
    git(&h.dir, &["stash", "push", "-m", "keep me"]);
    run(&h, cx, "git.stashDrop");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    let prompt = cx.pending_prompt().expect("the question");
    assert_eq!(
        prompt.0,
        "Are you sure you want to drop the stash: keep me?"
    );
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(stash_count(&h.dir), 1, "nothing dropped on cancel");

    run(&h, cx, "git.stashDrop");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    cx.simulate_prompt_answer("Yes");
    until(&h, cx, "dropped", |h, _| stash_count(&h.dir) == 0);

    // Drop all: the singular and the plural.
    h.file("a.txt", "x1\n");
    git(&h.dir, &["stash", "push", "-m", "s1"]);
    run(&h, cx, "git.stashDropAll");
    assert_eq!(
        cx.pending_prompt().map(|p| p.0).as_deref(),
        Some(
            "Are you sure you want to drop ALL stashes? There is 1 stash that will be subject to pruning, and MAY BE IMPOSSIBLE TO RECOVER."
        )
    );
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    h.file("a.txt", "x2\n");
    git(&h.dir, &["stash", "push", "-m", "s2"]);
    run(&h, cx, "git.stashDropAll");
    assert_eq!(
        cx.pending_prompt().map(|p| p.0).as_deref(),
        Some(
            "Are you sure you want to drop ALL stashes? There are 2 stashes that will be subject to pruning, and MAY BE IMPOSSIBLE TO RECOVER."
        )
    );
    cx.simulate_prompt_answer("Yes");
    until(&h, cx, "cleared", |h, _| stash_count(&h.dir) == 0);

    // A merge commit: the question names the button; cancel undoes nothing.
    git(&h.dir, &["checkout", "-q", "-b", "side"]);
    std::fs::write(h.dir.join("s.txt"), "s\n").unwrap();
    commit_all(&h.dir, "side");
    git(&h.dir, &["checkout", "-q", "main"]);
    std::fs::write(h.dir.join("m.txt"), "m\n").unwrap();
    commit_all(&h.dir, "main two");
    git(&h.dir, &["merge", "-q", "--no-edit", "side"]);
    refresh(&h, cx);
    let head = git(&h.dir, &["rev-parse", "HEAD"]);
    run(&h, cx, "git.undoCommit");
    until(&h, cx, "the question", |_, cx| cx.has_pending_prompt());
    assert_eq!(
        cx.pending_prompt().map(|p| p.0).as_deref(),
        Some("The last commit was a merge commit. Are you sure you want to undo it?")
    );
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(git(&h.dir, &["rev-parse", "HEAD"]), head, "nothing undone");
    run(&h, cx, "git.undoCommit");
    until(&h, cx, "the question", |_, cx| cx.has_pending_prompt());
    cx.simulate_prompt_answer("Undo merge commit");
    until(&h, cx, "undone", |h, _| {
        git(&h.dir, &["rev-parse", "HEAD"]) != head
    });
}

#[gpui::test]
fn a_stash_conflict_shows_the_warning_with_show_changes(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    h.file("a.txt", "stashed\n");
    git(&h.dir, &["stash", "push", "-m", "c"]);
    h.file("a.txt", "committed\n");
    commit_all(&h.dir, "moved on");
    refresh(&h, cx);
    run(&h, cx, "git.stashPopLatest");
    until(&h, cx, "the warning", |h, cx| {
        !note_messages(h, cx).is_empty()
    });
    assert_eq!(
        notes(&h, cx),
        [(
            "There are merge conflicts while applying the stash. Please resolve them before committing your changes."
                .to_string(),
            vec!["Show Changes".to_string()]
        )]
    );
}

// ---- merge and rebase ----

#[gpui::test]
fn merge_picker_lists_branches_and_tags_and_conflicts_warn(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    git(&h.dir, &["tag", "v1"]);
    diverge(&h.dir);
    refresh(&h, cx);
    run(&h, cx, "git.merge");
    let (placeholder, rows) = picker(&h, cx);
    assert_eq!(placeholder, "Select a branch or tag to merge from");
    // The current branch is left out.
    assert_eq!(labels(&rows), ["topic", "v1"]);
    assert_eq!(rows[0].2.as_deref(), Some("branches"));
    assert_eq!(rows[1].2.as_deref(), Some("tags"));
    cx.simulate_keystrokes(h.any, "enter");
    until(&h, cx, "the warning", |h, cx| {
        !note_messages(h, cx).is_empty()
    });
    assert_eq!(
        notes(&h, cx),
        [(
            "There are merge conflicts. Please resolve them before committing your changes."
                .to_string(),
            vec!["Show Changes".to_string()]
        )]
    );
    assert!(key_on(&h, cx, "gitMergeInProgress"));
    run(&h, cx, "git.mergeAbort");
    until(&h, cx, "aborted", |h, cx| {
        !key_on(h, cx, "gitMergeInProgress")
    });
    assert_eq!(
        std::fs::read_to_string(h.dir.join("a.txt")).unwrap(),
        "main\n"
    );
}

#[gpui::test]
fn rebase_picker_puts_the_upstream_first(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    let bare = h.dir.parent().unwrap().join(format!(
        "{}-origin.git",
        h.dir.file_name().unwrap().to_string_lossy()
    ));
    git(
        &h.dir,
        &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()],
    );
    git(&h.dir, &["remote", "add", "origin", bare.to_str().unwrap()]);
    git(&h.dir, &["push", "-q", "-u", "origin", "main"]);
    git(&h.dir, &["checkout", "-q", "-b", "work"]);
    git(&h.dir, &["push", "-q", "-u", "origin", "work"]);
    git(&h.dir, &["checkout", "-q", "-b", "other"]);
    git(&h.dir, &["branch", "-q", "--set-upstream-to=origin/work"]);
    git(&h.dir, &["tag", "v1"]);
    refresh(&h, cx);
    run(&h, cx, "git.rebase");
    let (placeholder, rows) = picker(&h, cx);
    assert_eq!(placeholder, "Select a branch to rebase onto");
    // The upstream first, described "(upstream)"; the current branch and tags are left out.
    assert_eq!(rows[0].0, "origin/work");
    assert_eq!(rows[0].1, "(upstream)");
    let rest: Vec<&str> = labels(&rows)[1..].to_vec();
    assert!(
        !rest.contains(&"other") && !rest.contains(&"v1") && !rest.contains(&"origin/work"),
        "{rest:?}"
    );
    assert!(
        rest.contains(&"main") && rest.contains(&"work") && rest.contains(&"origin/main"),
        "{rest:?}"
    );
    cx.simulate_keystrokes(h.any, "escape");
}

#[gpui::test]
fn rebasing_conflicts_warn_and_abort_restores(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    diverge(&h.dir);
    git(&h.dir, &["checkout", "-q", "topic"]);
    refresh(&h, cx);
    run(&h, cx, "git.rebase");
    cx.simulate_input(h.any, "main");
    cx.simulate_keystrokes(h.any, "enter");
    until(&h, cx, "the warning", |h, cx| {
        !note_messages(h, cx).is_empty()
    });
    assert_eq!(
        note_messages(&h, cx),
        ["There are merge conflicts. Please resolve them before committing your changes."]
    );
    assert!(key_on(&h, cx, "gitRebaseInProgress"));
    run(&h, cx, "git.rebaseAbort");
    until(&h, cx, "aborted", |h, cx| {
        !key_on(h, cx, "gitRebaseInProgress")
    });
    assert_eq!(
        std::fs::read_to_string(h.dir.join("a.txt")).unwrap(),
        "topic\n"
    );
}

// ---- tags ----

#[gpui::test]
fn create_tag_with_a_message_is_annotated_and_without_is_lightweight(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    run(&h, cx, "git.createTag");
    let (placeholder, _) = {
        let p = h
            .window
            .update(cx, |wb, _, cx| {
                wb.quick
                    .as_ref()
                    .unwrap()
                    .picker
                    .read(cx)
                    .placeholder(cx)
                    .to_string()
            })
            .unwrap();
        (p, ())
    };
    assert_eq!(placeholder, "Tag name");
    cx.simulate_input(h.any, "my release");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    let placeholder = h
        .window
        .update(cx, |wb, _, cx| {
            wb.quick
                .as_ref()
                .unwrap()
                .picker
                .read(cx)
                .placeholder(cx)
                .to_string()
        })
        .unwrap();
    assert_eq!(placeholder, "Message");
    cx.simulate_input(h.any, "notes");
    cx.simulate_keystrokes(h.any, "enter");
    until(&h, cx, "annotated", |h, _| {
        git(&h.dir, &["tag"]).contains("my-release")
    });
    assert_eq!(git(&h.dir, &["cat-file", "-t", "my-release"]).trim(), "tag");

    run(&h, cx, "git.createTag");
    cx.simulate_input(h.any, "light");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "enter");
    until(&h, cx, "lightweight", |h, _| {
        git(&h.dir, &["tag"]).contains("light")
    });
    assert_eq!(git(&h.dir, &["cat-file", "-t", "light"]).trim(), "commit");
}

#[test]
fn a_tag_name_loses_what_git_refuses() {
    for (typed, want) in [
        ("v1.0", "v1.0"),
        ("my tag", "my-tag"),
        (".hidden", "-hidden"),
        ("a..b", "a-b"),
        ("a~b^c:d", "a-b-c-d"),
        ("feature/", "feature-"),
        ("x.lock", "x-"),
        ("end.", "end-"),
        ("a\\b*c", "a-b-c"),
    ] {
        assert_eq!(sanitize_tag_name(typed), want, "{typed:?}");
    }
}

#[gpui::test]
fn delete_tag_with_no_tags_shows_the_info_row_and_deletes_a_picked_one(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    run(&h, cx, "git.deleteTag");
    let (placeholder, rows) = picker(&h, cx);
    assert_eq!(placeholder, "Select a tag to delete");
    assert_eq!(labels(&rows), ["$(info) This repository has no tags."]);
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert!(!h.window.update(cx, |wb, _, _| wb.quick.is_some()).unwrap());

    git(&h.dir, &["tag", "v1"]);
    run(&h, cx, "git.deleteTag");
    let (_, rows) = picker(&h, cx);
    assert_eq!(labels(&rows), ["$(tag) v1"]);
    cx.simulate_keystrokes(h.any, "enter");
    until(&h, cx, "deleted", |h, _| {
        git(&h.dir, &["tag"]).trim().is_empty()
    });
}

/// A bare `origin.git` next to the repository, which pushes `main` to it.
fn with_origin(h: &Harness, cx: &mut TestAppContext) -> std::path::PathBuf {
    let bare = h.dir.parent().unwrap().join(format!(
        "{}-origin.git",
        h.dir.file_name().unwrap().to_string_lossy()
    ));
    git(
        &h.dir,
        &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()],
    );
    git(&h.dir, &["remote", "add", "origin", bare.to_str().unwrap()]);
    git(&h.dir, &["push", "-q", "-u", "origin", "main"]);
    refresh(h, cx);
    bare
}

#[gpui::test]
fn remote_tags_and_branches_are_deleted_from_a_local_bare_repository(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    let bare = with_origin(&h, cx);
    run(&h, cx, "git.deleteRemoteTag");
    until(&h, cx, "the tag picker", |h, cx| {
        h.window.update(cx, |wb, _, _| wb.quick.is_some()).unwrap()
    });
    let (placeholder, rows) = picker(&h, cx);
    assert_eq!(placeholder, "Select a remote tag to delete");
    assert_eq!(labels(&rows), ["$(info) Remote \"origin\" has no tags."]);
    cx.simulate_keystrokes(h.any, "escape");

    git(&h.dir, &["tag", "v1"]);
    git(&h.dir, &["push", "-q", "origin", "v1"]);
    git(&h.dir, &["branch", "gone"]);
    git(&h.dir, &["push", "-q", "origin", "gone"]);
    run(&h, cx, "git.deleteRemoteTag");
    until(&h, cx, "the tag picker", |h, cx| {
        h.window.update(cx, |wb, _, _| wb.quick.is_some()).unwrap()
    });
    let (_, rows) = picker(&h, cx);
    assert_eq!(labels(&rows), ["$(tag) v1"]);
    assert!(rows[0].1.starts_with("Remote tag at "), "{rows:?}");
    cx.simulate_keystrokes(h.any, "enter");
    until(&h, cx, "tag deleted", |_, _| {
        git(&bare, &["tag"]).trim().is_empty()
    });

    run(&h, cx, "git.deleteRemoteBranch");
    let (placeholder, rows) = picker(&h, cx);
    assert_eq!(placeholder, "Select a remote branch to delete");
    // origin/main is the current branch's upstream: left out.
    assert_eq!(labels(&rows), ["origin/gone"]);
    cx.simulate_keystrokes(h.any, "enter");
    until(&h, cx, "branch deleted", |_, _| {
        !git(&bare, &["branch"]).contains("gone")
    });
}

/// FW-12 (C3 M-8): reading a remote's tags is `GetRemoteRefs`, a read (GE 428925): no
/// progress, no wait behind a running operation, and no status refresh after it.
#[gpui::test]
fn reading_remote_tags_is_a_read_that_runs_beside_a_fetch(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    with_origin(&h, cx);
    git(&h.dir, &["tag", "v1"]);
    git(&h.dir, &["push", "-q", "origin", "v1"]);
    refresh(&h, cx);
    // An autofetch runs (silent: no progress).
    h.window
        .update(cx, |wb, window, cx| {
            wb.hold_remote_op_for_test(
                Some((nv_shell::git_remote::RemoteKind::Fetch, true)),
                window,
                cx,
            )
        })
        .unwrap();
    let refreshes = h.window.update(cx, |wb, _, _| wb.scm_refreshes()).unwrap();
    run(&h, cx, "git.deleteRemoteTag");
    until(&h, cx, "the tag picker", |h, cx| {
        h.window.update(cx, |wb, _, _| wb.quick.is_some()).unwrap()
    });
    assert_eq!(labels(&picker(&h, cx).1), ["$(tag) v1"]);
    let (progress, after) = h
        .window
        .update(cx, |wb, _, _| (wb.scm_progress_shown(), wb.scm_refreshes()))
        .unwrap();
    assert!(!progress, "no progress for a read");
    assert_eq!(after, refreshes, "no refresh after a read");
    h.window
        .update(cx, |wb, window, cx| {
            wb.hold_remote_op_for_test(None, window, cx)
        })
        .unwrap();
}

/// G2F1 M-5: the `ls-remote` read ends with its window, as the remote operations do.
#[gpui::test]
fn closing_the_window_ends_a_stalled_remote_tag_read(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    with_origin(&h, cx);
    git(
        &h.dir,
        &[
            "config",
            "remote.origin.uploadpack",
            "sleep 30; git upload-pack",
        ],
    );
    // Started without parking: parking would run the stalled read inline.
    let token = h
        .window
        .update(cx, |wb, window, cx| {
            wb.pick_remote_tag_for_test("origin".into(), window, cx);
            wb.scm_window_cancel_token()
        })
        .unwrap();
    assert!(!token.is_cancelled());
    h.window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    let started = std::time::Instant::now();
    cx.run_until_parked();
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "the read ran on after its window closed ({:?})",
        started.elapsed()
    );
    assert!(token.is_cancelled());
}

#[gpui::test]
fn delete_remote_tag_without_remotes_is_an_error(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    run(&h, cx, "git.deleteRemoteTag");
    until(&h, cx, "the error", |h, cx| {
        !note_messages(h, cx).is_empty()
    });
    assert_eq!(
        note_messages(&h, cx),
        ["Your repository has no remotes configured to push to."]
    );
}

// ---- undo and amend ----

#[gpui::test]
fn undo_last_commit_restores_the_message_into_the_commit_box_and_keeps_the_changes(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    repo(&h, cx);
    h.file("b.txt", "b\n");
    commit_all(&h.dir, "add b\n\nwith a body");
    refresh(&h, cx);
    run(&h, cx, "git.undoCommit");
    until(&h, cx, "undone", |h, _| last(&h.dir) == "first");
    cx.run_until_parked();
    assert_eq!(input_text(&h, cx), "add b\n\nwith a body");
    assert!(h.dir.join("b.txt").exists());
    assert_eq!(
        git(&h.dir, &["diff", "--cached", "--name-only"]).trim(),
        "b.txt"
    );
}

#[gpui::test]
fn undo_without_a_commit_warns(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    open_folder(&h, cx, &h.dir);
    run(&h, cx, "git.undoCommit");
    assert_eq!(
        note_messages(&h, cx),
        ["Can't undo because HEAD doesn't point to any commit."]
    );
}

#[gpui::test]
fn amend_keeps_the_message_or_takes_the_commit_box(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    h.file("b.txt", "b\n");
    git(&h.dir, &["add", "b.txt"]);
    refresh(&h, cx);
    // An empty box keeps the message (`--no-edit`) and amends the staged file in.
    run(&h, cx, "git.commitAmend");
    until(&h, cx, "amended", |h, _| {
        git(&h.dir, &["show", "--name-only", "--format="]).contains("b.txt")
    });
    assert_eq!(last(&h.dir), "first");
    assert_eq!(git(&h.dir, &["rev-list", "--count", "HEAD"]).trim(), "1");
    // Text in the box is the new message, and the box empties.
    set_input(&h, cx, "reworded");
    run(&h, cx, "git.commitAmend");
    until(&h, cx, "reworded", |h, _| last(&h.dir) == "reworded");
    assert_eq!(input_text(&h, cx), "");
}

#[gpui::test]
fn amend_staged_leaves_working_tree_changes_and_amend_all_takes_them(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    h.file("a.txt", "edited\n");
    h.file("new.txt", "new\n");
    refresh(&h, cx);
    run(&h, cx, "git.commitStagedAmend");
    cx.run_until_parked();
    std::thread::sleep(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    let files = git(&h.dir, &["show", "--name-only", "--format="]);
    assert!(!files.contains("new.txt"), "{files}");
    assert_eq!(
        git(&h.dir, &["show", "HEAD:a.txt"]),
        "one\n",
        "the edit was not taken"
    );
    run(&h, cx, "git.commitAllAmend");
    until(&h, cx, "amended all", |h, _| {
        let f = git(&h.dir, &["show", "--name-only", "--format="]);
        f.contains("a.txt") && f.contains("new.txt")
    });
    assert_eq!(git(&h.dir, &["rev-list", "--count", "HEAD"]).trim(), "1");
}

// ---- cherry-pick ----

#[gpui::test]
fn cherry_pick_empty_and_conflict_messages(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    git(&h.dir, &["checkout", "-q", "-b", "other"]);
    h.file("c.txt", "c\n");
    commit_all(&h.dir, "add c");
    let c = git(&h.dir, &["rev-parse", "HEAD"]).trim().to_string();
    h.file("a.txt", "other\n");
    commit_all(&h.dir, "change a");
    let a = git(&h.dir, &["rev-parse", "HEAD"]).trim().to_string();
    git(&h.dir, &["checkout", "-q", "main"]);
    refresh(&h, cx);

    run(&h, cx, "git.cherryPick");
    cx.simulate_input(h.any, &c);
    cx.simulate_keystrokes(h.any, "enter");
    until(&h, cx, "picked", |h, _| h.dir.join("c.txt").exists());
    assert!(
        note_messages(&h, cx).is_empty(),
        "a clean pick says nothing"
    );

    run(&h, cx, "git.cherryPick");
    cx.simulate_input(h.any, &c);
    cx.simulate_keystrokes(h.any, "enter");
    until(&h, cx, "the info", |h, cx| !note_messages(h, cx).is_empty());
    assert_eq!(
        note_messages(&h, cx),
        ["The changes are already present in the current branch."]
    );

    h.file("a.txt", "main side\n");
    commit_all(&h.dir, "main change");
    refresh(&h, cx);
    run(&h, cx, "git.cherryPick");
    cx.simulate_input(h.any, &a);
    cx.simulate_keystrokes(h.any, "enter");
    until(&h, cx, "the warning", |h, cx| {
        note_messages(h, cx).len() == 2
    });
    let shown = notes(&h, cx);
    assert_eq!(
        shown[0].0,
        "There were merge conflicts while cherry picking the changes. Resolve the conflicts before committing them."
    );
    assert!(
        shown[0].1.contains(&"Show Changes".to_string()),
        "{shown:?}"
    );
    assert!(key_on(&h, cx, "gitCherryPickInProgress"));
    run(&h, cx, "git.cherryPickAbort");
    until(&h, cx, "aborted", |h, cx| {
        !key_on(h, cx, "gitCherryPickInProgress")
    });
}

// ---- branches ----

#[gpui::test]
fn delete_branch_offers_force_when_not_merged(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    git(&h.dir, &["checkout", "-q", "-b", "wip"]);
    h.file("w.txt", "w\n");
    commit_all(&h.dir, "wip work");
    git(&h.dir, &["checkout", "-q", "main"]);
    git(&h.dir, &["branch", "merged"]);
    refresh(&h, cx);
    run(&h, cx, "git.deleteBranch");
    let (placeholder, rows) = picker(&h, cx);
    assert_eq!(placeholder, "Select a branch to delete");
    // The current branch is not offered.
    let mut names = labels(&rows);
    names.sort();
    assert_eq!(names, ["merged", "wip"]);
    cx.simulate_input(h.any, "merged");
    cx.simulate_keystrokes(h.any, "enter");
    until(&h, cx, "merged deleted", |h, _| {
        !git(&h.dir, &["branch"]).contains("merged")
    });

    run(&h, cx, "git.deleteBranch");
    cx.simulate_keystrokes(h.any, "enter");
    until(&h, cx, "the question", |_, cx| cx.has_pending_prompt());
    assert_eq!(
        cx.pending_prompt().map(|p| p.0).as_deref(),
        Some("The branch \"wip\" is not fully merged. Delete anyway?")
    );
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(git(&h.dir, &["branch"]).contains("wip"));
    run(&h, cx, "git.deleteBranch");
    cx.simulate_keystrokes(h.any, "enter");
    until(&h, cx, "the question", |_, cx| cx.has_pending_prompt());
    cx.simulate_prompt_answer("Delete Branch");
    until(&h, cx, "forced", |h, _| {
        !git(&h.dir, &["branch"]).contains("wip")
    });
}

#[gpui::test]
fn rename_branch_starts_with_the_current_name_and_reports_a_taken_name(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    git(&h.dir, &["branch", "taken"]);
    refresh(&h, cx);
    run(&h, cx, "git.renameBranch");
    until(&h, cx, "the box", |h, cx| {
        h.window.update(cx, |wb, _, _| wb.quick.is_some()).unwrap()
    });
    let query = h
        .window
        .update(cx, |wb, _, cx| {
            wb.quick.as_ref().unwrap().picker.read(cx).query(cx)
        })
        .unwrap();
    assert_eq!(query, "main");
    cx.simulate_input(h.any, "taken");
    cx.simulate_keystrokes(h.any, "enter");
    // This git says "a branch named ... already exists", which the extension's pattern (a
    // capital A) does not code, so the error is the modal "Git: <line>".
    until(&h, cx, "the error", |_, cx| cx.has_pending_prompt());
    let message = cx.pending_prompt().unwrap().0;
    assert!(
        message.starts_with("Git: ") && message.contains("already exists"),
        "{message}"
    );
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    run(&h, cx, "git.renameBranch");
    until(&h, cx, "the box", |h, cx| {
        h.window.update(cx, |wb, _, _| wb.quick.is_some()).unwrap()
    });
    cx.simulate_keystrokes(h.any, "cmd-a backspace");
    cx.simulate_input(h.any, "trunk line");
    cx.simulate_keystrokes(h.any, "enter");
    until(&h, cx, "renamed", |h, _| {
        git(&h.dir, &["rev-parse", "--abbrev-ref", "HEAD"]).trim() == "trunk-line"
    });
}

// ---- keys, palette and menus ----

#[gpui::test]
fn the_in_progress_context_keys_follow_the_repository_state(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    diverge(&h.dir);
    refresh(&h, cx);
    let keys = |cx: &mut TestAppContext| {
        [
            "gitMergeInProgress",
            "gitRebaseInProgress",
            "gitCherryPickInProgress",
        ]
        .map(|k| key_on(&h, cx, k))
    };
    assert_eq!(keys(cx), [false, false, false]);
    let _ = std::process::Command::new("git")
        .args(["merge", "topic"])
        .current_dir(&h.dir)
        .output();
    refresh(&h, cx);
    assert_eq!(keys(cx), [true, false, false]);
    git(&h.dir, &["merge", "--abort"]);
    refresh(&h, cx);
    assert_eq!(keys(cx), [false, false, false]);
}

#[test]
fn the_palette_lists_the_history_commands_with_the_extensions_conditions() {
    let mut ctx = ContextKeys::new();
    ctx.set_bool("config.git.enabled", true);
    ctx.set_bool("git.missing", false);
    ctx.set("gitOpenRepositoryCount", "1");
    for id in [
        "git.stash",
        "git.stashPop",
        "git.merge",
        "git.createTag",
        "git.undoCommit",
        "git.commitAmend",
        "git.cherryPick",
        "git.renameBranch",
        "git.deleteRemoteBranch",
    ] {
        assert!(palette_lists(id, &ctx), "{id}");
    }
    for id in [
        "git.mergeAbort",
        "git.rebaseAbort",
        "git.cherryPickAbort",
        "git.stashStaged",
    ] {
        assert!(!palette_lists(id, &ctx), "{id} needs its key");
    }
    ctx.set_bool("gitMergeInProgress", true);
    ctx.set_bool("gitRebaseInProgress", true);
    ctx.set_bool("gitCherryPickInProgress", true);
    ctx.set_bool("gitVersion2.35", true);
    for id in [
        "git.mergeAbort",
        "git.rebaseAbort",
        "git.cherryPickAbort",
        "git.stashStaged",
    ] {
        assert!(palette_lists(id, &ctx), "{id}");
    }
    ctx.set("gitOpenRepositoryCount", "0");
    assert!(!palette_lists("git.stash", &ctx));
    assert!(!palette_lists("git.clone", &ctx), "not one of these");
}

// ---- the menu rows ----

fn scm_menu(extra: &[(&str, &str)]) -> Vec<nv_widgets::context_menu::Entry> {
    use nv_shell::context_menus::{MENU_ITEMS, SCM_TITLE, build_menu};
    let mut registry = nv_command::Registry::<nv_shell::AppHandler>::new();
    nv_shell::commands::register_workbench_commands(&mut registry);
    let mut keys = ContextKeys::new();
    keys.set("scmProvider", "git");
    keys.set("gitState", "idle");
    for &(k, v) in extra {
        keys.set(k, v);
    }
    build_menu(
        MENU_ITEMS,
        SCM_TITLE,
        &keys,
        &registry,
        &nv_keymap::Keymap::new(),
    )
}

fn submenu(entries: &[nv_widgets::context_menu::Entry], name: &str) -> Vec<String> {
    use nv_widgets::context_menu::Entry;
    entries
        .iter()
        .find_map(|e| match e {
            Entry::Submenu(s) if s.label == name => Some(
                s.entries
                    .iter()
                    .map(|e| match e {
                        Entry::Separator => "|".to_string(),
                        Entry::Item(i) => i.label.to_string(),
                        Entry::Submenu(s) => s.label.to_string(),
                    })
                    .collect(),
            ),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no submenu {name}"))
}

#[test]
fn the_menu_rows_for_stash_tags_and_branch_exist_with_their_groups() {
    let entries = scm_menu(&[("gitVersion2.35", "true")]);
    assert_eq!(
        submenu(&entries, "Stash"),
        [
            "Stash",
            "Stash (Include Untracked)",
            "Stash Staged",
            "|",
            "Apply Latest Stash",
            "Apply Stash...",
            "|",
            "Pop Latest Stash",
            "Pop Stash...",
            "|",
            "Drop Stash...",
            "Drop All Stashes..."
        ]
    );
    // Stash Staged needs git 2.35 (`gitVersion2.35`).
    assert!(!submenu(&scm_menu(&[]), "Stash").contains(&"Stash Staged".to_string()));
    assert_eq!(
        submenu(&entries, "Tags"),
        [
            "Create Tag...",
            "Delete Tag...",
            "Delete Remote Tag...",
            "|",
            "Push Tags"
        ]
    );
    let branch = submenu(&entries, "Branch");
    assert_eq!(
        branch,
        [
            "Merge...",
            "Rebase Branch...",
            "|",
            "Create Branch...",
            "Create Branch From...",
            "|",
            "Rename Branch...",
            "Delete Branch...",
            "Delete Remote Branch...",
            "|",
            "Publish Branch..."
        ]
    );
    assert_eq!(
        submenu(&entries, "Commit"),
        [
            "Commit",
            "Undo Last Commit",
            "Abort Rebase",
            "|",
            "Commit (Amend)",
            "Commit Staged (Amend)",
            "Commit All (Amend)"
        ]
    );
}

// ---- fix round 1 ----

fn git_log_lines(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, _| {
            let hub = wb.output_hub();
            let hub = hub.lock().unwrap();
            hub.get(&nv_output::ChannelId("git".into()))
                .map(|c| c.lines().map(|l| l.text.clone()).collect())
                .unwrap_or_default()
        })
        .unwrap()
}

#[gpui::test]
fn undo_then_commit_writes_the_original_message(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    h.file("b.txt", "b\n");
    commit_all(&h.dir, "add b\n\nwith a body");
    refresh(&h, cx);
    run(&h, cx, "git.undoCommit");
    until(&h, cx, "undone", |h, _| last(&h.dir) == "first");
    cx.run_until_parked();
    assert_eq!(
        input_text(&h, cx),
        "add b\n\nwith a body",
        "the box holds the message as it was"
    );
    run(&h, cx, "git.commit");
    until(&h, cx, "recommitted", |h, _| last(&h.dir) != "first");
    assert_eq!(
        git(&h.dir, &["log", "-1", "--format=%B"]).trim_end(),
        "add b\n\nwith a body"
    );
    assert_eq!(input_text(&h, cx), "", "the box empties");
}

#[gpui::test]
fn an_edit_after_undo_commits_the_edited_text(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    h.file("b.txt", "b\n");
    commit_all(&h.dir, "add b\n\nwith a body");
    refresh(&h, cx);
    run(&h, cx, "git.undoCommit");
    until(&h, cx, "undone", |h, _| last(&h.dir) == "first");
    cx.run_until_parked();
    set_input(&h, cx, "add b  with a body, fixed");
    run(&h, cx, "git.commit");
    until(&h, cx, "recommitted", |h, _| last(&h.dir) != "first");
    assert_eq!(
        git(&h.dir, &["log", "-1", "--format=%B"]).trim_end(),
        "add b  with a body, fixed"
    );
}

#[gpui::test]
fn a_history_operation_shows_progress_and_the_next_one_waits(cx: &mut TestAppContext) {
    use nv_shell::scm_sync::LocalOp;
    let h = setup(cx);
    repo(&h, cx);
    git(&h.dir, &["branch", "topic"]);
    let (progress, op, queued) = h
        .window
        .update(cx, |wb, window, cx| {
            wb.merge_ref("topic".into(), window, cx);
            let first = (wb.scm_progress_shown(), wb.local_op_for_test());
            wb.merge_ref("topic".into(), window, cx);
            (first.0, first.1, wb.queued_git_ops())
        })
        .unwrap();
    assert!(progress, "the Source Control view shows progress");
    assert_eq!(op, Some(LocalOp::History));
    assert_eq!(queued, 1, "the second waits for the first");
    until(&h, cx, "both ran", |h, cx| {
        git_log_lines(h, cx)
            .iter()
            .filter(|l| l.contains("git merge"))
            .count()
            == 2
    });
    h.window
        .update(cx, |wb, _, _| {
            assert_eq!(wb.queued_git_ops(), 0);
            assert_eq!(wb.local_op_for_test(), None);
            assert!(!wb.scm_progress_shown());
        })
        .unwrap();
}

#[gpui::test]
fn the_stash_picker_describes_a_stash_with_its_age_and_branch(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    h.file("a.txt", "changed\n");
    git(&h.dir, &["stash", "push", "-m", "a note"]);
    run(&h, cx, "git.stashApply");
    let (_, rows) = picker(&h, cx);
    assert_eq!(rows[0].1, "now \u{2022} main");
}

#[gpui::test]
fn the_delete_tag_picker_follows_show_reference_details(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("settings.json");
    std::fs::write(&settings, r#"{ "git.showReferenceDetails": false }"#).unwrap();
    let s = settings.clone();
    let h = support::setup_with(cx, move |cx| nv_shell::load_user_settings(cx, s));
    repo(&h, cx);
    h.file("b.txt", "b\n");
    commit_all(&h.dir, "second");
    git(&h.dir, &["tag", "v1"]);
    let short = git(&h.dir, &["rev-parse", "--short=7", "HEAD"]);
    run(&h, cx, "git.deleteTag");
    let (_, rows) = picker(&h, cx);
    assert_eq!(rows[0].1, format!("Tag at {}", short.trim()));
}

#[gpui::test]
fn the_delete_tag_picker_shows_the_date_with_reference_details(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    // A root commit has no details, as in VS Code.
    h.file("b.txt", "b\n");
    commit_all(&h.dir, "second");
    git(&h.dir, &["tag", "v1"]);
    run(&h, cx, "git.deleteTag");
    let (_, rows) = picker(&h, cx);
    assert_eq!(rows[0].1, "now");
}

// ---- chunk 3 re-review 1: the queue across a repository change ----

#[gpui::test]
fn a_queued_operation_never_runs_in_the_next_folder(cx: &mut TestAppContext) {
    use nv_shell::scm_sync::LocalOp;
    let h = setup(cx);
    repo(&h, cx);
    git(&h.dir, &["branch", "topic"]);
    let queued = h
        .window
        .update(cx, |wb, window, cx| {
            wb.hold_local_op_for_test(Some(LocalOp::History), cx);
            wb.merge_ref("topic".into(), window, cx);
            wb.queued_git_ops()
        })
        .unwrap();
    assert_eq!(queued, 1);
    // Another folder: what waited for the first one's repository is gone.
    let other = h.dir.join("other");
    std::fs::create_dir(&other).unwrap();
    init_repo(&other);
    std::fs::write(other.join("f.txt"), "f\n").unwrap();
    commit_all(&other, "other first");
    git(&other, &["branch", "topic"]);
    open_folder(&h, cx, &other);
    cx.run_until_parked();
    h.window
        .update(cx, |wb, _, cx| {
            assert_eq!(wb.queued_git_ops(), 0);
            wb.hold_local_op_for_test(None, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(
        !git_log_lines(&h, cx)
            .iter()
            .any(|l| l.contains("git merge")),
        "{:?}",
        git_log_lines(&h, cx)
    );
}

/// An Undo Last Commit still running when the folder changes does not write the old
/// repository's message into the new one's input.
#[gpui::test]
fn an_undo_that_finishes_after_a_folder_switch_writes_nothing(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    h.file("b.txt", "b\n");
    commit_all(&h.dir, "second\nline two");
    // Started in this folder, finished (when the app next runs) in the other.
    h.window
        .update(cx, |wb, window, cx| {
            wb.undo_last_commit_for_test(window, cx)
        })
        .unwrap();
    let other = h.dir.join("other");
    std::fs::create_dir(&other).unwrap();
    init_repo(&other);
    std::fs::write(other.join("f.txt"), "f\n").unwrap();
    commit_all(&other, "other first");
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_folder(other.clone(), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    h.window
        .update(cx, |wb, _, cx| {
            let input = wb
                .scm
                .view
                .as_ref()
                .map(|v| v.input.read(cx).editor().text());
            assert!(input.as_ref().is_none_or(|t| t.is_empty()), "{input:?}");
        })
        .unwrap();
}

/// F1-M4: a commit still running when the folder changes (a slow pre-commit hook) does
/// not put its repository's template into the new folder's input or history
/// (`commitOperationCleanup` runs for the repository it was started in).
// The scheduler's order is the seed's: seed 2 lands the commit after the other folder's
// repository is shown (the case the guard is for); the others before it.
#[gpui::test(iterations = 8)]
fn a_commit_that_finishes_after_a_folder_switch_leaves_the_new_input_alone(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    repo(&h, cx);
    h.file(".git/msg-template", "A template\n");
    git(&h.dir, &["config", "commit.template", ".git/msg-template"]);
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
    h.file("b.txt", "b\n");
    git(&h.dir, &["add", "b.txt"]);
    run(&h, cx, "git.refresh");
    let other = h.dir.join("other");
    std::fs::create_dir(&other).unwrap();
    init_repo(&other);
    std::fs::write(other.join("f.txt"), "f\n").unwrap();
    commit_all(&other, "other first");
    // Started in this folder, finished (when the app next runs) in the other.
    h.window
        .update(cx, |wb, window, cx| {
            wb.scm_input_set_value("A message", true, nv_shell::scm_input::SetReason::Other, cx);
            assert_eq!(wb.scm_input_text(cx), "A message");
            wb.commit_scm(window, cx);
            assert_eq!(
                wb.local_op_for_test(),
                Some(nv_shell::scm_sync::LocalOp::Commit),
                "the commit runs"
            );
            wb.open_folder(other.clone(), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    until(&h, cx, "the commit in the first folder", |h, _| {
        last(&h.dir) == "A message"
    });
    until(&h, cx, "the other repository", |_, cx| {
        h.window
            .update(cx, |wb, _, _| {
                wb.scm
                    .repository()
                    .is_some_and(|r| r.root().ends_with("other"))
            })
            .unwrap()
    });
    cx.run_until_parked();
    h.window
        .update(cx, |wb, _, cx| {
            assert_eq!(wb.scm_input_text(cx), "", "the other folder's input");
            let history: Vec<String> = wb
                .scm_input_history()
                .map(|h| h.nav.entries().map(str::to_string).collect())
                .unwrap_or_default();
            assert!(
                !history.iter().any(|e| e.contains("A ")),
                "the other folder's history: {history:?}"
            );
        })
        .unwrap();
}

/// F2-m5: the same as the seeded test, without the scheduler: the cleanup of a commit
/// started in folder A (an older generation) runs while folder B is shown.
#[gpui::test]
fn a_stale_commit_cleanup_leaves_the_shown_input_and_history_alone(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
    let started = h
        .window
        .update(cx, |wb, _, _| wb.scm_generation_for_test())
        .unwrap();
    let other = h.dir.join("other");
    std::fs::create_dir(&other).unwrap();
    init_repo(&other);
    std::fs::write(other.join("f.txt"), "f\n").unwrap();
    commit_all(&other, "other first");
    open_folder(&h, cx, &other);
    until(&h, cx, "the other repository", |_, cx| {
        h.window
            .update(cx, |wb, _, _| {
                wb.scm
                    .repository()
                    .is_some_and(|r| r.root().ends_with("other"))
            })
            .unwrap()
    });
    let history = |cx: &mut TestAppContext| -> Vec<String> {
        h.window
            .update(cx, |wb, _, _| {
                wb.scm_input_history()
                    .map(|h| h.nav.entries().map(str::to_string).collect())
                    .unwrap_or_default()
            })
            .unwrap()
    };
    h.window
        .update(cx, |wb, _, cx| {
            wb.scm_input_set_value("B draft", true, nv_shell::scm_input::SetReason::Other, cx)
        })
        .unwrap();
    let before = history(cx);
    h.window
        .update(cx, |wb, window, cx| {
            assert_ne!(wb.scm_generation_for_test(), started);
            wb.commit_cleanup_for_test(started, Some("A template".into()), window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(input_text(&h, cx), "B draft", "B's input");
    assert_eq!(history(cx), before, "B's history");
}

#[gpui::test]
fn entries_that_start_nothing_do_not_stall_the_queue(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    git(&h.dir, &["branch", "topic"]);
    h.window
        .update(cx, |wb, window, cx| {
            wb.merge_ref("topic".into(), window, cx);
            wb.merge_ref("topic".into(), window, cx);
            wb.merge_ref("topic".into(), window, cx);
            assert_eq!(wb.queued_git_ops(), 2);
            // The repository goes while they wait (without the folder change that would clear them).
            wb.scm.status = nv_shell::scm::ScmStatus::NoFolder;
        })
        .unwrap();
    cx.run_until_parked();
    h.window
        .update(cx, |wb, _, _| {
            assert_eq!(wb.queued_git_ops(), 0, "none is left waiting");
            assert_eq!(wb.local_op_for_test(), None);
        })
        .unwrap();
}
