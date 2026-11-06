//! Stash, merge, rebase, tags, undo, amend, cherry-pick and branch operations, against real
//! repositories in temp folders (remote deletes against a local bare repository).
mod support;

use nv_process::CancelToken;
use nv_scm::{CherryPickOutcome, GitErrorCode, Progress, Repository, ScmError};
use support::{TestRepo, origin_and_repo};

fn repo_of(t: &TestRepo) -> Repository {
    Repository::discover(&t.root)
        .unwrap()
        .expect("a repository")
}

/// A repository with one commit `a.txt` = "one".
fn base() -> (TestRepo, Repository) {
    let t = TestRepo::new();
    t.write("a.txt", "one\n");
    t.commit_all("first");
    let r = repo_of(&t);
    (t, r)
}

fn progress<R>(f: impl FnOnce(&mut Progress) -> R) -> R {
    f(&mut Progress {
        cancel: CancelToken::new(),
        on_line: &mut |_| {},
    })
}

/// `main` and `topic` both changed `a.txt` line 1: merging or rebasing conflicts.
fn diverged(t: &TestRepo) {
    t.git(&["checkout", "-q", "-b", "topic"]);
    t.write("a.txt", "topic\n");
    t.commit_all("topic change");
    t.git(&["checkout", "-q", "main"]);
    t.write("a.txt", "main\n");
    t.commit_all("main change");
}

// ---- stash ----

#[test]
fn stash_push_and_pop_round_trip() {
    let (t, r) = base();
    t.write("a.txt", "changed\n");
    t.write("new.txt", "untracked\n");
    r.stash(None, false, false).unwrap();
    assert_eq!(
        std::fs::read_to_string(t.root.join("a.txt")).unwrap(),
        "one\n"
    );
    assert!(
        t.root.join("new.txt").exists(),
        "untracked stays without -u"
    );
    r.stash_pop(None, false).unwrap();
    assert_eq!(
        std::fs::read_to_string(t.root.join("a.txt")).unwrap(),
        "changed\n"
    );
    assert!(r.stash_list().unwrap().is_empty());

    r.stash(None, true, false).unwrap();
    assert!(
        !t.root.join("new.txt").exists(),
        "-u takes the untracked file"
    );
    r.stash_apply(Some(0), false).unwrap();
    assert!(t.root.join("new.txt").exists());
    assert_eq!(r.stash_list().unwrap().len(), 1, "apply keeps the stash");
}

#[test]
fn stash_staged_only_leaves_the_working_tree_change() {
    let (t, r) = base();
    t.write("b.txt", "second\n");
    t.commit_all("second");
    t.write("a.txt", "staged\n");
    t.git(&["add", "a.txt"]);
    t.write("b.txt", "second, edited\n");
    r.stash(Some("only index"), false, true).unwrap();
    assert_eq!(
        std::fs::read_to_string(t.root.join("a.txt")).unwrap(),
        "one\n"
    );
    assert_eq!(
        std::fs::read_to_string(t.root.join("b.txt")).unwrap(),
        "second, edited\n",
        "the unstaged edit stays"
    );
    assert_eq!(r.stash_list().unwrap()[0].description, "only index");
}

#[test]
fn stash_list_parses_nul_separated_records_and_descriptions() {
    let (t, r) = base();
    t.write("a.txt", "one more\n");
    r.stash(Some("first note"), false, false).unwrap();
    t.write("a.txt", "another\n");
    r.stash(None, false, false).unwrap();
    let list = r.stash_list().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].index, 0);
    assert_eq!(list[0].branch_name, "main");
    assert!(list[0].description.starts_with("WIP ("), "{:?}", list[0]);
    assert_eq!(list[1].index, 1);
    assert_eq!(list[1].description, "first note");
    assert_eq!(
        list[1].parents.len(),
        2,
        "a stash commit has the index commit as parent"
    );
    assert_eq!(list[0].hash.len(), 40);
    assert!(list[0].commit_time >= list[1].commit_time);
}

/// Git 2.x answers "No local changes to save" with exit code 0, so there is no error to code
/// (the extension's catch block never runs); the command checks the status first.
#[test]
fn stash_with_nothing_to_stash_makes_no_stash() {
    let (_t, r) = base();
    r.stash(None, false, false).unwrap();
    assert!(r.stash_list().unwrap().is_empty());
}

/// Popping with no stash fails with git's own words ("No stash entries found."), which the
/// extension's `No stash found` pattern does not match; the code is `None` as in VS Code.
#[test]
fn pop_apply_and_drop_a_missing_stash_fail_with_gits_message() {
    let (_t, r) = base();
    for err in [
        r.stash_pop(None, false).unwrap_err(),
        r.stash_apply(Some(3), false).unwrap_err(),
        r.stash_drop(0).unwrap_err(),
    ] {
        assert!(matches!(err, ScmError::Git { .. }), "{err}");
        assert_eq!(err.code(), None, "{err}");
    }
}

#[test]
fn pop_with_a_conflict_is_stash_conflict() {
    let (t, r) = base();
    t.write("a.txt", "stashed\n");
    r.stash(None, false, false).unwrap();
    t.write("a.txt", "committed\n");
    t.commit_all("moved on");
    let err = r.stash_pop(None, false).unwrap_err();
    assert_eq!(err.code(), Some(GitErrorCode::StashConflict), "{err}");
    assert_eq!(
        r.stash_list().unwrap().len(),
        1,
        "a conflicted pop keeps the stash"
    );
}

#[test]
fn stash_drop_and_drop_all() {
    let (t, r) = base();
    for n in 0..3 {
        t.write("a.txt", &format!("v{n}\n"));
        r.stash(Some(&format!("s{n}")), false, false).unwrap();
    }
    assert_eq!(r.stash_list().unwrap().len(), 3);
    r.stash_drop(1).unwrap();
    let left: Vec<String> = r
        .stash_list()
        .unwrap()
        .into_iter()
        .map(|s| s.description)
        .collect();
    assert_eq!(left, ["s2", "s0"]);
    r.stash_drop_all().unwrap();
    assert!(r.stash_list().unwrap().is_empty());
}

// ---- merge and rebase ----

#[test]
fn merge_fast_forwards_and_conflicts_report_the_code() {
    let (t, r) = base();
    t.git(&["checkout", "-q", "-b", "ahead"]);
    t.write("b.txt", "b\n");
    t.commit_all("ahead");
    t.git(&["checkout", "-q", "main"]);
    r.merge("ahead").unwrap();
    assert!(t.root.join("b.txt").exists(), "fast-forwarded");

    diverged(&t);
    let err = r.merge("topic").unwrap_err();
    assert_eq!(err.code(), Some(GitErrorCode::Conflict), "{err}");
    assert!(r.state().unwrap().merge_in_progress);
}

#[test]
fn merge_abort_restores_the_tree() {
    let (t, r) = base();
    diverged(&t);
    let _ = r.merge("topic").unwrap_err();
    r.merge_abort().unwrap();
    assert_eq!(
        std::fs::read_to_string(t.root.join("a.txt")).unwrap(),
        "main\n"
    );
    assert!(!r.state().unwrap().merge_in_progress);
}

#[test]
fn rebase_onto_and_abort() {
    let (t, r) = base();
    t.git(&["checkout", "-q", "-b", "topic"]);
    t.write("t.txt", "t\n");
    t.commit_all("topic");
    t.git(&["checkout", "-q", "main"]);
    t.write("m.txt", "m\n");
    t.commit_all("main moved");
    t.git(&["checkout", "-q", "topic"]);
    r.rebase("main").unwrap();
    assert!(t.root.join("m.txt").exists() && t.root.join("t.txt").exists());

    // A conflicting one is the code, and aborts.
    t.git(&["checkout", "-q", "main"]);
    t.git(&["branch", "-q", "-D", "topic"]);
    diverged(&t);
    t.git(&["checkout", "-q", "topic"]);
    let err = r.rebase("main").unwrap_err();
    assert_eq!(err.code(), Some(GitErrorCode::Conflict), "{err}");
    assert!(r.state().unwrap().rebase_in_progress);
    r.rebase_abort().unwrap();
    assert!(!r.state().unwrap().rebase_in_progress);
    assert_eq!(
        std::fs::read_to_string(t.root.join("a.txt")).unwrap(),
        "topic\n"
    );
}

#[test]
fn rebase_continue_does_not_open_an_editor() {
    let (t, r) = base();
    diverged(&t);
    t.git(&["checkout", "-q", "topic"]);
    let _ = r.rebase("main").unwrap_err();
    t.write("a.txt", "resolved\n");
    t.git(&["add", "a.txt"]);
    // An editor that fails would stop the continue: GIT_EDITOR=true must win.
    t.git(&["config", "core.editor", "false"]);
    r.rebase_continue().unwrap();
    assert!(!r.state().unwrap().rebase_in_progress);
    assert_eq!(
        std::fs::read_to_string(t.root.join("a.txt")).unwrap(),
        "resolved\n"
    );
}

// ---- tags ----

#[test]
fn tags_create_lightweight_annotated_and_delete() {
    let (t, r) = base();
    r.create_tag("light", None, None).unwrap();
    r.create_tag("noted", Some("a message"), None).unwrap();
    r.create_tag("empty-message", Some(""), None).unwrap();
    assert_eq!(t.git(&["cat-file", "-t", "light"]).trim(), "commit");
    assert_eq!(t.git(&["cat-file", "-t", "noted"]).trim(), "tag");
    assert_eq!(t.git(&["cat-file", "-t", "empty-message"]).trim(), "commit");
    let mut tags = r.tags().unwrap();
    tags.sort();
    assert_eq!(tags, ["empty-message", "light", "noted"]);
    r.delete_tag("light").unwrap();
    assert!(!r.tags().unwrap().contains(&"light".to_string()));
    // At a given commit.
    let first = t.git(&["rev-parse", "HEAD"]).trim().to_string();
    t.write("b.txt", "b\n");
    t.commit_all("second");
    r.create_tag("old", None, Some(&first)).unwrap();
    assert_eq!(t.git(&["rev-parse", "old"]).trim(), first);
    assert!(
        r.create_tag("--force", None, None).is_err(),
        "an option is not a name"
    );
}

// ---- undo and amend ----

#[test]
fn undo_last_commit_keeps_changes_and_returns_the_message() {
    let (t, r) = base();
    t.write("b.txt", "b\n");
    t.commit_all("second\n\nbody line");
    let out = r.undo_last_commit().unwrap();
    assert_eq!(out.message, "second\n\nbody line");
    assert!(!out.was_merge);
    assert_eq!(t.git(&["log", "--format=%s"]).trim(), "first");
    // `reset --soft`: the undone change stays staged.
    assert_eq!(t.git(&["diff", "--cached", "--name-only"]).trim(), "b.txt");
    assert!(t.root.join("b.txt").exists());
}

#[test]
fn undo_on_the_first_commit_unsets_head() {
    let (t, r) = base();
    let out = r.undo_last_commit().unwrap();
    assert_eq!(out.message, "first");
    assert!(r.head().unwrap().commit.is_none(), "HEAD has no commit");
    assert!(
        t.git(&["diff", "--cached", "--name-only"])
            .trim()
            .is_empty(),
        "everything is unstaged"
    );
    assert!(t.root.join("a.txt").exists());
    // And now there is nothing to undo.
    let err = r.undo_last_commit().unwrap_err();
    assert_eq!(
        err.to_string(),
        "Can't undo because HEAD doesn't point to any commit."
    );
}

#[test]
fn undo_reports_a_merge_commit() {
    let (t, r) = base();
    t.git(&["checkout", "-q", "-b", "side"]);
    t.write("s.txt", "s\n");
    t.commit_all("side");
    t.git(&["checkout", "-q", "main"]);
    t.write("m.txt", "m\n");
    t.commit_all("main");
    t.git(&["merge", "-q", "--no-edit", "side"]);
    assert!(r.is_last_commit_merge().unwrap());
    let out = r.undo_last_commit().unwrap();
    assert!(out.was_merge);
    assert!(
        out.message.starts_with("Merge branch 'side'"),
        "{:?}",
        out.message
    );
    assert!(!r.is_last_commit_merge().unwrap());
}

#[test]
fn amend_changes_the_message_and_no_edit_keeps_it() {
    let (t, r) = base();
    r.amend(Some("reworded"), false, false, true).unwrap();
    assert_eq!(t.git(&["log", "-1", "--format=%s"]).trim(), "reworded");
    t.write("b.txt", "b\n");
    t.git(&["add", "b.txt"]);
    r.amend(None, false, false, true).unwrap();
    assert_eq!(t.git(&["log", "-1", "--format=%s"]).trim(), "reworded");
    assert_eq!(
        t.git(&["rev-list", "--count", "HEAD"]).trim(),
        "1",
        "amended, not added"
    );
    assert!(
        t.git(&["show", "--name-only", "--format="])
            .contains("b.txt")
    );
    r.amend(Some("signed"), true, false, true).unwrap();
    assert!(
        t.git(&["log", "-1", "--format=%B"])
            .contains("Signed-off-by: Test")
    );
}

#[test]
fn amend_no_verify_skips_the_commit_hooks() {
    let (t, r) = base();
    let hooks = t.root.join("hooks");
    std::fs::create_dir(&hooks).unwrap();
    let hook = hooks.join("pre-commit");
    std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    t.git(&["config", "core.hooksPath", hooks.to_str().unwrap()]);
    assert!(
        r.amend(Some("blocked"), false, false, true).is_err(),
        "the hook refuses"
    );
    r.amend(Some("forced"), false, true, true).unwrap();
    assert_eq!(t.git(&["log", "-1", "--format=%s"]).trim(), "forced");
}

// ---- cherry-pick ----

#[test]
fn cherry_pick_applies_empty_aborts_and_conflicts_report() {
    let (t, r) = base();
    t.git(&["checkout", "-q", "-b", "other"]);
    t.write("c.txt", "c\n");
    t.commit_all("add c");
    let c = t.git(&["rev-parse", "HEAD"]).trim().to_string();
    t.write("a.txt", "other\n");
    t.commit_all("change a on other");
    let a = t.git(&["rev-parse", "HEAD"]).trim().to_string();
    t.git(&["checkout", "-q", "main"]);

    assert_eq!(r.cherry_pick(&c).unwrap(), CherryPickOutcome::Applied);
    assert!(t.root.join("c.txt").exists());
    // The same change again leaves nothing: aborted, `Empty`.
    assert_eq!(r.cherry_pick(&c).unwrap(), CherryPickOutcome::Empty);
    assert!(!t.root.join(".git/CHERRY_PICK_HEAD").exists(), "aborted");

    // A conflicting pick is the error with its code.
    t.write("a.txt", "main side\n");
    t.commit_all("main change");
    let err = r.cherry_pick(&a).unwrap_err();
    assert_eq!(err.code(), Some(GitErrorCode::CherryPickConflict), "{err}");
    assert!(t.root.join(".git/CHERRY_PICK_HEAD").exists());
    r.cherry_pick_abort().unwrap();
    assert!(!t.root.join(".git/CHERRY_PICK_HEAD").exists());
    assert!(
        r.cherry_pick("--abort").is_err(),
        "an option is not a commit"
    );
}

// ---- branches ----

#[test]
fn delete_branch_refuses_unmerged_without_force() {
    let (t, r) = base();
    t.git(&["checkout", "-q", "-b", "wip"]);
    t.write("w.txt", "w\n");
    t.commit_all("wip work");
    t.git(&["checkout", "-q", "main"]);
    let err = r.delete_branch("wip", false).unwrap_err();
    assert_eq!(
        err.code(),
        Some(GitErrorCode::BranchNotFullyMerged),
        "{err}"
    );
    r.delete_branch("wip", true).unwrap();
    assert!(t.git(&["branch", "--list", "wip"]).trim().is_empty());
    t.git(&["branch", "merged"]);
    r.delete_branch("merged", false).unwrap();
}

#[test]
fn the_cherry_pick_in_progress_flag_follows_the_stopped_pick() {
    let (t, r) = base();
    t.git(&["checkout", "-q", "-b", "other"]);
    t.write("a.txt", "other\n");
    t.commit_all("change a on other");
    let a = t.git(&["rev-parse", "HEAD"]).trim().to_string();
    t.git(&["checkout", "-q", "main"]);
    t.write("a.txt", "main side\n");
    t.commit_all("main change");
    assert!(!r.state().unwrap().cherry_pick_in_progress);
    let _ = r.cherry_pick(&a).unwrap_err();
    assert!(r.state().unwrap().cherry_pick_in_progress);
    r.cherry_pick_abort().unwrap();
    assert!(!r.state().unwrap().cherry_pick_in_progress);
}

#[test]
fn rename_branch() {
    let (t, r) = base();
    r.rename_branch("trunk").unwrap();
    assert_eq!(r.head().unwrap().name.as_deref(), Some("trunk"));
    t.git(&["branch", "other"]);
    assert!(r.rename_branch("other").is_err(), "the name is taken");
}

#[test]
fn delete_remote_branch_and_tag_against_a_local_bare_repo() {
    let (bare, t) = origin_and_repo();
    let r = repo_of(&t);
    t.git(&["branch", "gone"]);
    t.git(&["push", "-q", "origin", "gone"]);
    t.git(&["tag", "v1"]);
    t.git(&["push", "-q", "origin", "v1"]);
    let remote_has = |what: &str| {
        !support::git(bare.path(), &["for-each-ref", what])
            .trim()
            .is_empty()
    };
    assert!(remote_has("refs/heads/gone") && remote_has("refs/tags/v1"));
    progress(|p| r.delete_remote_branch("origin", "gone", p)).unwrap();
    assert!(!remote_has("refs/heads/gone"));
    let tags = progress(|p| r.remote_tags("origin", p)).unwrap();
    assert_eq!(tags.len(), 1);
    assert_eq!(tags[0].0, "v1");
    assert_eq!(
        tags[0].1,
        t.git(&["rev-parse", "v1"]).trim(),
        "a lightweight tag is its commit"
    );
    progress(|p| r.delete_remote_tag("origin", "v1", p)).unwrap();
    assert!(!remote_has("refs/tags/v1"));
    let err = progress(|p| r.delete_remote_branch("origin", "never-existed", p)).unwrap_err();
    assert!(matches!(err, ScmError::Git { .. }), "{err}");
}
