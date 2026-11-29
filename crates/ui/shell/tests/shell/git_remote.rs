//! Fetch, pull, push, sync, publish and the remote commands, against local bare repositories
//! only (no network, no credential prompt).
use crate::support;

use gpui::{TestAppContext, VisualTestContext};
use nv_keymap::ContextKeys;
use nv_output::ChannelId;
use nv_scm::{ScmError, sanitize_remote_name};
use nv_shell::Commands;
use nv_shell::git_remote::{
    ErrorButton, Level, RemoteKind, command_output_text, error_presentation, remote_name_message,
    shell_command,
};
use std::path::{Path, PathBuf};
use support::{
    Harness,
    git::{commit_all, git, init_repo, open_folder},
    setup, setup_with,
};

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

/// Poll (with real time: the git runs on a thread) until `f` holds.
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

/// The open picker's placeholder and rows: (label, separator, description).
fn picker(h: &Harness, cx: &mut TestAppContext) -> (String, Vec<(String, Option<String>, String)>) {
    h.window
        .update(cx, |wb, _, cx| {
            let p = wb.quick.as_ref().expect("a picker is open").picker.read(cx);
            let rows = p
                .items()
                .iter()
                .map(|i| {
                    (
                        i.label.clone(),
                        i.separator.clone(),
                        i.description.clone().unwrap_or_default(),
                    )
                })
                .collect();
            (p.placeholder(cx).to_string(), rows)
        })
        .unwrap()
}

fn notifications(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, _| {
            wb.notifications()
                .items()
                .iter()
                .map(|n| n.raw_message().to_string())
                .collect()
        })
        .unwrap()
}

/// The Git channel's lines, without their timestamps.
fn git_log(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, _| {
            let hub = wb.output_hub();
            let hub = hub.lock().unwrap();
            hub.get(&ChannelId("git".into()))
                .map(|c| c.lines().map(|l| l.text.clone()).collect())
                .unwrap_or_default()
        })
        .unwrap()
}

fn log_has(h: &Harness, cx: &mut TestAppContext, needle: &str) -> bool {
    git_log(h, cx).iter().any(|l| l.contains(needle))
}

fn scratch() -> tempfile::TempDir {
    support::git::isolate();
    tempfile::tempdir().unwrap()
}

/// A bare repository `origin` (in `root`) the workspace's repository is pushed to.
fn with_origin(h: &Harness, cx: &mut TestAppContext, root: &Path) -> PathBuf {
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_all(&h.dir, "first");
    let bare = root.join("origin.git");
    git(root, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
    git(&h.dir, &["remote", "add", "origin", bare.to_str().unwrap()]);
    git(&h.dir, &["push", "-q", "-u", "origin", "main"]);
    open_folder(h, cx, &h.dir);
    bare
}

/// Another clone of `bare` pushes a commit to it.
fn advance(root: &Path, bare: &Path, file: &str) {
    let other = root.join(format!("other-{file}"));
    git(
        root,
        &[
            "clone",
            "-q",
            bare.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    for (k, v) in [
        ("user.name", "Other"),
        ("user.email", "o@example.com"),
        ("commit.gpgsign", "false"),
    ] {
        git(&other, &["config", k, v]);
    }
    std::fs::write(other.join(file), "x\n").unwrap();
    commit_all(&other, &format!("add {file}"));
    git(&other, &["push", "-q", "origin", "main"]);
}

fn rev(dir: &Path, name: &str) -> String {
    git(dir, &["rev-parse", name]).trim().to_string()
}

fn git_err(args: &[&str], stderr: &str) -> ScmError {
    ScmError::Git {
        args: args.iter().map(|s| s.to_string()).collect(),
        code: Some(1),
        stdout: String::new(),
        stderr: stderr.into(),
    }
}

// ---- pure ----

#[test]
fn the_error_table_follows_the_extension() {
    let auth = error_presentation(&git_err(
        &["fetch"],
        "fatal: Authentication failed for 'https://example.com/r.git/'\n",
    ))
    .unwrap();
    assert_eq!(
        auth.message,
        "Failed to authenticate to git remote:\n\nhttps://example.com/r.git/"
    );
    assert!(auth.modal);
    assert_eq!(
        auth.buttons,
        [
            ErrorButton::OpenInTerminal,
            ErrorButton::OpenGitLog,
            ErrorButton::ShowCommandOutput
        ]
    );

    let rejected = error_presentation(&git_err(
        &["push"],
        "! [rejected] main -> main (fetch first)\nerror: failed to push some refs to '/r.git'\n",
    ))
    .unwrap();
    assert_eq!(
        rejected.message,
        "Can't push refs to remote. Try running \"Pull\" first to integrate your changes."
    );

    let conflict = error_presentation(&ScmError::Git {
        args: vec!["pull".into()],
        code: Some(1),
        stdout: "CONFLICT (content): Merge conflict in a.txt\nAutomatic merge failed; fix conflicts and then commit the result.\n".into(),
        stderr: String::new(),
    })
    .unwrap();
    assert_eq!(conflict.level, Level::Warning);
    assert!(!conflict.modal);
    assert_eq!(conflict.buttons, [ErrorButton::ShowChanges]);

    let plain = error_presentation(&git_err(&["fetch"], "")).unwrap();
    assert_eq!(
        plain.buttons,
        [ErrorButton::OpenGitLog],
        "no output to show"
    );

    assert!(
        error_presentation(&ScmError::Cancelled {
            command: "fetch".into()
        })
        .is_none()
    );
}

#[test]
fn a_command_line_is_shell_quoted() {
    let args: Vec<String> = ["push", "origin", "a b", "it's"].map(String::from).to_vec();
    assert_eq!(shell_command(&args), "git push origin 'a b' 'it'\\''s'");
    let plain: Vec<String> = ["fetch", "--all"].map(String::from).to_vec();
    assert_eq!(shell_command(&plain), "git fetch --all");
}

#[test]
fn the_command_output_document_joins_the_arguments_with_spaces() {
    let args: Vec<String> = ["push", "origin", "a b", "it's"].map(String::from).to_vec();
    assert_eq!(
        command_output_text(&args, "fatal: nope\n"),
        "> git push origin a b it's\nfatal: nope\n"
    );
}

#[test]
fn a_remote_name_is_sanitized_exactly_like_the_bundle() {
    // `JR`: trim, then each invalid part becomes "-"; a leading dash stays.
    assert_eq!(sanitize_remote_name("-x"), "-x");
    assert_eq!(sanitize_remote_name("  my remote "), "my-remote");
    assert_eq!(sanitize_remote_name("a..b"), "a-b");
    assert_eq!(sanitize_remote_name(".hidden"), "-hidden");
    assert_eq!(sanitize_remote_name("x.lock"), "x-");
    assert_eq!(sanitize_remote_name("   "), "");
}

#[test]
fn a_remote_name_is_validated_like_the_extension() {
    let existing = vec!["origin".to_string()];
    assert_eq!(
        remote_name_message("origin", &existing),
        "Remote \"origin\" already exists."
    );
    assert_eq!(
        remote_name_message("", &existing),
        "Please provide a remote name"
    );
    assert_eq!(
        remote_name_message("mirror", &existing),
        "Please provide a remote name"
    );
}

// ---- commands ----

#[gpui::test]
fn the_remote_commands_are_registered_with_their_titles(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    let rows: Vec<(String, String)> = cx.update(|cx| {
        cx.global::<Commands>()
            .0
            .iter()
            .filter(|e| {
                e.meta.id.0.starts_with("git.")
                    || e.meta.id.0 == nv_shell::git_remote::CANCEL_COMMAND
            })
            .map(|e| (e.meta.id.0.to_string(), e.meta.display_title()))
            .collect()
    });
    for (id, title) in [
        ("git.fetch", "Git: Fetch"),
        ("git.pull", "Git: Pull"),
        ("git.push", "Git: Push"),
        ("git.sync", "Git: Sync"),
        ("git.publish", "Git: Publish Branch..."),
        ("git.addRemote", "Git: Add Remote..."),
        ("git.removeRemote", "Git: Remove Remote"),
        ("git.showOutput", "Git: Show Git Output"),
    ] {
        assert!(
            rows.iter().any(|r| r.0 == id && r.1 == title),
            "{id}: {rows:?}"
        );
    }
}

#[test]
fn show_git_output_needs_only_the_git_setting_in_the_palette() {
    use nv_shell::git_remote::palette_lists;
    let mut ctx = ContextKeys::new();
    ctx.set_bool("config.git.enabled", true);
    ctx.set_bool("git.missing", false);
    ctx.set("gitOpenRepositoryCount", "0");
    assert!(
        palette_lists("git.showOutput", &ctx),
        "listed with no repository open"
    );
    assert!(!palette_lists("git.fetch", &ctx));
    ctx.set("gitOpenRepositoryCount", "1");
    assert!(palette_lists("git.fetch", &ctx));
    ctx.set_bool("config.git.enabled", false);
    assert!(!palette_lists("git.showOutput", &ctx));
}

// ---- fetch ----

#[gpui::test]
fn fetch_with_one_remote_runs_a_plain_fetch(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    let bare = with_origin(&h, cx, root.path());
    advance(root.path(), &bare, "b.txt");
    let before = rev(&h.dir, "origin/main");
    run(&h, cx, "git.fetch");
    until(&h, cx, "fetch done", |h, cx| {
        log_has(h, cx, "> git fetch [")
    });
    assert_ne!(
        rev(&h.dir, "origin/main"),
        before,
        "the tracking branch moved"
    );
    assert!(!h.window.update(cx, |wb, _, _| wb.remote_running()).unwrap());
    assert!(
        git_log(&h, cx)
            .iter()
            .any(|l| l.contains("> git fetch [") && l.trim_end().ends_with("ms]")),
        "{:?}",
        git_log(&h, cx)
    );
}

#[gpui::test]
fn fetch_with_two_remotes_picks_one(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    with_origin(&h, cx, root.path());
    let mirror = root.path().join("mirror.git");
    git(root.path(), &["init", "-q", "--bare", "mirror.git"]);
    git(
        &h.dir,
        &["remote", "add", "mirror", mirror.to_str().unwrap()],
    );
    open_folder(&h, cx, &h.dir);
    run(&h, cx, "git.fetch");
    let (placeholder, rows) = picker(&h, cx);
    assert_eq!(placeholder, "Select a remote to fetch");
    let labels: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(
        labels,
        [
            "$(cloud) origin",
            "$(cloud) mirror",
            "$(cloud-download) Fetch all remotes"
        ]
    );
    assert!(rows[2].1.is_some(), "a separator before the all row");
    let (origin, mirror) = (
        root.path().join("origin.git"),
        root.path().join("mirror.git"),
    );
    assert_eq!(
        rows[0].2,
        origin.to_str().unwrap(),
        "the fetch URL as description"
    );
    assert_eq!(rows[1].2, mirror.to_str().unwrap());
}

#[gpui::test]
fn pull_without_remotes_warns_and_push_offers_add_remote(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_all(&h.dir, "first");
    open_folder(&h, cx, &h.dir);
    run(&h, cx, "git.pull");
    assert!(
        notifications(&h, cx)
            .iter()
            .any(|m| m == "Your repository has no remotes configured to pull from."),
        "{:?}",
        notifications(&h, cx)
    );
    run(&h, cx, "git.push");
    assert!(
        notifications(&h, cx)
            .iter()
            .any(|m| m == "Your repository has no remotes configured to push to."),
        "{:?}",
        notifications(&h, cx)
    );
    let action = h
        .window
        .update(cx, |wb, _, _| {
            let n = wb
                .notifications()
                .items()
                .iter()
                .find(|n| n.raw_message().contains("push to"))
                .unwrap();
            (n.id(), n.actions().primary[0].label.clone())
        })
        .unwrap();
    assert_eq!(action.1, "Add Remote");
    run(&h, cx, "git.addRemote");
    let placeholder = h
        .window
        .update(cx, |wb, _, cx| {
            wb.quick
                .as_ref()
                .map(|q| q.picker.read(cx).placeholder(cx).to_string())
        })
        .unwrap();
    assert_eq!(placeholder.as_deref(), Some("Provide repository URL"));
}

#[gpui::test]
fn the_url_box_offers_add_remote_from_url_for_what_is_typed(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    with_origin(&h, cx, root.path());
    run(&h, cx, "git.addRemote");
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_input("https://example.com/r.git");
    vcx.run_until_parked();
    let (placeholder, rows) = picker(&h, cx);
    assert_eq!(placeholder, "Provide repository URL");
    assert_eq!(
        rows.iter()
            .map(|r| (r.0.as_str(), r.2.as_str()))
            .collect::<Vec<_>>(),
        [("Add remote from URL", "https://example.com/r.git")]
    );
}

#[gpui::test]
fn pull_from_lists_remote_branches_as_cloud_items(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    with_origin(&h, cx, root.path());
    run(&h, cx, "git.pullFrom");
    until(&h, cx, "the branch picker", |h, cx| {
        h.window.update(cx, |wb, _, _| wb.quick.is_some()).unwrap()
    });
    let (placeholder, rows) = picker(&h, cx);
    assert_eq!(placeholder, "Pick a branch to pull from");
    assert_eq!(rows[0].0, "$(cloud) origin/main");
    assert!(rows[0].2.starts_with("Remote branch at "), "{}", rows[0].2);
}

#[gpui::test]
fn push_to_ends_its_remote_list_with_add_a_new_remote(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    with_origin(&h, cx, root.path());
    git(&h.dir, &["checkout", "-q", "-b", "topic"]);
    open_folder(&h, cx, &h.dir);
    run(&h, cx, "git.pushTo");
    until(&h, cx, "the remote list", |h, cx| {
        h.window.update(cx, |wb, _, _| wb.quick.is_some()).unwrap()
    });
    let (_, rows) = picker(&h, cx);
    assert_eq!(
        rows.last().map(|r| r.0.as_str()),
        Some("$(plus) Add a new remote...")
    );
}

// ---- pull and push ----

#[gpui::test]
fn pull_takes_the_remote_commits(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    let bare = with_origin(&h, cx, root.path());
    advance(root.path(), &bare, "b.txt");
    run(&h, cx, "git.pull");
    until(&h, cx, "pull done", |h, cx| log_has(h, cx, "> git pull"));
    until(&h, cx, "file arrives", |h, _| h.dir.join("b.txt").exists());
}

#[gpui::test]
fn push_sends_the_commit(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    let bare = with_origin(&h, cx, root.path());
    h.file("c.txt", "c\n");
    commit_all(&h.dir, "second");
    open_folder(&h, cx, &h.dir);
    run(&h, cx, "git.push");
    until(&h, cx, "pushed", |h, cx| log_has(h, cx, "> git push"));
    assert_eq!(rev(&bare, "main"), rev(&h.dir, "HEAD"));
}

#[gpui::test]
fn a_force_push_is_refused_until_the_setting_allows_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    let bare = with_origin(&h, cx, root.path());
    git(&h.dir, &["commit", "-q", "--amend", "-m", "rewritten"]);
    open_folder(&h, cx, &h.dir);
    run(&h, cx, "git.pushForce");
    assert!(
        notifications(&h, cx).iter().any(|m| m == "Force push is not allowed, please enable it with the \"git.allowForcePush\" setting."),
        "off by default: {:?}",
        notifications(&h, cx)
    );
    assert!(
        cx.pending_prompt().is_none(),
        "refused, so nothing to confirm"
    );
    assert!(!log_has(&h, cx, "--force"), "nothing was pushed");
    assert_ne!(rev(&bare, "main"), rev(&h.dir, "HEAD"));
}

/// A window with `git.allowForcePush` and `extra`, a pushed repository whose last commit was
/// then rewritten (so a plain push is refused and a force push is needed).
fn rewritten(
    cx: &mut TestAppContext,
    extra: &str,
) -> (Harness, [tempfile::TempDir; 2], PathBuf, PathBuf) {
    let dir = scratch();
    let settings = dir.path().join("settings.json");
    std::fs::write(
        &settings,
        format!(r#"{{"git.allowForcePush": true{extra}}}"#),
    )
    .unwrap();
    let s = settings.clone();
    let h = setup_with(cx, move |cx| nv_shell::load_user_settings(cx, s));
    let root = scratch();
    let bare = with_origin(&h, cx, root.path());
    git(&h.dir, &["commit", "-q", "--amend", "-m", "rewritten"]);
    open_folder(&h, cx, &h.dir);
    // The folders live as long as the caller holds them.
    (h, [dir, root], bare, settings)
}

#[gpui::test]
fn force_push_confirms_and_can_stop_asking(cx: &mut TestAppContext) {
    let dir = scratch();
    let settings = dir.path().join("settings.json");
    std::fs::write(&settings, r#"{"git.allowForcePush": true}"#).unwrap();
    let s = settings.clone();
    let h = setup_with(cx, move |cx| nv_shell::load_user_settings(cx, s));
    let root = scratch();
    let bare = with_origin(&h, cx, root.path());
    git(&h.dir, &["commit", "-q", "--amend", "-m", "rewritten"]);
    open_folder(&h, cx, &h.dir);
    run(&h, cx, "git.pushForce");
    let prompt = cx.pending_prompt().expect("a confirmation");
    assert!(
        prompt
            .0
            .starts_with("You are about to force push your changes"),
        "{}",
        prompt.0
    );
    cx.simulate_prompt_answer("OK, Don't Ask Again");
    until(&h, cx, "force pushed", |h, cx| {
        log_has(h, cx, "--force-with-lease")
    });
    assert_eq!(rev(&bare, "main"), rev(&h.dir, "HEAD"));
    assert!(log_has(&h, cx, "--force-if-includes"));
    let written = std::fs::read_to_string(&settings).unwrap();
    assert!(
        written.contains("\"git.confirmForcePush\": false"),
        "{written}"
    );
}

#[gpui::test]
fn declining_the_force_push_confirmation_pushes_nothing(cx: &mut TestAppContext) {
    let (h, _root, bare, settings) = rewritten(cx, "");
    run(&h, cx, "git.pushForce");
    assert!(cx.pending_prompt().is_some(), "asked first");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    std::thread::sleep(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    assert!(!log_has(&h, cx, "--force"));
    assert_ne!(rev(&bare, "main"), rev(&h.dir, "HEAD"));
    let written = std::fs::read_to_string(&settings).unwrap();
    assert!(!written.contains("confirmForcePush"), "{written}");
}

#[gpui::test]
fn after_dont_ask_again_the_next_force_push_runs_without_asking(cx: &mut TestAppContext) {
    let (h, _root, bare, _settings) = rewritten(cx, "");
    run(&h, cx, "git.pushForce");
    cx.simulate_prompt_answer("OK, Don't Ask Again");
    until(&h, cx, "force pushed", |h, cx| {
        log_has(h, cx, "--force-with-lease")
    });
    git(&h.dir, &["commit", "-q", "--amend", "-m", "again"]);
    open_folder(&h, cx, &h.dir);
    run(&h, cx, "git.pushForce");
    until(&h, cx, "pushed again", |_, _| {
        rev(&bare, "main") == rev(&h.dir, "HEAD")
    });
    assert!(cx.pending_prompt().is_none(), "no second question");
}

#[gpui::test]
fn without_the_lease_setting_a_force_push_uses_plain_force(cx: &mut TestAppContext) {
    let (h, _root, bare, _settings) = rewritten(
        cx,
        r#", "git.useForcePushWithLease": false, "git.confirmForcePush": false"#,
    );
    run(&h, cx, "git.pushForce");
    until(&h, cx, "pushed", |_, _| {
        rev(&bare, "main") == rev(&h.dir, "HEAD")
    });
    let pushes: Vec<String> = git_log(&h, cx)
        .into_iter()
        .filter(|l| l.contains("> git push"))
        .collect();
    assert!(pushes.iter().any(|l| l.contains("--force")), "{pushes:?}");
    assert!(
        pushes.iter().all(|l| !l.contains("--force-with-lease")),
        "{pushes:?}"
    );
}

// ---- publish and sync ----

#[gpui::test]
fn sync_to_a_read_only_remote_pulls_without_asking_and_pushes_nothing(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    let bare = with_origin(&h, cx, root.path());
    advance(root.path(), &bare, "b.txt");
    git(&h.dir, &["config", "pull.rebase", "false"]);
    git(&h.dir, &["config", "remote.origin.pushurl", "no_push"]);
    h.file("c.txt", "c\n");
    commit_all(&h.dir, "local");
    open_folder(&h, cx, &h.dir);
    run(&h, cx, "git.sync");
    assert!(
        cx.pending_prompt().is_none(),
        "a read-only remote needs no confirmation"
    );
    until(&h, cx, "pulled", |h, _| h.dir.join("b.txt").exists());
    cx.run_until_parked();
    assert!(!log_has(&h, cx, "> git push"));
    assert_ne!(rev(&bare, "main"), rev(&h.dir, "HEAD"));
}

#[gpui::test]
fn sync_on_a_detached_head_asks_for_a_branch(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    let _bare = with_origin(&h, cx, root.path());
    git(&h.dir, &["checkout", "-q", "--detach"]);
    open_folder(&h, cx, &h.dir);
    run(&h, cx, "git.sync");
    until(&h, cx, "the warning", |h, cx| {
        notifications(h, cx)
            .iter()
            .any(|m| m == "Please check out a branch to push to a remote.")
    });
}

#[gpui::test]
fn pushing_tags_notifies_when_the_success_notification_is_on(cx: &mut TestAppContext) {
    let dir = scratch();
    let settings = dir.path().join("settings.json");
    std::fs::write(&settings, r#"{"git.showPushSuccessNotification": true}"#).unwrap();
    let s = settings.clone();
    let h = setup_with(cx, move |cx| nv_shell::load_user_settings(cx, s));
    let root = scratch();
    let _bare = with_origin(&h, cx, root.path());
    // Detached, so the branch part after the tags warns instead of pushing and notifying.
    git(&h.dir, &["checkout", "-q", "--detach"]);
    open_folder(&h, cx, &h.dir);
    run(&h, cx, "git.pushTags");
    until(&h, cx, "the tags pushed", |h, cx| {
        notifications(h, cx)
            .iter()
            .any(|m| m == "Successfully pushed.")
    });
}

#[gpui::test]
fn push_of_a_branch_without_an_upstream_offers_to_publish(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    let bare = with_origin(&h, cx, root.path());
    git(&h.dir, &["checkout", "-q", "-b", "topic"]);
    open_folder(&h, cx, &h.dir);
    run(&h, cx, "git.push");
    until(&h, cx, "the offer", |_, cx| cx.pending_prompt().is_some());
    assert_eq!(
        cx.pending_prompt().map(|p| p.0),
        Some(
            "The branch \"topic\" has no remote branch. Would you like to publish this branch?"
                .to_string()
        )
    );
    cx.simulate_prompt_answer("OK");
    until(&h, cx, "published", |_, _| {
        git(&bare, &["branch", "--list", "topic"]).contains("topic")
    });
}

/// Read `storage.json` from `path`, keeping the harness folder trusted.
fn load_trusted_storage(h: &Harness, cx: &mut TestAppContext, path: &Path) {
    let (p, trusted) = (path.to_path_buf(), h.dir.clone());
    cx.update(|cx| {
        nv_shell::load_storage(cx, p);
        nv_shell::folder::update_storage(cx, move |s| {
            s.workspace_trust.set_paths_trust(&[trusted], true)
        });
    });
}

/// FW-11 (C2 M-12, NF-1): "OK, Don't Ask Again" of the publish question is the extension's
/// `globalState` `confirmBranchPublish` (GE 675761): kept in storage, so a later push of
/// another unpublished branch publishes without asking, in this session and the next.
#[gpui::test]
fn publish_dont_ask_again_is_stored_and_holds_for_the_next_branch(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    let storage = root.path().join("storage.json");
    load_trusted_storage(&h, cx, &storage);
    let bare = with_origin(&h, cx, root.path());
    git(&h.dir, &["checkout", "-q", "-b", "topic"]);
    open_folder(&h, cx, &h.dir);
    run(&h, cx, "git.push");
    until(&h, cx, "the offer", |_, cx| cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("OK, Don't Ask Again");
    until(&h, cx, "published", |_, _| {
        git(&bare, &["branch", "--list", "topic"]).contains("topic")
    });
    until(&h, cx, "stored", |_, _| {
        std::fs::read_to_string(&storage)
            .is_ok_and(|t| t.contains("\"confirmBranchPublish\": false"))
    });
    git(&h.dir, &["checkout", "-q", "-b", "topic2"]);
    run(&h, cx, "git.push");
    until(&h, cx, "published without asking", |_, _| {
        git(&bare, &["branch", "--list", "topic2"]).contains("topic2")
    });
    assert!(cx.pending_prompt().is_none());
}

/// FW-11: a session that starts with `confirmBranchPublish` false in storage does not ask.
#[gpui::test]
fn a_stored_publish_answer_holds_in_a_new_session(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    let storage = root.path().join("storage.json");
    std::fs::write(&storage, r#"{"confirmBranchPublish": false}"#).unwrap();
    load_trusted_storage(&h, cx, &storage);
    let bare = with_origin(&h, cx, root.path());
    git(&h.dir, &["checkout", "-q", "-b", "topic"]);
    open_folder(&h, cx, &h.dir);
    run(&h, cx, "git.push");
    until(&h, cx, "published without asking", |_, _| {
        git(&bare, &["branch", "--list", "topic"]).contains("topic")
    });
    assert!(cx.pending_prompt().is_none());
}

/// FW-11 (C2 M-12): `git.commandsToLog` end to end: the named commands' stdout follows their
/// line in Output > Git; the others' does not.
#[gpui::test]
fn commands_to_log_puts_their_output_in_the_git_channel(cx: &mut TestAppContext) {
    let dir = scratch();
    let settings = dir.path().join("settings.json");
    std::fs::write(&settings, r#"{"git.commandsToLog": ["symbolic-ref"]}"#).unwrap();
    let s = settings.clone();
    let h = setup_with(cx, move |cx| nv_shell::load_user_settings(cx, s));
    let root = scratch();
    with_origin(&h, cx, root.path());
    run(&h, cx, "git.refresh");
    let log = git_log(&h, cx);
    let after = |command: &str| {
        log.iter()
            .position(|l| l.contains(command))
            .map(|i| log.get(i + 1).cloned().unwrap_or_default())
    };
    // `symbolic-ref --short HEAD` prints the branch.
    assert!(
        after("> git symbolic-ref").is_some_and(|l| l.ends_with("] main")),
        "{log:#?}"
    );
    // `rev-parse` is not in the list: its stdout (the root) is not logged.
    let root_name = h.dir.file_name().unwrap().to_string_lossy().to_string();
    assert!(
        !log.iter()
            .any(|l| !l.contains("> git") && l.contains(&root_name)),
        "{log:#?}"
    );
}

#[gpui::test]
fn sync_confirms_once_and_pulls_then_pushes(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    let bare = with_origin(&h, cx, root.path());
    advance(root.path(), &bare, "b.txt");
    git(&h.dir, &["config", "pull.rebase", "false"]);
    h.file("c.txt", "c\n");
    commit_all(&h.dir, "local");
    open_folder(&h, cx, &h.dir);
    run(&h, cx, "git.sync");
    assert_eq!(
        cx.pending_prompt().map(|p| p.0),
        Some("This action will pull and push commits from and to \"origin/main\".".to_string())
    );
    cx.simulate_prompt_answer("OK");
    until(&h, cx, "synced", |_, _| {
        rev(&bare, "main") == rev(&h.dir, "HEAD")
    });
    assert!(h.dir.join("b.txt").exists());
}

/// Press the button `label` of the notification whose message contains `needle`.
fn press(h: &Harness, cx: &mut TestAppContext, needle: &str, label: &str) {
    h.window
        .update(cx, |wb, window, cx| {
            let (id, ix) = wb
                .notifications()
                .items()
                .iter()
                .find(|n| n.raw_message().contains(needle))
                .and_then(|n| {
                    let ix = n.actions().primary.iter().position(|a| a.label == label)?;
                    Some((n.id(), ix))
                })
                .unwrap_or_else(|| panic!("no notification {needle:?} with a {label:?} button"));
            wb.run_notification_action(id, ix, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
}

/// A repository whose last commit was amended after the remote moved: the branch "might have
/// been rebased".
fn rebased_repo(h: &Harness, cx: &mut TestAppContext, root: &Path) {
    let bare = with_origin(h, cx, root);
    h.file("c.txt", "c\n");
    commit_all(&h.dir, "second");
    git(&h.dir, &["push", "-q", "origin", "main"]);
    advance(root, &bare, "b.txt");
    git(&h.dir, &["config", "pull.rebase", "false"]);
    git(&h.dir, &["commit", "-q", "--amend", "-m", "amended"]);
    open_folder(h, cx, &h.dir);
}

fn ask_open(h: &Harness, cx: &mut TestAppContext) {
    until(h, cx, "the question", |h, cx| {
        notifications(h, cx)
            .iter()
            .any(|m| m.contains("might have been rebased"))
    });
}

#[gpui::test]
fn a_rebased_branch_asks_in_a_warning_notification_and_dont_pull_pulls_nothing(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let root = scratch();
    rebased_repo(&h, cx, root.path());
    run(&h, cx, "git.pull");
    ask_open(&h, cx);
    assert!(cx.pending_prompt().is_none(), "not a modal prompt");
    let shown: Vec<(String, Vec<String>)> = h
        .window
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
        .unwrap();
    assert_eq!(
        shown,
        vec![(
            "It looks like the current branch \"main\" might have been rebased. Are you sure you still want to pull into it?".to_string(),
            vec!["Always Pull".to_string(), "Pull".to_string(), "Don't Pull".to_string()]
        )]
    );
    press(&h, cx, "might have been rebased", "Don't Pull");
    assert!(!h.dir.join("b.txt").exists(), "declined: nothing pulled");
    assert!(notifications(&h, cx).is_empty(), "the question closed");
}

/// Close the notification whose message contains `needle` the way the close button does.
fn dismiss(h: &Harness, cx: &mut TestAppContext, needle: &str) {
    h.window
        .update(cx, |wb, window, cx| {
            let id = wb
                .notifications()
                .items()
                .iter()
                .find(|n| n.raw_message().contains(needle))
                .map(|n| n.id())
                .unwrap_or_else(|| panic!("no notification {needle:?}"));
            wb.close_notification(id, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn the_rebased_question_is_not_sticky(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    rebased_repo(&h, cx, root.path());
    run(&h, cx, "git.pull");
    ask_open(&h, cx);
    let sticky = h
        .window
        .update(cx, |wb, _, _| {
            wb.notifications()
                .items()
                .iter()
                .find(|n| n.raw_message().contains("might have been rebased"))
                .map(|n| n.sticky())
        })
        .unwrap();
    assert_eq!(sticky, Some(false), "a warning with buttons times out");
}

#[gpui::test]
fn dismissing_the_rebased_question_during_sync_skips_the_pull_but_still_pushes(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let root = scratch();
    rebased_repo(&h, cx, root.path());
    run(&h, cx, "git.sync");
    assert!(cx.pending_prompt().is_some(), "the sync confirmation");
    cx.simulate_prompt_answer("OK");
    ask_open(&h, cx);
    dismiss(&h, cx, "might have been rebased");
    until(&h, cx, "the push ran", |h, cx| log_has(h, cx, "> git push"));
    assert!(!h.dir.join("b.txt").exists(), "nothing was pulled");
}

#[gpui::test]
fn dismissing_the_rebased_question_during_a_pull_pulls_nothing(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    rebased_repo(&h, cx, root.path());
    run(&h, cx, "git.pull");
    ask_open(&h, cx);
    dismiss(&h, cx, "might have been rebased");
    std::thread::sleep(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    assert!(!h.dir.join("b.txt").exists());
    assert!(!log_has(&h, cx, "> git pull"));
}

#[gpui::test]
fn pull_after_the_rebased_question_pulls(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    rebased_repo(&h, cx, root.path());
    run(&h, cx, "git.pull");
    ask_open(&h, cx);
    press(&h, cx, "might have been rebased", "Pull");
    until(&h, cx, "pulled", |h, _| h.dir.join("b.txt").exists());
}

#[gpui::test]
fn always_pull_pulls_and_stops_asking(cx: &mut TestAppContext) {
    let dir = scratch();
    let settings = dir.path().join("settings.json");
    std::fs::write(&settings, "{}").unwrap();
    let s = settings.clone();
    let h = setup_with(cx, move |cx| nv_shell::load_user_settings(cx, s));
    let root = scratch();
    rebased_repo(&h, cx, root.path());
    run(&h, cx, "git.pull");
    ask_open(&h, cx);
    press(&h, cx, "might have been rebased", "Always Pull");
    until(&h, cx, "pulled", |h, _| h.dir.join("b.txt").exists());
    let written = std::fs::read_to_string(&settings).unwrap();
    assert!(
        written.contains("\"git.ignoreRebaseWarning\": true"),
        "{written}"
    );
}

// ---- errors ----

#[gpui::test]
fn an_authentication_failure_offers_the_terminal(cx: &mut TestAppContext) {
    let h = setup(cx);
    let err = git_err(
        &["fetch"],
        "fatal: Authentication failed for 'https://example.com/r.git/'\n",
    );
    h.window
        .update(cx, |wb, window, cx| wb.present_git_error(err, window, cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        cx.pending_prompt().map(|p| p.0),
        Some("Failed to authenticate to git remote:\n\nhttps://example.com/r.git/".to_string())
    );
    assert!(
        h.window.update(cx, |wb, _, _| wb.quick.is_none()).unwrap(),
        "no input box"
    );
    cx.simulate_prompt_answer("Open in Terminal");
    cx.run_until_parked();
    let bytes = h
        .window
        .update(cx, |wb, _, cx| {
            let view = wb.terminals.active().expect("a terminal").view.clone();
            view.update(cx, |v, cx| v.update_terminal(cx, |t| t.take_written()))
        })
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&bytes), "git fetch\r");
}

// ---- one at a time, and cancel ----

fn hold_remote(h: &Harness, cx: &mut TestAppContext, held: Option<(RemoteKind, bool)>) {
    h.window
        .update(cx, |wb, window, cx| {
            wb.hold_remote_op_for_test(held, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
}

fn progress_shown(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window
        .update(cx, |wb, _, _| wb.scm_progress_shown())
        .unwrap()
}

/// How many next-frame callbacks a fresh frame leaves: an animation asks for the next frame.
fn frames_asked(h: &Harness, cx: &mut TestAppContext) -> usize {
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.update(|window, cx| {
        window.simulate_next_frame(cx);
        window.refresh();
        window.draw(cx).clear(cx);
        window.simulate_next_frame(cx)
    })
}

/// FW-18: the Source Control view's bar runs (`.monaco-progress-container.infinite
/// .progress-bit`, 4 s linear; 1.143.0 workbench CSS 152195, 152491) while an operation does,
/// and once it ends nothing is left asking for frames.
#[gpui::test]
fn the_scm_progress_bar_moves_while_an_operation_runs(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    with_origin(&h, cx, root.path());
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
    assert_eq!(frames_asked(&h, cx), 0, "idle: nothing animates");
    hold_remote(&h, cx, Some((RemoteKind::Fetch, false)));
    let first = h
        .bounds(cx, "scm-progress-bit")
        .expect("the bar's bit is drawn");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        std::thread::sleep(std::time::Duration::from_millis(20));
        let now = h.bounds(cx, "scm-progress-bit").expect("still drawn");
        if now != first {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the bit never moved from {first:?}"
        );
    }
    assert!(frames_asked(&h, cx) > 0, "it asks for frames while it runs");
    hold_remote(&h, cx, None);
    assert!(h.bounds(cx, "scm-progress").is_none());
    assert_eq!(frames_asked(&h, cx), 0, "nothing animates once it ends");
}

/// FW-18: `$(sync~spin)` turns (`animation: codicon-spin 1.5s steps(30) infinite`, 1.143.0
/// workbench CSS 67724) while a sync runs, and stops with it.
#[gpui::test]
fn the_sync_icon_turns_while_a_sync_runs(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    with_origin(&h, cx, root.path());
    cx.run_until_parked();
    hold_remote(&h, cx, Some((RemoteKind::Sync, false)));
    assert!(h.bounds(cx, "status-icon-sync~spin").is_some());
    let first = nv_icons::take_spin_for_test().expect("the icon is drawn turning");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        std::thread::sleep(std::time::Duration::from_millis(20));
        h.bounds(cx, "status-icon-sync~spin").expect("still drawn");
        let now = nv_icons::take_spin_for_test().expect("still turning");
        if now != first {
            assert_eq!(
                (now * 30.).fract(),
                0.,
                "steps(30): a 30th of a turn at a time"
            );
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the icon never turned from {first}"
        );
    }
    hold_remote(&h, cx, None);
    assert!(h.bounds(cx, "status-icon-sync").is_some());
    nv_icons::take_spin_for_test();
    h.bounds(cx, "status-icon-sync");
    assert_eq!(nv_icons::take_spin_for_test(), None, "no spin once it ends");
    assert_eq!(frames_asked(&h, cx), 0, "nothing animates once it ends");
}

/// FW-4 (C3 M-5): an operation asked while another runs waits its turn (the extension's
/// operations do not refuse), and the view's progress shows for it at once.
#[gpui::test]
fn a_pull_asked_during_a_silent_fetch_runs_after_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    with_origin(&h, cx, root.path());
    // An autofetch runs: silent, so no progress.
    hold_remote(&h, cx, Some((RemoteKind::Fetch, true)));
    assert!(!progress_shown(&h, cx));
    run(&h, cx, "git.pull");
    assert!(
        notifications(&h, cx).is_empty(),
        "{:?}",
        notifications(&h, cx)
    );
    assert!(progress_shown(&h, cx), "the pull's progress");
    assert!(!log_has(&h, cx, "git pull"), "not yet");
    hold_remote(&h, cx, None);
    until(&h, cx, "the pull", |h, cx| log_has(h, cx, "git pull"));
    until(&h, cx, "the pull's end", |h, cx| {
        !h.window.update(cx, |wb, _, _| wb.remote_running()).unwrap()
    });
    assert!(!progress_shown(&h, cx));
}

/// FW-4: the throttle: a repeat of an operation that already waits is that one.
#[gpui::test]
fn fetches_asked_during_a_fetch_run_once_after_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    with_origin(&h, cx, root.path());
    let fetches = |h: &Harness, cx: &mut TestAppContext| {
        git_log(h, cx)
            .iter()
            .filter(|l| l.contains("git fetch"))
            .count()
    };
    hold_remote(&h, cx, Some((RemoteKind::Fetch, false)));
    run(&h, cx, "git.fetch");
    run(&h, cx, "git.fetch");
    assert!(notifications(&h, cx).is_empty());
    assert_eq!(fetches(&h, cx), 0);
    hold_remote(&h, cx, None);
    until(&h, cx, "the fetch", |h, cx| fetches(h, cx) == 1);
    until(&h, cx, "the fetch's end", |h, cx| {
        !h.window.update(cx, |wb, _, _| wb.remote_running()).unwrap()
    });
    assert_eq!(fetches(&h, cx), 1, "one fetch for the two asked");
}

#[gpui::test]
fn a_cancelled_operation_shows_nothing(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    with_origin(&h, cx, root.path());
    git(
        &h.dir,
        &[
            "config",
            "remote.origin.uploadpack",
            "sleep 30; git upload-pack",
        ],
    );
    let token = h
        .window
        .update(cx, |wb, window, cx| {
            wb.run_remote(
                RemoteKind::Fetch,
                "Fetching",
                |repo, p| repo.fetch(&Default::default(), p),
                |_, _, _, _| {},
                window,
                cx,
            );
            wb.remote_cancel_token().expect("running")
        })
        .unwrap();
    let canceller = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(500));
        token.cancel();
    });
    cx.run_until_parked();
    canceller.join().unwrap();
    assert!(
        cx.pending_prompt().is_none(),
        "a cancelled operation is never shown"
    );
    assert!(!h.window.update(cx, |wb, _, _| wb.remote_running()).unwrap());
    assert!(
        git_log(&h, cx)
            .iter()
            .any(|l| l.trim_end().ends_with("(cancelled)")),
        "{:?}",
        git_log(&h, cx)
    );
}

// ---- remotes ----

#[gpui::test]
fn add_remote_asks_url_then_name_and_fetches(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    with_origin(&h, cx, root.path());
    let url = root.path().join("mirror.git");
    git(root.path(), &["init", "-q", "--bare", "mirror.git"]);
    run(&h, cx, "git.addRemote");
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_input(url.to_str().unwrap());
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    // The default name is taken, so the name box shows the message and `origin` is refused.
    vcx.simulate_input("origin");
    let message = h
        .window
        .update(&mut vcx, |wb, _, cx| {
            wb.quick
                .as_ref()
                .and_then(|q| q.picker.read(cx).message().map(str::to_string))
        })
        .unwrap();
    assert_eq!(
        message.as_deref(),
        Some("Remote \"origin\" already exists.")
    );
    vcx.simulate_keystrokes("backspace backspace backspace backspace backspace backspace");
    vcx.simulate_input("mirror");
    vcx.simulate_keystrokes("enter");
    until(&h, cx, "remote added", |h, _| {
        git(&h.dir, &["remote"]).contains("mirror")
    });
}

#[gpui::test]
fn remove_remote_picks_and_removes(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    with_origin(&h, cx, root.path());
    run(&h, cx, "git.removeRemote");
    let (placeholder, rows) = picker(&h, cx);
    assert_eq!(placeholder, "Pick a remote to remove");
    assert_eq!(rows[0].0, "$(cloud) origin");
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    until(&h, cx, "removed", |h, _| {
        !git(&h.dir, &["remote"]).contains("origin")
    });
}

// ---- every git spawn of the window is logged (chunk-2 review I-1) ----

#[gpui::test]
fn opening_a_repository_logs_the_discovery(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_all(&h.dir, "first");
    open_folder(&h, cx, &h.dir);
    until(&h, cx, "the discovery is logged", |h, cx| {
        log_has(h, cx, "> git rev-parse --show-toplevel")
    });
}

#[gpui::test]
fn the_branch_picker_logs_its_ref_listing(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_all(&h.dir, "first");
    open_folder(&h, cx, &h.dir);
    // Let the status and branch reads that opening starts finish and log first.
    until(&h, cx, "the branch is read", |h, cx| {
        h.window
            .update(cx, |wb, _, _| wb.scm.branch.is_some())
            .unwrap()
    });
    std::thread::sleep(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    let count = |h: &Harness, cx: &mut TestAppContext| {
        git_log(h, cx)
            .iter()
            .filter(|l| l.contains("> git for-each-ref"))
            .count()
    };
    let before = count(&h, cx);
    run(&h, cx, "git.checkout");
    until(&h, cx, "the ref listing is logged", |h, cx| {
        count(h, cx) > before
    });
}

#[gpui::test]
fn git_init_logs_its_command(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_folder(&h, cx, &h.dir);
    run(&h, cx, "git.init");
    until(&h, cx, "init is logged", |h, cx| {
        log_has(h, cx, "> git init")
    });
}

// ---- progress shows where VS Code shows it (AM-7D-C2-1) ----

fn slow_origin(h: &Harness, cx: &mut TestAppContext, root: &Path) {
    with_origin(h, cx, root);
    git(
        &h.dir,
        &[
            "config",
            "remote.origin.uploadpack",
            "sleep 30; git upload-pack",
        ],
    );
}

/// Cancel the running operation from another thread and let it end.
fn cancel_and_finish(h: &Harness, cx: &mut TestAppContext) {
    let token = h
        .window
        .update(cx, |wb, _, _| wb.remote_cancel_token())
        .unwrap()
        .expect("running");
    let canceller = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        token.cancel();
    });
    cx.run_until_parked();
    canceller.join().unwrap();
}

/// G2F1 M-3: the queue drains at the running operation's own end, not only through the test
/// hook: a pull asked during a stalled fetch runs once that fetch ends (here, cancelled).
#[gpui::test]
fn a_pull_asked_during_a_fetch_runs_when_the_fetch_really_ends(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    slow_origin(&h, cx, root.path());
    // Both asked without parking (parking would run the stalled fetch inline), through the
    // runner `git.fetch` and `git.pull` end in (the commands read the remotes first).
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_remote(
                RemoteKind::Fetch,
                "Fetching",
                |repo, p| repo.fetch(&Default::default(), p),
                |_, _, _, _| {},
                window,
                cx,
            );
            wb.run_remote(
                RemoteKind::Pull,
                "Pulling",
                |repo, p| repo.pull(&Default::default(), p),
                |_, _, _, _| {},
                window,
                cx,
            );
        })
        .unwrap();
    assert!(!log_has(&h, cx, "git pull"), "the pull waits");
    // Only the running fetch stalls: the pull, once it starts, reads the origin at once.
    git(
        &h.dir,
        &["config", "remote.origin.uploadpack", "git upload-pack"],
    );
    cancel_and_finish(&h, cx);
    until(&h, cx, "the waiting pull", |h, cx| {
        log_has(h, cx, "> git pull")
    });
    until(&h, cx, "the pull's end", |h, cx| {
        !h.window.update(cx, |wb, _, _| wb.remote_running()).unwrap()
    });
}

#[gpui::test]
fn a_slow_fetch_shows_no_progress_notification(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    slow_origin(&h, cx, root.path());
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_remote(
                RemoteKind::Fetch,
                "Fetching",
                |repo, p| repo.fetch(&Default::default(), p),
                |_, _, _, _| {},
                window,
                cx,
            );
            wb.remote_progress_tick(cx);
        })
        .unwrap();
    assert_eq!(notifications(&h, cx), Vec::<String>::new());
    cancel_and_finish(&h, cx);
}

#[gpui::test]
fn a_slow_fetch_shows_the_scm_progress_while_it_runs_and_clears_it_after(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    slow_origin(&h, cx, root.path());
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
    assert!(
        !h.window
            .update(cx, |wb, _, _| wb.scm_progress_shown())
            .unwrap()
    );
    assert!(h.bounds(cx, "scm-progress").is_none(), "idle: no bar");
    let token = h
        .window
        .update(cx, |wb, window, cx| {
            wb.run_remote(
                RemoteKind::Fetch,
                "Fetching",
                |repo, p| repo.fetch(&Default::default(), p),
                |_, _, _, _| {},
                window,
                cx,
            );
            wb.remote_cancel_token().expect("running")
        })
        .unwrap();
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.scm_progress_shown())
            .unwrap()
    );
    // The frame drawn while it runs has the bar. A frame is drawn directly: parking would run
    // the fetch (inline in the test executor) to its end first.
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let during = vcx.debug_bounds("scm-progress");
    let canceller = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        token.cancel();
    });
    assert!(during.is_some(), "the bar is drawn while the fetch runs");
    assert_eq!(notifications(&h, cx), Vec::<String>::new());
    cx.run_until_parked();
    canceller.join().unwrap();
    assert!(
        !h.window
            .update(cx, |wb, _, _| wb.scm_progress_shown())
            .unwrap()
    );
    assert!(h.bounds(cx, "scm-progress").is_none(), "gone after it ends");
}

#[gpui::test]
fn sync_with_support_cancellation_shows_the_cancellable_notification(cx: &mut TestAppContext) {
    let dir = scratch();
    let settings = dir.path().join("settings.json");
    std::fs::write(&settings, r#"{"git.supportCancellation": true}"#).unwrap();
    let s = settings.clone();
    let h = setup_with(cx, move |cx| nv_shell::load_user_settings(cx, s));
    let root = scratch();
    slow_origin(&h, cx, root.path());
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_remote(
                RemoteKind::Sync,
                "Syncing",
                |repo, p| repo.fetch(&Default::default(), p),
                |_, _, _, _| {},
                window,
                cx,
            );
        })
        .unwrap();
    // C2 N-3: at once, not after a delay.
    let shown: Vec<(String, Vec<String>)> = h
        .window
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
        .unwrap();
    assert_eq!(
        shown,
        vec![(
            "Syncing. Cancelling may cause serious damages to the repository".to_string(),
            vec!["Cancel".to_string()]
        )]
    );
    // A fetch with the setting on still shows none: only sync does.
    cancel_and_finish(&h, cx);
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_remote(
                RemoteKind::Fetch,
                "Fetching",
                |repo, p| repo.fetch(&Default::default(), p),
                |_, _, _, _| {},
                window,
                cx,
            );
            wb.remote_progress_tick(cx);
        })
        .unwrap();
    assert_eq!(notifications(&h, cx), Vec::<String>::new());
    cancel_and_finish(&h, cx);
}

fn cancellable_sync_harness(cx: &mut TestAppContext) -> (Harness, tempfile::TempDir) {
    let dir = scratch();
    let settings = dir.path().join("settings.json");
    std::fs::write(&settings, r#"{"git.supportCancellation": true}"#).unwrap();
    let h = setup_with(cx, move |cx| nv_shell::load_user_settings(cx, settings));
    (h, dir)
}

/// G2F1 M-4: the end of a sync's pull closes that sync's notification only. A wake that
/// comes after its sync ended, with the next sync running, leaves the next one's notification.
#[gpui::test]
fn a_late_pull_wake_closes_only_its_own_syncs_notification(cx: &mut TestAppContext) {
    let (h, _dir) = cancellable_sync_harness(cx);
    let root = scratch();
    with_origin(&h, cx, root.path());
    let start_sync = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, window, cx| {
                // Cancelled: no first-good-operation question follows.
                wb.run_remote(
                    RemoteKind::Sync,
                    "Syncing",
                    |_, _| -> Result<(), ScmError> {
                        Err(ScmError::Cancelled {
                            command: "pull".into(),
                        })
                    },
                    |_, _, _, _| {},
                    window,
                    cx,
                );
                wb.remote_cancel_token().expect("running")
            })
            .unwrap()
    };
    let first = start_sync(&h, cx);
    cx.run_until_parked();
    assert!(notifications(&h, cx).is_empty(), "the first sync ended");
    let second = start_sync(&h, cx);
    let syncing = "Syncing. Cancelling may cause serious damages to the repository".to_string();
    assert_eq!(notifications(&h, cx), [syncing.clone()]);
    h.window
        .update(cx, |wb, _, cx| wb.end_sync_notice_for_test(&first, cx))
        .unwrap();
    assert_eq!(notifications(&h, cx), [syncing], "not the first sync's");
    h.window
        .update(cx, |wb, _, cx| wb.end_sync_notice_for_test(&second, cx))
        .unwrap();
    assert!(notifications(&h, cx).is_empty(), "its own");
    cx.run_until_parked();
}

#[gpui::test]
fn a_progress_tick_redraws_nothing_when_no_notification_shows(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    slow_origin(&h, cx, root.path());
    let ticks = h
        .window
        .update(cx, |wb, window, cx| {
            wb.run_remote(
                RemoteKind::Fetch,
                "Fetching",
                |repo, p| repo.fetch(&Default::default(), p),
                |_, _, _, _| {},
                window,
                cx,
            );
            [wb.remote_progress_tick(cx), wb.remote_progress_tick(cx)]
        })
        .unwrap();
    assert_eq!(ticks, [false, false]);
    cancel_and_finish(&h, cx);
}
