//! Confirmations, the working set's Keep and Undo (all, per file, per hunk), and the pickers.
mod support;

use gpui::TestAppContext;
use nv_agent_host::ReviewDecision;
use serde_json::json;
use std::fs;
use support::*;

fn send(h: &mut Harness, text: &str) {
    h.focus_input();
    h.type_text(text);
    h.keys("enter");
}

#[gpui::test]
fn the_confirmation_allows_and_denies(cx: &mut TestAppContext) {
    let mut h = setup(
        cx,
        steps(json!([
            {"do": "tool", "id": "t1", "title": "Run `ls`", "kind": "execute"},
            {"do": "permission", "tool": "t1", "title": "Run `ls`"},
            {"do": "text", "text": "listed"}
        ])),
    );
    send(&mut h, "ls");
    h.until("the agent asks", |p, _| {
        p.session().is_some_and(|s| !s.permissions().is_empty())
    });
    let card = h.bounds("chat-confirmation").expect("the confirmation");
    let allow = h.bounds("chat-allow").unwrap();
    assert!(card.contains(&allow.center()));
    assert!(h.bounds("chat-allow-always").is_some() && h.bounds("chat-deny").is_some());
    h.click("chat-allow");
    h.until("the turn ends", |p, _| !p.is_busy());
    assert_eq!(h.read(|p, _| said(p)), "listed");
    assert!(h.bounds("chat-confirmation").is_none());

    send(&mut h, "ls again");
    h.until("the agent asks again", |p, _| {
        p.session().is_some_and(|s| !s.permissions().is_empty())
    });
    h.click("chat-deny");
    h.until("the turn ends", |p, _| !p.is_busy());
    assert_eq!(h.read(|p, _| said(p)), "Permission denied.");
}

fn write_turn(path: &std::path::Path, content: &str) -> serde_json::Value {
    json!([
        {"do": "write", "path": path, "content": content},
        {"do": "text", "text": "edited"}
    ])
}

const BEFORE: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\n";
const AFTER: &str = "ONE\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nTEN\n";

fn edited(cx: &mut TestAppContext) -> (Harness, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().canonicalize().unwrap().join("notes.txt");
    let mut h = setup(cx, steps(json!([])));
    // The panel's workspace is its own temp dir; put the file there.
    let file = h.read(|p, _| p.cwd().join(file.file_name().unwrap()));
    drop(dir);
    fs::write(&file, BEFORE).unwrap();
    h.launcher
        .scripts
        .borrow_mut()
        .insert("fake".into(), steps(write_turn(&file, AFTER)));
    send(&mut h, "Shout the ends");
    h.until("the turn ends", |p, _| {
        !p.is_busy()
            && p.session()
                .is_some_and(|s| s.review().pending().count() == 1)
    });
    (h, file)
}

#[gpui::test]
fn the_working_set_keeps_everything(cx: &mut TestAppContext) {
    let (mut h, file) = edited(cx);
    assert!(h.bounds("chat-working-set").is_some());
    let ctx = h.context();
    assert!(ctx.is_true("hasUndecidedChatEditingResource"));
    h.click("chat-working-set-toggle");
    assert!(h.bounds("chat-changed-file-0").is_some());
    h.click("chat-keep-all");
    assert!(h.bounds("chat-working-set").is_none());
    assert_eq!(fs::read_to_string(&file).unwrap(), AFTER);
    assert!(!h.context().is_true("hasUndecidedChatEditingResource"));
}

#[gpui::test]
fn undo_all_asks_first(cx: &mut TestAppContext) {
    let (mut h, file) = edited(cx);
    h.click("chat-undo-all");
    assert!(h.cx.has_pending_prompt());
    h.cx.simulate_prompt_answer("Cancel");
    h.cx.run_until_parked();
    assert_eq!(fs::read_to_string(&file).unwrap(), AFTER);
    h.click("chat-undo-all");
    h.cx.simulate_prompt_answer("Yes");
    h.cx.run_until_parked();
    assert_eq!(fs::read_to_string(&file).unwrap(), BEFORE);
    assert!(h.bounds("chat-working-set").is_none());
}

#[gpui::test]
fn hunks_are_kept_or_undone_one_by_one(cx: &mut TestAppContext) {
    let (mut h, file) = edited(cx);
    h.click("chat-working-set-toggle");
    h.click("chat-file-hunks-0");
    assert!(h.bounds("chat-hunk-0-0").is_some() && h.bounds("chat-hunk-0-1").is_some());
    h.click("chat-undo-hunk-0-0");
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nTEN\n"
    );
    assert!(h.bounds("chat-hunk-0-1").is_none(), "one hunk left");
    h.click("chat-keep-hunk-0-0");
    assert!(
        h.bounds("chat-working-set").is_none(),
        "nothing left to decide"
    );
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nTEN\n"
    );
}

#[gpui::test]
fn file_decisions(cx: &mut TestAppContext) {
    let (mut h, file) = edited(cx);
    h.panel.update(&mut h.cx, |p, cx| {
        p.review(ReviewDecision::UndoFile(file.clone()), cx)
    });
    assert_eq!(fs::read_to_string(&file).unwrap(), BEFORE);
    assert!(h.bounds("chat-working-set").is_none());
}

#[gpui::test]
fn pickers_switch_agent_mode_and_model(cx: &mut TestAppContext) {
    let mut script = steps(json!([{"do": "text", "text": "hi"}]));
    script.modes = vec![
        ("ask".into(), "Always Ask".into()),
        ("auto".into(), "Accept Edits".into()),
    ];
    script.models = vec![
        ("small".into(), "Small Model".into()),
        ("large".into(), "Large Model".into()),
    ];
    let mut h = setup(cx, script);
    // Before any message only the agent picker shows.
    assert!(h.bounds("chat-agent-picker").is_some());
    assert!(h.bounds("chat-mode-picker").is_none());
    h.click("chat-agent-picker");
    assert!(h.bounds("chat-picker-menu").is_some());
    h.click("chat-picker-option-other");
    assert_eq!(
        h.read(|p, _| p.agent().map(|a| a.spec.id.clone())),
        Some("other".into())
    );
    assert!(h.bounds("chat-picker-menu").is_none());
    h.click("chat-agent-picker");
    h.keys("up enter");
    assert_eq!(
        h.read(|p, _| p.agent().map(|a| a.spec.id.clone())),
        Some("fake".into()),
        "the keyboard picks too"
    );

    send(&mut h, "hello");
    h.until("the turn ends", |p, _| !p.is_busy() && said(p) == "hi");
    let picker = |p: &nv_agent_panel::AgentPanel, id: &str| {
        p.pickers()
            .into_iter()
            .find(|x| format!("{:?}", x.id).contains(id))
            .map(|x| x.label())
    };
    assert_eq!(h.read(|p, _| picker(p, "Mode")), Some("Always Ask".into()));
    assert_eq!(
        h.read(|p, _| picker(p, "model")),
        Some("Small Model".into())
    );
    h.click("chat-mode-picker");
    h.click("chat-picker-option-auto");
    h.until("the mode switches", |p, _| {
        picker(p, "Mode").as_deref() == Some("Accept Edits")
    });
    h.panel.update(&mut h.cx, |p, cx| p.open_model_picker(cx));
    h.click("chat-picker-option-large");
    h.until("the model switches", |p, _| {
        picker(p, "model").as_deref() == Some("Large Model")
    });
    h.keys("escape");
}

#[gpui::test]
fn approving_everything_asks_first(cx: &mut TestAppContext) {
    let mut script = steps(json!([{"do": "text", "text": "hi"}]));
    script.modes = vec![
        ("default".into(), "Default".into()),
        ("bypassPermissions".into(), "Bypass Permissions".into()),
    ];
    let mut h = setup(cx, script);
    send(&mut h, "hello");
    h.until("the turn ends", |p, _| !p.is_busy() && said(p) == "hi");
    let mode = |h: &mut Harness| {
        h.read(|p, _| {
            p.pickers()
                .into_iter()
                .find(|x| format!("{:?}", x.id).contains("Mode"))
                .map(|x| x.label())
        })
    };
    assert_eq!(mode(&mut h), Some("Default".into()));

    h.click("chat-mode-picker");
    h.click("chat-picker-option-bypassPermissions");
    assert!(h.cx.has_pending_prompt(), "the switch asks first");
    h.cx.simulate_prompt_answer("Cancel");
    h.cx.run_until_parked();
    assert_eq!(
        mode(&mut h),
        Some("Default".into()),
        "Cancel keeps the mode"
    );

    h.click("chat-mode-picker");
    h.click("chat-picker-option-bypassPermissions");
    h.cx.simulate_prompt_answer("Enable");
    h.until("the mode switches", |p, _| {
        p.pickers()
            .into_iter()
            .any(|x| x.label() == "Bypass Permissions")
    });

    h.click("chat-mode-picker");
    h.click("chat-picker-option-default");
    assert!(!h.cx.has_pending_prompt(), "leaving it needs no question");
    h.until("the mode switches back", |p, _| {
        p.pickers().into_iter().any(|x| x.label() == "Default")
    });
    h.click("chat-mode-picker");
    h.click("chat-picker-option-bypassPermissions");
    assert!(
        !h.cx.has_pending_prompt(),
        "once enabled, the session does not ask again"
    );
}

/// XFIX-2 review: an answer to the question that comes after the chat was replaced belongs to
/// the chat it was asked in, not to the one that is there now.
#[gpui::test]
fn an_enable_answered_after_a_new_chat_does_not_reach_the_new_chat(cx: &mut TestAppContext) {
    let mut script = steps(json!([{"do": "text", "text": "hi"}]));
    script.modes = vec![
        ("default".into(), "Default".into()),
        ("bypassPermissions".into(), "Bypass Permissions".into()),
    ];
    let mut h = setup(cx, script);
    send(&mut h, "hello");
    h.until("the turn ends", |p, _| !p.is_busy() && said(p) == "hi");
    h.click("chat-mode-picker");
    h.click("chat-picker-option-bypassPermissions");
    assert!(h.cx.has_pending_prompt());
    let panel = h.panel.clone();
    h.cx.update(|window, cx| panel.update(cx, |p, cx| p.new_chat(window, cx)));
    send(&mut h, "again");
    h.until("the new chat's turn ends", |p, _| {
        !p.is_busy() && p.thread().user_messages().count() == 1 && said(p) == "hi"
    });
    h.cx.simulate_prompt_answer("Enable");
    h.cx.run_until_parked();
    std::thread::sleep(std::time::Duration::from_millis(200));
    h.cx.run_until_parked();
    let label = h.read(|p, _| {
        p.pickers()
            .into_iter()
            .find(|x| format!("{:?}", x.id).contains("Mode"))
            .map(|x| x.label())
    });
    assert_eq!(
        label,
        Some("Default".into()),
        "the new chat is not in bypass mode"
    );
}

#[gpui::test]
fn the_confirmation_offers_the_agents_own_options(cx: &mut TestAppContext) {
    let mut h = setup(
        cx,
        steps(json!([
            {"do": "tool", "id": "t1", "title": "Run `ls`", "kind": "execute"},
            {"do": "permission", "tool": "t1", "title": "Run `ls`", "options": [
                ["forever", "Yes, and don't ask again", "allow_always"],
                ["no", "No, and tell me what to do", "reject_once"]
            ]},
            {"do": "text", "text": " listed"}
        ])),
    );
    send(&mut h, "ls");
    h.until("the agent asks", |p, _| {
        p.session().is_some_and(|s| !s.permissions().is_empty())
    });
    assert!(
        h.bounds("chat-allow").is_none(),
        "no one-time Allow when the agent offers none"
    );
    assert!(h.bounds("chat-deny").is_some());
    let labels = h.read(|p, _| p.confirmation_labels());
    assert_eq!(
        labels,
        ["Yes, and don't ask again", "No, and tell me what to do"]
    );
    h.click("chat-allow-always");
    h.until("the turn ends", |p, _| !p.is_busy());
    assert_eq!(h.read(|p, _| said(p)), "Allowed with forever. listed");
}
