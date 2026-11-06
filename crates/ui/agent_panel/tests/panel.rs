//! The panel end to end against the fake agent: send, stream, cancel, context keys.
mod support;

use gpui::TestAppContext;
use nv_agent_panel::pickers::PickerId;
use serde_json::json;
use support::*;

#[gpui::test]
fn enter_sends_the_prompt_and_the_response_streams_in(cx: &mut TestAppContext) {
    let mut h = setup(
        cx,
        steps(json!([
            {"do": "text", "text": "Hello "},
            {"do": "text", "text": "there."}
        ])),
    );
    assert!(
        h.bounds("chat-welcome").is_some(),
        "an empty chat shows the welcome view"
    );
    h.type_text("Say hi");
    h.keys("enter");
    assert_eq!(h.input_text(), "", "sending clears the input");
    h.until("the turn ends", |p, _| {
        !p.is_busy() && said(p) == "Hello there."
    });
    let t = h.read(|p, _| p.thread().clone());
    assert_eq!(t.title, "Say hi");
    assert_eq!(
        h.launcher.started.borrow().as_slice(),
        [("fake".to_string(), 0)]
    );
    assert!(h.bounds("chat-welcome").is_none());
    let request = h.bounds("chat-request").expect("the request bubble");
    let response = h.bounds("chat-response").expect("the response");
    assert!(request.bottom() <= response.top());
    // The bubble hugs the right edge: 16 px item padding inside the 292 px card.
    assert_eq!(f32::from(request.right()), 292. - 16.);
}

#[gpui::test]
fn shift_enter_is_a_newline_and_up_recalls_the_last_request(cx: &mut TestAppContext) {
    let mut h = setup(cx, steps(json!([{"do": "text", "text": "ok"}])));
    h.type_text("one");
    h.keys("shift-enter");
    h.type_text("two");
    assert_eq!(h.input_text(), "one\ntwo");
    h.keys("enter");
    h.until("the turn ends", |p, _| !p.is_busy() && said(p) == "ok");
    h.keys("up");
    assert_eq!(
        h.input_text(),
        "one\ntwo",
        "up on an empty input recalls the request"
    );
    h.keys("down");
    assert_eq!(h.input_text(), "", "down comes back to the draft");
}

#[gpui::test]
fn the_send_button_sends_and_the_stop_button_cancels(cx: &mut TestAppContext) {
    let mut h = setup(
        cx,
        steps(json!([
            {"do": "text", "text": "Working on it"},
            {"do": "sleep", "ms": 10000},
            {"do": "text", "text": " never"}
        ])),
    );
    h.type_text("Long task");
    h.click("chat-send");
    h.until("the agent answers", |p, _| said(p) == "Working on it");
    assert!(h.read(|p, _| p.is_busy()));
    assert!(
        h.bounds("chat-send").is_none(),
        "a running turn shows stop, not send"
    );
    h.click("chat-stop");
    h.until("the turn is cancelled", |p, _| !p.is_busy());
    let stop = h.read(|p, _| match p.thread().entries.last() {
        Some(nv_threads::Entry::Agent { stop, .. }) => stop.clone(),
        _ => None,
    });
    assert_eq!(stop, Some(nv_threads::Stop::Cancelled));
    assert!(h.bounds("chat-send").is_some());
}

#[gpui::test]
fn chat_context_keys_follow_focus_input_and_turns(cx: &mut TestAppContext) {
    let mut h = setup(
        cx,
        steps(json!([
            {"do": "permission", "tool": "t1", "title": "Run ls"},
            {"do": "text", "text": "done"}
        ])),
    );
    let ctx = h.context();
    assert!(ctx.is_true("inChat") && ctx.is_true("inChatInput"));
    assert!(ctx.is_true("chatIsEnabled") && ctx.is_true("chatSessionOptionsValid"));
    assert!(!ctx.is_true("chatInputHasText") && !ctx.is_true("chatInputHasSendableContent"));
    assert_eq!(
        ctx.get("chatLocation"),
        Some(&nv_keymap::Value::Str("panel".into()))
    );
    h.type_text("  ");
    let ctx = h.context();
    assert!(ctx.is_true("chatInputHasText") && !ctx.is_true("chatInputHasSendableContent"));
    h.type_text("go");
    h.keys("enter");
    h.until("the agent asks", |p, _| {
        p.session().is_some_and(|s| !s.permissions().is_empty())
    });
    let ctx = h.context();
    assert!(ctx.is_true("chatSessionRequestInProgress"));
    assert!(ctx.is_true("chatSessionHasActiveRequest"));
    assert!(ctx.is_true("chatHasToolConfirmation"));
    h.panel.update(&mut h.cx, |p, cx| {
        p.answer_permission(nv_agent_host::PermissionChoice::AllowOnce, cx)
    });
    h.until("the turn ends", |p, _| !p.is_busy());
    let ctx = h.context();
    assert!(!ctx.is_true("chatSessionRequestInProgress"));
    assert!(!ctx.is_true("chatHasToolConfirmation"));
    assert_eq!(h.read(|p, _| said(p)), "done");
}

#[gpui::test]
fn without_an_installed_agent_sending_explains(cx: &mut TestAppContext) {
    let mut none = agents();
    none.list.retain(|a| !a.installed());
    let mut h = setup_with(cx, steps(json!([])), Some(none), None);
    assert!(!h.context().is_true("chatSessionOptionsValid"));
    h.type_text("hello");
    h.panel.update(&mut h.cx, |p, cx| p.submit(cx));
    let notices = h.read(|p, _| p.notices().to_vec());
    assert_eq!(notices.len(), 1);
    assert!(notices[0].text.starts_with("No agent is installed."));
    assert_eq!(h.input_text(), "hello", "the message is kept");
    assert!(h.bounds("chat-notice").is_some());
    assert!(h.launcher.started.borrow().is_empty());
}

#[gpui::test]
fn the_placeholder_names_the_agent(cx: &mut TestAppContext) {
    let mut h = setup(cx, steps(json!([])));
    assert_eq!(
        h.read(|p, cx| p.input().read(cx).placeholder().to_string()),
        "Chat with Fake Agent"
    );
    h.panel.update(&mut h.cx, |p, cx| p.set_agent("other", cx));
    assert_eq!(
        h.read(|p, cx| p.input().read(cx).placeholder().to_string()),
        "Chat with Other Agent"
    );
    h.panel
        .update(&mut h.cx, |p, cx| p.set_agent("missing", cx));
    assert_eq!(
        h.read(|p, _| p.agent().map(|a| a.spec.id.clone())),
        Some("other".into())
    );
}

#[gpui::test]
fn the_isolation_picker_starts_a_new_chat_in_a_worktree(cx: &mut TestAppContext) {
    let mut h = setup_in(
        cx,
        steps(json!([{"do": "text", "text": "hi"}])),
        Some(agents()),
        None,
        |dir| {
            let repo = dir.join("repo");
            std::fs::create_dir(&repo).expect("mkdir");
            git_repo(&repo);
            repo
        },
    );
    assert!(
        h.bounds("chat-isolation-picker").is_none(),
        "hidden until the repository is found"
    );
    let panel = h.panel.clone();
    h.cx.update(|_, cx| panel.update(cx, |p, cx| p.detect_worktrees(cx)));
    h.until("the repository is found", |p, _| {
        p.pickers().iter().any(|x| x.id == PickerId::Isolation)
    });
    h.click("chat-isolation-picker");
    h.click("chat-picker-option-worktree");
    h.focus_input();
    h.type_text("hello");
    h.keys("enter");
    h.until("the turn ends", |p, _| !p.is_busy() && said(p) == "hi");
    let worktree = h
        .read(|p, _| p.thread().worktree.clone())
        .expect("the chat has a worktree");
    assert!(worktree.path.join("main.rs").is_file(), "{worktree:?}");
    assert!(worktree.branch.starts_with("notvscode/"));
    let picker = h.read(|p, _| {
        p.pickers()
            .into_iter()
            .find(|x| x.id == PickerId::Isolation)
            .expect("isolation picker")
    });
    assert_eq!(picker.label(), worktree.branch);
    assert!(picker.disabled, "a chat keeps where it started");

    // A new chat is set to a worktree too, but has none until it starts.
    let panel = h.panel.clone();
    h.cx.update(|window, cx| panel.update(cx, |p, cx| p.new_chat(window, cx)));
    let picker = h.read(|p, _| {
        p.pickers()
            .into_iter()
            .find(|x| x.id == PickerId::Isolation)
            .expect("isolation picker")
    });
    assert_eq!(picker.label(), "Worktree");
    assert!(!picker.disabled);
    assert!(h.read(|p, _| p.thread().worktree.is_none()));
}

#[gpui::test]
fn outside_a_repository_there_is_no_isolation_picker(cx: &mut TestAppContext) {
    let mut h = setup(cx, steps(json!([{"do": "text", "text": "hi"}])));
    let panel = h.panel.clone();
    h.cx.update(|_, cx| panel.update(cx, |p, cx| p.detect_worktrees(cx)));
    h.until("the check is done", |p, _| p.worktrees_checked());
    assert!(h.bounds("chat-isolation-picker").is_none());
    // Not offered, so not taken.
    h.cx.update(|w, cx| panel.update(cx, |p, cx| p.pick(&PickerId::Isolation, "worktree", w, cx)));
    h.type_text("hello");
    h.keys("enter");
    h.until("the turn ends", |p, _| !p.is_busy() && said(p) == "hi");
    assert!(h.read(|p, _| p.thread().worktree.is_none()));
}

#[gpui::test]
fn a_queued_message_comes_back_when_the_agent_crashes(cx: &mut TestAppContext) {
    let mut h = setup(
        cx,
        steps(json!([
            {"do": "text", "text": "Working"},
            {"do": "sleep", "ms": 300},
            {"do": "crash", "code": 3}
        ])),
    );
    h.type_text("first");
    h.keys("enter");
    h.until("the agent is working", |p, _| {
        p.is_busy() && said(p) == "Working"
    });
    h.type_text("second");
    let panel = h.panel.clone();
    h.cx.update(|_, cx| panel.update(cx, |p, cx| p.queue_message(cx)));
    assert_eq!(h.input_text(), "", "queued");
    h.until("the turn ends", |p, _| !p.is_busy());
    assert_eq!(h.input_text(), "second", "the queued message is not lost");
    assert!(h.read(|p, _| {
        p.notices()
            .iter()
            .any(|n| n.level == nv_threads::NoticeLevel::Error)
    }));
}

#[gpui::test]
fn the_list_follows_the_response_until_scrolled_up(cx: &mut TestAppContext) {
    let long: String = (0..80).map(|i| format!("Line {i}\n\n")).collect();
    let mut h = setup(
        cx,
        steps(json!([
            {"do": "text", "text": long},
            {"do": "sleep", "ms": 400},
            {"do": "text", "text": long}
        ])),
    );
    let at_bottom = |h: &mut Harness| {
        h.bounds("chat-list");
        h.read(|p, _| {
            let s = p.transcript_scroll();
            (s.offset().y, -s.max_offset().y)
        })
    };
    h.type_text("go");
    h.keys("enter");
    h.until("the first part streams in", |p, _| {
        said(p).len() == long.len()
    });
    let (y, bottom) = at_bottom(&mut h);
    assert!(bottom < gpui::px(0.), "the response overflows the panel");
    assert_eq!(y, bottom, "following the response");
    // Scrolled up, new content leaves the view where the user put it.
    h.read(|p, _| {
        p.transcript_scroll()
            .set_offset(gpui::point(gpui::px(0.), gpui::px(0.)))
    });
    h.until("the turn ends", |p, _| !p.is_busy());
    let (y, _) = at_bottom(&mut h);
    assert_eq!(y, gpui::px(0.));
    // A new request scrolls to it, as VS Code does.
    h.type_text("again");
    h.keys("enter");
    h.until("the second turn ends", |p, _| !p.is_busy());
    let (y, bottom) = at_bottom(&mut h);
    assert_eq!(y, bottom);
}

#[gpui::test]
fn the_worktree_is_made_off_the_ui_thread(cx: &mut TestAppContext) {
    let mut h = setup_in(
        cx,
        steps(json!([{"do": "text", "text": "hi"}])),
        Some(agents()),
        None,
        |dir| {
            let repo = dir.join("repo");
            std::fs::create_dir(&repo).expect("mkdir");
            git_repo(&repo);
            repo
        },
    );
    let panel = h.panel.clone();
    h.cx.update(|_, cx| panel.update(cx, |p, cx| p.detect_worktrees(cx)));
    h.until("the repository is found", |p, _| p.worktrees_checked());
    h.cx.update(|w, cx| panel.update(cx, |p, cx| p.pick(&PickerId::Isolation, "worktree", w, cx)));
    h.type_text("hello");
    let (made, busy) = h.cx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.submit(cx);
            (p.thread().worktree.is_some(), p.is_busy())
        })
    });
    assert!(!made, "`git worktree add` does not run in submit");
    assert!(busy, "the panel is busy while it runs");
    h.until("the turn ends", |p, _| !p.is_busy() && said(p) == "hi");
    let worktree = h
        .read(|p, _| p.thread().worktree.clone())
        .expect("worktree");
    assert_eq!(
        h.read(|p, _| p.session().map(|s| s.cwd().to_path_buf())),
        Some(worktree.path)
    );
}

#[gpui::test]
fn a_worktree_that_cannot_be_made_is_never_claimed(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt;
    let mut h = setup_in(
        cx,
        steps(json!([{"do": "text", "text": "hi"}])),
        Some(agents()),
        None,
        |dir| {
            let parent = dir.join("locked");
            let repo = parent.join("repo");
            std::fs::create_dir_all(&repo).expect("mkdir");
            git_repo(&repo);
            repo
        },
    );
    let parent = h
        .dir
        .path()
        .canonicalize()
        .expect("canonical")
        .join("locked");
    let panel = h.panel.clone();
    h.cx.update(|_, cx| panel.update(cx, |p, cx| p.detect_worktrees(cx)));
    h.until("the repository is found", |p, _| p.worktrees_checked());
    h.cx.update(|w, cx| panel.update(cx, |p, cx| p.pick(&PickerId::Isolation, "worktree", w, cx)));
    // The worktree goes next to the repository: there it cannot be made.
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o555)).expect("chmod");
    h.type_text("hello");
    h.keys("enter");
    h.until("the turn ends", |p, _| !p.is_busy() && said(p) == "hi");
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    assert!(h.read(|p, _| p.thread().worktree.is_none()));
    assert!(h.read(|p, _| {
        p.notices().iter().any(|n| {
            n.level == nv_threads::NoticeLevel::Warning
                && n.text.starts_with("Could not create a worktree")
        })
    }));
    let picker = h.read(|p, _| {
        p.pickers()
            .into_iter()
            .find(|x| x.id == PickerId::Isolation)
            .expect("isolation picker")
    });
    assert_eq!(
        picker.label(),
        "Workspace",
        "the agent works in the workspace"
    );
}

#[gpui::test]
fn a_new_folder_starts_in_the_workspace_and_a_stale_check_is_dropped(cx: &mut TestAppContext) {
    let mut h = setup_in(
        cx,
        steps(json!([{"do": "text", "text": "hi"}])),
        Some(agents()),
        None,
        |dir| {
            let repo = dir.join("repo");
            std::fs::create_dir(&repo).expect("mkdir");
            git_repo(&repo);
            repo
        },
    );
    let root = h.dir.path().canonicalize().expect("canonical");
    let (repo, plain) = (root.join("repo"), root.join("plain"));
    std::fs::create_dir(&plain).expect("mkdir");
    let panel = h.panel.clone();
    h.cx.update(|_, cx| panel.update(cx, |p, cx| p.detect_worktrees(cx)));
    h.until("the repository is found", |p, _| p.worktrees_checked());
    h.cx.update(|w, cx| panel.update(cx, |p, cx| p.pick(&PickerId::Isolation, "worktree", w, cx)));
    // The repository's check is still out when the folder changes: its answer is not the
    // new folder's.
    h.cx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.set_cwd(plain.clone(), cx);
            p.set_cwd(repo.clone(), cx);
            p.set_cwd(plain.clone(), cx);
        })
    });
    h.until("the new folder is checked", |p, _| p.worktrees_checked());
    assert!(
        h.read(|p, _| !p.pickers().iter().any(|x| x.id == PickerId::Isolation)),
        "not a repository"
    );
    h.cx.update(|_, cx| panel.update(cx, |p, cx| p.set_cwd(repo.clone(), cx)));
    h.until("the repository is found", |p, _| p.worktrees_checked());
    let picker = h.read(|p, _| {
        p.pickers()
            .into_iter()
            .find(|x| x.id == PickerId::Isolation)
            .expect("isolation picker")
    });
    assert_eq!(
        picker.label(),
        "Workspace",
        "a new folder starts in the workspace"
    );
}

#[gpui::test]
fn a_disabled_picker_ignores_picks(cx: &mut TestAppContext) {
    let mut h = setup_in(
        cx,
        steps(json!([{"do": "text", "text": "hi"}])),
        Some(agents()),
        None,
        |dir| {
            let repo = dir.join("repo");
            std::fs::create_dir(&repo).expect("mkdir");
            git_repo(&repo);
            repo
        },
    );
    let panel = h.panel.clone();
    h.cx.update(|_, cx| panel.update(cx, |p, cx| p.detect_worktrees(cx)));
    h.until("the repository is found", |p, _| p.worktrees_checked());
    h.type_text("hello");
    h.keys("enter");
    h.until("the turn ends", |p, _| !p.is_busy() && said(p) == "hi");
    // The running chat's picker is disabled: a pick there changes nothing, now or later.
    h.cx.update(|w, cx| panel.update(cx, |p, cx| p.pick(&PickerId::Isolation, "worktree", w, cx)));
    h.cx.update(|window, cx| panel.update(cx, |p, cx| p.new_chat(window, cx)));
    let picker = h.read(|p, _| {
        p.pickers()
            .into_iter()
            .find(|x| x.id == PickerId::Isolation)
            .expect("isolation picker")
    });
    assert_eq!(picker.label(), "Workspace");
}

fn repo_panel_set_to_a_worktree(cx: &mut TestAppContext) -> Harness {
    let mut h = setup_in(
        cx,
        steps(json!([{"do": "text", "text": "hi"}])),
        Some(agents()),
        None,
        |dir| {
            let repo = dir.join("repo");
            std::fs::create_dir(&repo).expect("mkdir");
            git_repo(&repo);
            repo
        },
    );
    let panel = h.panel.clone();
    h.cx.update(|_, cx| panel.update(cx, |p, cx| p.detect_worktrees(cx)));
    h.until("the repository is found", |p, _| p.worktrees_checked());
    h.cx.update(|w, cx| panel.update(cx, |p, cx| p.pick(&PickerId::Isolation, "worktree", w, cx)));
    h
}

/// The repository's worktrees, its own included.
fn worktrees(h: &Harness) -> usize {
    let repo = h.dir.path().join("repo");
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["worktree", "list", "--porcelain"])
        .output()
        .expect("git worktree list");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.starts_with("worktree "))
        .count()
}

#[gpui::test]
fn a_message_sent_before_its_worktree_is_ready_is_not_lost(cx: &mut TestAppContext) {
    let mut h = repo_panel_set_to_a_worktree(cx);
    let panel = h.panel.clone();
    h.type_text("hello");
    let (input, pending) = h.cx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.submit(cx);
            let state = (
                p.input().read(cx).text().to_string(),
                p.pending_request().map(str::to_string),
            );
            // Enter again (busy, so `queueMessage`), then a follow-up.
            p.queue_message(cx);
            p.input()
                .clone()
                .update(cx, |i, cx| i.set_text("and more", cx));
            p.queue_message(cx);
            state
        })
    });
    assert_eq!(input, "", "the message leaves the input when sent");
    assert_eq!(
        pending.as_deref(),
        Some("hello"),
        "it waits for the worktree"
    );
    h.until("both are sent", |p, _| {
        !p.is_busy() && p.thread().user_messages().count() == 2
    });
    let sent: Vec<String> = h.read(|p, _| p.thread().user_messages().map(String::from).collect());
    assert_eq!(sent, ["hello", "and more"]);
    assert_eq!(h.input_text(), "");
}

#[gpui::test]
fn stop_before_the_worktree_is_ready_sends_nothing(cx: &mut TestAppContext) {
    let mut h = repo_panel_set_to_a_worktree(cx);
    let panel = h.panel.clone();
    h.type_text("hello");
    let busy = h.cx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.submit(cx);
            p.cancel(cx);
            p.is_busy()
        })
    });
    assert!(!busy, "stopped");
    h.cx.run_until_parked();
    assert_eq!(
        h.input_text(),
        "hello",
        "the message goes back to the input"
    );
    assert_eq!(h.read(|p, _| p.thread().user_messages().count()), 0);
    assert!(h.launcher.started.borrow().is_empty(), "no agent started");
    assert!(h.read(|p, _| p.thread().worktree.is_none()));
    assert_eq!(worktrees(&h), 1, "the unused worktree is removed");
}

#[gpui::test]
fn a_replaced_chats_worktree_is_removed_and_never_starts_the_next(cx: &mut TestAppContext) {
    let mut h = repo_panel_set_to_a_worktree(cx);
    let panel = h.panel.clone();
    h.cx.update(|window, cx| {
        panel.update(cx, |p, cx| {
            p.input()
                .clone()
                .update(cx, |i, cx| i.set_text("first", cx));
            p.submit(cx);
            p.new_chat(window, cx);
            p.input()
                .clone()
                .update(cx, |i, cx| i.set_text("second", cx));
            p.submit(cx);
        })
    });
    h.until("the turn ends", |p, _| !p.is_busy() && said(p) == "hi");
    h.cx.run_until_parked();
    let sent: Vec<String> = h.read(|p, _| p.thread().user_messages().map(String::from).collect());
    assert_eq!(sent, ["second"]);
    assert_eq!(
        h.launcher.started.borrow().len(),
        1,
        "one agent, for the second chat"
    );
    assert!(h.read(|p, _| p.thread().worktree.is_some()));
    assert_eq!(
        worktrees(&h),
        2,
        "the repository's and the chat's: the replaced chat's is removed"
    );
}

#[gpui::test]
fn a_message_queued_while_the_agent_fails_to_start_comes_back(cx: &mut TestAppContext) {
    let mut script = steps(json!([{"do": "text", "text": "hi"}]));
    script.new_session_error = Some(nv_fake_agent::ScriptError {
        code: -32000,
        message: "Authentication required".into(),
    });
    let mut h = setup(cx, script);
    let panel = h.panel.clone();
    h.type_text("first");
    h.cx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.submit(cx);
            p.input()
                .clone()
                .update(cx, |i, cx| i.set_text("second", cx));
            p.queue_message(cx);
        })
    });
    assert_eq!(h.input_text(), "", "queued");
    h.until("the start fails", |p, _| {
        !p.is_busy()
            && p.session()
                .is_some_and(|s| s.status() == nv_agent_host::Status::Closed)
    });
    assert_eq!(h.input_text(), "second", "the queued message is not lost");
    assert!(h.read(|p, _| {
        p.notices().iter().any(|n| {
            n.level == nv_threads::NoticeLevel::Error
                && n.text
                    .starts_with("The agent stopped before it could take your queued message")
        })
    }));
}

#[gpui::test]
fn what_waits_for_the_worktree_comes_back_when_the_chat_stops_or_goes(cx: &mut TestAppContext) {
    let mut h = repo_panel_set_to_a_worktree(cx);
    let panel = h.panel.clone();
    let plain = h
        .dir
        .path()
        .canonicalize()
        .expect("canonical")
        .join("plain");
    std::fs::create_dir(&plain).expect("mkdir");
    // Stop with a follow-up queued: both come back.
    h.cx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.input()
                .clone()
                .update(cx, |i, cx| i.set_text("hello", cx));
            p.submit(cx);
            p.input()
                .clone()
                .update(cx, |i, cx| i.set_text("and more", cx));
            p.queue_message(cx);
            p.cancel(cx);
        })
    });
    assert_eq!(h.input_text(), "hello\n\nand more");
    // The chat goes (here, to another folder) while its message waits: it stays in the input.
    h.cx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.input()
                .clone()
                .update(cx, |i, cx| i.set_text("again", cx));
            p.submit(cx);
            p.set_cwd(plain.clone(), cx);
        })
    });
    assert_eq!(h.input_text(), "again");
    h.cx.run_until_parked();
    assert_eq!(h.read(|p, _| p.thread().user_messages().count()), 0);
}

#[gpui::test]
fn new_chat_keeps_what_waits_for_the_worktree(cx: &mut TestAppContext) {
    let mut h = repo_panel_set_to_a_worktree(cx);
    let panel = h.panel.clone();
    h.cx.update(|window, cx| {
        panel.update(cx, |p, cx| {
            p.input()
                .clone()
                .update(cx, |i, cx| i.set_text("hello", cx));
            p.submit(cx);
            p.input()
                .clone()
                .update(cx, |i, cx| i.set_text("and more", cx));
            p.queue_message(cx);
            p.new_chat(window, cx);
        })
    });
    assert_eq!(
        h.input_text(),
        "hello\n\nand more",
        "New Chat keeps the waiting message and the queued one"
    );
    h.cx.run_until_parked();
    assert_eq!(h.read(|p, _| p.thread().user_messages().count()), 0);
    assert!(h.launcher.started.borrow().is_empty(), "nothing was sent");
}

#[gpui::test(iterations = 20)]
fn sending_again_after_stop_waits_for_the_same_worktree(cx: &mut TestAppContext) {
    let mut h = repo_panel_set_to_a_worktree(cx);
    let panel = h.panel.clone();
    h.cx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.input()
                .clone()
                .update(cx, |i, cx| i.set_text("hello", cx));
            p.submit(cx);
            p.cancel(cx);
            // The same chat, so the same branch: a second `git worktree add` would fail.
            p.submit(cx);
        })
    });
    h.until("the turn ends", |p, _| !p.is_busy() && said(p) == "hi");
    h.cx.run_until_parked();
    let sent: Vec<String> = h.read(|p, _| p.thread().user_messages().map(String::from).collect());
    assert_eq!(sent, ["hello"]);
    assert!(h.read(|p, _| p.thread().worktree.is_some()), "isolated");
    assert!(
        h.read(|p, _| p.notices().is_empty()),
        "{:?}",
        h.read(|p, _| p.notices().to_vec())
    );
    assert_eq!(worktrees(&h), 2);
    // One preparation served both sends: it does not depend on a second one failing.
    assert_eq!(h.read(|p, _| p.worktree_preparations()), 1);
}

/// X2-I6: a link in the agent's markdown leaves the app only as http, https or mailto, as in
/// the Markdown view. Agent output (or a page it summarised) can name any scheme: `smb://`
/// and `vnc://` mount or connect, an app's own scheme runs the app.
#[gpui::test]
fn chat_links_open_only_web_and_mail_schemes(cx: &mut TestAppContext) {
    let mut h = setup(cx, steps(json!([])));
    let panel = h.panel.clone();
    let open = |h: &mut Harness, link: &str| {
        let panel = panel.clone();
        h.cx.update(|window, cx| panel.update(cx, |p, cx| p.open_link(link, window, cx)));
        h.cx.run_until_parked();
    };
    for link in [
        "smb://host/share",
        "vnc://host",
        "ssh://host",
        "x-apple.systempreferences://com.apple.preference",
        "vscode://file/etc/passwd",
        "ftp://host/file",
    ] {
        open(&mut h, link);
        assert_eq!(cx.opened_url(), None, "{link} is not opened");
    }
    for link in [
        "https://example.com/a?b=c",
        "HTTP://example.com",
        "mailto:someone@example.com",
    ] {
        open(&mut h, link);
        assert_eq!(cx.opened_url().as_deref(), Some(link), "{link} is opened");
    }
}

#[gpui::test]
fn a_worktree_made_before_trust_was_revoked_is_left_alone(cx: &mut TestAppContext) {
    let mut h = repo_panel_set_to_a_worktree(cx);
    let panel = h.panel.clone();
    h.type_text("hello");
    h.cx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.submit(cx);
            // Trust goes before the worktree is ready: the preparation is forgotten.
            p.set_trusted(false, cx);
        })
    });
    h.cx.run_until_parked();
    std::thread::sleep(std::time::Duration::from_millis(500));
    h.cx.run_until_parked();
    assert!(h.launcher.started.borrow().is_empty(), "no agent started");
    // No `git worktree remove` ran in a repository that is no longer trusted: the worktree
    // it made while trusted stays for the user to prune.
    assert_eq!(worktrees(&h), 2);
}

#[gpui::test]
fn session_keys_exist_only_while_focus_is_in_the_chat(cx: &mut TestAppContext) {
    let mut h = setup(
        cx,
        steps(json!([{"do": "permission", "tool": "t1", "title": "Run ls"}])),
    );
    h.type_text("go");
    h.keys("enter");
    h.until("the agent asks", |p, _| {
        p.session().is_some_and(|s| !s.permissions().is_empty())
    });
    let ctx = h.context();
    assert!(ctx.is_true("chatSessionHasActiveRequest") && ctx.is_true("chatHasToolConfirmation"));
    // Focus leaves the chat (an editor has it): the running turn is not addressable by keys.
    h.cx.update(|window, cx| window.blur(cx));
    let ctx = h.context();
    assert!(!ctx.is_true("inChat"));
    for key in [
        "chatSessionHasActiveRequest",
        "chatSessionRequestInProgress",
        "chatSessionOptionsValid",
        "chatHasToolConfirmation",
        "chatInputHasText",
        "chatInputHasSendableContent",
        "hasUndecidedChatEditingResource",
    ] {
        assert!(!ctx.is_true(key), "{key} must not be set outside the chat");
    }
    assert!(h.read(|p, _| p.is_busy()), "the turn keeps running");
}

/// FW-B2: the agent's stream and the busy ticker that find the app busy (an AppKit nested
/// run loop) do not panic; the turn goes on once the app is free.
#[gpui::test]
fn a_turn_whose_stream_and_ticker_find_the_app_busy_goes_on(cx: &mut TestAppContext) {
    let mut h = setup(
        cx,
        steps(json!([
            {"do": "text", "text": "Hello "},
            {"do": "sleep", "ms": 100},
            {"do": "text", "text": "there."}
        ])),
    );
    h.type_text("Say hi");
    h.keys("enter");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        // The ticker's 500 ms and whatever the agent sent meanwhile land inside an update of
        // the window; then a frame passes with the app free.
        h.cx.update(|_, cx| {
            cx.background_executor()
                .advance_clock(std::time::Duration::from_millis(500));
            cx.background_executor().run_until_parked();
        });
        h.cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        h.cx.run_until_parked();
        if h.read(|p, _| !p.is_busy() && said(p) == "Hello there.") {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the turn did not go on"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}
