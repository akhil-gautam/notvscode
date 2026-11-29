//! The checkout picker (the status bar's branch item, `git.checkout`) and new branches
//! (`git.branch`, `git.branchFrom`), in real repositories.
use crate::support;

use gpui::TestAppContext;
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

fn message(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    h.window
        .update(cx, |wb, _, cx| {
            let q = wb.quick.as_ref()?;
            q.picker.read(cx).message().map(str::to_string)
        })
        .unwrap()
}

fn head(h: &Harness) -> String {
    git(&h.dir, &["rev-parse", "--abbrev-ref", "HEAD"])
        .trim()
        .to_string()
}

/// `main` with one commit, a `feature` branch and an annotated tag `v1` on it.
fn repo(h: &Harness, cx: &mut TestAppContext) -> String {
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_all(&h.dir, "first");
    git(&h.dir, &["branch", "feature"]);
    git(&h.dir, &["tag", "-a", "v1", "-m", "v1"]);
    open_folder(h, cx, &h.dir);
    git(&h.dir, &["rev-parse", "HEAD"]).trim()[..7].to_string()
}

#[gpui::test]
fn the_branch_item_opens_the_checkout_picker(cx: &mut TestAppContext) {
    let h = setup(cx);
    let short = repo(&h, cx);
    h.click(cx, "status-branch");
    let (placeholder, rows) = picker(&h, cx);
    assert_eq!(placeholder, "Select a branch or tag to checkout");
    let labels: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(
        labels[..3],
        [
            "Create new branch...",
            "Create new branch from...",
            "Checkout detached..."
        ]
    );
    // The two branches point at one commit, so their order is git's.
    let mut branches = labels[3..5].to_vec();
    branches.sort();
    assert_eq!(branches, ["feature", "main"]);
    assert_eq!(labels[5], "v1");
    assert_eq!(
        rows.iter().map(|r| r.2.as_deref()).collect::<Vec<_>>(),
        [None, None, None, Some("branches"), None, Some("tags")]
    );
    assert_eq!(rows[3].1, short);
    assert_eq!(rows[5].1, format!("Tag at {short}"));
    // Typing filters the refs, which come before the actions.
    cx.simulate_input(h.any, "feat");
    let (_, rows) = picker(&h, cx);
    assert_eq!(rows[0].0, "feature");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(head(&h), "feature");
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.scm_branch())
            .unwrap()
            .map(|b| b.1),
        Some("feature".into())
    );
}

/// Commit everything with author and committer dates `ago` seconds back.
fn commit_ago(dir: &std::path::Path, message: &str, ago: u64) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let date = format!("@{} +0000", now - ago);
    git(dir, &["add", "-A"]);
    let out = std::process::Command::new("git")
        .args(["commit", "-q", "-m", message])
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_DATE", &date)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(out.status.success());
}

#[gpui::test]
fn ref_rows_show_the_commit_date_and_details(cx: &mut TestAppContext) {
    // `git.showReferenceDetails` (default true): the description is the commit's relative
    // date and a second line reads author, short hash and subject; the row is 44px.
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_ago(&h.dir, "first", 3 * 86_400);
    git(&h.dir, &["branch", "feature"]);
    h.file("a.txt", "two\n");
    commit_ago(&h.dir, "second change", 2 * 86_400 + 100);
    open_folder(&h, cx, &h.dir);
    let short = git(&h.dir, &["rev-parse", "HEAD"]).trim()[..7].to_string();
    let root = git(&h.dir, &["rev-parse", "feature"]).trim()[..7].to_string();
    run(&h, cx, "git.checkout");
    let (_, rows) = picker(&h, cx);
    assert_eq!(rows[3].0, "main");
    assert_eq!(rows[3].1, "2 days ago");
    // A root commit has no details (VS Code needs its parents): the short hash.
    assert_eq!(rows[4], ("feature".to_string(), root, None));
    let details: Vec<Option<Vec<nv_palette::DetailPart>>> = h
        .window
        .update(cx, |wb, _, cx| {
            let p = wb.quick.as_ref().unwrap().picker.read(cx);
            p.items().iter().map(|i| i.detail.clone()).collect()
        })
        .unwrap();
    let text: Vec<String> = details[3]
        .as_ref()
        .expect("main has a detail line")
        .iter()
        .map(|p| match p {
            nv_palette::DetailPart::Text(t) => t.clone(),
            nv_palette::DetailPart::Glyph(g) => format!("<{:x}>", g.character as u32),
        })
        .collect();
    assert_eq!(text, ["Test", "<eb8a>", &short, "<eb8a>", "second change"]);
    assert!(
        details[..3]
            .iter()
            .chain(&details[4..])
            .all(Option::is_none)
    );
    let mut bounds = |s| h.bounds(cx, s).unwrap();
    let (r2, r3, r4) = (
        bounds("palette-row-2"),
        bounds("palette-row-3"),
        bounds("palette-row-4"),
    );
    assert_eq!(r2.size.height, gpui::px(22.));
    assert_eq!(r3.size.height, gpui::px(44.));
    assert_eq!(r4.size.height, gpui::px(22.));
    assert_eq!((r3.top(), r4.top()), (r2.bottom(), r3.bottom()));
    let detail = bounds("palette-row-3-detail");
    assert!(detail.top() >= r3.top() + gpui::px(22.) && detail.bottom() <= r3.bottom());
}

#[gpui::test]
fn branch_rows_show_how_far_they_are_from_their_upstream(cx: &mut TestAppContext) {
    // VS Code's `BranchItem.description`: `{behind}↓ {ahead}↑`, then the date after a
    // `circle-small-filled` codicon.
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_ago(&h.dir, "first", 4 * 86_400);
    h.file("a.txt", "two\n");
    commit_ago(&h.dir, "second", 3 * 86_400);
    git(&h.dir, &["branch", "base"]);
    h.file("a.txt", "three\n");
    commit_ago(&h.dir, "third", 2 * 86_400 + 100);
    git(&h.dir, &["branch", "-q", "--set-upstream-to=base", "main"]);
    open_folder(&h, cx, &h.dir);
    run(&h, cx, "git.checkout");
    let (_, rows) = picker(&h, cx);
    assert_eq!(rows[3].0, "main");
    let parts = h
        .window
        .update(cx, |wb, _, cx| {
            let p = wb.quick.as_ref().unwrap().picker.read(cx);
            p.items()[3].description_parts.clone()
        })
        .unwrap()
        .expect("main's description has a codicon")
        .iter()
        .map(|p| match p {
            nv_palette::DetailPart::Text(t) => t.clone(),
            nv_palette::DetailPart::Glyph(g) => format!("<{:x}>", g.character as u32),
        })
        .collect::<Vec<_>>();
    assert_eq!(parts, ["0↓ 1↑", "<eb8a>", "2 days ago"]);
    assert_eq!(rows[3].1, "0↓ 1↑ 2 days ago");
    // The codicon is 16px, as VS Code's `.codicon` and the detail line's.
    let dot = h.bounds(cx, "palette-row-3-description-glyph-1").unwrap();
    assert_eq!(dot.size.height, gpui::px(16.));
    // `base` has no upstream: the date alone, in plain text.
    assert_eq!(rows[4].0, "base");
    assert_eq!(rows[4].1, "3 days ago");
}

#[gpui::test]
fn without_reference_details_rows_show_the_commit(cx: &mut TestAppContext) {
    // `git.showReferenceDetails: false`: VS Code reads no commit details, so no date,
    // detail line or upstream counts; the short hash instead.
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_ago(&h.dir, "first", 4 * 86_400);
    git(&h.dir, &["branch", "base"]);
    h.file("a.txt", "two\n");
    commit_ago(&h.dir, "second", 2 * 86_400);
    git(&h.dir, &["branch", "-q", "--set-upstream-to=base", "main"]);
    h.window
        .update(cx, |wb, _, _| {
            wb.settings
                .set_user(Some(r#"{ "git.showReferenceDetails": false }"#))
                .unwrap()
        })
        .unwrap();
    open_folder(&h, cx, &h.dir);
    let short = git(&h.dir, &["rev-parse", "HEAD"]).trim()[..7].to_string();
    run(&h, cx, "git.checkout");
    let (_, rows) = picker(&h, cx);
    assert_eq!(
        (rows[3].0.as_str(), rows[3].1.as_str()),
        ("main", short.as_str())
    );
    let rich = h
        .window
        .update(cx, |wb, _, cx| {
            let p = wb.quick.as_ref().unwrap().picker.read(cx);
            p.items()
                .iter()
                .any(|i| i.detail.is_some() || i.description_parts.is_some())
        })
        .unwrap();
    assert!(!rich);
}

#[gpui::test]
fn new_branch_names_are_checked_like_vs_code(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    run(&h, cx, "git.branch");
    let (placeholder, rows) = picker(&h, cx);
    assert_eq!(placeholder, "Branch name");
    assert!(rows.is_empty());
    assert_eq!(
        message(&h, cx).as_deref(),
        Some("Please provide a new branch name (Press 'Enter' to confirm or 'Escape' to cancel)")
    );
    cx.simulate_input(h.any, "main");
    assert_eq!(
        message(&h, cx).as_deref(),
        Some("Branch \"main\" already exists")
    );
    cx.simulate_keystrokes(h.any, "cmd-a backspace");
    cx.simulate_input(h.any, "my topic");
    assert_eq!(
        message(&h, cx).as_deref(),
        Some("The new branch will be \"my-topic\"")
    );
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(head(&h), "my-topic");
}

#[gpui::test]
fn a_branch_from_a_tag_and_a_detached_checkout(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    h.file("a.txt", "two\n");
    commit_all(&h.dir, "second");
    run(&h, cx, "git.branchFrom");
    let (placeholder, _) = picker(&h, cx);
    assert_eq!(placeholder, "Select a ref to create the branch from");
    cx.simulate_input(h.any, "v1");
    cx.simulate_keystrokes(h.any, "down enter");
    cx.run_until_parked();
    cx.simulate_input(h.any, "from-tag");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(head(&h), "from-tag");
    assert_eq!(
        std::fs::read_to_string(h.dir.join("a.txt")).unwrap(),
        "one\n",
        "the branch starts at the tag"
    );
    // Detached: the picker has no tags.
    run(&h, cx, "git.checkoutDetached");
    let (placeholder, rows) = picker(&h, cx);
    assert_eq!(placeholder, "Select a branch to checkout in detached mode");
    assert!(rows.iter().all(|r| r.0 != "v1"));
    cx.simulate_input(h.any, "main");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(head(&h), "HEAD");
    assert_eq!(
        std::fs::read_to_string(h.dir.join("a.txt")).unwrap(),
        "two\n"
    );
}

#[gpui::test]
fn a_typed_name_creates_a_branch_from_the_checkout_picker(cx: &mut TestAppContext) {
    let h = setup(cx);
    let short = repo(&h, cx);
    h.file("a.txt", "two\n");
    commit_all(&h.dir, "second");
    let actions = [
        "Create new branch...",
        "Create new branch from...",
        "Checkout detached...",
    ];
    // The actions always show, after the matching refs (VS Code's `alwaysShow`).
    run(&h, cx, "git.checkout");
    cx.simulate_input(h.any, "feat");
    let (_, rows) = picker(&h, cx);
    let labels: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(labels, ["feature", actions[0], actions[1], actions[2]]);
    assert_eq!(
        rows.iter().map(|r| r.2.as_deref()).collect::<Vec<_>>(),
        [Some("branches"), Some(""), None, None]
    );
    cx.simulate_keystrokes(h.any, "escape");
    // A name no ref matches: Enter on "Create new branch..." creates it, with no name box.
    run(&h, cx, "git.checkout");
    cx.simulate_input(h.any, "my topic");
    let (_, rows) = picker(&h, cx);
    assert_eq!(
        rows.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(),
        actions
    );
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(head(&h), "my-topic");
    assert!(h.window.update(cx, |wb, _, _| wb.quick.is_none()).unwrap());
    // "Create new branch from..." keeps the name for after the ref; HEAD comes first.
    run(&h, cx, "git.checkout");
    cx.simulate_input(h.any, "from-v1");
    cx.simulate_keystrokes(h.any, "down enter");
    cx.run_until_parked();
    let (placeholder, rows) = picker(&h, cx);
    assert_eq!(placeholder, "Select a ref to create the branch from");
    let now = git(&h.dir, &["rev-parse", "HEAD"]).trim()[..7].to_string();
    assert_eq!(rows[0], ("HEAD".to_string(), now, None));
    assert_eq!(rows[1].2.as_deref(), Some("branches"));
    cx.simulate_input(h.any, "v1");
    let (_, rows) = picker(&h, cx);
    assert_eq!(
        rows.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(),
        ["HEAD", "v1"]
    );
    cx.simulate_keystrokes(h.any, "down enter");
    cx.run_until_parked();
    assert_eq!(head(&h), "from-v1");
    assert!(h.window.update(cx, |wb, _, _| wb.quick.is_none()).unwrap());
    assert_eq!(
        git(&h.dir, &["rev-parse", "HEAD"]).trim()[..7],
        short,
        "the branch starts at the tag"
    );
}

#[gpui::test]
fn the_branch_name_box_stays_open_when_focus_leaves(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h, cx);
    run(&h, cx, "git.branch");
    cx.simulate_input(h.any, "keep");
    h.window
        .update(cx, |wb, window, cx| window.focus(&wb.focus_handle, cx))
        .unwrap();
    cx.run_until_parked();
    let text = h
        .window
        .update(cx, |wb, _, cx| {
            wb.quick.as_ref().map(|q| q.picker.read(cx).query(cx))
        })
        .unwrap();
    assert_eq!(text.as_deref(), Some("keep"), "ignoreFocusOut");
}

/// `main` and `feature` differ in `a.txt`'s first line; on `main`, `a.txt`'s last line is
/// changed and not committed, and `new.txt` is untracked: `git checkout feature` refuses.
fn dirty_checkout(h: &Harness, cx: &mut TestAppContext) {
    init_repo(&h.dir);
    h.file("a.txt", "1\n2\n3\n");
    commit_all(&h.dir, "first");
    git(&h.dir, &["checkout", "-q", "-b", "feature"]);
    h.file("a.txt", "F\n2\n3\n");
    commit_all(&h.dir, "feature change");
    git(&h.dir, &["checkout", "-q", "main"]);
    open_folder(h, cx, &h.dir);
    h.file("a.txt", "1\n2\nL\n");
    h.file("new.txt", "untracked\n");
    run(h, cx, "git.refresh");
    run(h, cx, "git.checkout");
    cx.simulate_input(h.any, "feature");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(head(h), "main");
    // The checkout picker's own catch (GE 657285), not createCommand's table.
    assert_eq!(
        cx.pending_prompt().map(|p| p.0),
        Some("Your local changes would be overwritten by checkout.".into())
    );
}

fn until(h: &Harness, cx: &mut TestAppContext, what: &str, f: impl Fn(&Harness) -> bool) {
    for _ in 0..200 {
        cx.run_until_parked();
        if f(h) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    panic!("timed out: {what}");
}

fn read(h: &Harness, name: &str) -> String {
    std::fs::read_to_string(h.dir.join(name)).unwrap_or_default()
}

fn stashes(h: &Harness) -> Vec<String> {
    git(&h.dir, &["stash", "list"])
        .lines()
        .map(str::to_string)
        .collect()
}

fn quick_placeholder(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.quick
                .as_ref()
                .map(|q| q.picker.read(cx).placeholder(cx).to_string())
        })
        .unwrap()
}

#[gpui::test]
fn stash_and_checkout_stashes_with_untracked_files_and_keeps_the_stash(cx: &mut TestAppContext) {
    let h = setup(cx);
    dirty_checkout(&h, cx);
    cx.simulate_prompt_answer("Stash & Checkout");
    cx.run_until_parked();
    // `_stash(repository, true)`: the stash message box first.
    assert_eq!(quick_placeholder(&h, cx).as_deref(), Some("Stash message"));
    cx.simulate_input(h.any, "before feature");
    cx.simulate_keystrokes(h.any, "enter");
    until(&h, cx, "the checkout", |h| head(h) == "feature");
    // No pop: the changes stay in the stash, untracked file included (`stash push -u`).
    let list = stashes(&h);
    assert_eq!(list.len(), 1, "{list:?}");
    assert!(list[0].ends_with("before feature"), "{list:?}");
    assert_eq!(read(&h, "a.txt"), "F\n2\n3\n");
    assert!(!h.dir.join("new.txt").exists());
    assert!(cx.pending_prompt().is_none());
}

#[gpui::test]
fn escape_in_the_stash_message_box_checks_nothing_out(cx: &mut TestAppContext) {
    let h = setup(cx);
    dirty_checkout(&h, cx);
    cx.simulate_prompt_answer("Migrate Changes");
    cx.run_until_parked();
    assert_eq!(quick_placeholder(&h, cx).as_deref(), Some("Stash message"));
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert_eq!(head(&h), "main");
    assert!(stashes(&h).is_empty());
    assert_eq!(read(&h, "a.txt"), "1\n2\nL\n");
}

#[gpui::test]
fn migrate_changes_stashes_checks_out_and_pops_the_stash(cx: &mut TestAppContext) {
    let h = setup(cx);
    dirty_checkout(&h, cx);
    cx.simulate_prompt_answer("Migrate Changes");
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "enter");
    until(&h, cx, "the checkout and the pop", |h| {
        head(h) == "feature" && h.dir.join("new.txt").exists()
    });
    until(&h, cx, "the stash dropped", |h| stashes(h).is_empty());
    // `stashPopLatest`: the change merges into feature's version of the file.
    assert_eq!(read(&h, "a.txt"), "F\n2\nL\n");
    assert_eq!(read(&h, "new.txt"), "untracked\n");
}

#[gpui::test]
fn a_migrated_change_that_conflicts_is_left_in_the_stash_with_a_warning(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_all(&h.dir, "first");
    git(&h.dir, &["checkout", "-q", "-b", "feature"]);
    h.file("a.txt", "on feature\n");
    commit_all(&h.dir, "feature change");
    git(&h.dir, &["checkout", "-q", "main"]);
    open_folder(&h, cx, &h.dir);
    h.file("a.txt", "uncommitted\n");
    run(&h, cx, "git.refresh");
    run(&h, cx, "git.checkout");
    cx.simulate_input(h.any, "feature");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    cx.simulate_prompt_answer("Migrate Changes");
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "enter");
    until(&h, cx, "the conflicted pop", |h| {
        read(h, "a.txt").contains("<<<<<<<")
    });
    assert_eq!(head(&h), "feature");
    // `git stash pop` keeps a stash it could not apply cleanly; StashConflict's warning.
    assert_eq!(stashes(&h).len(), 1);
    let warned = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| {
                wb.notifications().items().iter().any(|n| {
                    n.raw_message()
                        .starts_with("There are merge conflicts while applying the stash.")
                })
            })
            .unwrap()
    };
    for _ in 0..200 {
        cx.run_until_parked();
        if warned(&h, cx) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    panic!("timed out: the warning");
}

#[gpui::test]
fn force_checkout_discards_the_changes_then_checks_out(cx: &mut TestAppContext) {
    let h = setup(cx);
    dirty_checkout(&h, cx);
    cx.simulate_prompt_answer("Force Checkout");
    cx.run_until_parked();
    // `cleanAll`: the working tree group (tracked and untracked, `git.untrackedChanges`
    // mixed) through the discard question.
    let (question, _) = cx.pending_prompt().expect("the discard question");
    assert!(question.ends_with("Are you sure you want to discard changes in 'a.txt'?\n\nThis is IRREVERSIBLE!\nYour current working set will be FOREVER LOST if you proceed."), "{question}");
    // Only the tracked file: the untracked one would go to the user's Trash.
    cx.simulate_prompt_answer("Discard 1 Tracked File");
    until(&h, cx, "the checkout", |h| head(h) == "feature");
    assert_eq!(read(&h, "a.txt"), "F\n2\n3\n");
    assert_eq!(read(&h, "new.txt"), "untracked\n");
    assert!(stashes(&h).is_empty());
}

#[gpui::test]
fn force_checkout_with_the_discard_cancelled_retries_and_shows_the_git_error(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    dirty_checkout(&h, cx);
    cx.simulate_prompt_answer("Force Checkout");
    cx.run_until_parked();
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    // `cleanAll` returns either way and `m.run` runs again; its refusal is not caught a
    // second time, so createCommand's table shows it (GE 697671).
    let mut prompt = None;
    for _ in 0..200 {
        cx.run_until_parked();
        prompt = cx.pending_prompt().map(|p| p.0);
        if prompt.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert_eq!(
        prompt,
        Some("Please clean your repository working tree before checkout.".into())
    );
    assert_eq!(head(&h), "main");
    cx.simulate_prompt_answer("Show Command Output");
    cx.run_until_parked();
    let text = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_view().map(|v| v.read(cx).editor().text())
        })
        .unwrap()
        .unwrap_or_default();
    assert!(
        text.contains("> git checkout") && text.contains("would be overwritten by checkout"),
        "{text}"
    );
}
