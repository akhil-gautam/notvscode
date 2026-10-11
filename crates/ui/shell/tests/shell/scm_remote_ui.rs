//! The status bar's sync item, the Source Control view's publish and sync button and its "..."
//! menu (git extension 1.141.0: `Bv.command` at 476692, `getPublishBranchActionButton` and
//! `getSyncChangesActionButton` at 434641, `syncLabel` / `syncTooltip` at 557906, the
//! `scm/title` menus in package.json).
use crate::support;

use gpui::TestAppContext;
use nv_command::Registry;
use nv_keymap::{ContextKeys, Keymap};
use nv_scm::{BranchInfo, Remote, Upstream};
use nv_shell::{
    context_menus::{MENU_ITEMS, SCM_TITLE, build_menu},
    git_remote::RemoteKind,
    globals::AppHandler,
    scm_sync::{ActionButton, ButtonInputs, SyncInputs, SyncItem, action_button, sync_item},
};
use nv_widgets::context_menu::Entry;
use std::path::{Path, PathBuf};
use support::{
    Harness,
    git::{commit_all, git, init_repo, open_folder},
    setup, setup_with,
};

fn branch(ahead: u32, behind: u32) -> BranchInfo {
    BranchInfo {
        name: Some("main".into()),
        commit: "abc".into(),
        upstream: Some(Upstream {
            remote: "origin".into(),
            name: "main".into(),
            ahead,
            behind,
        }),
    }
}

fn no_upstream() -> BranchInfo {
    BranchInfo {
        upstream: None,
        ..branch(0, 0)
    }
}

fn remote(name: &str, read_only: bool) -> Remote {
    Remote {
        name: name.into(),
        fetch_url: Some("/r".into()),
        push_url: None,
        is_read_only: read_only,
    }
}

fn item(branch: Option<&BranchInfo>, remotes: &[Remote]) -> Option<SyncItem> {
    sync_item(&SyncInputs {
        enabled: true,
        branch,
        remotes,
        checkout: false,
        commit: false,
        syncing: false,
    })
}

fn row(i: Option<SyncItem>) -> (String, String, Option<&'static str>) {
    let i = i.expect("an item");
    (i.text, i.tooltip, i.command)
}

// ---- the status bar item ----

#[test]
fn the_sync_item_shows_ahead_and_behind_and_the_right_tooltip() {
    let origin = [remote("origin", false)];
    let cases: [(BranchInfo, &[Remote], &str, &str); 5] = [
        (branch(0, 0), &origin, "$(sync)", "Synchronize Changes"),
        (
            branch(0, 2),
            &origin,
            "$(sync) 2\u{2193} 0\u{2191}",
            "Pull 2 commits from origin/main",
        ),
        (
            branch(3, 0),
            &origin,
            "$(sync) 0\u{2193} 3\u{2191}",
            "Push 3 commits to origin/main",
        ),
        (
            branch(3, 2),
            &origin,
            "$(sync) 2\u{2193} 3\u{2191}",
            "Pull 2 and push 3 commits between origin/main",
        ),
        (
            branch(3, 2),
            &[remote("origin", true)],
            "$(sync) 2\u{2193}",
            "Pull 2 commits from origin/main",
        ),
    ];
    for (b, remotes, text, tooltip) in cases {
        assert_eq!(
            row(item(Some(&b), remotes)),
            (text.to_string(), tooltip.to_string(), Some("git.sync")),
            "{text}"
        );
    }
}

#[test]
fn without_an_upstream_it_offers_to_publish() {
    let b = no_upstream();
    assert_eq!(
        row(item(Some(&b), &[remote("origin", false)])),
        (
            "$(cloud-upload)".into(),
            "Publish Branch".into(),
            Some("git.publish")
        )
    );
}

#[test]
fn without_a_branch_it_does_nothing_and_without_remotes_there_is_no_item() {
    let detached = BranchInfo {
        name: None,
        commit: "abc".into(),
        upstream: None,
    };
    assert_eq!(
        row(item(Some(&detached), &[remote("origin", false)])),
        ("$(sync)".into(), String::new(), None)
    );
    let unborn = BranchInfo {
        commit: String::new(),
        ..no_upstream()
    };
    assert_eq!(row(item(Some(&unborn), &[remote("origin", false)])).2, None);
    assert_eq!(item(Some(&branch(1, 1)), &[]), None, "no remotes");
    let off = sync_item(&SyncInputs {
        enabled: false,
        branch: Some(&branch(1, 1)),
        remotes: &[remote("origin", false)],
        checkout: false,
        commit: false,
        syncing: false,
    });
    assert_eq!(off, None, "git.enableStatusBarSync off");
}

#[test]
fn while_busy_it_has_no_command_and_says_so() {
    let b = branch(1, 1);
    let remotes = [remote("origin", false)];
    let busy = |checkout, commit, syncing| {
        sync_item(&SyncInputs {
            enabled: true,
            branch: Some(&b),
            remotes: &remotes,
            checkout,
            commit,
            syncing,
        })
        .unwrap()
    };
    let checkout = busy(true, false, false);
    assert_eq!(
        (
            checkout.command,
            checkout.tooltip.as_str(),
            checkout.spinning
        ),
        (None, "Checking Out Changes...", false)
    );
    let commit = busy(false, true, false);
    assert_eq!(
        (commit.command, commit.tooltip.as_str()),
        (None, "Committing Changes...")
    );
    let syncing = busy(false, false, true);
    assert_eq!(
        (
            syncing.command,
            syncing.tooltip.as_str(),
            syncing.spinning,
            syncing.text.as_str()
        ),
        (
            None,
            "Synchronizing Changes...",
            true,
            "$(sync~spin) 1\u{2193} 1\u{2191}"
        )
    );
}

// ---- the action button ----

fn button(b: &BranchInfo, edit: impl FnOnce(&mut ButtonInputs)) -> Option<ActionButton> {
    let remotes = [remote("origin", false)];
    let mut inputs = ButtonInputs {
        branch: Some(b),
        remotes: &remotes,
        has_changes_to_commit: false,
        merge: false,
        rebase: false,
        checkout: false,
        commit: false,
        syncing: false,
        publish: true,
        sync: true,
    };
    edit(&mut inputs);
    action_button(&inputs)
}

#[test]
fn the_action_button_publishes_or_syncs_and_is_disabled_while_syncing() {
    let publish = button(&no_upstream(), |_| {}).unwrap();
    assert_eq!(
        (
            publish.title.as_str(),
            publish.tooltip.as_str(),
            publish.command,
            publish.enabled
        ),
        (
            "$(cloud-upload) Publish Branch",
            "Publish Branch \"main\"",
            "git.publish",
            true
        )
    );
    let spinning = button(&no_upstream(), |i| i.syncing = true).unwrap();
    assert_eq!(
        (
            spinning.title.as_str(),
            spinning.tooltip.as_str(),
            spinning.enabled
        ),
        (
            "$(sync~spin) Publish Branch",
            "Publishing Branch \"main\"...",
            false
        )
    );
    let sync = button(&branch(2, 1), |_| {}).unwrap();
    assert_eq!(
        (
            sync.title.as_str(),
            sync.tooltip.as_str(),
            sync.command,
            sync.enabled
        ),
        (
            "$(sync) Sync Changes 1$(arrow-down) 2$(arrow-up)",
            "Pull 1 and push 2 commits between origin/main",
            "git.sync",
            true
        )
    );
    let behind = button(&branch(0, 3), |_| {}).unwrap();
    assert_eq!(behind.title, "$(sync) Sync Changes 3$(arrow-down)");
    let running = button(&branch(2, 1), |i| i.syncing = true).unwrap();
    assert_eq!(
        (
            running.tooltip.as_str(),
            running.enabled,
            running.title.as_str()
        ),
        (
            "Synchronizing Changes...",
            false,
            "$(sync~spin) Sync Changes 1$(arrow-down) 2$(arrow-up)"
        )
    );
    assert!(
        !button(&branch(2, 1), |i| i.checkout = true)
            .unwrap()
            .enabled
    );
    // In sync: the commit button stays.
    assert_eq!(button(&branch(0, 0), |_| {}), None);
    // Changes to commit, a commit, a merge or a rebase in progress: not these buttons.
    assert_eq!(
        button(&no_upstream(), |i| i.has_changes_to_commit = true),
        None
    );
    assert_eq!(button(&no_upstream(), |i| i.merge = true), None);
    assert_eq!(button(&branch(1, 0), |i| i.rebase = true), None);
    assert_eq!(button(&branch(1, 0), |i| i.commit = true), None);
}

#[test]
fn show_action_button_settings_hide_them() {
    assert_eq!(button(&no_upstream(), |i| i.publish = false), None);
    assert_eq!(button(&branch(1, 0), |i| i.sync = false), None);
    assert!(button(&branch(1, 0), |i| i.publish = false).is_some());
}

// ---- the "..." menu ----

fn registry() -> Registry<AppHandler> {
    let mut r = Registry::new();
    nv_shell::commands::register_workbench_commands(&mut r);
    r
}

fn labels(entries: &[Entry]) -> Vec<String> {
    entries
        .iter()
        .map(|e| match e {
            Entry::Separator => "|".to_string(),
            Entry::Item(i) => i.label.to_string(),
            Entry::Submenu(s) => format!("{} > [{}]", s.label, labels(&s.entries).join(", ")),
        })
        .collect()
}

fn scm_keys(force: bool) -> ContextKeys {
    let mut k = ContextKeys::new();
    k.set("scmProvider", "git");
    k.set("gitState", "idle");
    k.set_bool("config.git.allowForcePush", force);
    k
}

#[test]
fn the_more_menu_has_vs_codes_groups_in_order() {
    let entries = build_menu(
        MENU_ITEMS,
        SCM_TITLE,
        &scm_keys(false),
        &registry(),
        &Keymap::new(),
    );
    let rows = labels(&entries);
    // Header, a separator, the submenus, a separator, the footer. `git.clone` is not
    // registered yet, so Clone is hidden; so are the submenus without a registered row.
    assert_eq!(rows[..4], ["Pull", "Push", "Checkout to...", "Fetch"]);
    assert_eq!(rows[4], "|");
    let names: Vec<&str> = rows[5..11]
        .iter()
        .map(|r| r.split(" > ").next().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "Commit",
            "Changes",
            "Pull, Push",
            "Branch",
            "Remote",
            "Tags"
        ]
    );
    assert_eq!(rows[11], "|");
    assert_eq!(rows[12], "Show Git Output");
    assert_eq!(rows.len(), 13);
    assert!(!rows.iter().any(|r| r == "Clone"));

    let pull_push = |force| {
        let entries = build_menu(
            MENU_ITEMS,
            SCM_TITLE,
            &scm_keys(force),
            &registry(),
            &Keymap::new(),
        );
        entries
            .into_iter()
            .find_map(|e| match e {
                Entry::Submenu(s) if s.label == "Pull, Push" => Some(labels(&s.entries)),
                _ => None,
            })
            .unwrap()
    };
    let with = pull_push(true);
    assert_eq!(
        with,
        [
            "Sync",
            "Sync (Rebase)",
            "|",
            "Pull",
            "Pull (Rebase)",
            "Pull from...",
            "|",
            "Push",
            "Push (Force)",
            "Push to...",
            "Push to... (Force)",
            "|",
            "Fetch",
            "Fetch (Prune)",
            "Fetch From All Remotes"
        ]
    );
    let without = pull_push(false);
    assert!(!without.iter().any(|r| r.contains("Force")), "{without:?}");
    assert_eq!(without.iter().filter(|r| *r != "|").count(), 10);
    // A running operation hides Sync (Rebase) (`gitState == idle`).
    let mut busy = scm_keys(false);
    busy.set("gitState", "running");
    let entries = build_menu(MENU_ITEMS, SCM_TITLE, &busy, &registry(), &Keymap::new());
    assert!(!labels(&entries).join(",").contains("Sync (Rebase)"));
    // Without a repository there is no menu.
    let none = build_menu(
        MENU_ITEMS,
        SCM_TITLE,
        &ContextKeys::new(),
        &registry(),
        &Keymap::new(),
    );
    assert!(none.is_empty());
}

// ---- in a window, with real repositories ----

fn scratch() -> tempfile::TempDir {
    support::git::isolate();
    tempfile::tempdir().unwrap()
}

fn with_origin(h: &Harness, cx: &mut TestAppContext, root: &Path, upstream: bool) -> PathBuf {
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_all(&h.dir, "first");
    let bare = root.join("origin.git");
    git(root, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
    git(&h.dir, &["remote", "add", "origin", bare.to_str().unwrap()]);
    if upstream {
        git(&h.dir, &["push", "-q", "-u", "origin", "main"]);
    }
    open_folder(h, cx, &h.dir);
    cx.run_until_parked();
    bare
}

/// Poll with real time while the background status read runs.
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

fn sync_item_of(h: &Harness, cx: &mut TestAppContext) -> Option<SyncItem> {
    h.window
        .update(cx, |wb, _, _| wb.scm_sync_item().map(|i| (*i).clone()))
        .unwrap()
}

#[gpui::test]
fn a_frame_that_changes_nothing_shares_the_sync_item(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    with_origin(&h, cx, root.path(), false);
    until(&h, cx, "publish", |h, cx| {
        sync_item_of(h, cx).is_some_and(|i| i.command == Some("git.publish"))
    });
    let (a, b) = h
        .window
        .update(cx, |wb, _, _| (wb.scm_sync_item(), wb.scm_sync_item()))
        .unwrap();
    let (a, b) = (a.expect("an item"), b.expect("an item"));
    assert!(std::rc::Rc::ptr_eq(&a, &b));
}

fn refresh(h: &Harness, cx: &mut TestAppContext) {
    h.window
        .update(cx, |wb, window, cx| wb.refresh_scm(window, cx))
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn the_item_follows_the_repository(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    let bare = with_origin(&h, cx, root.path(), true);
    until(&h, cx, "in sync", |h, cx| {
        sync_item_of(h, cx).is_some_and(|i| i.text == "$(sync)" && i.command == Some("git.sync"))
    });
    // A local commit: ahead 1.
    h.file("b.txt", "b\n");
    commit_all(&h.dir, "second");
    refresh(&h, cx);
    until(&h, cx, "ahead", |h, cx| {
        sync_item_of(h, cx).is_some_and(|i| i.text == "$(sync) 0\u{2193} 1\u{2191}")
    });
    // The remote moved: fetch, then behind 1 as well.
    let other = root.path().join("other");
    git(
        root.path(),
        &[
            "clone",
            "-q",
            bare.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    for (k, v) in [
        ("user.name", "O"),
        ("user.email", "o@example.com"),
        ("commit.gpgsign", "false"),
    ] {
        git(&other, &["config", k, v]);
    }
    std::fs::write(other.join("c.txt"), "c\n").unwrap();
    commit_all(&other, "remote");
    git(&other, &["push", "-q", "origin", "main"]);
    git(&h.dir, &["fetch", "-q"]);
    refresh(&h, cx);
    until(&h, cx, "ahead and behind", |h, cx| {
        sync_item_of(h, cx).is_some_and(|i| {
            i.text == "$(sync) 1\u{2193} 1\u{2191}"
                && i.tooltip == "Pull 1 and push 1 commits between origin/main"
        })
    });
    // The status bar shows it right after the branch item, and a click runs `git.sync`.
    assert!(h.bounds(cx, "status-sync").is_some());
    let (branch_x, sync_x) = (
        h.bounds(cx, "status-branch").unwrap().origin.x,
        h.bounds(cx, "status-sync").unwrap().origin.x,
    );
    assert!(sync_x > branch_x, "after the branch item");
}

#[gpui::test]
fn a_branch_without_an_upstream_shows_publish_in_both_places(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    with_origin(&h, cx, root.path(), false);
    until(&h, cx, "publish", |h, cx| {
        sync_item_of(h, cx).is_some_and(|i| i.command == Some("git.publish"))
    });
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
    let a = h
        .window
        .update(cx, |wb, _, _| wb.scm_action_button())
        .unwrap()
        .unwrap();
    assert_eq!(a.title, "$(cloud-upload) Publish Branch");
    assert!(
        h.bounds(cx, "scm-action-button").is_some(),
        "the button is drawn"
    );
    assert!(
        h.bounds(cx, "scm-commit-button").is_none(),
        "in place of the commit button"
    );
    // Nothing is computed again by a frame that changes nothing.
    let before = h
        .window
        .update(cx, |wb, _, _| wb.scm_sync_computes())
        .unwrap();
    for _ in 0..3 {
        h.window
            .update(cx, |wb, _, _| {
                let _ = (wb.scm_sync_item(), wb.scm_action_button());
            })
            .unwrap();
        cx.run_until_parked();
    }
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.scm_sync_computes())
            .unwrap(),
        before
    );
    // A change makes the commit button come back.
    h.file("a.txt", "changed\n");
    refresh(&h, cx);
    until(&h, cx, "commit button", |h, cx| {
        h.bounds(cx, "scm-commit-button").is_some()
    });
    assert!(h.bounds(cx, "scm-action-button").is_none());
}

#[gpui::test]
fn the_settings_hide_the_item_and_the_buttons(cx: &mut TestAppContext) {
    let dir = scratch();
    let settings = dir.path().join("settings.json");
    std::fs::write(
        &settings,
        r#"{"git.enableStatusBarSync": false, "git.showActionButton": {"publish": false}}"#,
    )
    .unwrap();
    let s = settings.clone();
    let h = setup_with(cx, move |cx| nv_shell::load_user_settings(cx, s));
    let root = scratch();
    with_origin(&h, cx, root.path(), false);
    until(&h, cx, "branch read", |h, cx| {
        h.window
            .update(cx, |wb, _, _| wb.scm.branch.is_some())
            .unwrap()
    });
    assert_eq!(sync_item_of(&h, cx), None);
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.scm_action_button())
            .unwrap(),
        None
    );
    assert!(h.bounds(cx, "status-sync").is_none());
}

#[gpui::test]
fn while_syncing_the_item_spins_and_the_button_is_disabled(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    with_origin(&h, cx, root.path(), true);
    until(&h, cx, "branch read", |h, cx| {
        h.window
            .update(cx, |wb, _, _| wb.scm.branch.is_some())
            .unwrap()
    });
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
                RemoteKind::Sync,
                "Syncing",
                |repo, p| repo.fetch(&Default::default(), p),
                |_, _, _, _| {},
                window,
                cx,
            );
            wb.remote_cancel_token().expect("running")
        })
        .unwrap();
    let item = sync_item_of(&h, cx).unwrap();
    assert_eq!(
        (
            item.text.as_str(),
            item.command,
            item.spinning,
            item.tooltip.as_str()
        ),
        ("$(sync~spin)", None, true, "Synchronizing Changes...")
    );
    let canceller = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        token.cancel();
    });
    cx.run_until_parked();
    canceller.join().unwrap();
    assert_eq!(
        sync_item_of(&h, cx).unwrap().text,
        "$(sync)",
        "the spin ends with the operation"
    );
}

#[gpui::test]
fn the_more_button_opens_the_menu(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    with_origin(&h, cx, root.path(), true);
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
    h.click(cx, "scm-title-more");
    let open = h
        .window
        .update(cx, |wb, _, _| wb.context_menu_open())
        .unwrap();
    assert!(open, "the menu opens");
    let rows = h
        .window
        .update(cx, |wb, _, cx| wb.context_menu_entries(cx))
        .unwrap()
        .unwrap();
    let rows = labels(&rows);
    assert_eq!(rows[..4], ["Pull", "Push", "Checkout to...", "Fetch"]);
}
