//! Past chats: listed, reopened with their agent, deleted; new chat; another agent continues.
mod support;

use gpui::TestAppContext;
use nv_agent_panel::Page;
use nv_threads::ThreadStore;
use serde_json::json;
use support::*;

/// How long a command may take to write its pid once its file exists (`echo $! > file`
/// creates the file before it writes it).
const PID_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// The pid the command wrote into `file`, failing after `wait` instead of spinning for ever
/// when the shell never writes it.
fn pid_in(file: &std::path::Path, wait: std::time::Duration) -> i32 {
    let deadline = std::time::Instant::now() + wait;
    loop {
        if let Some(pid) = std::fs::read_to_string(file)
            .ok()
            .and_then(|t| t.trim().parse().ok())
        {
            return pid;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the command never wrote its pid"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
#[should_panic(expected = "the command never wrote its pid")]
fn a_pid_that_is_never_written_fails_the_wait() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pid");
    std::fs::write(&file, "").unwrap();
    pid_in(&file, std::time::Duration::from_millis(50));
}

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

#[gpui::test]
fn a_chat_left_mid_turn_reopens_ready_to_continue(cx: &mut TestAppContext) {
    let store_dir = tempfile::tempdir().unwrap();
    let store = ThreadStore::new(store_dir.path());
    let script = nv_fake_agent::Script {
        turns: vec![
            nv_fake_agent::Turn {
                when: Some("Again".into()),
                steps: serde_json::from_value(json!([{"do": "text", "text": "again"}])).unwrap(),
            },
            nv_fake_agent::Turn {
                when: None,
                steps: serde_json::from_value(json!([
                    {"do": "permission", "tool": "t1", "title": "Edit main.rs"}
                ]))
                .unwrap(),
            },
        ],
        ..nv_fake_agent::Script::default()
    };
    let mut h = setup_with(cx, script, Some(agents()), Some(store));
    send(&mut h, "Start");
    h.until("the agent asks", |p, _| {
        p.session().is_some_and(|s| !s.permissions().is_empty())
    });
    let first = h.read(|p, _| p.thread().id.clone());
    new_chat(&mut h);
    // Concurrent chats (P7E-T10): the chat waiting on the user was parked, not stopped; it
    // comes back still asking, and goes on once answered.
    h.panel.update(&mut h.cx, |p, cx| p.open_thread(&first, cx));
    h.cx.run_until_parked();
    assert!(
        h.read(|p, _| p.session().is_some_and(|s| !s.permissions().is_empty())),
        "the reopened chat lost its question"
    );
    h.panel.update(&mut h.cx, |p, cx| {
        p.answer_permission(nv_agent_host::PermissionChoice::Reject, cx)
    });
    h.until("the turn ends", |p, _| !p.is_busy());
    send(&mut h, "Again");
    h.until("the second message is answered", |p, _| {
        !p.is_busy() && said(p) == "again"
    });
    assert_eq!(h.input_text(), "");
}

#[gpui::test]
fn a_chat_saved_mid_turn_reopens_with_that_turn_ended(cx: &mut TestAppContext) {
    // The app quit (or crashed) mid-turn: the log has no end for it.
    let store_dir = tempfile::tempdir().unwrap();
    let store = ThreadStore::new(store_dir.path());
    let mut thread = nv_threads::Thread::with_id("t1".into(), "/w".into(), 1);
    for e in [
        nv_threads::ThreadEvent::RunStarted {
            agent_id: "fake".into(),
            agent_name: "Fake Agent".into(),
            at: 1,
        },
        nv_threads::ThreadEvent::UserMessage {
            text: "Start".into(),
            at: 2,
        },
        nv_threads::ThreadEvent::AgentText {
            text: "Working".into(),
        },
    ] {
        thread.apply(&e);
    }
    store.rewrite(&thread).unwrap();
    let mut h = setup_with(
        cx,
        steps(json!([{"do": "text", "text": "again"}])),
        Some(agents()),
        Some(store),
    );
    h.panel.update(&mut h.cx, |p, cx| p.open_thread("t1", cx));
    h.cx.run_until_parked();
    assert!(!h.read(|p, _| p.is_busy()), "not stuck busy");
    assert!(!h.read(|p, _| p.thread().in_turn()));
    send(&mut h, "Again");
    h.until("the message is answered", |p, _| {
        !p.is_busy() && said(p) == "again"
    });
}

#[gpui::test]
fn quitting_the_app_ends_the_turn_and_stops_what_the_agent_started(cx: &mut TestAppContext) {
    let store_dir = tempfile::tempdir().unwrap();
    let store = ThreadStore::new(store_dir.path());
    let pid_dir = tempfile::tempdir().unwrap();
    let file = pid_dir.path().join("pid");
    let mut h = setup_with(
        cx,
        steps(json!([
            {"do": "terminal", "id": "t", "command": format!("sleep 30 & echo $! > '{}'; sleep 30; :", file.display())}
        ])),
        Some(agents()),
        Some(store.clone()),
    );
    send(&mut h, "Run it");
    h.until("the command runs", |_, _| file.exists());
    let background = pid_in(&file, PID_WAIT);
    let id = h.read(|p, _| p.thread().id.clone());
    h.cx.quit();
    let alive = || {
        std::process::Command::new("kill")
            .args(["-0", &background.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while alive() {
        assert!(
            std::time::Instant::now() < deadline,
            "the command outlived the app"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let saved = store.load(&id).expect("saved");
    assert!(!saved.in_turn(), "the turn was ended and saved");
}

#[gpui::test]
fn closing_the_panel_ends_the_turn_and_stops_what_the_agent_started(cx: &mut TestAppContext) {
    let store_dir = tempfile::tempdir().unwrap();
    let store = ThreadStore::new(store_dir.path());
    let pid_dir = tempfile::tempdir().unwrap();
    let file = pid_dir.path().join("pid");
    let mut h = setup_with(
        cx,
        steps(json!([
            {"do": "terminal", "id": "t", "command": format!("sleep 30 & echo $! > '{}'; sleep 30; :", file.display())}
        ])),
        Some(agents()),
        Some(store.clone()),
    );
    send(&mut h, "Run it");
    h.until("the command runs", |_, _| file.exists());
    let background = pid_in(&file, PID_WAIT);
    let id = h.read(|p, _| p.thread().id.clone());
    // The window goes, and with it the panel: its session is dropped, not shut down.
    h.cx.update(|window, _| window.remove_window());
    let Harness { panel, mut cx, .. } = h;
    drop(panel);
    // The app releases the panel at the end of its next update.
    let app: &mut TestAppContext = &mut cx;
    app.update(|_| {});
    let alive = || {
        std::process::Command::new("kill")
            .args(["-0", &background.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while alive() {
        assert!(
            std::time::Instant::now() < deadline,
            "the command outlived the panel"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let saved = store.load(&id).expect("saved");
    assert!(!saved.in_turn(), "the turn was ended and saved");
}
