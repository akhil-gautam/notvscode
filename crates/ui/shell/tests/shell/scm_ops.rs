//! Source Control operations: stage, unstage, discard and commit from the Changes view's
//! rows, its commands and Cmd+Enter, with VS Code's prompts. The repositories are real.
use crate::support;

use gpui::{Modifiers, TestAppContext, VisualTestContext};
use nv_scm::{GroupKind, Status};
use support::{
    Harness,
    git::{changed_repo, commit_all, git, init_repo, open_folder},
    setup,
};

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

/// Each group's files, relative to the repository.
fn groups(h: &Harness, cx: &mut TestAppContext) -> Vec<Vec<(String, Status)>> {
    h.window
        .update(cx, |wb, _, _| {
            let state = wb.scm.state().cloned().unwrap_or_default();
            GroupKind::ALL
                .iter()
                .map(|&k| {
                    state
                        .group(k)
                        .iter()
                        .map(|r| {
                            let rel = r.path.strip_prefix(&h.dir).unwrap();
                            (rel.display().to_string(), r.status)
                        })
                        .collect()
                })
                .collect()
        })
        .unwrap()
}

fn staged(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    groups(h, cx)[1].iter().map(|(p, _)| p.clone()).collect()
}

fn hover(h: &Harness, cx: &mut TestAppContext, selector: &'static str) {
    let bounds = h.bounds(cx, selector).expect("drawn");
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_move(bounds.center(), None, Modifiers::none());
    vcx.run_until_parked();
}

fn last_commit(h: &Harness) -> String {
    git(&h.dir, &["log", "-1", "--format=%s"])
        .trim()
        .to_string()
}

#[gpui::test]
fn row_actions_stage_and_unstage(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed_repo(&h, cx);
    // Rows: 0 Staged Changes, 1 c.txt, 2 Changes, 3 a.txt, 4 b.txt, 5 d/e.txt.
    assert!(
        h.bounds(cx, "scm-row-3-stage").is_none(),
        "hidden until hovered"
    );
    h.click(cx, "scm-row-3");
    h.click(cx, "scm-row-3-stage");
    assert_eq!(staged(&h, cx), vec!["a.txt", "c.txt"]);
    // A deleted file (now row 4, below the two staged files) stages as a deletion.
    hover(&h, cx, "scm-row-4");
    h.click(cx, "scm-row-4-stage");
    assert_eq!(groups(&h, cx)[1][1], ("b.txt".into(), Status::IndexDeleted));
    hover(&h, cx, "scm-row-0");
    h.click(cx, "scm-row-0-unstage-all");
    assert!(staged(&h, cx).is_empty());
    assert_eq!(groups(&h, cx)[2].len(), 4);
    // Stage All takes the untracked file too.
    hover(&h, cx, "scm-row-0");
    h.click(cx, "scm-row-0-stage-all");
    assert_eq!(staged(&h, cx), vec!["a.txt", "b.txt", "c.txt", "d/e.txt"]);
    assert!(groups(&h, cx)[2].is_empty());
}

#[gpui::test]
fn commands_act_on_the_active_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed_repo(&h, cx);
    h.open(cx, &h.dir.join("a.txt"));
    run(&h, cx, "git.stage");
    assert_eq!(staged(&h, cx), vec!["a.txt", "c.txt"]);
    run(&h, cx, "git.unstage");
    assert_eq!(staged(&h, cx), vec!["c.txt"]);
    // A file with no changes is left alone.
    h.file("clean.txt", "x\n");
    git(&h.dir, &["add", "clean.txt"]);
    git(&h.dir, &["commit", "-q", "-m", "clean"]);
    run(&h, cx, "git.refresh");
    h.open(cx, &h.dir.join("clean.txt"));
    run(&h, cx, "git.stage");
    assert!(cx.pending_prompt().is_none());
    assert!(h.status_message(cx).is_none());
}

#[gpui::test]
fn discard_asks_like_vs_code(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed_repo(&h, cx);
    h.click(cx, "scm-row-3");
    h.click(cx, "scm-row-3-discard");
    assert_eq!(
        cx.pending_prompt(),
        Some((
            "Are you sure you want to discard changes in 'a.txt'?".into(),
            String::new()
        ))
    );
    cx.simulate_prompt_answer("Discard File");
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(h.dir.join("a.txt")).unwrap(),
        "one\n"
    );
    // A deleted file is restored.
    h.click(cx, "scm-row-3");
    h.click(cx, "scm-row-3-discard");
    assert_eq!(
        cx.pending_prompt().map(|p| p.0),
        Some("Are you sure you want to restore 'b.txt'?".into())
    );
    cx.simulate_prompt_answer("Restore File");
    cx.run_until_parked();
    assert!(h.dir.join("b.txt").exists());
    // An untracked file would go to the Trash; cancelled, it stays.
    h.click(cx, "scm-row-3");
    h.click(cx, "scm-row-3-discard");
    assert_eq!(
        cx.pending_prompt(),
        Some((
            "Are you sure you want to DELETE the following untracked file: 'e.txt'?".into(),
            "You can restore this file from the Trash.".into()
        ))
    );
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(h.dir.join("d/e.txt").exists());
}

/// A repository whose only change is the untracked `new.txt`, the SCM view open; with
/// `settings` as the user settings.
fn untracked_only_repo(h: &Harness, cx: &mut TestAppContext, settings: Option<&'static str>) {
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_all(&h.dir, "first");
    h.file("new.txt", "new\n");
    h.window
        .update(cx, |wb, _, _| wb.settings.set_user(settings).unwrap())
        .unwrap();
    open_folder(h, cx, &h.dir);
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
}

/// G2F1 fix 2: `git.discardUntrackedChangesToTrash` (default on, 1.143.0 package.json): the
/// untracked file goes to the Trash (`fs.delete(.., {useTrash: true})`, GE 524859), here the
/// test fuse's fake one.
#[gpui::test]
fn a_discarded_untracked_file_goes_to_the_trash_by_default(cx: &mut TestAppContext) {
    let h = setup(cx);
    untracked_only_repo(&h, cx, None);
    run(&h, cx, "git.cleanAll");
    assert_eq!(
        cx.pending_prompt(),
        Some((
            "Are you sure you want to DELETE the following untracked file: 'new.txt'?".into(),
            "You can restore this file from the Trash.".into()
        ))
    );
    cx.simulate_prompt_answer("Move to Trash");
    cx.run_until_parked();
    assert!(!h.dir.join("new.txt").exists());
    let trashed = nv_workspace::trash_fuse::fake_trash_location(&h.dir.join("new.txt"));
    assert!(trashed.is_some_and(|p| p.exists()), "in the (fake) Trash");
}

/// G2F1 fix 2: with `git.discardUntrackedChangesToTrash` off the question says the files are
/// lost for good (`getDiscardUntrackedChangesDialogDetails`, GE 646540: no detail, "Delete
/// File") and `git clean` deletes them (`_clean`, GE 524859); nothing goes to the Trash.
#[gpui::test]
fn with_discard_to_trash_off_git_clean_deletes_untracked_files_for_good(cx: &mut TestAppContext) {
    let h = setup(cx);
    untracked_only_repo(
        &h,
        cx,
        Some(r#"{ "git.discardUntrackedChangesToTrash": false }"#),
    );
    run(&h, cx, "git.cleanAll");
    assert_eq!(
        cx.pending_prompt(),
        Some((
            "Are you sure you want to DELETE the following untracked file: 'new.txt'?\n\nThis is IRREVERSIBLE!\nThis file will be FOREVER LOST if you proceed."
                .into(),
            String::new()
        ))
    );
    cx.simulate_prompt_answer("Delete File");
    cx.run_until_parked();
    assert!(!h.dir.join("new.txt").exists());
    assert_eq!(
        nv_workspace::trash_fuse::fake_trash_location(&h.dir.join("new.txt")),
        None,
        "not trashed"
    );
    // Two untracked files and a tracked change: the mixed question, then all of them go.
    h.file("x.txt", "x\n");
    h.file("y.txt", "y\n");
    h.file("a.txt", "two\n");
    run(&h, cx, "git.refresh");
    run(&h, cx, "git.cleanAll");
    assert_eq!(
        cx.pending_prompt().map(|p| p.0),
        Some(
            "Are you sure you want to DELETE the 2 untracked files?\n\nThis is IRREVERSIBLE!\nThese files will be FOREVER LOST if you proceed. \n\nAre you sure you want to discard changes in 'a.txt'?\n\nThis is IRREVERSIBLE!\nYour current working set will be FOREVER LOST if you proceed."
                .into()
        )
    );
    cx.simulate_prompt_answer("Discard All 3 Files");
    cx.run_until_parked();
    assert!(!h.dir.join("x.txt").exists() && !h.dir.join("y.txt").exists());
    assert_eq!(
        std::fs::read_to_string(h.dir.join("a.txt")).unwrap(),
        "one\n"
    );
    for f in ["x.txt", "y.txt"] {
        assert_eq!(
            nv_workspace::trash_fuse::fake_trash_location(&h.dir.join(f)),
            None,
            "{f} not trashed"
        );
    }
}

#[gpui::test]
fn discard_all_can_keep_the_untracked_files(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed_repo(&h, cx);
    run(&h, cx, "git.cleanAll");
    assert_eq!(
        cx.pending_prompt().map(|p| p.0),
        Some(
            "Are you sure you want to DELETE the following untracked file: 'e.txt'? You can restore this file from the Trash.\n\nAre you sure you want to discard ALL changes in 2 files?\n\nThis is IRREVERSIBLE!\nYour current working set will be FOREVER LOST if you proceed."
                .into()
        )
    );
    cx.simulate_prompt_answer("Discard All 2 Tracked Files");
    cx.run_until_parked();
    assert_eq!(
        groups(&h, cx)[2],
        vec![("d/e.txt".into(), Status::Untracked)]
    );
    assert_eq!(
        std::fs::read_to_string(h.dir.join("a.txt")).unwrap(),
        "one\n"
    );
    assert!(h.dir.join("b.txt").exists());
}

#[gpui::test]
fn cmd_enter_commits_the_staged_changes(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed_repo(&h, cx);
    cx.simulate_input(h.any, "Add c");
    cx.simulate_keystrokes(h.any, "cmd-enter");
    cx.run_until_parked();
    assert_eq!(last_commit(&h), "Add c");
    assert!(staged(&h, cx).is_empty());
    let input = h
        .window
        .update(cx, |wb, _, cx| {
            wb.scm.view.as_ref().unwrap().input.read(cx).editor().text()
        })
        .unwrap();
    assert_eq!(input, "", "the input empties after the commit");
    assert_eq!(groups(&h, cx)[2].len(), 3, "unstaged changes stay");
}

#[gpui::test]
fn smart_commit_offers_to_commit_everything(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_all(&h.dir, "first");
    h.file("a.txt", "two\n");
    h.file("new.txt", "new\n");
    open_folder(&h, cx, &h.dir);
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
    cx.simulate_input(h.any, "Everything");
    cx.simulate_keystrokes(h.any, "cmd-enter");
    cx.run_until_parked();
    assert_eq!(
        cx.pending_prompt().map(|p| p.0),
        Some("There are no staged changes to commit.\n\nWould you like to stage all your changes and commit them directly?".into())
    );
    cx.simulate_prompt_answer("Yes");
    cx.run_until_parked();
    assert_eq!(last_commit(&h), "Everything");
    assert!(
        groups(&h, cx).iter().all(Vec::is_empty),
        "untracked files too"
    );
    // "Never" stops asking, and commits nothing.
    h.file("a.txt", "three\n");
    run(&h, cx, "git.refresh");
    cx.simulate_input(h.any, "Not this");
    run(&h, cx, "git.commit");
    cx.simulate_prompt_answer("Never");
    cx.run_until_parked();
    run(&h, cx, "git.commit");
    assert!(cx.pending_prompt().is_none());
    assert_eq!(last_commit(&h), "Everything");
}

#[gpui::test]
fn smart_commit_settings_are_read(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_all(&h.dir, "first");
    h.file("a.txt", "two\n");
    open_folder(&h, cx, &h.dir);
    let user = |h: &Harness, cx: &mut TestAppContext, json: &'static str| {
        h.window
            .update(cx, |wb, _, _| wb.settings.set_user(Some(json)).unwrap())
            .unwrap();
    };
    // `git.suggestSmartCommit: false`: nothing staged commits nothing, and nothing asks.
    user(&h, cx, r#"{ "git.suggestSmartCommit": false }"#);
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
    cx.simulate_input(h.any, "Not asked");
    run(&h, cx, "git.commit");
    assert!(cx.pending_prompt().is_none());
    assert_eq!(last_commit(&h), "first");
    // `git.enableSmartCommit: true`: every change is committed without asking.
    user(&h, cx, r#"{ "git.enableSmartCommit": true }"#);
    run(&h, cx, "git.commit");
    assert!(cx.pending_prompt().is_none());
    assert_eq!(last_commit(&h), "Not asked");
}

#[gpui::test]
fn an_empty_message_is_asked_for(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed_repo(&h, cx);
    h.click(cx, "scm-commit-button");
    let (placeholder, message) = h
        .window
        .update(cx, |wb, _, cx| {
            let q = wb.quick.as_ref().expect("an input box opens");
            let picker = q.picker.read(cx);
            (picker.placeholder(cx), picker.message().map(str::to_string))
        })
        .unwrap();
    assert_eq!(placeholder, "Message (commit on \"main\")");
    assert_eq!(
        message.as_deref(),
        Some("Please provide a commit message (Press 'Enter' to confirm or 'Escape' to cancel)")
    );
    cx.simulate_input(h.any, "Typed later");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(last_commit(&h), "Typed later");
    assert!(h.window.update(cx, |wb, _, _| wb.quick.is_none()).unwrap());
}

#[gpui::test]
fn nothing_to_commit_offers_an_empty_commit(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_all(&h.dir, "first");
    open_folder(&h, cx, &h.dir);
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
    cx.simulate_input(h.any, "Empty");
    run(&h, cx, "git.commit");
    assert_eq!(
        cx.pending_prompt().map(|p| p.0),
        Some("There are no changes to commit.".into())
    );
    cx.simulate_prompt_answer("Create Empty Commit");
    cx.run_until_parked();
    assert_eq!(last_commit(&h), "Empty");
}

#[gpui::test]
fn a_commit_error_shows_the_bundles_modal(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed_repo(&h, cx);
    // A pre-commit hook that refuses.
    let hooks = h.dir.join(".hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let hook = hooks.join("pre-commit");
    std::fs::write(&hook, "#!/bin/sh\necho 'hook says no' >&2\nexit 1\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    git(
        &h.dir,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );
    cx.simulate_input(h.any, "Blocked");
    cx.simulate_keystrokes(h.any, "cmd-enter");
    cx.run_until_parked();
    // FW-1: VS Code's createCommand table, a modal with the log and the command's output.
    assert_eq!(
        cx.pending_prompt().map(|p| p.0),
        Some("Git: hook says no".into())
    );
    assert!(h.status_message(cx).is_none(), "not a status-bar message");
    cx.simulate_prompt_answer("Open Git Log");
    cx.run_until_parked();
    assert_eq!(last_commit(&h), "first");
    // The title bar's Refresh runs git.refresh.
    h.click(cx, "scm-title-refresh");
    h.bounds(cx, "scm-title-commit")
        .expect("Commit is a title action");
}

/// Open `name` in the editor and type into it: an unsaved file.
fn dirty_file(h: &Harness, cx: &mut TestAppContext, name: &str) {
    h.open(cx, &h.dir.join(name));
    cx.simulate_input(h.any, "unsaved ");
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
}

fn committed_text(h: &Harness, name: &str) -> String {
    git(&h.dir, &["show", &format!("HEAD:{name}")])
}

/// X1-I3: `git.promptToSaveFilesBeforeCommit` (default `always`): unsaved files in the
/// repository are offered a save first, with VS Code's text and buttons. With something
/// staged only the staged ones count (`smartCommit` filters by the index group).
#[gpui::test]
fn commit_offers_to_save_unsaved_files_first(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed_repo(&h, cx);
    // c.txt is staged; a.txt (modified, unstaged) is unsaved too but not in the commit.
    dirty_file(&h, cx, "a.txt");
    dirty_file(&h, cx, "c.txt");
    cx.simulate_input(h.any, "Add c");
    run(&h, cx, "git.commit");
    assert_eq!(
        cx.pending_prompt().map(|p| p.0),
        Some("The following file has unsaved changes which won't be included in the commit if you proceed: c.txt.\n\nWould you like to save it before committing?".into())
    );
    // Cancel commits nothing.
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(last_commit(&h), "first");
    // "Commit Changes" goes on without saving.
    run(&h, cx, "git.commit");
    cx.simulate_prompt_answer("Commit Changes");
    cx.run_until_parked();
    assert_eq!(last_commit(&h), "Add c");
    assert_eq!(committed_text(&h, "c.txt"), "staged\n");
    assert_eq!(
        std::fs::read_to_string(h.dir.join("c.txt")).unwrap(),
        "staged\n"
    );
    assert!(h.edited(cx), "still unsaved");
}

#[gpui::test]
fn save_all_and_commit_saves_and_restages_the_staged_files(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed_repo(&h, cx);
    dirty_file(&h, cx, "c.txt");
    cx.simulate_input(h.any, "With c");
    run(&h, cx, "git.commit");
    assert!(cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Save All & Commit Changes");
    cx.run_until_parked();
    assert_eq!(last_commit(&h), "With c");
    assert!(
        committed_text(&h, "c.txt").starts_with("unsaved"),
        "the saved text is in the commit"
    );
    assert!(!h.edited(cx));
}

/// Nothing staged: every unsaved file under the repository counts, and there are several.
#[gpui::test]
fn with_nothing_staged_every_unsaved_file_counts(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    h.file("b.txt", "bee\n");
    commit_all(&h.dir, "first");
    h.file("a.txt", "two\n");
    open_folder(&h, cx, &h.dir);
    dirty_file(&h, cx, "a.txt");
    dirty_file(&h, cx, "b.txt");
    cx.simulate_input(h.any, "All");
    run(&h, cx, "git.commit");
    assert_eq!(
        cx.pending_prompt().map(|p| p.0),
        Some("There are 2 unsaved files.\n\nWould you like to save them before committing?".into())
    );
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(last_commit(&h), "first");
}

#[gpui::test]
fn the_setting_chooses_which_unsaved_files_matter(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed_repo(&h, cx);
    dirty_file(&h, cx, "a.txt");
    let user = |h: &Harness, cx: &mut TestAppContext, json: &'static str| {
        h.window
            .update(cx, |wb, _, _| wb.settings.set_user(Some(json)).unwrap())
            .unwrap();
    };
    // `staged`: a.txt is not staged, so it does not matter.
    user(
        &h,
        cx,
        r#"{ "git.promptToSaveFilesBeforeCommit": "staged" }"#,
    );
    cx.simulate_input(h.any, "Staged");
    run(&h, cx, "git.commit");
    assert!(cx.pending_prompt().is_none());
    assert_eq!(last_commit(&h), "Staged");
    // `never` asks nothing even with a staged unsaved file.
    git(&h.dir, &["add", "a.txt"]);
    run(&h, cx, "git.refresh");
    user(
        &h,
        cx,
        r#"{ "git.promptToSaveFilesBeforeCommit": "never" }"#,
    );
    cx.simulate_input(h.any, "Never");
    run(&h, cx, "git.commit");
    assert!(cx.pending_prompt().is_none());
    assert_eq!(last_commit(&h), "Never");
}

/// G2F1 M-6: with `git.requireGitUserConfig` off, no `-c user.useConfigOnly=true`: git
/// guesses what is not configured (here the name) and the commit is made.
#[gpui::test]
fn without_require_git_user_config_git_guesses_and_commits(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed_repo(&h, cx);
    let user = |h: &Harness, cx: &mut TestAppContext, json: &'static str| {
        h.window
            .update(cx, |wb, _, _| wb.settings.set_user(Some(json)).unwrap())
            .unwrap();
    };
    git(&h.dir, &["config", "--unset", "user.name"]);
    user(&h, cx, r#"{ "git.requireGitUserConfig": false }"#);
    let count = || {
        git(&h.dir, &["rev-list", "--count", "HEAD"])
            .trim()
            .to_string()
    };
    assert_eq!(count(), "1");
    cx.simulate_input(h.any, "Guessed");
    cx.simulate_keystrokes(h.any, "cmd-enter");
    cx.run_until_parked();
    assert!(cx.pending_prompt().is_none(), "{:?}", cx.pending_prompt());
    assert_eq!(count(), "2", "committed under a guessed name");
    assert_eq!(last_commit(&h), "Guessed");
    // On again (the default), the same identity is refused.
    user(&h, cx, r#"{ "git.requireGitUserConfig": true }"#);
    h.file("a.txt", "again\n");
    git(&h.dir, &["add", "a.txt"]);
    run(&h, cx, "git.refresh");
    cx.simulate_input(h.any, "Refused");
    cx.simulate_keystrokes(h.any, "cmd-enter");
    cx.run_until_parked();
    assert_eq!(count(), "2");
    assert_eq!(
        cx.pending_prompt().map(|p| p.0),
        Some("Make sure you configure your \"user.name\" and \"user.email\" in git.".into())
    );
    cx.simulate_prompt_answer("Learn More");
}

/// FW-2: `git.requireGitUserConfig` (default on) commits with `-c user.useConfigOnly=true`:
/// with no identity configured git refuses instead of guessing one, and the bundle's modal
/// says what to configure.
#[gpui::test]
fn a_commit_without_a_configured_identity_is_refused(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed_repo(&h, cx);
    git(&h.dir, &["config", "--unset", "user.name"]);
    git(&h.dir, &["config", "--unset", "user.email"]);
    let count = || {
        git(&h.dir, &["rev-list", "--count", "HEAD"])
            .trim()
            .to_string()
    };
    assert_eq!(count(), "1");
    cx.simulate_input(h.any, "Anonymous");
    cx.simulate_keystrokes(h.any, "cmd-enter");
    cx.run_until_parked();
    assert_eq!(count(), "1", "no commit under a guessed identity");
    assert_eq!(
        cx.pending_prompt().map(|p| p.0),
        Some("Make sure you configure your \"user.name\" and \"user.email\" in git.".into())
    );
    cx.simulate_prompt_answer("Learn More");
}
