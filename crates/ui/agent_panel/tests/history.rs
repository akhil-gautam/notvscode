//! Past chats: listed, reopened with their agent, deleted; new chat; another agent continues.
mod support;

use gpui::TestAppContext;
use nv_agent_panel::Page;
use nv_threads::ThreadStore;
use serde_json::json;
use support::*;

fn send(h: &mut Harness, text: &str) {
    h.focus_input();
    h.type_text(text);
    h.keys("enter");
}

fn with_store(cx: &mut TestAppContext) -> (Harness, tempfile::TempDir) {
    let store_dir = tempfile::tempdir().unwrap();
    let store = ThreadStore::new(store_dir.path());
    let h = setup_with(
        cx,
        steps(json!([{"do": "text", "text": "answer"}])),
        Some(agents()),
        Some(store),
    );
    (h, store_dir)
}

fn new_chat(h: &mut Harness) {
    let panel = h.panel.clone();
    h.cx.update(|window, cx| panel.update(cx, |p, cx| p.new_chat(window, cx)));
}

#[gpui::test]
fn chats_are_listed_reopened_and_deleted(cx: &mut TestAppContext) {
    let (mut h, _store) = with_store(cx);
    send(&mut h, "First question");
    h.until("the first turn ends", |p, _| {
        !p.is_busy() && said(p) == "answer"
    });
    let first = h.read(|p, _| p.thread().id.clone());
    new_chat(&mut h);
    assert!(h.bounds("chat-welcome").is_some(), "a new chat is empty");
    assert_ne!(h.read(|p, _| p.thread().id.clone()), first);
    send(&mut h, "Second question");
    h.until("the second turn ends", |p, _| {
        !p.is_busy() && said(p) == "answer"
    });
    let second = h.read(|p, _| p.thread().id.clone());

    h.panel.update(&mut h.cx, |p, cx| p.show_history(cx));
    h.until("the history loads", |p, _| p.page() == Page::History);
    h.cx.run_until_parked();
    assert!(h.bounds("chat-history").is_some());
    assert!(h.bounds("chat-input-part").is_none());
    // Newest first: row 0 is the second chat.
    assert!(h.bounds("chat-history-row-1").is_some());
    h.click("chat-history-row-1");
    assert_eq!(h.read(|p, _| p.page()), Page::Chat);
    let t = h.read(|p, _| p.thread().clone());
    assert_eq!(t.id, first);
    assert_eq!(t.title, "First question");
    assert!(
        h.read(|p, _| p.session().is_none()),
        "reopening does not start the agent"
    );

    // Continuing it resumes the recorded session.
    send(&mut h, "Follow-up");
    h.until("the follow-up ends", |p, _| {
        !p.is_busy() && p.thread().user_messages().count() == 2
    });
    assert_eq!(
        h.read(|p, _| p.thread().runs.len()),
        1,
        "same agent, same run"
    );

    h.panel.update(&mut h.cx, |p, cx| p.show_history(cx));
    h.until("both chats are listed", |p, _| {
        p.page() == Page::History && p.history().is_some_and(|l| l.len() == 2)
    });
    let id = h.read(|p, _| p.thread().id.clone());
    h.panel.update(&mut h.cx, |p, cx| p.delete_thread(&id, cx));
    assert_ne!(
        h.read(|p, _| p.thread().id.clone()),
        id,
        "deleting the open chat clears it"
    );
    assert_eq!(
        h.read(|p, _| p.page()),
        Page::History,
        "deleting from the list stays on it"
    );
    h.cx.run_until_parked();
    let left = h.read(|p, _| {
        p.history()
            .map(|l| l.iter().map(|t| t.id.clone()).collect::<Vec<_>>())
    });
    assert_eq!(left, Some(vec![second]), "one chat left");
    assert!(h.bounds("chat-history-row-0").is_some());
    assert!(h.bounds("chat-history-row-1").is_none());
}

#[gpui::test]
fn another_agent_continues_the_thread(cx: &mut TestAppContext) {
    let (mut h, _store) = with_store(cx);
    h.launcher.scripts.borrow_mut().insert(
        "other".into(),
        steps(json!([{"do": "text", "text": "other here"}])),
    );
    send(&mut h, "Start with fake");
    h.until("the turn ends", |p, _| !p.is_busy() && said(p) == "answer");
    h.panel.update(&mut h.cx, |p, cx| p.set_agent("other", cx));
    assert!(
        h.read(|p, _| p.session().is_none()),
        "switching stops the first agent"
    );
    send(&mut h, "Now you");
    h.until("the other agent answers", |p, _| {
        !p.is_busy() && said(p) == "other here"
    });
    let started = h.launcher.started.borrow().clone();
    assert_eq!(started[0], ("fake".to_string(), 0));
    assert_eq!(started[1].0, "other");
    assert!(started[1].1 > 0, "the other agent gets the thread so far");
    let t = h.read(|p, _| p.thread().clone());
    assert_eq!(t.runs.len(), 2);
    assert_eq!(t.runs[1].agent_id, "other");
    // Both answers stay in the one transcript.
    assert_eq!(t.user_messages().count(), 2);
}
