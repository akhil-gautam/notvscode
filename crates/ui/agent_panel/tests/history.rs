//! Past chats: listed, reopened with their agent, deleted; new chat; another agent continues.
mod support;

use gpui::AppContext;
use gpui::TestAppContext;
use nv_agent_panel::{AgentPanel, Page};
use nv_threads::ThreadStore;
use serde_json::json;
use std::rc::Rc;
use support::*;

/// A command that starts a second shell in its process group, which prints `started` once it
/// runs and then sleeps (the terminal fuse runs no `&` or `$!`, so the test watches the group).
const STARTS_A_SHELL: &str = "sh -c 'echo started; sleep 30'; :";

/// The process group of the agent's first terminal (its command leads it), once the shell the
/// command started has printed `started`.
fn started_group(p: &AgentPanel) -> Option<u32> {
    let terminals = p.session()?.terminals();
    let id = nv_acp::schema::v1::TerminalId::new("term-1");
    if !terminals.snapshot(&id)?.output.contains("started\n") {
        return None;
    }
    terminals.pid(&id)
}

/// Whether process group `pgid` has a member left (a zombie counts): signal 0 to the group.
fn group_alive(pgid: u32) -> bool {
    std::process::Command::new("/bin/kill")
        .args(["-0", "--", &format!("-{pgid}")])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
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
    let mut h = setup_with(
        cx,
        steps(json!([
            {"do": "terminal", "id": "t", "command": STARTS_A_SHELL}
        ])),
        Some(agents()),
        Some(store.clone()),
    );
    send(&mut h, "Run it");
    h.until("the command starts its shell", |p, _| {
        started_group(p).is_some()
    });
    let group = h.read(|p, _| started_group(p)).expect("the group");
    assert!(group_alive(group), "the group runs");
    let id = h.read(|p, _| p.thread().id.clone());
    h.cx.quit();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while group_alive(group) {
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
    let mut h = setup_with(
        cx,
        steps(json!([
            {"do": "terminal", "id": "t", "command": STARTS_A_SHELL}
        ])),
        Some(agents()),
        Some(store.clone()),
    );
    send(&mut h, "Run it");
    h.until("the command starts its shell", |p, _| {
        started_group(p).is_some()
    });
    let group = h.read(|p, _| started_group(p)).expect("the group");
    assert!(group_alive(group), "the group runs");
    let id = h.read(|p, _| p.thread().id.clone());
    // The window goes, and with it the panel: its session is dropped, not shut down.
    h.cx.update(|window, _| window.remove_window());
    let Harness { panel, mut cx, .. } = h;
    drop(panel);
    // The app releases the panel at the end of its next update.
    let app: &mut TestAppContext = &mut cx;
    app.update(|_| {});
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while group_alive(group) {
        assert!(
            std::time::Instant::now() < deadline,
            "the command outlived the panel"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let saved = store.load(&id).expect("saved");
    assert!(!saved.in_turn(), "the turn was ended and saved");
}

mod cross_window {
    use super::*;
    use gpui::{AppContext, Entity, WindowHandle};
    use nv_agent_host::{AgentSession, Input};
    use nv_agent_panel::{Launcher, NoEditors};
    use std::{
        io,
        path::{Path, PathBuf},
        rc::Rc,
        time::{Duration, Instant},
    };

    pub const OTHER_WINDOW_NOTICE: &str = "This chat is open in another window.";

    struct FailingLauncher;

    impl Launcher for FailingLauncher {
        fn start(
            &self,
            _: &nv_agents::Detected,
            _: &str,
            _: PathBuf,
            _: nv_threads::Thread,
            _: Option<ThreadStore>,
        ) -> io::Result<(AgentSession, async_channel::Receiver<Input>)> {
            Err(io::Error::other("fake connect refused"))
        }
    }

    fn panel_window(
        cx: &mut TestAppContext,
        cwd: &Path,
        store: ThreadStore,
        launcher: Rc<dyn Launcher>,
    ) -> (WindowHandle<Host>, Entity<AgentPanel>) {
        cx.executor().allow_parking();
        let cwd = cwd.to_path_buf();
        let window = cx.add_window(move |_, cx| {
            let panel = cx.new(|cx| {
                let mut p =
                    AgentPanel::new(colors(), cwd, Some(store), launcher, Rc::new(NoEditors), cx);
                p.set_agents(agents(), cx);
                p
            });
            Host { panel }
        });
        let panel = window.update(cx, |h, _, _| h.panel.clone()).unwrap();
        cx.run_until_parked();
        (window, panel)
    }

    fn fake_launcher(script: nv_fake_agent::Script) -> Rc<FakeLauncher> {
        let l = Rc::new(FakeLauncher::default());
        l.scripts.borrow_mut().insert("fake".into(), script);
        l
    }

    fn submit(cx: &mut TestAppContext, p: &Entity<AgentPanel>, text: &str) {
        p.update(cx, |p, cx| {
            let input = p.input().clone();
            input.update(cx, |i, cx| i.set_text(text, cx));
            p.submit(cx);
        });
    }

    fn until(cx: &mut TestAppContext, what: &str, done: impl Fn(&mut TestAppContext) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn open(cx: &mut TestAppContext, p: &Entity<AgentPanel>, id: &str) {
        p.update(cx, |p, cx| p.open_thread(id, cx));
        cx.run_until_parked();
    }

    fn seed_store(store: &ThreadStore, cwd: &Path, id: &str) {
        let t = nv_threads::Thread::with_id(id.to_string(), cwd.to_path_buf(), 1);
        drop(store.create(&t).unwrap());
    }

    #[gpui::test]
    fn a_chat_live_in_another_windows_current_chat_does_not_open_here(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let store = ThreadStore::new(dir.path());
        let l1 = fake_launcher(steps(json!([{"do": "text", "text": "answer"}])));
        let l2 = fake_launcher(steps(json!([{"do": "text", "text": "second"}])));
        let (_w1, p1) = panel_window(cx, dir.path(), store.clone(), l1);
        let (_w2, p2) = panel_window(cx, dir.path(), store.clone(), l2.clone());
        submit(cx, &p1, "hello");
        until(cx, "first session live", |cx| {
            p1.read_with(cx, |p, _| p.session().is_some() && !p.is_busy())
        });
        let live_id = p1.read_with(cx, |p, _| p.thread().id.clone());
        let before_id = p2.read_with(cx, |p, _| p.thread().id.clone());
        assert_ne!(before_id, live_id);

        open(cx, &p2, &live_id);
        let (after_id, session_there, notice) = p2.read_with(cx, |p, _| {
            (
                p.thread().id.clone(),
                p.session().is_some(),
                p.notices().iter().any(|n| n.text == OTHER_WINDOW_NOTICE),
            )
        });
        let started = l2.started.borrow().len();
        assert_eq!(after_id, before_id, "this panel stays as it was");
        assert!(
            !session_there && started == 0,
            "no second session started here"
        );
        assert!(notice, "notice says the chat is open in another window");

        // Its session ended in window 1: now the chat opens here.
        p1.update(cx, |p, cx| p.set_agent("other", cx));
        cx.run_until_parked();
        open(cx, &p2, &live_id);
        assert_eq!(p2.read_with(cx, |p, _| p.thread().id.clone()), live_id);
    }

    #[gpui::test]
    fn a_chat_live_in_another_windows_background_does_not_open_here(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let store = ThreadStore::new(dir.path());
        let l1 = fake_launcher(steps(json!([
            {"do": "sleep", "ms": 3000},
            {"do": "text", "text": "slow"}
        ])));
        let l2 = fake_launcher(steps(json!([{"do": "text", "text": "second"}])));
        let (w1, p1) = panel_window(cx, dir.path(), store.clone(), l1);
        let (_w2, p2) = panel_window(cx, dir.path(), store.clone(), l2);
        submit(cx, &p1, "busy");
        until(cx, "turn busy", |cx| p1.read_with(cx, |p, _| p.is_busy()));
        let live_id = p1.read_with(cx, |p, _| p.thread().id.clone());
        w1.update(cx, |_, window, cx| {
            p1.update(cx, |p, cx| p.new_chat(window, cx))
        })
        .unwrap();
        assert!(
            p1.read_with(cx, |p, _| p.live_sessions() > 0),
            "session still live in window 1's background"
        );
        let before_id = p2.read_with(cx, |p, _| p.thread().id.clone());

        open(cx, &p2, &live_id);
        assert_eq!(
            p2.read_with(cx, |p, _| p.thread().id.clone()),
            before_id,
            "background live chat is not pulled over"
        );
        assert!(p2.read_with(cx, |p, _| p.session().is_none()));
        assert!(p2.read_with(cx, |p, _| {
            p.notices().iter().any(|n| n.text == OTHER_WINDOW_NOTICE)
        }));
    }

    #[gpui::test]
    fn a_closed_windows_session_releases_its_chat(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let store = ThreadStore::new(dir.path());
        let l1 = fake_launcher(steps(json!([
            {"do": "sleep", "ms": 1500},
            {"do": "text", "text": "slow"}
        ])));
        let l2 = fake_launcher(steps(json!([{"do": "text", "text": "second"}])));
        let (w1, p1) = panel_window(cx, dir.path(), store.clone(), l1);
        let (_w2, p2) = panel_window(cx, dir.path(), store.clone(), l2);
        submit(cx, &p1, "busy");
        until(cx, "turn busy", |cx| p1.read_with(cx, |p, _| p.is_busy()));
        let live_id = p1.read_with(cx, |p, _| p.thread().id.clone());

        w1.update(cx, |_, window, _| window.remove_window())
            .unwrap();
        drop(p1);
        cx.update(|_| {});
        cx.run_until_parked();

        open(cx, &p2, &live_id);
        assert_eq!(
            p2.read_with(cx, |p, _| p.thread().id.clone()),
            live_id,
            "closing the owning window released the chat"
        );
        assert!(!p2.read_with(cx, |p, _| {
            p.notices().iter().any(|n| n.text == OTHER_WINDOW_NOTICE)
        }));
    }

    #[gpui::test]
    fn a_failed_connect_leaves_the_chat_openable_in_another_window(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path();
        let store = ThreadStore::new(cwd);
        seed_store(&store, cwd, "failed-chat");
        let (_w1, p1) = panel_window(
            cx,
            cwd,
            store.clone(),
            Rc::new(FailingLauncher) as Rc<dyn Launcher>,
        );
        let l2 = fake_launcher(steps(json!([{"do": "text", "text": "ok"}])));
        let (_w2, p2) = panel_window(cx, cwd, store.clone(), l2);

        open(cx, &p1, "failed-chat");
        submit(cx, &p1, "try to connect");
        cx.run_until_parked();
        assert!(p1.read_with(cx, |p, _| p.session().is_none()));

        open(cx, &p2, "failed-chat");
        assert_eq!(
            p2.read_with(cx, |p, _| p.thread().id.clone()),
            "failed-chat"
        );
        assert!(!p2.read_with(cx, |p, _| {
            p.notices().iter().any(|n| n.text == OTHER_WINDOW_NOTICE)
        }));
        submit(cx, &p2, "now it works");
        assert!(p2.read_with(cx, |p, _| p.session().is_some()));
    }

    #[gpui::test]
    fn a_live_claim_on_one_thread_does_not_block_other_threads(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path();
        let store = ThreadStore::new(cwd);
        seed_store(&store, cwd, "other-chat");
        let l1 = fake_launcher(steps(json!([{"do": "text", "text": "one"}])));
        let l2 = fake_launcher(steps(json!([{"do": "text", "text": "two"}])));
        let (_w1, p1) = panel_window(cx, cwd, store.clone(), l1);
        let (_w2, p2) = panel_window(cx, cwd, store.clone(), l2);
        submit(cx, &p1, "one");
        until(cx, "first chat session live", |cx| {
            p1.read_with(cx, |p, _| p.session().is_some())
        });

        open(cx, &p2, "other-chat");
        assert_eq!(p2.read_with(cx, |p, _| p.thread().id.clone()), "other-chat");
        submit(cx, &p2, "go");
        assert!(p2.read_with(cx, |p, _| p.session().is_some()));
    }

    fn turn_script(pairs: &[(&str, serde_json::Value)]) -> nv_fake_agent::Script {
        nv_fake_agent::Script {
            turns: pairs
                .iter()
                .map(|(when, steps)| nv_fake_agent::Turn {
                    when: Some((*when).to_string()),
                    steps: serde_json::from_value(steps.clone()).unwrap(),
                })
                .collect(),
            ..nv_fake_agent::Script::default()
        }
    }

    fn add_turn(
        mut t: nv_threads::Thread,
        user: &str,
        answer: &str,
        at: u64,
    ) -> nv_threads::Thread {
        for e in [
            nv_threads::ThreadEvent::UserMessage {
                text: user.to_string(),
                at,
            },
            nv_threads::ThreadEvent::AgentText {
                text: answer.to_string(),
            },
            nv_threads::ThreadEvent::TurnEnded {
                stop: nv_threads::Stop::EndTurn,
                at: at + 1,
            },
        ] {
            t.apply(&e);
        }
        t
    }

    fn user_messages(p: &AgentPanel) -> Vec<String> {
        p.thread().user_messages().map(str::to_string).collect()
    }

    fn disk_users(store: &ThreadStore, id: &str) -> Vec<String> {
        store
            .load(id)
            .map(|t| t.user_messages().map(str::to_string).collect())
            .unwrap_or_default()
    }

    fn transcript_texts(t: &nv_threads::Thread) -> Vec<String> {
        t.entries
            .iter()
            .filter_map(|e| match e {
                nv_threads::Entry::User { text, .. } => Some(format!("user:{text}")),
                nv_threads::Entry::Agent { parts, .. } => {
                    let text: String = parts
                        .iter()
                        .filter_map(|p| match p {
                            nv_threads::Part::Text { text } => Some(text.as_str()),
                            _ => None,
                        })
                        .collect();
                    (!text.is_empty()).then(|| format!("agent:{text}"))
                }
                _ => None,
            })
            .collect()
    }

    #[gpui::test]
    fn a_stale_copy_continues_from_the_saved_log_without_losing_turns(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let store = ThreadStore::new(dir.path());
        seed_store(&store, dir.path(), "stale-chat");
        let l1 = fake_launcher(turn_script(&[(
            "from one",
            json!([{"do": "text", "text": "answer one"}]),
        )]));
        let l2 = fake_launcher(turn_script(&[(
            "from two",
            json!([{"do": "text", "text": "answer two"}]),
        )]));
        let (_w1, p1) = panel_window(cx, dir.path(), store.clone(), l1);
        let (_w2, p2) = panel_window(cx, dir.path(), store.clone(), l2.clone());
        open(cx, &p1, "stale-chat");
        open(cx, &p2, "stale-chat");

        submit(cx, &p1, "from one");
        until(cx, "window 1's turn saved", |cx| {
            p1.read_with(cx, |p, _| {
                !p.is_busy()
                    && p.thread().user_messages().count() == 1
                    && disk_users(&store, "stale-chat") == ["from one"]
            })
        });
        p1.update(cx, |p, cx| p.set_agent("other", cx));
        cx.run_until_parked();
        assert!(
            !nv_agent_host::ThreadClaim::is_claimed(store.dir(), "stale-chat"),
            "closing window 1's session released the claim"
        );
        assert_eq!(
            p2.read_with(cx, |p, _| user_messages(p)),
            Vec::<String>::new()
        );

        submit(cx, &p2, "from two");
        until(cx, "window 2's follow-up answered", |cx| {
            p2.read_with(cx, |p, _| {
                !p.is_busy() && p.thread().user_messages().any(|m| m == "from two")
            })
        });

        assert_eq!(
            p2.read_with(cx, |p, _| user_messages(p)),
            ["from one", "from two"],
            "window 2 shows the continued transcript"
        );
        assert_eq!(l2.started.borrow().len(), 1);
        assert!(
            l2.started.borrow()[0].1 > 0,
            "launcher received the disk thread, not the empty stale copy"
        );
        let saved = store.load("stale-chat").unwrap();
        assert_eq!(
            transcript_texts(&saved),
            [
                "user:from one",
                "agent:answer one",
                "user:from two",
                "agent:answer two"
            ]
        );
    }

    #[gpui::test]
    fn a_chat_not_yet_saved_starts_and_saves(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let store = ThreadStore::new(dir.path());
        seed_store(&store, dir.path(), "other-chat");
        let l1 = fake_launcher(turn_script(&[(
            "unrelated",
            json!([{"do": "text", "text": "one"}]),
        )]));
        let l2 = fake_launcher(turn_script(&[(
            "brand new",
            json!([{"do": "text", "text": "fresh answer"}]),
        )]));
        let (_w1, _p1) = panel_window(cx, dir.path(), store.clone(), l1);
        let (_w2, p2) = panel_window(cx, dir.path(), store.clone(), l2);
        let id = p2.read_with(cx, |p, _| p.thread().id.clone());
        assert!(store.load(&id).is_err());

        submit(cx, &p2, "brand new");
        until(cx, "unsaved chat answered and saved", |cx| {
            p2.read_with(cx, |p, _| !p.is_busy() && said(p) == "fresh answer")
                && disk_users(&store, &id) == ["brand new"]
        });
        assert_eq!(disk_users(&store, &id), ["brand new"]);
    }

    #[gpui::test]
    fn a_deleted_log_is_recreated_from_the_panels_copy(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let store = ThreadStore::new(dir.path());
        let seeded = add_turn(
            nv_threads::Thread::with_id("deleted-log".into(), dir.path().to_path_buf(), 1),
            "seeded turn",
            "seeded answer",
            10,
        );
        store.rewrite(&seeded).unwrap();
        let l1 = fake_launcher(turn_script(&[]));
        let l2 = fake_launcher(turn_script(&[(
            "after delete",
            json!([{"do": "text", "text": "after answer"}]),
        )]));
        let (_w1, _p1) = panel_window(cx, dir.path(), store.clone(), l1);
        let (_w2, p2) = panel_window(cx, dir.path(), store.clone(), l2);
        open(cx, &p2, "deleted-log");
        assert_eq!(p2.read_with(cx, |p, _| user_messages(p)), ["seeded turn"]);

        store.delete("deleted-log").unwrap();
        submit(cx, &p2, "after delete");
        until(cx, "recreated log has both turns", |cx| {
            disk_users(&store, "deleted-log") == ["seeded turn", "after delete"]
                && p2.read_with(cx, |p, _| !p.is_busy() && said(p) == "after answer")
        });
        assert_eq!(
            p2.read_with(cx, |p, _| user_messages(p)),
            ["seeded turn", "after delete"]
        );
    }

    #[gpui::test]
    fn an_unreadable_log_is_not_overwritten_and_message_stays_in_input(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let store = ThreadStore::new(dir.path());
        let seeded = add_turn(
            nv_threads::Thread::with_id("bad-log".into(), dir.path().to_path_buf(), 1),
            "safe turn",
            "safe answer",
            10,
        );
        store.rewrite(&seeded).unwrap();
        let l2 = fake_launcher(turn_script(&[(
            "must not lose this",
            json!([{"do": "text", "text": "should not run"}]),
        )]));
        let l1 = fake_launcher(turn_script(&[]));
        let (_w1, _p1) = panel_window(cx, dir.path(), store.clone(), l1);
        let (_w2, p2) = panel_window(cx, dir.path(), store.clone(), l2.clone());
        open(cx, &p2, "bad-log");

        let path = store.dir().join("bad-log.jsonl");
        std::fs::write(&path, b"not a thread header\n").unwrap();
        submit(cx, &p2, "must not lose this");
        cx.run_until_parked();

        assert_eq!(
            l2.started.borrow().len(),
            0,
            "agent not started on a corrupt log"
        );
        assert!(p2.read_with(cx, |p, _| p.session().is_none()));
        assert_eq!(
            p2.read_with(cx, |p, cx| p.input().read(cx).text().to_string()),
            "must not lose this",
            "message stays in the input"
        );
        assert_eq!(
            std::fs::read(&path).unwrap(),
            b"not a thread header\n",
            "corrupt log was not overwritten"
        );
        assert!(
            p2.read_with(cx, |p, _| p.notices().last().is_some_and(|n| {
                n.text.contains("saved log") && n.text.contains("still in the input")
            })),
            "a clear notice explains why nothing was sent"
        );
        assert!(
            !nv_agent_host::ThreadClaim::is_claimed(store.dir(), "bad-log"),
            "claim released after refusing"
        );
    }

    #[gpui::test]
    fn a_newer_local_copy_is_kept_and_written_to_disk(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let store = ThreadStore::new(dir.path());
        let older = add_turn(
            nv_threads::Thread::with_id("local-newer".into(), dir.path().to_path_buf(), 1),
            "older turn",
            "older answer",
            10,
        );
        let newer = add_turn(older.clone(), "newer local turn", "local answer", 20);
        store.rewrite(&newer).unwrap();
        let l2 = fake_launcher(turn_script(&[(
            "after failed write",
            json!([{"do": "text", "text": "third answer"}]),
        )]));
        let l1 = fake_launcher(turn_script(&[]));
        let (_w1, _p1) = panel_window(cx, dir.path(), store.clone(), l1);
        let (_w2, p2) = panel_window(cx, dir.path(), store.clone(), l2);
        open(cx, &p2, "local-newer");
        assert_eq!(p2.read_with(cx, |p, _| user_messages(p)).len(), 2);

        // The turn's write never reached disk: memory has turn 2, the log is still at turn 1.
        store.rewrite(&older).unwrap();
        submit(cx, &p2, "after failed write");
        until(cx, "local turns and follow-up saved", |cx| {
            disk_users(&store, "local-newer")
                == ["older turn", "newer local turn", "after failed write"]
                && p2.read_with(cx, |p, _| !p.is_busy())
        });
        assert_eq!(
            store
                .load("local-newer")
                .unwrap()
                .user_messages()
                .collect::<Vec<_>>(),
            ["older turn", "newer local turn", "after failed write"]
        );
    }

    #[gpui::test]
    fn diverged_copies_are_not_overwritten_and_message_stays_in_input(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let store = ThreadStore::new(dir.path());
        let base = add_turn(
            nv_threads::Thread::with_id("diverged".into(), dir.path().to_path_buf(), 1),
            "common turn",
            "common answer",
            10,
        );
        let local = add_turn(base.clone(), "local-only turn", "local answer", 20);
        let disk = add_turn(base, "disk-only turn", "disk answer", 30);
        store.rewrite(&local).unwrap();
        let l2 = fake_launcher(turn_script(&[(
            "new message",
            json!([{"do": "text", "text": "should not run"}]),
        )]));
        let l1 = fake_launcher(turn_script(&[]));
        let (_w1, _p1) = panel_window(cx, dir.path(), store.clone(), l1);
        let (_w2, p2) = panel_window(cx, dir.path(), store.clone(), l2.clone());
        open(cx, &p2, "diverged");
        store.rewrite(&disk).unwrap();

        submit(cx, &p2, "new message");
        cx.run_until_parked();

        assert_eq!(l2.started.borrow().len(), 0);
        assert!(p2.read_with(cx, |p, _| p.session().is_none()));
        assert_eq!(
            p2.read_with(cx, |p, cx| p.input().read(cx).text().to_string()),
            "new message"
        );
        assert_eq!(
            store
                .load("diverged")
                .unwrap()
                .user_messages()
                .collect::<Vec<_>>(),
            ["common turn", "disk-only turn"],
            "disk version not overwritten by diverged local copy"
        );
        assert_eq!(
            p2.read_with(cx, |p, _| user_messages(p)),
            ["common turn", "local-only turn"],
            "panel keeps its own local turns in memory"
        );
        assert!(p2.read_with(cx, |p, _| p.notices().last().is_some_and(|n| {
            n.text.contains("different turns") && n.text.contains("still in the input")
        })));
        assert!(!nv_agent_host::ThreadClaim::is_claimed(
            store.dir(),
            "diverged"
        ));
    }

    #[gpui::test]
    fn a_stale_chat_with_pending_review_keeps_its_edits(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        std::fs::create_dir(&work).unwrap();
        let store = ThreadStore::new(dir.path().join("store"));
        seed_store(&store, &work, "review-chat");
        let file = work.join("notes.txt");
        std::fs::write(&file, "one\n").unwrap();

        let l1 = fake_launcher(turn_script(&[(
            "from window 1",
            json!([{"do": "text", "text": "w1 answer"}]),
        )]));
        let l2 = fake_launcher(turn_script(&[(
            "edit notes",
            json!([{"do": "write", "path": file, "content": "TWO\n"}, {"do": "text", "text": "edited"}]),
        )]));
        l2.scripts.borrow_mut().insert(
            "other".into(),
            turn_script(&[("continue", json!([{"do": "text", "text": "other answer"}]))]),
        );
        let (_w1, p1) = panel_window(cx, &work, store.clone(), l1);
        let (_w2, p2) = panel_window(cx, &work, store.clone(), l2);
        open(cx, &p2, "review-chat");
        submit(cx, &p2, "edit notes");
        until(cx, "edit reviewable in window 2", |cx| {
            p2.read_with(cx, |p, _| {
                !p.is_busy()
                    && p.session()
                        .is_some_and(|s| s.review().pending().count() == 1)
            })
        });
        p2.update(cx, |p, cx| p.set_agent("other", cx));
        cx.run_until_parked();
        assert_eq!(
            p2.read_with(cx, |p, _| p.session().map(|s| s.review().pending().count())),
            Some(1)
        );
        assert!(!nv_agent_host::ThreadClaim::is_claimed(
            store.dir(),
            "review-chat"
        ));

        open(cx, &p1, "review-chat");
        submit(cx, &p1, "from window 1");
        until(cx, "window 1's turn on the same chat saved", |cx| {
            disk_users(&store, "review-chat") == ["edit notes", "from window 1"]
                && p1.read_with(cx, |p, _| !p.is_busy())
        });
        p1.update(cx, |p, cx| p.set_agent("other", cx));
        cx.run_until_parked();

        assert_eq!(p2.read_with(cx, |p, _| user_messages(p)), ["edit notes"]);
        submit(cx, &p2, "continue");
        until(cx, "follow-up continued with review and both turns", |cx| {
            p2.read_with(cx, |p, _| {
                !p.is_busy() && p.thread().user_messages().any(|m| m == "continue")
            })
        });
        assert_eq!(
            p2.read_with(cx, |p, _| user_messages(p)),
            ["edit notes", "from window 1", "continue"]
        );
        assert_eq!(
            p2.read_with(cx, |p, _| p.session().map(|s| s.review().pending().count())),
            Some(1),
            "pending review carried into the continued session"
        );
        assert_eq!(
            disk_users(&store, "review-chat"),
            ["edit notes", "from window 1", "continue"]
        );
    }

    #[gpui::test]
    fn deleting_a_chat_live_in_another_window_is_refused_until_its_session_closes(
        cx: &mut TestAppContext,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let store = ThreadStore::new(dir.path());
        seed_store(&store, dir.path(), "live-elsewhere");
        let l1 = fake_launcher(turn_script(&[]));
        let l2 = fake_launcher(turn_script(&[(
            "run in two",
            json!([{"do": "text", "text": "done in two"}]),
        )]));
        let (_w1, p1) = panel_window(cx, dir.path(), store.clone(), l1);
        let (_w2, p2) = panel_window(cx, dir.path(), store.clone(), l2);

        open(cx, &p2, "live-elsewhere");
        submit(cx, &p2, "run in two");
        until(cx, "window 2 session live after its turn", |cx| {
            p2.read_with(cx, |p, _| {
                p.session().is_some() && !p.is_busy() && said(p) == "done in two"
            })
        });
        assert!(nv_agent_host::ThreadClaim::is_claimed(
            store.dir(),
            "live-elsewhere"
        ));

        p1.update(cx, |p, cx| p.delete_thread("live-elsewhere", cx));
        assert_eq!(
            p1.read_with(cx, |p, _| p.notices().last().map(|n| n.text.clone())),
            Some(OTHER_WINDOW_NOTICE.to_string())
        );
        assert!(
            store.load("live-elsewhere").is_ok(),
            "live chat's log was deleted by window 1"
        );
        assert_eq!(
            p2.read_with(cx, |p, _| p.thread().id.clone()),
            "live-elsewhere"
        );

        p2.update(cx, |p, cx| p.set_agent("other", cx));
        cx.run_until_parked();
        assert!(!nv_agent_host::ThreadClaim::is_claimed(
            store.dir(),
            "live-elsewhere"
        ));
        p1.update(cx, |p, cx| p.delete_thread("live-elsewhere", cx));
        assert!(store.load("live-elsewhere").is_err(), "deleted after close");
    }

    #[gpui::test]
    fn the_panels_own_idle_chat_is_still_deletable_with_its_claim(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let store = ThreadStore::new(dir.path());
        seed_store(&store, dir.path(), "idle-history-chat");
        let l1 = fake_launcher(turn_script(&[]));
        let l2 = fake_launcher(turn_script(&[(
            "my own",
            json!([{"do": "text", "text": "my answer"}]),
        )]));
        let (_w1, _p1) = panel_window(cx, dir.path(), store.clone(), l1);
        let (_w2, p2) = panel_window(cx, dir.path(), store.clone(), l2);

        submit(cx, &p2, "my own");
        until(cx, "own session live and idle", |cx| {
            p2.read_with(cx, |p, _| p.session().is_some() && !p.is_busy())
        });
        let own_id = p2.read_with(cx, |p, _| p.thread().id.clone());
        assert!(nv_agent_host::ThreadClaim::is_claimed(store.dir(), &own_id));
        p2.update(cx, |p, cx| p.delete_thread(&own_id, cx));
        assert!(store.load(&own_id).is_err(), "own idle live chat deleted");
        assert_ne!(p2.read_with(cx, |p, _| p.thread().id.clone()), own_id);
        assert!(!p2.read_with(cx, |p, _| {
            p.notices().iter().any(|n| n.text == OTHER_WINDOW_NOTICE)
        }));

        open(cx, &p2, "idle-history-chat");
        p2.update(cx, |p, cx| p.delete_thread("idle-history-chat", cx));
        assert!(
            store.load("idle-history-chat").is_err(),
            "own idle session-less chat deleted"
        );
    }
}

#[gpui::test]
fn the_same_thread_id_in_two_different_stores_is_not_blocked(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let da = tempfile::tempdir().unwrap();
    let db = tempfile::tempdir().unwrap();
    let sa = ThreadStore::new(da.path());
    let sb = ThreadStore::new(db.path());
    for (s, d) in [(&sa, da.path()), (&sb, db.path())] {
        let t = nv_threads::Thread::with_id("dup".to_string(), d.to_path_buf(), 1);
        drop(s.create(&t).unwrap());
    }
    let mk = |cx: &mut TestAppContext, store: ThreadStore| -> gpui::Entity<AgentPanel> {
        let launcher = Rc::new(FakeLauncher::default());
        launcher.scripts.borrow_mut().insert(
            "fake".into(),
            steps(serde_json::json!([{"do": "text", "text": "ok"}])),
        );
        let dir = da.path().to_path_buf();
        let window = cx.add_window(move |_, cx| {
            let panel = cx.new(|cx| {
                let mut p = AgentPanel::new(
                    colors(),
                    dir,
                    Some(store),
                    launcher,
                    Rc::new(nv_agent_panel::NoEditors),
                    cx,
                );
                p.set_agents(agents(), cx);
                p
            });
            Host { panel }
        });
        window.update(cx, |h, _, _| h.panel.clone()).unwrap()
    };
    let pa = mk(cx, sa);
    let pb = mk(cx, sb);
    pa.update(cx, |p, cx| p.open_thread("dup", cx));
    pb.update(cx, |p, cx| p.open_thread("dup", cx));
    for p in [&pa, &pb] {
        p.update(cx, |p, cx| {
            let input = p.input().clone();
            input.update(cx, |i, cx| i.set_text("hi", cx));
            p.submit(cx);
        });
    }
    cx.run_until_parked();
    assert!(pa.read_with(cx, |p, _| p.session().is_some()));
    assert!(
        pb.read_with(cx, |p, _| p.session().is_some()),
        "other store's chat still starts"
    );
}

#[gpui::test]
fn with_room_the_sessions_are_listed_beside_the_chat(cx: &mut TestAppContext) {
    let (mut h, _store) = with_store(cx);
    h.panel.update(&mut h.cx, |p, cx| {
        p.set_room(900., false);
        cx.notify();
    });
    assert!(h.bounds("chat-sessions").is_some());
    assert!(h.bounds("chat-history-row-0").is_none(), "none yet");
    send(&mut h, "First question");
    h.until("the first turn ends", |p, _| {
        !p.is_busy() && said(p) == "answer"
    });
    h.until("the chat is listed", |p, _| {
        p.history()
            .is_some_and(|l| l.len() == 1 && l[0].title == "First question")
    });
    let first = h.read(|p, _| p.thread().id.clone());
    // New Session, then back through the list, without leaving the chat page.
    h.click("chat-sessions-new");
    assert_ne!(h.read(|p, _| p.thread().id.clone()), first);
    assert!(h.bounds("chat-input-part").is_some());
    h.click("chat-history-row-0");
    assert_eq!(h.read(|p, _| p.thread().id.clone()), first);
    assert_eq!(h.read(|p, _| p.page()), Page::Chat);
    // Too narrow for both: the chat alone.
    h.panel.update(&mut h.cx, |p, cx| {
        p.set_room(599., false);
        cx.notify();
    });
    assert!(h.bounds("chat-sessions").is_none());
}
