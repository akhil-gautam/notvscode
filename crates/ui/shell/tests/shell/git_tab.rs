//! The Git tab: its graph, search, details, actions with their way back, and editing commits.
use crate::support;
use gpui::{Entity, TestAppContext};
use nv_scm::rewrite::Action;
use nv_shell::git_tab::{Act, GitTab, Pick, Section, SideRow};
use support::{
    Harness,
    git::{commit_all, git, init_repo, open_folder},
    setup,
};

/// main: one, two, three, merge of `side`; a tag, a change that is not committed.
fn repo(h: &Harness) {
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_all(&h.dir, "one\n\nThe body of one.");
    git(&h.dir, &["checkout", "-q", "-b", "side"]);
    h.file("side.txt", "s\n");
    commit_all(&h.dir, "on the side");
    git(&h.dir, &["checkout", "-q", "main"]);
    h.file("a.txt", "one\ntwo\n");
    commit_all(&h.dir, "two");
    h.file("b.txt", "bee\n");
    commit_all(&h.dir, "three");
    git(
        &h.dir,
        &["merge", "-q", "--no-ff", "-m", "merge side", "side"],
    );
    git(&h.dir, &["tag", "v1", "HEAD~"]);
}

fn run(h: &Harness, cx: &mut TestAppContext, id: &str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn open(h: &Harness, cx: &mut TestAppContext) -> Entity<GitTab> {
    open_folder(h, cx, &h.dir);
    run(h, cx, "notvscode.git.open");
    let tab = h
        .window
        .update(cx, |wb, _, _| wb.git_tab())
        .unwrap()
        .expect("the tab is open");
    settle(h, cx, &tab);
    tab
}

fn settle(h: &Harness, cx: &mut TestAppContext, tab: &Entity<GitTab>) {
    let _ = h;
    for _ in 0..200 {
        cx.run_until_parked();
        if tab.read_with(cx, |t, _| t.is_settled()) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("the tab did not settle");
}

fn act(h: &Harness, cx: &mut TestAppContext, tab: &Entity<GitTab>, act: Act) {
    h.window
        .update(cx, |_, w, cx| tab.update(cx, |t, cx| t.act(act, w, cx)))
        .unwrap();
    settle(h, cx, tab);
}

fn subjects(cx: &mut TestAppContext, tab: &Entity<GitTab>) -> Vec<String> {
    tab.read_with(cx, |t, _| t.subjects())
}

fn hash(h: &Harness, rev: &str) -> String {
    git(&h.dir, &["rev-parse", rev]).trim().to_string()
}

#[gpui::test]
fn the_tab_shows_the_graph_and_what_a_commit_changed(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h);
    let tab = open(&h, cx);
    let all = subjects(cx, &tab);
    assert_eq!(all.len(), 5);
    assert_eq!(all[0], "merge side");
    assert_eq!(all[4], "one");
    for id in ["git-graph", "git-commit-4", "git-details", "git-search"] {
        assert!(h.bounds(cx, id).is_some(), "{id} is not drawn");
    }
    h.click(cx, "git-commit-4");
    settle(&h, cx, &tab);
    tab.read_with(cx, |t, _| {
        let d = t.detail().unwrap();
        assert_eq!(
            (d.title.as_str(), d.body.as_str()),
            ("one", "The body of one.")
        );
        assert_eq!(d.files.len(), 1);
        assert_eq!(d.files[0].lines, Some((1, 0)));
    });
    // Its file opens as a change, in a tab of its own.
    let tabs = h.tabs(cx);
    h.click(cx, "git-file-0");
    assert_eq!(h.tabs(cx), tabs + 1);
}

#[gpui::test]
fn uncommitted_changes_are_the_first_row_and_go_when_committed(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h);
    h.file("a.txt", "changed\n");
    let tab = open(&h, cx);
    assert_eq!(subjects(cx, &tab)[0], "Uncommitted changes");
    tab.read_with(cx, |t, _| assert_eq!(t.picked(), Some(&Pick::Working)));
    assert!(h.bounds(cx, "git-open-scm").is_some());
    commit_all(&h.dir, "four");
    run(&h, cx, "git.refresh");
    settle(&h, cx, &tab);
    assert_eq!(subjects(cx, &tab)[0], "four");
}

#[gpui::test]
fn the_keyboard_walks_the_graph_and_escape_leaves_a_search(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h);
    let tab = open(&h, cx);
    cx.simulate_keystrokes(h.any, "down down");
    settle(&h, cx, &tab);
    let third = tab.read_with(cx, |t, _| {
        (t.subjects()[2].clone(), t.detail().unwrap().title.clone())
    });
    assert_eq!(third.0, third.1);
    h.window
        .update(cx, |_, w, cx| {
            tab.update(cx, |t, cx| t.set_search("SIDE", w, cx))
        })
        .unwrap();
    settle(&h, cx, &tab);
    assert_eq!(subjects(cx, &tab), ["merge side", "on the side"]);
    cx.simulate_keystrokes(h.any, "escape");
    settle(&h, cx, &tab);
    assert_eq!(subjects(cx, &tab).len(), 5);
}

#[gpui::test]
fn a_reset_is_undone_from_the_toolbar(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h);
    let tab = open(&h, cx);
    let before = hash(&h, "HEAD");
    let to = hash(&h, "HEAD~2");
    act(
        &h,
        cx,
        &tab,
        Act::Reset(to.clone(), nv_scm::rewrite::ResetMode::Hard),
    );
    assert_eq!(hash(&h, "HEAD"), to);
    tab.read_with(cx, |t, _| assert_eq!(t.undo_label(), Some("reset")));
    h.click(cx, "git-undo");
    settle(&h, cx, &tab);
    assert_eq!(hash(&h, "HEAD"), before);
    tab.read_with(cx, |t, _| assert_eq!(t.undo_label(), None));
}

#[gpui::test]
fn a_branch_is_named_in_the_tab_and_made_at_the_commit(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h);
    let tab = open(&h, cx);
    let at = hash(&h, "HEAD~2");
    act(&h, cx, &tab, Act::NewBranch(at.clone()));
    assert!(h.bounds(cx, "git-answer").is_some());
    cx.simulate_input(h.any, "my topic");
    cx.simulate_keystrokes(h.any, "enter");
    settle(&h, cx, &tab);
    assert_eq!(hash(&h, "my-topic"), at);
    assert_eq!(
        git(&h.dir, &["branch", "--show-current"]).trim(),
        "my-topic"
    );
}

#[gpui::test]
fn a_failed_operation_says_why_in_the_tab(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h);
    let tab = open(&h, cx);
    act(&h, cx, &tab, Act::Merge("no-such-branch".into()));
    tab.read_with(cx, |t, _| {
        let e = t.error().expect("an error");
        assert!(e.contains("no-such-branch"), "{e}");
        assert!(!e.starts_with("fatal"), "{e}");
    });
    assert!(h.bounds(cx, "git-error").is_some());
}

#[gpui::test]
fn commits_are_edited_as_planned(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    for n in ["c1", "c2", "c3", "c4"] {
        h.file(&format!("{n}.txt"), "x\n");
        commit_all(&h.dir, &format!("{n}\n\nbody of {n}"));
    }
    let tab = open(&h, cx);
    let base = hash(&h, "HEAD~3");
    act(&h, cx, &tab, Act::PlanRebase(Some(base)));
    assert!(h.bounds(cx, "git-plan").is_some());
    // The newest is on top; it is moved down one, c2 is reworded, c3 dropped.
    cx.simulate_keystrokes(h.any, "alt-down");
    tab.read_with(cx, |t, _| {
        let names: Vec<_> = t.plan().unwrap().steps.iter().map(|s| &s.subject).collect();
        assert_eq!(names, ["c2", "c4", "c3"]);
    });
    h.click(cx, "git-step-2-Drop");
    h.click(cx, "git-step-0-Reword");
    cx.simulate_keystrokes(h.any, "cmd-a");
    cx.simulate_input(h.any, "second");
    cx.simulate_keystrokes(h.any, "enter");
    tab.read_with(cx, |t, _| {
        let plan = t.plan().unwrap();
        assert_eq!(plan.steps[0].action, Action::Reword);
        assert_eq!(
            plan.summary(),
            "3 commits become 2: 1 reworded, 1 dropped, reordered"
        );
    });
    h.click(cx, "git-plan-run");
    settle(&h, cx, &tab);
    assert_eq!(subjects(cx, &tab), ["c4", "second", "c1"]);
    let body = git(&h.dir, &["log", "-1", "--format=%b", "HEAD~"]);
    assert_eq!(body.trim(), "body of c2", "the rest of the message stays");
    tab.read_with(cx, |t, _| assert_eq!(t.undo_label(), Some("commit edits")));
}

#[gpui::test]
fn the_sidebar_lists_refs_and_opens_menus(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h);
    h.file("a.txt", "for the stash\n");
    git(&h.dir, &["stash", "push", "-q", "-m", "later"]);
    git(
        &h.dir,
        &["remote", "add", "origin", "git@github.com:me/app.git"],
    );
    let tab = open(&h, cx);
    tab.read_with(cx, |t, _| {
        let rows = t.side_rows();
        assert_eq!(rows[0], SideRow::Header(Section::Branches, 2));
        assert!(rows.contains(&SideRow::Stash(0)));
        assert!(rows.contains(&SideRow::Header(Section::Tags, 1)));
        assert!(!rows.contains(&SideRow::Tag(0)), "closed at first");
    });
    // The second branch is `side`.
    let at = gpui::point(gpui::px(400.), gpui::px(300.));
    h.window
        .update(cx, |_, w, cx| {
            tab.update(cx, |t, cx| t.side_menu(2, at, w, cx))
        })
        .unwrap();
    cx.run_until_parked();
    let menu = tab.read_with(cx, |t, _| t.menu_acts().to_vec());
    assert!(menu.contains(&Act::Merge("side".into())), "{menu:?}");
    let page = "https://github.com/me/app/tree/side";
    assert!(menu.contains(&Act::OpenUrl(page.into())), "{menu:?}");
    let shown = h
        .window
        .update(cx, |wb, _, cx| wb.context_menu_entries(cx))
        .unwrap();
    assert!(shown.is_some_and(|e| e.len() > 8));
}

#[gpui::test]
fn the_history_of_selected_lines(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h);
    let tab_path = h.dir.join("a.txt");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &tab_path);
    cx.simulate_keystrokes(h.any, "down");
    run(&h, cx, "notvscode.git.lineHistory");
    let tab = h
        .window
        .update(cx, |wb, _, _| wb.git_tab())
        .unwrap()
        .unwrap();
    settle(&h, cx, &tab);
    assert_eq!(subjects(cx, &tab), ["two"], "line 2 came with `two`");
    assert!(h.bounds(cx, "git-file-chip").is_some());
    h.click(cx, "git-file-chip");
    settle(&h, cx, &tab);
    assert_eq!(subjects(cx, &tab).len(), 5);
}

#[gpui::test]
fn a_folder_without_a_repository_says_so(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_folder(&h, cx, &h.dir);
    run(&h, cx, "notvscode.git.open");
    assert!(h.bounds(cx, "git-none").is_some());
}
