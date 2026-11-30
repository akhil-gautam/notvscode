//! The worktrees page: list, open, merge back and delete the chats' session worktrees.
mod support;

use gpui::{App, TestAppContext, Window};
use nv_agent_panel::{
    Documents, Page,
    pickers::{MANAGE_WORKTREES, PickerId},
    worktrees_ui::{KEPT_WORKTREE, RowAction},
};
use nv_text::TextEdit;
use nv_threads::ThreadStore;
use serde_json::json;
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};
use support::*;

/// Editors that record the folders the panel opens.
#[derive(Default)]
struct Recording {
    folders: RefCell<Vec<PathBuf>>,
}

impl Documents for Recording {
    fn open_text(&self, _: &Path, _: &App) -> Option<String> {
        None
    }
    fn edit_open(&self, path: &Path, _: &[TextEdit], _: &mut App) -> Result<(), String> {
        Err(format!("{} is not open", path.display()))
    }
    fn reload(&self, _: &[PathBuf], _: &mut App) {}
    fn open(&self, _: &Path, _: Option<u32>, _: &mut Window, _: &mut App) {}
    fn open_folder(&self, path: &Path, _: &mut Window, _: &mut App) {
        self.folders.borrow_mut().push(path.to_path_buf());
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    isolate();
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .expect("git");
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A panel in a repository with a thread store, set to give new chats a worktree.
fn repo_panel(cx: &mut TestAppContext, docs: Rc<dyn Documents>) -> Harness {
    let store = ThreadStore::new(tempfile::tempdir().unwrap().keep());
    let mut h = setup_docs(
        cx,
        steps(json!([{"do": "text", "text": "hi"}])),
        Some(agents()),
        Some(store),
        |dir| {
            let repo = dir.join("repo");
            std::fs::create_dir(&repo).expect("mkdir");
            git_repo(&repo);
            repo
        },
        docs,
    );
    let panel = h.panel.clone();
    h.cx.update(|_, cx| panel.update(cx, |p, cx| p.detect_worktrees(cx)));
    h.until("the repository is found", |p, _| p.worktrees_checked());
    isolated(&mut h);
    h
}

fn isolated(h: &mut Harness) {
    let panel = h.panel.clone();
    h.cx.update(|w, cx| panel.update(cx, |p, cx| p.pick(&PickerId::Isolation, "worktree", w, cx)));
}

/// A chat with its own worktree, its turn done; returns the worktree's path.
fn chat(h: &mut Harness, text: &str) -> PathBuf {
    h.focus_input();
    h.type_text(text);
    h.keys("enter");
    h.until("the turn ends", |p, _| {
        !p.is_busy() && p.thread().worktree.is_some() && said(p) == "hi"
    });
    let path = h.read(|p, _| p.thread().worktree.clone().unwrap().path);
    let panel = h.panel.clone();
    h.cx.update(|w, cx| panel.update(cx, |p, cx| p.new_chat(w, cx)));
    isolated(h);
    path
}

fn show(h: &mut Harness) {
    h.panel.update(&mut h.cx, |p, cx| p.show_worktrees(cx));
    h.until("the rows load", |p, _| p.worktree_rows().is_some());
}

fn act(h: &mut Harness, index: usize, action: RowAction) {
    let panel = h.panel.clone();
    h.cx.update(|w, cx| panel.update(cx, |p, cx| p.worktree_action(index, action, w, cx)));
    h.cx.run_until_parked();
}

fn confirm(h: &mut Harness, yes: bool) {
    let panel = h.panel.clone();
    h.cx.update(|w, cx| panel.update(cx, |p, cx| p.confirm_worktree(yes, w, cx)));
}

fn row_of(h: &mut Harness, path: &Path) -> usize {
    let path = path.to_path_buf();
    h.read(move |p, _| {
        p.worktree_rows()
            .unwrap()
            .iter()
            .position(|w| w.path == path)
    })
    .expect("listed")
}

fn last_notice(h: &mut Harness) -> Option<String> {
    h.read(|p, _| p.notices().last().map(|n| n.text.clone()))
}

#[gpui::test]
fn the_worktrees_page_lists_session_worktrees(cx: &mut TestAppContext) {
    let mut h = repo_panel(cx, Rc::new(Recording::default()));
    chat(&mut h, "one");
    chat(&mut h, "two");
    show(&mut h);
    assert_eq!(h.read(|p, _| p.page()), Page::Worktrees);
    assert_eq!(h.read(|p, _| p.worktree_rows().unwrap().len()), 2);
    assert!(h.bounds("chat-worktree-row-1").is_some());
    let titles = h.read(|p, _| {
        let mut t: Vec<_> = p
            .worktree_rows()
            .unwrap()
            .iter()
            .map(|w| w.title.clone())
            .collect();
        t.sort();
        t
    });
    assert_eq!(titles, [Some("one".into()), Some("two".into())]);
    h.click("chat-worktrees-back");
    assert_eq!(h.read(|p, _| p.page()), Page::Chat);
}

#[gpui::test]
fn open_reaches_the_documents_trait(cx: &mut TestAppContext) {
    let docs = Rc::new(Recording::default());
    let mut h = repo_panel(cx, docs.clone());
    let path = chat(&mut h, "one");
    show(&mut h);
    h.click("chat-worktree-open-0");
    assert_eq!(*docs.folders.borrow(), [path]);
}

#[gpui::test]
fn delete_asks_then_removes_a_clean_worktree(cx: &mut TestAppContext) {
    let mut h = repo_panel(cx, Rc::new(Recording::default()));
    let a = chat(&mut h, "one");
    chat(&mut h, "two");
    show(&mut h);
    let ix = row_of(&mut h, &a);
    act(&mut h, ix, RowAction::Delete);
    assert!(
        h.bounds("chat-worktree-confirm").is_some(),
        "no confirmation"
    );
    let (_, text) = h.read(|p, _| p.worktree_confirmation()).unwrap();
    assert!(
        text.starts_with("Delete the worktree and branch notvscode/"),
        "{text}"
    );
    assert!(a.exists(), "deleted before the answer");
    h.click("chat-worktree-confirm-yes");
    h.until("the list reloads", |p, _| {
        p.worktree_rows().is_some_and(|r| r.len() == 1)
    });
    assert!(!a.exists());
}

#[gpui::test]
fn delete_of_a_dirty_worktree_asks_twice(cx: &mut TestAppContext) {
    let mut h = repo_panel(cx, Rc::new(Recording::default()));
    let a = chat(&mut h, "one");
    std::fs::write(a.join("main.rs"), "edited\n").unwrap();
    show(&mut h);
    act(&mut h, 0, RowAction::Delete);
    confirm(&mut h, true);
    h.until("asked again", |p, _| {
        p.worktree_confirmation()
            .is_some_and(|(_, t)| t.contains("Delete anyway?"))
    });
    assert!(
        h.read(|p, _| p.notices().is_empty()),
        "a notice instead of asking"
    );
    assert!(a.exists());
    confirm(&mut h, false);
    h.cx.run_until_parked();
    assert!(a.exists(), "Cancel deleted it");
    act(&mut h, 0, RowAction::Delete);
    confirm(&mut h, true);
    h.until("asked again", |p, _| p.worktree_confirmation().is_some());
    confirm(&mut h, true);
    h.until("the list reloads", |p, _| {
        p.worktree_rows().is_some_and(|r| r.is_empty())
    });
    assert!(!a.exists());
}

#[gpui::test]
fn merge_back_reports_conflicts(cx: &mut TestAppContext) {
    let mut h = repo_panel(cx, Rc::new(Recording::default()));
    let a = chat(&mut h, "one");
    let repo = h.read(|p, _| p.cwd().to_path_buf());
    std::fs::write(a.join("main.rs"), "theirs\n").unwrap();
    std::fs::write(repo.join("main.rs"), "ours\n").unwrap();
    git(&repo, &["commit", "-q", "-am", "ours"]);
    show(&mut h);
    act(&mut h, 0, RowAction::MergeBack);
    let (_, text) = h.read(|p, _| p.worktree_confirmation()).unwrap();
    assert!(text.starts_with("Merge notvscode/"), "{text}");
    assert!(text.ends_with(" and remove the worktree?"), "{text}");
    confirm(&mut h, true);
    h.until("the merge ends", |p, _| !p.notices().is_empty());
    assert_eq!(
        last_notice(&mut h).as_deref(),
        Some("Merge stopped: conflicts in main.rs. The branch was kept.")
    );
    h.until("the list reloads", |p, _| {
        p.worktree_rows().is_some_and(|r| r.len() == 1)
    });
    assert!(a.exists());
}

#[gpui::test]
fn merge_into_a_dirty_tree_says_so(cx: &mut TestAppContext) {
    let mut h = repo_panel(cx, Rc::new(Recording::default()));
    let a = chat(&mut h, "one");
    let repo = h.read(|p, _| p.cwd().to_path_buf());
    std::fs::write(a.join("new.rs"), "agent\n").unwrap();
    std::fs::write(repo.join("main.rs"), "mine\n").unwrap();
    show(&mut h);
    act(&mut h, 0, RowAction::MergeBack);
    confirm(&mut h, true);
    h.until("the merge ends", |p, _| !p.notices().is_empty());
    assert_eq!(
        last_notice(&mut h).as_deref(),
        Some("Merge stopped: your working tree has changes. Commit or stash them first.")
    );
}

#[gpui::test]
fn merge_back_merges_and_removes(cx: &mut TestAppContext) {
    let mut h = repo_panel(cx, Rc::new(Recording::default()));
    let a = chat(&mut h, "one");
    let repo = h.read(|p, _| p.cwd().to_path_buf());
    std::fs::write(a.join("new.rs"), "agent\n").unwrap();
    show(&mut h);
    let branch = h.read(|p, _| p.worktree_rows().unwrap()[0].branch.clone().unwrap());
    act(&mut h, 0, RowAction::MergeBack);
    confirm(&mut h, true);
    h.until("the merge ends", |p, _| !p.notices().is_empty());
    assert_eq!(last_notice(&mut h), Some(format!("Merged {branch}.")));
    assert_eq!(
        std::fs::read_to_string(repo.join("new.rs")).unwrap(),
        "agent\n"
    );
    h.until("the list reloads", |p, _| {
        p.worktree_rows().is_some_and(|r| r.is_empty())
    });
}

#[gpui::test]
fn deleting_a_chat_keeps_a_dirty_worktree_and_says_so(cx: &mut TestAppContext) {
    let mut h = repo_panel(cx, Rc::new(Recording::default()));
    h.focus_input();
    h.type_text("one");
    h.keys("enter");
    h.until("the turn ends", |p, _| !p.is_busy() && said(p) == "hi");
    let (id, a) = h.read(|p, _| {
        (
            p.thread().id.clone(),
            p.thread().worktree.clone().unwrap().path,
        )
    });
    std::fs::write(a.join("main.rs"), "edited\n").unwrap();
    h.panel.update(&mut h.cx, |p, cx| p.delete_thread(&id, cx));
    h.until("the notice", |p, _| {
        p.notices().iter().any(|n| n.text == KEPT_WORKTREE)
    });
    assert!(a.exists());
    show(&mut h);
    let title = h.read(|p, _| p.worktree_rows().unwrap()[0].title.clone());
    assert_eq!(title, None, "listed as a deleted chat");
}

#[gpui::test]
fn deleting_a_chat_removes_its_clean_worktree(cx: &mut TestAppContext) {
    let mut h = repo_panel(cx, Rc::new(Recording::default()));
    let a = chat(&mut h, "one");
    let id = h.read(|p, _| p.store().unwrap().list()[0].id.clone());
    h.panel.update(&mut h.cx, |p, cx| p.delete_thread(&id, cx));
    h.until("removed", |_, _| !a.exists());
    assert!(h.read(|p, _| p.notices().is_empty()));
}

#[gpui::test]
fn the_picker_item_opens_the_page(cx: &mut TestAppContext) {
    let mut h = repo_panel(cx, Rc::new(Recording::default()));
    let last = h.read(|p, _| {
        let picker = p
            .pickers()
            .into_iter()
            .find(|x| x.id == PickerId::Isolation)
            .unwrap();
        let o = picker.options.last().unwrap().clone();
        (o.id, o.name)
    });
    assert_eq!(
        last,
        (
            MANAGE_WORKTREES.to_string(),
            "Manage worktrees…".to_string()
        )
    );
    h.click("chat-isolation-picker");
    h.click("chat-picker-option-manage-worktrees");
    assert_eq!(h.read(|p, _| p.page()), Page::Worktrees);
    // Still a worktree chat: the action is not a choice.
    let label = h.read(|p, _| {
        p.pickers()
            .into_iter()
            .find(|x| x.id == PickerId::Isolation)
            .unwrap()
            .label()
    });
    assert_eq!(label, "Worktree");
}

#[gpui::test]
fn no_git_runs_while_untrusted(cx: &mut TestAppContext) {
    let mut h = repo_panel(cx, Rc::new(Recording::default()));
    let a = chat(&mut h, "one");
    show(&mut h);
    act(&mut h, 0, RowAction::Delete);
    h.panel.update(&mut h.cx, |p, cx| p.set_trusted(false, cx));
    confirm(&mut h, true);
    h.cx.run_until_parked();
    assert!(a.exists(), "git ran untrusted");
    assert_eq!(
        last_notice(&mut h).as_deref(),
        Some(nv_agent_panel::UNTRUSTED_NOTICE)
    );
    h.panel.update(&mut h.cx, |p, cx| {
        p.show_history(cx);
        p.show_worktrees(cx)
    });
    assert_eq!(h.read(|p, _| p.page()), Page::History, "listed untrusted");
}

#[gpui::test]
fn live_current_chat_worktree_refuses_merge_and_delete(cx: &mut TestAppContext) {
    let mut h = repo_panel(cx, Rc::new(Recording::default()));
    h.focus_input();
    h.type_text("one");
    h.keys("enter");
    h.until("the turn ends", |p, _| {
        !p.is_busy() && p.thread().worktree.is_some() && said(p) == "hi"
    });
    let wt = h.read(|p, _| p.thread().worktree.clone().unwrap().path);
    // Current chat is live (idle, not stopped).
    show(&mut h);

    act(&mut h, 0, RowAction::MergeBack);
    assert!(
        h.read(|p, _| p.worktree_confirmation()).is_none(),
        "merge confirmation opened for a live current chat's worktree"
    );
    assert_eq!(
        last_notice(&mut h).as_deref(),
        Some(nv_agent_panel::history::STILL_RUNNING)
    );
    assert!(wt.exists());

    act(&mut h, 0, RowAction::Delete);
    assert!(
        h.read(|p, _| p.worktree_confirmation()).is_none(),
        "delete confirmation opened for a live current chat's worktree"
    );
    assert_eq!(
        last_notice(&mut h).as_deref(),
        Some(nv_agent_panel::history::STILL_RUNNING)
    );
    assert!(wt.exists());
}

#[gpui::test]
fn live_background_chat_worktree_refuses_merge_and_delete(cx: &mut TestAppContext) {
    let mut h = repo_panel(cx, Rc::new(Recording::default()));
    h.launcher.scripts.borrow_mut().insert(
        "fake".into(),
        steps(json!([
            {"do": "sleep", "ms": 1500},
            {"do": "text", "text": "done"}
        ])),
    );
    h.focus_input();
    h.type_text("slow");
    h.keys("enter");
    h.until("worktree created and running", |p, _| {
        p.is_busy() && p.thread().worktree.is_some()
    });
    let wt = h.read(|p, _| p.thread().worktree.clone().unwrap().path);
    // Park the running chat in the background.
    let panel = h.panel.clone();
    h.cx.update(|w, cx| panel.update(cx, |p, cx| p.new_chat(w, cx)));
    h.cx.run_until_parked();
    assert_eq!(h.read(|p, _| p.background_chats()), 1);

    show(&mut h);
    act(&mut h, 0, RowAction::Delete);
    assert!(
        h.read(|p, _| p.worktree_confirmation()).is_none(),
        "delete confirmation opened for a live background chat's worktree"
    );
    assert_eq!(
        last_notice(&mut h).as_deref(),
        Some(nv_agent_panel::history::STILL_RUNNING)
    );
    assert!(wt.exists());

    act(&mut h, 0, RowAction::MergeBack);
    assert!(
        h.read(|p, _| p.worktree_confirmation()).is_none(),
        "merge confirmation opened for a live background chat's worktree"
    );
    assert_eq!(
        last_notice(&mut h).as_deref(),
        Some(nv_agent_panel::history::STILL_RUNNING)
    );
    assert!(wt.exists());
}

#[gpui::test]
fn kept_chat_worktree_refuses_merge_and_delete(cx: &mut TestAppContext) {
    let mut h = repo_panel(cx, Rc::new(Recording::default()));
    let (cwd, id) = h.read(|p, _| (p.cwd().to_path_buf(), p.thread().id.clone()));
    let root = cwd.canonicalize().unwrap();
    let wt = root
        .parent()
        .unwrap()
        .join(".notvscode-worktrees/repo")
        .join(&id);
    h.launcher.scripts.borrow_mut().insert(
        "fake".into(),
        steps(json!([
            {"do": "write", "path": wt.join("README.md"), "content": "edited\n"},
            {"do": "text", "text": "hi"}
        ])),
    );
    h.focus_input();
    h.type_text("one");
    h.keys("enter");
    h.until("the edit is reviewable", |p, _| {
        !p.is_busy()
            && p.session()
                .is_some_and(|s| s.review().pending().count() == 1)
    });
    assert_eq!(h.read(|p, _| p.thread().worktree.clone().unwrap().path), wt);
    // Left with its edits to review: kept, its agent stopped (not live).
    let panel = h.panel.clone();
    h.cx.update(|w, cx| panel.update(cx, |p, cx| p.new_chat(w, cx)));
    h.cx.run_until_parked();
    assert_eq!(h.read(|p, _| p.background_chats()), 1);

    show(&mut h);
    let row = row_of(&mut h, &wt);
    for action in [RowAction::MergeBack, RowAction::Delete] {
        act(&mut h, row, action);
        assert!(
            h.read(|p, _| p.worktree_confirmation()).is_none(),
            "confirmation opened for a kept chat's worktree"
        );
        assert_eq!(
            last_notice(&mut h).as_deref(),
            Some(nv_agent_panel::history::EDITS_TO_REVIEW)
        );
        assert!(wt.exists());
    }
}
