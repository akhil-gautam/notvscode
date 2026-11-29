//! The `/` menu: the agent's slash commands (ACP `available_commands`) above the input, and
//! VS Code's core `/clear` (pre-audit T16-02).
mod support;

use gpui::TestAppContext;
use nv_acp::schema::v1::ContentBlock;
use nv_agent_panel::{
    SlashCommand,
    slash::{CLEAR, CLEAR_DESCRIPTION},
};
use nv_fake_agent::{Recorder, Script};
use serde_json::json;
use support::*;

struct T {
    h: Harness,
    rec: Recorder,
}

fn cmd(name: &str, description: &str, hint: Option<&str>) -> SlashCommand {
    SlashCommand {
        name: name.into(),
        description: description.into(),
        hint: hint.map(str::to_string),
    }
}

fn clear() -> SlashCommand {
    cmd(CLEAR, CLEAR_DESCRIPTION, None)
}

fn script() -> Script {
    serde_json::from_value(json!({"turns": [
        {"when": "/compact now", "steps": [{"do": "text", "text": "compacted"}]},
        {"when": "hello", "steps": [
            {"do": "slash_commands", "commands": [
                {"name": "init", "description": "Initialize"},
                {"name": "compact", "description": "Summarize the conversation", "hint": "<instructions>"}
            ]},
            {"do": "text", "text": "hi"}
        ]}
    ]}))
    .unwrap()
}

fn panel(cx: &mut TestAppContext) -> T {
    let rec = Recorder::default();
    let h = setup_with(
        cx,
        Script {
            record: Some(rec.clone()),
            ..script()
        },
        Some(agents()),
        None,
    );
    T { h, rec }
}

/// A panel whose agent has said its commands (in its first turn).
fn ready(cx: &mut TestAppContext) -> T {
    let mut t = panel(cx);
    t.h.type_text("hello");
    t.h.keys("enter");
    t.h.until("the agent reports its commands", |p, _| {
        !p.is_busy() && said(p) == "hi"
    });
    t
}

fn menu(t: &mut T) -> Option<Vec<SlashCommand>> {
    t.h.cx.run_until_parked();
    t.h.read(|p, _| p.slash_menu().map(|m| m.items.clone()))
}

fn names(t: &mut T) -> Option<Vec<String>> {
    menu(t).map(|v| v.into_iter().map(|c| c.name).collect())
}

fn prompts(t: &T) -> Vec<String> {
    t.rec
        .get()
        .prompts
        .iter()
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|b| match b {
                    ContentBlock::Text(t) => Some(t.text.as_str()),
                    _ => None,
                })
                .collect::<String>()
        })
        .collect()
}

fn user_entries(t: &mut T) -> usize {
    t.h.read(|p, _| {
        p.thread()
            .entries
            .iter()
            .filter(|e| matches!(e, nv_threads::Entry::User { .. }))
            .count()
    })
}

#[gpui::test]
fn typing_slash_opens_the_menu_with_descriptions(cx: &mut TestAppContext) {
    let mut t = ready(cx);
    t.h.type_text("/");
    assert_eq!(
        menu(&mut t),
        Some(vec![
            clear(),
            cmd(
                "compact",
                "Summarize the conversation",
                Some("<instructions>")
            ),
            cmd("init", "Initialize", None),
        ])
    );
    assert!(t.h.bounds("chat-slash-menu").is_some());
    assert!(t.h.bounds("chat-slash-item-2").is_some());
    // The menu has the keyboard: enter and escape are its, not the input's.
    let ctx = t.h.context();
    assert_eq!(ctx.get("inChatInput"), Some(&nv_keymap::Value::Bool(false)));
}

#[gpui::test]
fn typing_filters(cx: &mut TestAppContext) {
    let mut t = ready(cx);
    t.h.type_text("/CO");
    assert_eq!(names(&mut t), Some(vec!["compact".to_string()]));
    t.h.keys("backspace");
    assert_eq!(
        names(&mut t),
        Some(vec!["clear".to_string(), "compact".to_string()])
    );
    // Nothing matches: no menu.
    t.h.type_text("x");
    assert_eq!(names(&mut t), None);
}

#[gpui::test]
fn tab_completes_with_a_trailing_space(cx: &mut TestAppContext) {
    let mut t = ready(cx);
    t.h.type_text("/co");
    t.h.keys("down");
    t.h.keys("tab");
    assert_eq!(t.h.input_text(), "/compact ");
    assert_eq!(names(&mut t), None);
    // The cursor is at the end: typing goes after the space.
    t.h.type_text("x");
    assert_eq!(t.h.input_text(), "/compact x");
}

#[gpui::test]
fn enter_accepts_when_the_menu_is_open_and_sends_otherwise(cx: &mut TestAppContext) {
    let mut t = ready(cx);
    let before = user_entries(&mut t);
    t.h.type_text("/comp");
    t.h.keys("enter");
    assert_eq!(t.h.input_text(), "/compact ");
    assert_eq!(user_entries(&mut t), before, "accepting sends nothing");
    t.h.type_text("now");
    t.h.keys("enter");
    t.h.until("the command's turn ends", |p, _| {
        !p.is_busy() && said(p) == "compacted"
    });
    assert_eq!(t.h.input_text(), "");
}

#[gpui::test]
fn escape_closes_it(cx: &mut TestAppContext) {
    let mut t = ready(cx);
    t.h.type_text("/c");
    assert!(names(&mut t).is_some());
    t.h.keys("escape");
    assert_eq!(names(&mut t), None);
    assert_eq!(t.h.input_text(), "/c", "escape leaves the text");
    // It stays closed while the same command name is typed.
    t.h.type_text("o");
    assert_eq!(names(&mut t), None);
    // Once the text is no longer a command name, a new `/` opens it again.
    for _ in 0..3 {
        t.h.keys("backspace");
    }
    assert_eq!(t.h.input_text(), "");
    t.h.type_text("/");
    assert!(names(&mut t).is_some());
}

#[gpui::test]
fn menu_is_hidden_after_a_space(cx: &mut TestAppContext) {
    let mut t = ready(cx);
    t.h.type_text("/compact");
    assert_eq!(names(&mut t), Some(vec!["compact".to_string()]));
    t.h.type_text(" ");
    assert_eq!(names(&mut t), None);
    // Plain text never opens it.
    for _ in 0.."/compact ".len() {
        t.h.keys("backspace");
    }
    assert_eq!(t.h.input_text(), "");
    t.h.type_text("compact");
    assert_eq!(names(&mut t), None);
}

#[gpui::test]
fn submit_sends_the_slash_text_verbatim(cx: &mut TestAppContext) {
    let mut t = ready(cx);
    t.h.type_text("/compact now");
    assert_eq!(names(&mut t), None);
    t.h.keys("enter");
    t.h.until("the command's turn ends", |p, _| {
        !p.is_busy() && said(p) == "compacted"
    });
    assert_eq!(prompts(&t).last().map(String::as_str), Some("/compact now"));
}

/// The plan's `no_menu_when_the_agent_has_no_commands`, with VS Code's core `/clear` always
/// there (pre-audit T16-02): an agent with no commands adds nothing to it.
#[gpui::test]
fn only_clear_when_the_agent_has_no_commands(cx: &mut TestAppContext) {
    let mut t = panel(cx);
    t.h.type_text("/");
    assert_eq!(menu(&mut t), Some(vec![clear()]));
    t.h.type_text("x");
    assert_eq!(names(&mut t), None);
}

#[gpui::test]
fn commands_survive_a_new_chat_only_for_the_same_agent(cx: &mut TestAppContext) {
    let mut t = ready(cx);
    t.h.panel
        .update_in(&mut t.h.cx, |p, window, cx| p.new_chat(window, cx));
    assert!(t.h.read(|p, _| p.session().is_none()));
    t.h.type_text("/");
    assert_eq!(
        names(&mut t),
        Some(vec![
            "clear".to_string(),
            "compact".to_string(),
            "init".to_string()
        ])
    );
    t.h.keys("escape backspace");
    t.h.panel
        .update(&mut t.h.cx, |p, cx| p.set_agent("other", cx));
    t.h.type_text("/");
    assert_eq!(names(&mut t), Some(vec!["clear".to_string()]));
}

#[gpui::test]
fn a_new_session_replaces_the_remembered_commands(cx: &mut TestAppContext) {
    let mut t = ready(cx);
    t.h.panel
        .update_in(&mut t.h.cx, |p, window, cx| p.new_chat(window, cx));
    t.h.launcher.scripts.borrow_mut().insert(
        "fake".into(),
        serde_json::from_value(json!({"turns": [{"steps": [
            {"do": "slash_commands", "commands": [{"name": "review", "description": "Review"}]},
            {"do": "text", "text": "ok"}
        ]}]}))
        .unwrap(),
    );
    t.h.type_text("go");
    t.h.keys("enter");
    t.h.until("the new agent answers", |p, _| {
        !p.is_busy() && said(p) == "ok"
    });
    t.h.type_text("/");
    assert_eq!(
        names(&mut t),
        Some(vec!["clear".to_string(), "review".to_string()])
    );
}

#[gpui::test]
fn clear_starts_a_new_chat_without_sending(cx: &mut TestAppContext) {
    let mut t = ready(cx);
    let sent = prompts(&t).len();
    t.h.type_text("/cle");
    t.h.keys("enter");
    t.h.cx.run_until_parked();
    assert!(t.h.read(|p, _| p.thread().entries.is_empty()));
    assert_eq!(t.h.input_text(), "");
    // Typed out and submitted (the menu closed by the space), it is ours too.
    t.h.type_text("hello");
    t.h.keys("enter");
    t.h.until("the turn ends", |p, _| !p.is_busy() && said(p) == "hi");
    let sent = sent + 1;
    t.h.type_text("/clear ");
    t.h.keys("enter");
    t.h.cx.run_until_parked();
    assert!(t.h.read(|p, _| p.thread().entries.is_empty()));
    assert_eq!(prompts(&t).len(), sent, "/clear never reaches the agent");
}
