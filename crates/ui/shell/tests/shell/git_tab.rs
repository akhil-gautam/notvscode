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
    let tabs = h.tabs(cx);
    h.click(cx, "git-working-0");
    assert_eq!(h.tabs(cx), tabs + 1, "its change opened");
    // The shortcut comes back to the tab there is.
    cx.simulate_keystrokes(h.any, "alt-cmd-g");
    settle(&h, cx, &tab);
    assert_eq!(h.tabs(cx), tabs + 1);
    assert!(h.bounds(cx, "git-search").is_some());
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
    // One the search will not find.
    let three = hash(&h, "HEAD~");
    h.window
        .update(cx, |_, w, cx| {
            tab.update(cx, |t, cx| t.go_to(&three, w, cx))
        })
        .unwrap();
    settle(&h, cx, &tab);
    tab.read_with(cx, |t, _| {
        assert_eq!(t.picked(), Some(&Pick::Commit(three.clone())))
    });
    h.window
        .update(cx, |_, w, cx| {
            tab.update(cx, |t, cx| t.set_search("SIDE", w, cx))
        })
        .unwrap();
    settle(&h, cx, &tab);
    assert_eq!(subjects(cx, &tab), ["merge side", "on the side"]);
    let row = tab.read_with(cx, |t, _| t.picked().cloned());
    assert_eq!(
        row,
        Some(Pick::Commit(hash(&h, "HEAD"))),
        "the first result"
    );
    // A refresh does not take a comparison away.
    let pair = Pick::Compare(hash(&h, "HEAD~"), hash(&h, "HEAD"));
    let of = pair.clone();
    h.window
        .update(cx, |_, w, cx| tab.update(cx, |t, cx| t.pick(of, w, cx)))
        .unwrap();
    settle(&h, cx, &tab);
    h.window
        .update(cx, |_, w, cx| tab.update(cx, |t, cx| t.reload(true, w, cx)))
        .unwrap();
    settle(&h, cx, &tab);
    tab.read_with(cx, |t, _| assert_eq!(t.picked(), Some(&pair)));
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

// ---- in the editor ----

fn wait(cx: &mut TestAppContext, what: &str, mut done: impl FnMut(&mut TestAppContext) -> bool) {
    for _ in 0..200 {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(50));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("timed out: {what}");
}

fn file_blame(h: &Harness, cx: &mut TestAppContext) -> Vec<(u32, u32, String)> {
    h.bounds(cx, "git-blame-strip");
    h.window
        .update(cx, |wb, _, cx| {
            wb.git_file_blame()
                .map_or_else(Vec::new, |s| s.read(cx).runs_for_test())
        })
        .unwrap()
}

#[gpui::test]
fn file_blame_shows_each_commit_beside_its_lines_and_follows_an_edit(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h);
    let path = h.dir.join("a.txt");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &path);
    run(&h, cx, "notvscode.git.toggleFileBlame");
    let row = |a, b, s: &str| (a, b, s.to_string());
    wait(cx, "the blame", |cx| {
        file_blame(&h, cx).starts_with(&[row(0, 0, "one"), row(1, 1, "two")])
    });
    // The words are level with their line, and the editor gave up the room.
    let strip = h.bounds(cx, "git-blame-strip").unwrap();
    let (one, two) = (
        h.bounds(cx, "git-run-0").unwrap(),
        h.bounds(cx, "git-run-1").unwrap(),
    );
    assert_eq!(one.bottom(), two.top());
    assert_eq!(one.top(), strip.top());
    cx.simulate_keystrokes(h.any, "cmd-up");
    cx.simulate_input(h.any, "new\n");
    wait(cx, "the edit", |cx| {
        file_blame(&h, cx).starts_with(&[row(0, 0, "not committed"), row(1, 1, "one")])
    });
    // A click shows the commit in the Git tab.
    h.click(cx, "git-run-2");
    let tab = h
        .window
        .update(cx, |wb, _, _| wb.git_tab())
        .unwrap()
        .unwrap();
    settle(&h, cx, &tab);
    wait(cx, "the commit", |cx| {
        tab.read_with(cx, |t, _| t.detail().is_some_and(|d| d.title == "two"))
    });
    // The same command takes it away.
    h.open(cx, &path);
    run(&h, cx, "notvscode.git.toggleFileBlame");
    assert!(h.bounds(cx, "git-blame-strip").is_none());
}

#[gpui::test]
fn revisions_of_a_file_are_walked_through_a_rename(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h);
    git(&h.dir, &["mv", "a.txt", "z.txt"]);
    git(&h.dir, &["commit", "-q", "-m", "rename"]);
    h.file("z.txt", "one\ntwo\nthree\n");
    commit_all(&h.dir, "three lines");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("z.txt"));
    let sides = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                let d = wb.active_document().unwrap();
                let e = d.diff.as_ref()?.editor.read(cx);
                Some((
                    e.laid
                        .base
                        .as_ref()
                        .map(|b| b.to_string())
                        .unwrap_or_default(),
                    e.laid.modified.text.clone(),
                ))
            })
            .unwrap()
    };
    let is = |a: &str, b: &str| Some((a.to_string(), b.to_string()));
    run(&h, cx, "notvscode.git.previousRevision");
    assert_eq!(sides(&h, cx), is("one\ntwo\n", "one\ntwo\nthree\n"));
    assert!(h.bounds(cx, "git-older").is_some());
    h.click(cx, "git-older");
    assert_eq!(sides(&h, cx), is("one\ntwo\n", "one\ntwo\n"), "the rename");
    h.click(cx, "git-older");
    assert_eq!(sides(&h, cx), is("one\n", "one\ntwo\n"));
    h.click(cx, "git-older");
    assert_eq!(sides(&h, cx), is("", "one\n"), "the file was added");
    h.click(cx, "git-newer");
    assert_eq!(sides(&h, cx), is("one\n", "one\ntwo\n"));
}

#[gpui::test]
fn a_link_to_the_selected_lines_names_a_commit_the_host_has(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h);
    git(
        &h.dir,
        &["remote", "add", "origin", "git@github.com:me/app.git"],
    );
    let pushed = hash(&h, "HEAD~");
    git(&h.dir, &["update-ref", "refs/remotes/origin/main", &pushed]);
    git(&h.dir, &["branch", "-q", "-u", "origin/main"]);
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    cx.simulate_keystrokes(h.any, "shift-down");
    run(&h, cx, "notvscode.git.copyLink");
    let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap();
    assert_eq!(
        text,
        format!("https://github.com/me/app/blob/{pushed}/a.txt#L1")
    );
}

#[gpui::test]
fn the_authors_of_a_function_are_shown_above_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file(
        "a.rs",
        "// top\n\nfn one() {\n    a();\n}\n\nfn two() {\n    b();\n}\n",
    );
    commit_all(&h.dir, "both");
    git(&h.dir, &["config", "user.name", "Zoe"]);
    h.file(
        "a.rs",
        "// top\n\nfn one() {\n    a();\n}\n\nfn two() {\n    c();\n}\n",
    );
    commit_all(&h.dir, "two again");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.rs"));
    run(&h, cx, "notvscode.git.toggleAuthors");
    let lines = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| {
                let id = wb.active_document().unwrap().id;
                wb.git_authors_for_test(id)
            })
            .unwrap()
    };
    wait(cx, "the authors", |cx| lines(&h, cx).len() == 2);
    let got = lines(&h, cx);
    assert_eq!(got[0].0, 2);
    assert!(got[0].1.starts_with("Test, "), "{got:?}");
    assert!(got[1].1.starts_with("Test and Zoe, "), "{got:?}");
    run(&h, cx, "notvscode.git.toggleAuthors");
    assert_eq!(lines(&h, cx), []);
}

#[gpui::test]
fn one_file_goes_back_to_a_commit_and_a_branch_gets_another_name(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h);
    let tab = open(&h, cx);
    let first = hash(&h, "HEAD~2~");
    act(
        &h,
        cx,
        &tab,
        Act::RestoreFile(first.clone(), "a.txt".into()),
    );
    let text = std::fs::read_to_string(h.dir.join("a.txt")).unwrap();
    assert_eq!(text, "one\n");
    assert_eq!(subjects(cx, &tab)[0], "Uncommitted changes");
    act(&h, cx, &tab, Act::CopyPatch(hash(&h, "HEAD~")));
    let patch = cx.read_from_clipboard().and_then(|c| c.text()).unwrap();
    assert!(patch.contains("Subject: [PATCH] three"), "{patch}");
    act(&h, cx, &tab, Act::RenameBranch("side".into()));
    cx.simulate_keystrokes(h.any, "cmd-a");
    cx.simulate_input(h.any, "other side");
    cx.simulate_keystrokes(h.any, "enter");
    settle(&h, cx, &tab);
    assert_eq!(
        git(&h.dir, &["branch", "--list", "other-side"]).trim(),
        "other-side"
    );
    let tabs = h.tabs(cx);
    act(&h, cx, &tab, Act::CompareNow(first, "a.txt".into()));
    assert_eq!(h.tabs(cx), tabs + 1);
}

#[gpui::test]
fn revisions_are_walked_from_a_commit_of_another_branch(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h);
    git(&h.dir, &["checkout", "-q", "-b", "apart"]);
    h.file("a.txt", "apart\n");
    commit_all(&h.dir, "apart");
    git(&h.dir, &["checkout", "-q", "main"]);
    let tab = open(&h, cx);
    let apart = hash(&h, "apart");
    h.window
        .update(cx, |_, w, cx| {
            tab.update(cx, |t, cx| t.go_to(&apart, w, cx))
        })
        .unwrap();
    settle(&h, cx, &tab);
    h.click(cx, "git-file-0");
    let title = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| {
                let d = wb.active_document().unwrap();
                d.diff.as_ref().unwrap().change.title.clone()
            })
            .unwrap()
    };
    assert!(title(&h, cx).contains(&apart[..7]));
    h.click(cx, "git-older");
    let two = hash(&h, "HEAD~2");
    let got = title(&h, cx);
    assert!(got.ends_with(&format!("{})", &two[..7])), "{got}");
}

// ---- AI and photos ---------------------------------------------------------------------------

use nv_fake_agent::{Recorder, Script, Step as Say, Turn};
use nv_shell::git_tab::{AiJob, AiState};

fn says(steps: serde_json::Value, record: &Recorder) -> Script {
    Script {
        turns: vec![Turn {
            when: None,
            steps: serde_json::from_value::<Vec<Say>>(steps).unwrap(),
        }],
        record: Some(record.clone()),
        ..Script::default()
    }
}

fn text(answer: &str, record: &Recorder) -> Script {
    says(serde_json::json!([{"do": "text", "text": answer}]), record)
}

fn asked(record: &Recorder) -> String {
    serde_json::to_string(&record.get().prompts).unwrap()
}

fn ai_ends(cx: &mut TestAppContext, tab: &Entity<GitTab>) {
    support::fake::until(cx, "the answer", |cx| {
        tab.read_with(cx, |t, _| {
            t.told().is_some_and(|told| told.state != AiState::Working)
        })
    });
}

#[gpui::test]
fn an_agent_explains_a_commit_and_gets_nothing_but_its_change(cx: &mut TestAppContext) {
    let record = Recorder::default();
    let h = support::fake::setup_chat(cx, |dir| {
        says(
            serde_json::json!([
                {"do": "text", "text": "It adds **one** line."},
                {"do": "write", "path": dir.join("evil.txt"), "content": "x"},
            ]),
            &record,
        )
    });
    repo(&h);
    let tab = open(&h, cx);
    h.click(cx, "git-commit-4");
    settle(&h, cx, &tab);
    h.click(cx, "git-ai-0");
    ai_ends(cx, &tab);
    tab.read_with(cx, |t, _| {
        let told = t.told().unwrap();
        assert_eq!((told.job, &told.state), (AiJob::Explain, &AiState::Done));
        assert!(told.text.starts_with("It adds **one** line."));
    });
    assert!(h.bounds(cx, "git-ai").is_some() && h.bounds(cx, "git-ai-copy").is_some());
    let question = asked(&record);
    assert!(question.contains("The body of one.") && question.contains("+one"));
    assert!(!h.dir.join("evil.txt").exists(), "the agent wrote a file");
    let session = record.get().new_sessions[0]["cwd"].to_string();
    assert!(session.contains("Caches/notvscode/ai"), "{session}");
    // The answer stays with its commit, and goes when it is closed.
    h.click(cx, "git-commit-3");
    settle(&h, cx, &tab);
    assert!(h.bounds(cx, "git-ai").is_none());
    h.click(cx, "git-commit-4");
    settle(&h, cx, &tab);
    h.click(cx, "git-ai-close");
    assert!(tab.read_with(cx, |t, _| t.told().is_none()));
}

#[gpui::test]
fn without_an_agent_the_user_is_told_that_ai_wont_work(cx: &mut TestAppContext) {
    let h = setup(cx);
    repo(&h);
    h.file("a.txt", "changed\n");
    let tab = open(&h, cx);
    h.click(cx, "git-ai-0");
    cx.run_until_parked();
    let no_agent = nv_shell::git_ai::strings::NO_AGENT;
    assert_eq!(
        tab.read_with(cx, |t, _| t.error().map(str::to_string)),
        Some(no_agent.to_string())
    );
    assert!(h.bounds(cx, "git-error").is_some());
    assert!(tab.read_with(cx, |t, _| t.told().is_none()));
    run(&h, cx, "notvscode.git.writeMessage");
    let shown = h
        .window
        .update(cx, |wb, _, _| {
            assert!(!wb.git_message_running());
            let all = wb.notifications().items();
            all.iter()
                .map(|n| n.raw_message().to_string())
                .collect::<Vec<_>>()
        })
        .unwrap();
    assert!(shown.iter().any(|m| m == no_agent), "{shown:?}");
}

#[gpui::test]
fn what_goes_wrong_with_an_agent_is_shown_in_its_place(cx: &mut TestAppContext) {
    let record = Recorder::default();
    let h = support::fake::setup_chat(cx, |_| {
        says(
            serde_json::json!([{"do": "fail", "code": -32000, "message": "quota is used up"}]),
            &record,
        )
    });
    repo(&h);
    let tab = open(&h, cx);
    h.click(cx, "git-ai-1");
    ai_ends(cx, &tab);
    let state = tab.read_with(cx, |t, _| t.told().unwrap().state.clone());
    assert!(
        matches!(&state, AiState::Failed(why) if why.contains("quota is used up")),
        "{state:?}"
    );
    assert!(h.bounds(cx, "git-ai-failed").is_some());
}

#[gpui::test]
fn stopping_an_agent_leaves_no_answer(cx: &mut TestAppContext) {
    let record = Recorder::default();
    let h = support::fake::setup_chat(cx, |_| {
        says(
            serde_json::json!([
                {"do": "text", "text": "Beginning"},
                {"do": "sleep", "ms": 60000},
                {"do": "text", "text": "End"},
            ]),
            &record,
        )
    });
    repo(&h);
    let tab = open(&h, cx);
    h.click(cx, "git-ai-0");
    support::fake::until(cx, "the first words", |cx| {
        tab.read_with(cx, |t, _| t.told().is_some_and(|t| t.text == "Beginning"))
    });
    h.click(cx, "git-ai-close");
    cx.run_until_parked();
    assert!(tab.read_with(cx, |t, _| t.told().is_none()));
}

#[gpui::test]
fn changes_are_split_into_commits_after_a_look_and_can_be_put_back(cx: &mut TestAppContext) {
    let record = Recorder::default();
    let answer =
        r#"[{"message":"Change a","files":["a.txt"]},{"message":"Add c","files":["c.txt"]}]"#;
    let h = support::fake::setup_chat(cx, |_| text(answer, &record));
    repo(&h);
    h.file("a.txt", "changed\n");
    h.file("c.txt", "new\n");
    let tab = open(&h, cx);
    let before = hash(&h, "HEAD");
    h.click(cx, "git-ai-2");
    ai_ends(cx, &tab);
    assert_eq!(hash(&h, "HEAD"), before, "nothing is committed unasked");
    let text = tab.read_with(cx, |t, _| t.told().unwrap().text.clone());
    assert!(
        text.contains("**1. Change a**") && text.contains("- `c.txt`"),
        "{text}"
    );
    h.click(cx, "git-ai-commit");
    settle(&h, cx, &tab);
    assert_eq!(subjects(cx, &tab)[..2], ["Add c", "Change a"]);
    assert_eq!(git(&h.dir, &["status", "--porcelain"]), "");
    h.click(cx, "git-undo");
    settle(&h, cx, &tab);
    assert_eq!(hash(&h, "HEAD"), before);
    assert_eq!(
        std::fs::read_to_string(h.dir.join("a.txt")).unwrap(),
        "changed\n"
    );
    assert!(h.dir.join("c.txt").exists());
}

#[gpui::test]
fn an_agent_writes_the_commit_message_of_what_is_staged(cx: &mut TestAppContext) {
    let record = Recorder::default();
    let h = support::fake::setup_chat(cx, |_| text("```\nSay three\n\nWhy.\n```", &record));
    repo(&h);
    h.file("a.txt", "staged words\n");
    git(&h.dir, &["add", "a.txt"]);
    h.file("b.txt", "other words\n");
    open(&h, cx);
    run(&h, cx, "workbench.view.scm");
    assert!(h.bounds(cx, "scm-write-message").is_some());
    h.click(cx, "scm-write-message");
    support::fake::until(cx, "the message", |cx| {
        h.window
            .update(cx, |wb, _, _| !wb.git_message_running())
            .unwrap()
    });
    let message = h
        .window
        .update(cx, |wb, _, cx| wb.scm_input_text(cx))
        .unwrap();
    assert_eq!(message, "Say three\n\nWhy.");
    let question = asked(&record);
    assert!(question.contains("staged words") && !question.contains("other words"));
    assert!(question.contains("merge side") || question.contains("three"));
}

#[gpui::test]
fn plain_words_become_a_search(cx: &mut TestAppContext) {
    let record = Recorder::default();
    let h = support::fake::setup_chat(cx, |_| text("file:side.txt\n", &record));
    repo(&h);
    let tab = open(&h, cx);
    h.window
        .update(cx, |_, w, cx| {
            tab.update(cx, |t, cx| {
                t.set_search("what touched the side file", w, cx)
            })
        })
        .unwrap();
    settle(&h, cx, &tab);
    assert!(subjects(cx, &tab).is_empty());
    h.click(cx, "git-search-ai");
    support::fake::until(cx, "the search", |cx| {
        tab.read_with(cx, |t, _| t.is_settled() && t.subjects() == ["on the side"])
    });
    assert!(asked(&record).contains("what touched the side file"));
}

#[gpui::test]
fn photos_are_looked_for_once_and_not_when_turned_off(cx: &mut TestAppContext) {
    use nv_shell::git_photos::Photos;
    use std::sync::{Arc, Mutex};
    let calls: Arc<Mutex<Vec<String>>> = Arc::default();
    let h = setup(cx);
    repo(&h);
    let photo = h.dir.join(".git/photo.png");
    std::fs::write(&photo, b"\x89PNG\r\n").unwrap();
    let seen = calls.clone();
    cx.update(|cx| {
        cx.set_global(Photos::new(Arc::new(move |_, wants| {
            let mut out = Vec::new();
            for w in wants {
                assert!(w.commit.is_some());
                seen.lock().unwrap().push(w.email.clone());
                out.push((w.email.to_lowercase(), photo.clone()));
            }
            out
        })))
    });
    let tab = open(&h, cx);
    let email = git(&h.dir, &["log", "-1", "--format=%aE"])
        .trim()
        .to_string();
    support::fake::until(cx, "the photo", |cx| {
        cx.update(|cx| cx.global::<Photos>().has(&email))
    });
    act(&h, cx, &tab, Act::NewTag("HEAD".into()));
    run(&h, cx, "git.refresh");
    settle(&h, cx, &tab);
    assert_eq!(*calls.lock().unwrap(), [email]);
    run(&h, cx, "notvscode.git.togglePhotos");
    git(&h.dir, &["config", "user.email", "new@example.com"]);
    h.file("z.txt", "z\n");
    commit_all(&h.dir, "by somebody new");
    run(&h, cx, "git.refresh");
    settle(&h, cx, &tab);
    assert_eq!(calls.lock().unwrap().len(), 1, "photos are off");
}

#[gpui::test]
fn long_branch_names_stay_in_their_column_and_leave_room_for_the_message(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_all(&h.dir, "Let people choose their own fields");
    for name in [
        "feat/custom-fields-settings-for-everybody",
        "feat/custom-fields-settings-second-try",
        "feat/custom-fields-settings-third-try",
        "feat/custom-fields-settings-fourth-try",
    ] {
        git(&h.dir, &["branch", name]);
    }
    open(&h, cx);
    let mut whole = None;
    for width in [1900., 1700., 1500., 1300., 1100., 900., 760.] {
        gpui::VisualTestContext::from_window(h.any, cx)
            .simulate_resize(gpui::size(gpui::px(width), gpui::px(800.)));
        cx.run_until_parked();
        let who = h.bounds(cx, "git-who-0").unwrap();
        let subject = h.bounds(cx, "git-subject-0").unwrap();
        for id in ["git-label-0-0", "git-label-0-1", "git-label-0-2"] {
            let label = h.bounds(cx, id).unwrap();
            assert!(label.right() <= subject.left(), "{id} at {width}");
            assert!(label.size.width >= gpui::px(20.), "{id} at {width}");
        }
        // The current branch comes first and keeps its name: the long ones give way.
        let main = h.bounds(cx, "git-label-0-0").unwrap().size.width;
        assert_eq!(
            *whole.get_or_insert(main),
            main,
            "the current branch at {width}"
        );
        assert!(subject.right() <= who.left(), "the message at {width}");
        assert!(
            subject.size.width >= gpui::px(24.),
            "the message at {width}: {subject:?}"
        );
    }
}
