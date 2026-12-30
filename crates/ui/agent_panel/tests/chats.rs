//! One chat per session; several chats at once (background sessions with a status).
mod support;

use gpui::TestAppContext;
use serde_json::json;
use support::*;

fn send(h: &mut Harness, text: &str) {
    h.focus_input();
    h.type_text(text);
    h.keys("enter");
}

fn new_chat(h: &mut Harness) {
    let panel = h.panel.clone();
    h.cx.update(|window, cx| panel.update(cx, |p, cx| p.new_chat(window, cx)));
    h.cx.run_until_parked();
}

#[gpui::test]
fn chat_ids_are_unique_and_never_reused(cx: &mut TestAppContext) {
    let mut h = setup(cx, steps(json!([{"do": "text", "text": "answer"}])));
    send(&mut h, "one");
    h.until("the turn ends", |p, _| {
        !p.is_busy() && p.session().is_some()
    });
    let first = h.read(|p, _| p.current_chat_id());
    new_chat(&mut h);
    send(&mut h, "two");
    h.until("the turn ends", |p, _| {
        !p.is_busy() && p.session().is_some()
    });
    let second = h.read(|p, _| p.current_chat_id());
    assert_ne!(first, second, "a new chat reused the id");
    assert!(second > first, "chat ids go up: {first:?} then {second:?}");
}

#[gpui::test]
fn a_stale_pump_does_not_touch_the_new_chat(cx: &mut TestAppContext) {
    let mut h = setup(
        cx,
        nv_fake_agent::Script {
            turns: vec![
                nv_fake_agent::Turn {
                    when: Some("first".into()),
                    steps: serde_json::from_value(json!([
                        {"do": "sleep", "ms": 200},
                        {"do": "text", "text": "A text"}
                    ]))
                    .unwrap(),
                },
                nv_fake_agent::Turn {
                    when: None,
                    steps: serde_json::from_value(json!([{"do": "text", "text": "answer"}]))
                        .unwrap(),
                },
            ],
            ..Default::default()
        },
    );
    send(&mut h, "first");
    h.until("A is running", |p, _| p.is_busy());
    new_chat(&mut h);
    send(&mut h, "hi");
    h.until("B answers", |p, _| {
        !p.is_busy() && support::said(p) == "answer"
    });
    // Let A's sleep run out: its late text must not land in B.
    std::thread::sleep(std::time::Duration::from_millis(300));
    h.cx.run_until_parked();
    let (said, texts) = h.read(|p, _| {
        let texts: Vec<String> = p
            .thread()
            .entries
            .iter()
            .map(|e| format!("{e:?}"))
            .collect();
        (support::said(p), texts)
    });
    assert_eq!(said, "answer");
    assert!(
        texts
            .iter()
            .all(|t| !t.contains("A text") && !t.contains("first")),
        "A leaked into B: {texts:?}"
    );
}

// ---- concurrent chats (Task 10) ---------------------------------------------------------

use nv_agent_panel::{
    AgentPanel, ChatStatus, MAX_KEPT_CHATS, MAX_LIVE_CHATS, TOO_MANY_CHATS, TOO_MANY_KEPT,
};
use nv_fake_agent::{Script, Turn};
use nv_threads::ThreadStore;

/// One fake agent whose turns are picked by a word of the prompt.
fn turns(list: &[(&str, serde_json::Value)]) -> Script {
    Script {
        turns: list
            .iter()
            .map(|(when, steps)| Turn {
                when: Some((*when).into()),
                steps: serde_json::from_value(steps.clone()).expect("steps"),
            })
            .collect(),
        ..Script::default()
    }
}

fn slow(text: &str) -> serde_json::Value {
    json!([{"do": "sleep", "ms": 600}, {"do": "text", "text": text}])
}

fn asking() -> serde_json::Value {
    json!([
        {"do": "tool", "id": "t1", "title": "Run `ls`", "kind": "execute"},
        {"do": "permission", "tool": "t1", "title": "Run `ls`"},
        {"do": "text", "text": "asked"}
    ])
}

fn with_store(cx: &mut TestAppContext, script: Script) -> Harness {
    let store = tempfile::tempdir().unwrap();
    let path = store.keep();
    setup_with(cx, script, Some(agents()), Some(ThreadStore::new(path)))
}

fn thread_id(h: &mut Harness) -> String {
    h.read(|p, _| p.thread().id.clone())
}

fn open(h: &mut Harness, id: &str) {
    let id = id.to_string();
    h.panel.update(&mut h.cx, |p, cx| p.open_thread(&id, cx));
    h.cx.run_until_parked();
}

/// Send in a new chat whose turn keeps running; returns its thread id.
fn start_busy(h: &mut Harness, prompt: &str) -> String {
    send(h, prompt);
    h.until("the turn runs", |p, _| p.is_busy());
    thread_id(h)
}

#[gpui::test]
fn status_labels_are_the_bundle_strings(_: &mut TestAppContext) {
    assert_eq!(ChatStatus::InProgress.label(), "In Progress");
    assert_eq!(ChatStatus::NeedsInput.label(), "Needs Attention");
    assert_eq!(ChatStatus::Completed.label(), "Completed");
    assert_eq!(ChatStatus::Failed.label(), "Failed");
}

#[gpui::test]
fn a_busy_chat_is_parked_by_new_chat(cx: &mut TestAppContext) {
    let mut h = setup(cx, turns(&[("alpha", slow("A done"))]));
    let a = start_busy(&mut h, "alpha");
    new_chat(&mut h);
    let (bg, fg, status) =
        h.read(|p, _| (p.background_chats(), p.thread().id.clone(), p.status_of(&a)));
    assert_eq!(bg, 1, "A was not parked");
    assert_ne!(fg, a, "A is still in the foreground");
    assert_eq!(status, Some(ChatStatus::InProgress));
    assert_eq!(
        h.launcher.started.borrow().len(),
        1,
        "A's session was restarted"
    );
    assert!(!h.read(|p, _| p.is_busy()), "the new chat is not busy");
    assert!(h.read(|p, _| p.any_busy()), "A is busy in the background");
}

#[gpui::test]
fn background_events_stay_in_their_chat(cx: &mut TestAppContext) {
    let mut h = with_store(
        cx,
        turns(&[
            ("alpha", slow("A done")),
            ("beta", json!([{"do": "text", "text": "B done"}])),
        ]),
    );
    let a = start_busy(&mut h, "alpha");
    new_chat(&mut h);
    send(&mut h, "beta");
    let b = thread_id(&mut h);
    h.until("A and B settle", |p, _| {
        !p.is_busy() && p.background_chats() == 0 && said(p) == "B done"
    });
    let b_text = h.read(|p, _| format!("{:?}", p.thread().entries));
    assert!(!b_text.contains("A done"), "A's answer reached B: {b_text}");
    open(&mut h, &a);
    assert_eq!(h.read(|p, _| p.thread().id.clone()), a);
    assert_eq!(h.read(|p, _| said(p)), "A done");
    let a_text = h.read(|p, _| format!("{:?}", p.thread().entries));
    assert!(!a_text.contains("B done"), "B's answer reached A: {a_text}");
    let store = h.read(|p, _| p.store().cloned()).unwrap();
    let saved_a = format!("{:?}", store.load(&a).unwrap().entries);
    let saved_b = format!("{:?}", store.load(&b).unwrap().entries);
    assert!(
        saved_a.contains("A done") && !saved_a.contains("B done"),
        "{saved_a}"
    );
    assert!(
        saved_b.contains("B done") && !saved_b.contains("A done"),
        "{saved_b}"
    );
}

#[gpui::test]
fn background_permission_marks_needs_input(cx: &mut TestAppContext) {
    let mut h = setup(cx, turns(&[("alpha", asking())]));
    let a = start_busy(&mut h, "alpha");
    new_chat(&mut h);
    h.until("A asks", |p, _| {
        p.status_of(&a) == Some(ChatStatus::NeedsInput)
    });
    let (busy, asks) = h.read(|p, _| {
        (
            p.is_busy(),
            p.session().is_some_and(|s| !s.permissions().is_empty()),
        )
    });
    assert!(!busy, "the foreground chat is busy");
    assert!(!asks, "A's prompt is shown in B");
    assert!(h.context().is_true("inChatInput"), "the input lost focus");
    assert!(
        h.bounds("chat-confirmation").is_none(),
        "A's confirmation is shown in B"
    );
    // Answering happens in the foreground.
    open(&mut h, &a);
    assert!(
        h.bounds("chat-confirmation").is_some(),
        "A's confirmation is not shown"
    );
    h.click("chat-allow");
    h.until("A ends", |p, _| !p.is_busy());
    assert_eq!(h.read(|p, _| said(p)), "asked");
}

#[gpui::test]
fn a_finished_background_chat_completes_and_stops(cx: &mut TestAppContext) {
    let mut h = setup(cx, turns(&[("alpha", slow("A done"))]));
    let a = start_busy(&mut h, "alpha");
    new_chat(&mut h);
    h.until("A finishes", |p, _| p.background_chats() == 0);
    assert_eq!(h.read(|p, _| p.status_of(&a)), Some(ChatStatus::Completed));
    assert_eq!(h.read(|p, _| p.live_sessions()), 0, "A's agent still runs");
}

#[gpui::test]
fn a_crashed_background_chat_fails(cx: &mut TestAppContext) {
    let mut h = setup(
        cx,
        turns(&[(
            "alpha",
            json!([{"do": "sleep", "ms": 400}, {"do": "crash", "code": 1}]),
        )]),
    );
    let a = start_busy(&mut h, "alpha");
    new_chat(&mut h);
    h.until("A fails", |p, _| {
        p.status_of(&a) == Some(ChatStatus::Failed)
    });
    assert_eq!(h.read(|p, _| p.live_sessions()), 0);
}

#[gpui::test]
fn opening_a_running_thread_foregrounds_it_without_a_second_session(cx: &mut TestAppContext) {
    let mut h = setup(
        cx,
        turns(&[
            ("alpha", asking()),
            ("beta", json!([{"do": "text", "text": "B done"}])),
        ]),
    );
    let a = start_busy(&mut h, "alpha");
    new_chat(&mut h);
    send(&mut h, "beta");
    h.until("B ends", |p, _| !p.is_busy() && said(p) == "B done");
    open(&mut h, &a);
    assert_eq!(thread_id(&mut h), a);
    assert_eq!(
        h.launcher.started.borrow().len(),
        2,
        "a second session on A"
    );
    assert_eq!(
        h.read(|p, _| p.background_chats()),
        0,
        "the idle B was parked"
    );
    assert!(h.read(|p, _| p.session().is_some_and(|s| !s.permissions().is_empty())));
    // Opening it again does nothing.
    open(&mut h, &a);
    assert_eq!(h.launcher.started.borrow().len(), 2);
}

#[gpui::test]
fn an_idle_live_chat_is_stopped_not_parked(cx: &mut TestAppContext) {
    let mut h = setup(
        cx,
        turns(&[("alpha", json!([{"do": "text", "text": "A done"}]))]),
    );
    send(&mut h, "alpha");
    h.until("A ends", |p, _| !p.is_busy() && said(p) == "A done");
    new_chat(&mut h);
    assert_eq!(h.read(|p, _| p.background_chats()), 0);
    assert_eq!(h.read(|p, _| p.live_sessions()), 0);
}

#[gpui::test]
fn at_the_cap_switching_is_refused_with_a_notice(cx: &mut TestAppContext) {
    let mut h = setup(cx, turns(&[("ask", asking())]));
    for _ in 0..MAX_LIVE_CHATS - 1 {
        start_busy(&mut h, "ask");
        new_chat(&mut h);
    }
    assert_eq!(h.read(|p, _| p.background_chats()), MAX_LIVE_CHATS - 1);
    let fourth = start_busy(&mut h, "ask");
    h.focus_input();
    h.type_text("draft");
    new_chat(&mut h);
    assert_eq!(thread_id(&mut h), fourth, "the fourth chat was replaced");
    assert_eq!(h.read(|p, _| p.background_chats()), MAX_LIVE_CHATS - 1);
    assert_eq!(
        h.read(|p, _| p.notices().last().map(|n| n.text.clone())),
        Some(TOO_MANY_CHATS.to_string())
    );
    assert_eq!(
        h.input_text(),
        "draft",
        "the refused switch cleared the input"
    );
}

#[gpui::test]
fn quit_stops_every_live_session(cx: &mut TestAppContext) {
    let mut h = setup(cx, turns(&[("ask", asking())]));
    start_busy(&mut h, "ask");
    new_chat(&mut h);
    start_busy(&mut h, "ask");
    new_chat(&mut h);
    start_busy(&mut h, "ask");
    assert_eq!(h.read(|p, _| p.live_sessions()), 3);
    h.cx.update(|_, cx| nv_agent_panel::stop_all_for_test(cx));
    h.cx.run_until_parked();
    assert_eq!(
        h.read(|p, _| p.live_sessions()),
        0,
        "an agent survived quit"
    );
}

#[gpui::test]
fn history_rows_show_status_labels(cx: &mut TestAppContext) {
    let mut h = with_store(cx, turns(&[("alpha", asking())]));
    let a = start_busy(&mut h, "alpha");
    new_chat(&mut h);
    h.until("A asks", |p, _| {
        p.status_of(&a) == Some(ChatStatus::NeedsInput)
    });
    h.panel.update(&mut h.cx, |p, cx| p.show_history(cx));
    h.until("the list loads", |p, _| {
        p.history().is_some_and(|l| !l.is_empty())
    });
    let row = h
        .read(|p, _| p.history().unwrap().iter().position(|t| t.id == a))
        .unwrap();
    let rows = h.read(|p, _| p.chat_rows());
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].status, ChatStatus::NeedsInput);
    assert!(!rows[0].foreground);
    let selector: &'static str = Box::leak(format!("chat-history-status-{row}").into_boxed_str());
    assert!(h.bounds(selector).is_some(), "no status label on A's row");
    // A is answered in the foreground and completes: then its row has no label once opened.
    open(&mut h, &a);
    h.click("chat-allow");
    h.until("A ends", |p, _| !p.is_busy());
    new_chat(&mut h);
    assert_eq!(
        h.read(|p, _| p.status_of(&a)),
        None,
        "an idle chat has a status"
    );
}

#[gpui::test]
fn trust_loss_and_a_folder_change_stop_every_chat(cx: &mut TestAppContext) {
    let mut h = setup(cx, turns(&[("ask", asking())]));
    start_busy(&mut h, "ask");
    new_chat(&mut h);
    start_busy(&mut h, "ask");
    assert_eq!(h.read(|p, _| p.live_sessions()), 2);
    h.panel.update(&mut h.cx, |p, cx| p.set_trusted(false, cx));
    h.cx.run_until_parked();
    assert_eq!(h.read(|p, _| p.live_sessions()), 0, "a chat runs untrusted");
    assert!(!h.read(|p, _| p.any_busy()));

    h.panel.update(&mut h.cx, |p, cx| p.set_trusted(true, cx));
    start_busy(&mut h, "ask");
    new_chat(&mut h);
    start_busy(&mut h, "ask");
    assert_eq!(h.read(|p, _| p.live_sessions()), 2);
    let other = h.dir.path().canonicalize().unwrap().join("other");
    std::fs::create_dir_all(&other).unwrap();
    h.panel.update(&mut h.cx, |p, cx| p.set_cwd(other, cx));
    h.cx.run_until_parked();
    assert_eq!(
        h.read(|p, _| p.live_sessions()),
        0,
        "a chat runs in the old folder"
    );
}

#[gpui::test]
fn deleting_a_running_background_chat_is_refused(cx: &mut TestAppContext) {
    let mut h = with_store(cx, turns(&[("alpha", asking())]));
    let a = start_busy(&mut h, "alpha");
    new_chat(&mut h);
    let id = a.clone();
    h.panel.update(&mut h.cx, |p, cx| p.delete_thread(&id, cx));
    assert_eq!(
        h.read(|p, _| p.background_chats()),
        1,
        "the running chat went"
    );
    assert_eq!(
        h.read(|p, _| p.notices().last().map(|n| n.text.clone())),
        Some(nv_agent_panel::history::STILL_RUNNING.to_string())
    );
    let store = h.read(|p, _| p.store().cloned()).unwrap();
    assert!(
        store.load(&a).is_ok(),
        "the running chat's file was deleted"
    );
}

#[gpui::test]
fn a_finished_chat_with_edits_to_review_is_kept(cx: &mut TestAppContext) {
    let mut h = setup(cx, Script::default());
    // In the panel's workspace, where the agent may write.
    let file = h.read(|p, _| p.cwd().join("notes.txt"));
    std::fs::write(&file, "one\n").unwrap();
    h.launcher.scripts.borrow_mut().insert(
        "fake".into(),
        turns(&[(
            "alpha",
            json!([
                {"do": "sleep", "ms": 300},
                {"do": "write", "path": file, "content": "ONE\n"},
                {"do": "text", "text": "edited"}
            ]),
        )]),
    );
    let a = start_busy(&mut h, "alpha");
    new_chat(&mut h);
    h.until("A finishes", |p, _| {
        p.status_of(&a) == Some(ChatStatus::Completed)
    });
    assert_eq!(
        h.read(|p, _| p.background_chats()),
        1,
        "A's review was dropped"
    );
    assert_eq!(h.read(|p, _| p.live_sessions()), 0, "A's agent still runs");
    open(&mut h, &a);
    let pending = h.read(|p, _| {
        p.session()
            .map(|s| s.review().pending().count())
            .unwrap_or(0)
    });
    assert_eq!(pending, 1, "A's edit is not reviewable");
}

#[gpui::test]
fn continuing_a_kept_review_chat_clears_outcome_and_keeps_review(cx: &mut TestAppContext) {
    let mut h = setup(cx, Script::default());
    let file = h.read(|p, _| p.cwd().join("notes.txt"));
    std::fs::write(&file, "one\n").unwrap();
    h.launcher.scripts.borrow_mut().insert(
        "fake".into(),
        turns(&[
            (
                "alpha",
                json!([
                    {"do": "sleep", "ms": 300},
                    {"do": "write", "path": file, "content": "ONE\n"},
                    {"do": "text", "text": "edited"}
                ]),
            ),
            (
                "followup",
                json!([
                    {"do": "tool", "id": "t1", "title": "Run `ls`", "kind": "execute"},
                    {"do": "permission", "tool": "t1", "title": "Run `ls`"},
                    {"do": "sleep", "ms": 250},
                    {"do": "text", "text": "continued"}
                ]),
            ),
        ]),
    );
    let a = start_busy(&mut h, "alpha");
    new_chat(&mut h);
    h.until("A finishes with pending review", |p, _| {
        p.status_of(&a) == Some(ChatStatus::Completed)
    });
    assert_eq!(h.read(|p, _| p.background_chats()), 1);
    assert_eq!(h.read(|p, _| p.live_sessions()), 0);

    // Open A and continue it with a follow-up message.
    open(&mut h, &a);
    send(&mut h, "followup");
    h.until("A is running follow-up", |p, _| p.is_busy());
    let pending = h.read(|p, _| {
        p.session()
            .map(|s| s.review().pending().count())
            .unwrap_or(0)
    });
    assert_eq!(
        pending, 1,
        "follow-up silently dropped A's pending ReviewSet"
    );

    // Re-park A while it runs: must show NeedsInput (not stale Completed).
    new_chat(&mut h);
    h.until("A asks for permission in background", |p, _| {
        p.status_of(&a) == Some(ChatStatus::NeedsInput)
    });

    // Allow permission, then re-park so A finishes in the background.
    open(&mut h, &a);
    h.click("chat-allow");
    new_chat(&mut h);
    assert_eq!(
        h.read(|p, _| p.status_of(&a)),
        Some(ChatStatus::InProgress),
        "re-parked running chat kept stale outcome"
    );

    // A finishes in background: agent must shut down and free its live slot,
    // while keeping its pending review.
    h.until("A finishes follow-up and shuts down", |p, _| {
        p.status_of(&a) == Some(ChatStatus::Completed) && p.live_sessions() == 0
    });
    open(&mut h, &a);
    let pending_after = h.read(|p, _| {
        p.session()
            .map(|s| s.review().pending().count())
            .unwrap_or(0)
    });
    assert_eq!(
        pending_after, 1,
        "A's pending review was lost after follow-up"
    );
}

#[gpui::test]
fn swapping_chats_clears_the_render_caches(cx: &mut TestAppContext) {
    let mut h = setup(
        cx,
        turns(&[
            (
                "alpha",
                json!([{"do": "text", "text": "**A**"}, {"do": "sleep", "ms": 1500}]),
            ),
            ("beta", json!([{"do": "text", "text": "**B**"}])),
        ]),
    );
    let a = start_busy(&mut h, "alpha");
    new_chat(&mut h);
    send(&mut h, "beta");
    h.until("B ends", |p, _| !p.is_busy() && said(p).contains("B"));
    // B's transcript was rendered: its markdown is cached.
    h.bounds("chat-list");
    assert!(
        h.read(|p, _| p.markdown_cache_len()) > 0,
        "nothing was cached"
    );
    assert_eq!(h.read(|p, _| p.background_chats()), 1, "A is not parked");
    // Read before the next render parses A's own markdown.
    let id = a.clone();
    let left = h.panel.update(&mut h.cx, |p, cx| {
        p.open_thread(&id, cx);
        p.markdown_cache_len()
    });
    assert_eq!(left, 0, "B's markdown is kept for A");
    assert_eq!(thread_id(&mut h), a);
}

/// The foreground chat's edits waiting for Keep / Undo.
fn pending(h: &mut Harness) -> usize {
    h.read(|p, _| {
        p.session()
            .map(|s| s.review().pending().count())
            .unwrap_or(0)
    })
}

/// A turn that writes `content` to `file` after `ms`.
fn writes(file: &std::path::Path, content: &str, ms: u64) -> serde_json::Value {
    json!([
        {"do": "sleep", "ms": ms},
        {"do": "write", "path": file, "content": content},
        {"do": "text", "text": "edited"}
    ])
}

/// Send `prompt` in the current chat, wait for its turn to end with one edit to review, and
/// leave it with New Chat; returns its thread id.
fn edit_and_leave(h: &mut Harness, prompt: &str) -> String {
    send(h, prompt);
    h.until("the edit is reviewable", |p, _| {
        !p.is_busy()
            && p.session()
                .is_some_and(|s| s.review().pending().count() == 1)
    });
    let id = thread_id(h);
    new_chat(h);
    id
}

#[gpui::test]
fn leaving_an_opened_kept_chat_keeps_its_review(cx: &mut TestAppContext) {
    let mut h = with_store(cx, Script::default());
    let file = h.read(|p, _| p.cwd().join("notes.txt"));
    std::fs::write(&file, "one\n").unwrap();
    h.launcher.scripts.borrow_mut().insert(
        "fake".into(),
        turns(&[
            ("alpha", writes(&file, "ONE\n", 300)),
            ("beta", json!([{"do": "text", "text": "B done"}])),
        ]),
    );
    let a = start_busy(&mut h, "alpha");
    new_chat(&mut h);
    send(&mut h, "beta");
    h.until("B ends", |p, _| !p.is_busy() && said(p) == "B done");
    let b = thread_id(&mut h);
    h.until("A is kept for its review", |p, _| {
        p.status_of(&a) == Some(ChatStatus::Completed) && p.live_sessions() == 1
    });

    // Opened to look at the edits, then left with New Chat.
    open(&mut h, &a);
    assert_eq!(pending(&mut h), 1, "A's edit is not reviewable");
    new_chat(&mut h);
    assert_ne!(thread_id(&mut h), a);
    assert_eq!(
        h.read(|p, _| p.background_chats()),
        1,
        "New Chat dropped A's pending review"
    );
    assert_eq!(h.read(|p, _| p.status_of(&a)), Some(ChatStatus::Completed));
    assert_eq!(h.read(|p, _| p.live_sessions()), 0, "an agent runs");
    open(&mut h, &a);
    assert_eq!(pending(&mut h), 1, "A's review was lost by New Chat");

    // Opened again, then left for another chat from the history.
    open(&mut h, &b);
    assert_eq!(thread_id(&mut h), b);
    assert_eq!(
        h.read(|p, _| p.background_chats()),
        1,
        "opening B dropped A's pending review"
    );
    assert_eq!(h.read(|p, _| p.status_of(&a)), Some(ChatStatus::Completed));
    open(&mut h, &a);
    assert_eq!(pending(&mut h), 1, "A's review was lost by opening B");
}

#[gpui::test]
fn leaving_an_idle_chat_with_edits_to_review_keeps_it(cx: &mut TestAppContext) {
    let mut h = setup(cx, Script::default());
    let file = h.read(|p, _| p.cwd().join("notes.txt"));
    std::fs::write(&file, "one\n").unwrap();
    h.launcher.scripts.borrow_mut().insert(
        "fake".into(),
        turns(&[("alpha", writes(&file, "ONE\n", 0))]),
    );
    let a = edit_and_leave(&mut h, "alpha");
    assert_eq!(
        h.read(|p, _| p.background_chats()),
        1,
        "New Chat dropped A's pending review"
    );
    assert_eq!(h.read(|p, _| p.live_sessions()), 0, "A's agent still runs");
    assert_eq!(h.read(|p, _| p.status_of(&a)), Some(ChatStatus::Completed));
    open(&mut h, &a);
    assert_eq!(pending(&mut h), 1, "A's review was lost");
}

#[gpui::test]
fn losing_trust_keeps_the_foreground_pending_review(cx: &mut TestAppContext) {
    let mut h = setup(cx, Script::default());
    let file = h.read(|p, _| p.cwd().join("notes.txt"));
    std::fs::write(&file, "one\n").unwrap();
    h.launcher.scripts.borrow_mut().insert(
        "fake".into(),
        turns(&[("alpha", writes(&file, "ONE\n", 0))]),
    );
    send(&mut h, "alpha");
    h.until("the edit is reviewable", |p, _| {
        !p.is_busy()
            && p.session()
                .is_some_and(|s| s.review().pending().count() == 1)
    });

    h.panel.update(&mut h.cx, |p, cx| p.set_trusted(false, cx));
    h.cx.run_until_parked();
    assert_eq!(
        h.read(|p, _| p.live_sessions()),
        0,
        "agent still runs untrusted"
    );
    assert_eq!(
        pending(&mut h),
        1,
        "losing trust dropped the foreground chat's pending review"
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "ONE\n");
}

#[gpui::test]
fn changing_cwd_keeps_the_foreground_pending_review(cx: &mut TestAppContext) {
    let mut h = setup(cx, Script::default());
    let file = h.read(|p, _| p.cwd().join("notes.txt"));
    std::fs::write(&file, "one\n").unwrap();
    h.launcher.scripts.borrow_mut().insert(
        "fake".into(),
        turns(&[("alpha", writes(&file, "ONE\n", 0))]),
    );
    send(&mut h, "alpha");
    h.until("the edit is reviewable", |p, _| {
        !p.is_busy()
            && p.session()
                .is_some_and(|s| s.review().pending().count() == 1)
    });
    let a = thread_id(&mut h);

    let other = h.dir.path().join("other-folder");
    std::fs::create_dir_all(&other).unwrap();
    let other = other.canonicalize().unwrap();
    h.panel
        .update(&mut h.cx, |p, cx| p.set_cwd(other.clone(), cx));
    h.cx.run_until_parked();

    assert_eq!(
        h.read(|p, _| p.cwd().to_path_buf()),
        other,
        "folder did not change"
    );
    assert_ne!(thread_id(&mut h), a, "the new folder reuses the old chat");
    assert_eq!(
        h.read(|p, _| p.live_sessions()),
        0,
        "an agent runs in the old folder"
    );
    open(&mut h, &a);
    assert_eq!(
        thread_id(&mut h),
        a,
        "the review chat could not be opened again"
    );
    assert_eq!(
        pending(&mut h),
        1,
        "changing cwd dropped the foreground chat's pending review"
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "ONE\n");
}

#[gpui::test]
fn kept_chats_do_not_count_against_the_running_cap(cx: &mut TestAppContext) {
    let mut h = setup(cx, Script::default());
    let dir = h.read(|p, _| p.cwd().to_path_buf());
    let words = ["first", "second", "third"];
    let mut list: Vec<(&str, serde_json::Value)> = words
        .iter()
        .map(|w| {
            let file = dir.join(format!("{w}.txt"));
            std::fs::write(&file, "one\n").unwrap();
            (*w, writes(&file, "ONE\n", 0))
        })
        .collect();
    list.push(("ask", asking()));
    h.launcher
        .scripts
        .borrow_mut()
        .insert("fake".into(), turns(&list));
    for w in words {
        edit_and_leave(&mut h, w);
    }
    assert_eq!(h.read(|p, _| p.background_chats()), MAX_LIVE_CHATS - 1);
    assert_eq!(h.read(|p, _| p.live_sessions()), 0);
    let running = start_busy(&mut h, "ask");
    new_chat(&mut h);
    assert_ne!(thread_id(&mut h), running, "parking was refused");
    assert_eq!(h.read(|p, _| p.background_chats()), MAX_LIVE_CHATS);
    assert!(
        h.read(|p, _| p.notices().iter().all(|n| n.text != TOO_MANY_CHATS)),
        "kept chats were counted as running"
    );
    h.until("the parked chat asks", |p, _| {
        p.status_of(&running) == Some(ChatStatus::NeedsInput)
    });
}

#[gpui::test]
fn at_the_kept_bound_leaving_a_chat_with_edits_is_refused(cx: &mut TestAppContext) {
    let mut h = setup(cx, Script::default());
    let file = h.read(|p, _| p.cwd().join("notes.txt"));
    std::fs::write(&file, "one\n").unwrap();
    h.launcher.scripts.borrow_mut().insert(
        "fake".into(),
        turns(&[
            ("odd", writes(&file, "ODD\n", 0)),
            ("even", writes(&file, "EVEN\n", 0)),
        ]),
    );
    for i in 0..MAX_KEPT_CHATS {
        edit_and_leave(&mut h, if i % 2 == 0 { "odd" } else { "even" });
    }
    assert_eq!(h.read(|p, _| p.background_chats()), MAX_KEPT_CHATS);
    let last = edit_and_leave(&mut h, "odd");
    assert_eq!(thread_id(&mut h), last, "the chat was left");
    assert_eq!(pending(&mut h), 1, "its review was dropped");
    assert_eq!(h.read(|p, _| p.background_chats()), MAX_KEPT_CHATS);
    assert_eq!(
        h.read(|p, _| p.notices().last().map(|n| n.text.clone())),
        Some(TOO_MANY_KEPT.to_string())
    );
}

#[gpui::test]
fn picking_another_agent_keeps_a_kept_chats_pending_review(cx: &mut TestAppContext) {
    let mut h = with_store(cx, Script::default());
    let file = h.read(|p, _| p.cwd().join("notes.txt"));
    std::fs::write(&file, "one\n").unwrap();
    h.launcher.scripts.borrow_mut().insert(
        "fake".into(),
        turns(&[("alpha", writes(&file, "ONE\n", 300))]),
    );
    h.launcher.scripts.borrow_mut().insert(
        "other".into(),
        turns(&[("continue", json!([{"do": "text", "text": "from other"}]))]),
    );
    let a = start_busy(&mut h, "alpha");
    new_chat(&mut h);
    h.until("A is kept for its review", |p, _| {
        p.status_of(&a) == Some(ChatStatus::Completed) && p.live_sessions() == 0
    });

    open(&mut h, &a);
    assert_eq!(pending(&mut h), 1, "A's edit is not reviewable");
    h.panel.update(&mut h.cx, |p, cx| p.set_agent("other", cx));
    assert_eq!(
        pending(&mut h),
        1,
        "set_agent dropped kept chat A's pending review"
    );

    send(&mut h, "continue");
    h.until("other finishes", |p, _| {
        !p.is_busy() && said(p).contains("from other")
    });
    assert_eq!(
        pending(&mut h),
        1,
        "continuing in other agent lost A's pending review"
    );
    assert_eq!(
        h.read(|p, _| p.session().map(|s| s.agent().id.clone())),
        Some("other".into()),
        "session does not belong to the picked agent"
    );
}

#[gpui::test]
fn picking_another_agent_keeps_an_idle_live_chats_pending_review(cx: &mut TestAppContext) {
    let mut h = setup(cx, Script::default());
    let file = h.read(|p, _| p.cwd().join("notes.txt"));
    std::fs::write(&file, "one\n").unwrap();
    h.launcher.scripts.borrow_mut().insert(
        "fake".into(),
        turns(&[("alpha", writes(&file, "ONE\n", 0))]),
    );
    h.launcher.scripts.borrow_mut().insert(
        "other".into(),
        turns(&[("continue", json!([{"do": "text", "text": "from other"}]))]),
    );
    send(&mut h, "alpha");
    h.until("edit is reviewable", |p, _| {
        !p.is_busy()
            && p.session()
                .is_some_and(|s| s.review().pending().count() == 1)
    });

    h.panel.update(&mut h.cx, |p, cx| p.set_agent("other", cx));
    assert_eq!(
        pending(&mut h),
        1,
        "set_agent dropped idle live chat's pending review"
    );
    assert_eq!(
        h.read(|p, _| p.live_sessions()),
        0,
        "old agent was not shut down"
    );

    send(&mut h, "continue");
    h.until("other finishes", |p, _| {
        !p.is_busy() && said(p).contains("from other")
    });
    assert_eq!(pending(&mut h), 1, "continuing in other lost the review");
    assert_eq!(
        h.read(|p, _| p.session().map(|s| s.agent().id.clone())),
        Some("other".into())
    );
}

#[allow(dead_code)]
fn _uses(_: &AgentPanel) {}
