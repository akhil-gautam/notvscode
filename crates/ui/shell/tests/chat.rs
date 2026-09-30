//! The chat view in the secondary side bar, driven through the keymap as a user would.
mod support;

use gpui::TestAppContext;
use nv_agent_panel::AgentPanel;
use serde_json::json;
use std::fs;

fn said(p: &AgentPanel) -> String {
    p.thread()
        .entries
        .iter()
        .rev()
        .find_map(|e| match e {
            nv_threads::Entry::Agent { parts, .. } => Some(
                parts
                    .iter()
                    .filter_map(|p| match p {
                        nv_threads::Part::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<String>(),
            ),
            _ => None,
        })
        .unwrap_or_default()
}

fn pending(p: &AgentPanel) -> usize {
    p.session().map_or(0, |s| s.review().pending().count())
}

/// `ctrl+cmd+i`, then type `text` and press enter.
fn send(h: &support::Harness, cx: &mut TestAppContext, text: &str) {
    cx.simulate_keystrokes(h.any, "ctrl-cmd-i");
    cx.simulate_input(h.any, text);
    cx.simulate_keystrokes(h.any, "enter");
}

#[gpui::test]
fn ctrl_cmd_i_opens_the_chat_and_enter_sends(cx: &mut TestAppContext) {
    let h = support::setup_chat(cx, |_| {
        support::steps(json!([{"do": "text", "text": "Hi there"}]))
    });
    cx.simulate_keystrokes(h.any, "alt-cmd-b");
    assert!(!h.window.update(cx, |wb, _, _| wb.aux_visible).unwrap());
    cx.simulate_keystrokes(h.any, "ctrl-cmd-i");
    assert!(h.window.update(cx, |wb, _, _| wb.aux_visible).unwrap());
    assert!(h.bounds(cx, "chat-input").is_some());
    assert!(h.context_true(cx, "inChatInput") && h.context_true(cx, "inChat"));
    assert!(!h.context_true(cx, "editorTextFocus"));
    // An empty input sends nothing; with text, enter is `workbench.action.chat.submit`.
    assert_eq!(h.resolves(cx, "enter"), None);
    cx.simulate_input(h.any, "hello");
    assert_eq!(
        h.resolves(cx, "enter").as_deref(),
        Some("workbench.action.chat.submit")
    );
    cx.simulate_keystrokes(h.any, "enter");
    h.until(cx, "the agent answers", |p, _| {
        !p.is_busy() && said(p) == "Hi there"
    });
    let panel = h.panel(cx);
    assert_eq!(
        panel.read_with(cx, |p, cx| p.input().read(cx).text().to_string()),
        ""
    );
}

#[gpui::test]
fn undo_in_the_chat_input_is_the_inputs_not_the_editors(cx: &mut TestAppContext) {
    let h = support::setup_chat(cx, |_| support::steps(json!([])));
    let file = h.file("a.txt", "text\n");
    h.open(cx, &file);
    cx.simulate_input(h.any, "x");
    assert_eq!(h.text(cx), "xtext\n");
    cx.simulate_keystrokes(h.any, "ctrl-cmd-i");
    cx.simulate_input(h.any, "hello");
    let input = |cx: &mut TestAppContext| {
        h.panel(cx)
            .read_with(cx, |p, cx| p.input().read(cx).text().to_string())
    };
    cx.simulate_keystrokes(h.any, "cmd-z");
    assert_eq!(input(cx), "");
    assert_eq!(h.text(cx), "xtext\n");
    cx.simulate_keystrokes(h.any, "shift-cmd-z");
    assert_eq!(input(cx), "hello");
}

const BEFORE: &str = "one\ntwo\nthree\n";
const AFTER: &str = "ONE\ntwo\nthree\n";

/// `a.txt` open in an editor, then changed by the agent.
fn edited(cx: &mut TestAppContext) -> (support::Harness, std::path::PathBuf) {
    let h = support::setup_chat(cx, |dir| {
        support::steps(json!([
            {"do": "write", "path": dir.join("a.txt"), "content": AFTER},
            {"do": "text", "text": "edited"}
        ]))
    });
    let file = h.file("a.txt", BEFORE);
    h.open(cx, &file);
    send(&h, cx, "Shout the first line");
    h.until(cx, "the agent edits", |p, _| {
        !p.is_busy() && pending(p) == 1
    });
    (h, file)
}

#[gpui::test]
fn agent_edits_land_in_the_open_editor_and_cmd_enter_keeps_them(cx: &mut TestAppContext) {
    let (h, file) = edited(cx);
    assert_eq!(h.text(cx), AFTER);
    assert_eq!(fs::read_to_string(&file).unwrap(), AFTER);
    // Saved: the window shows no unsaved-changes dot.
    assert!(!h.window.update(cx, |wb, _, _| wb.edited).unwrap());
    assert!(h.context_true(cx, "hasUndecidedChatEditingResource"));
    assert_eq!(
        h.resolves(cx, "cmd-enter").as_deref(),
        Some("chatEditing.acceptAllFiles")
    );
    cx.simulate_keystrokes(h.any, "cmd-enter");
    h.until(cx, "the edits are kept", |p, _| pending(p) == 0);
    assert_eq!(h.text(cx), AFTER);
    assert!(!h.context_true(cx, "hasUndecidedChatEditingResource"));
}

#[gpui::test]
fn cmd_backspace_undoes_the_edits_after_asking(cx: &mut TestAppContext) {
    let (h, file) = edited(cx);
    assert_eq!(
        h.resolves(cx, "cmd-backspace").as_deref(),
        Some("chatEditing.discardAllFiles")
    );
    cx.simulate_keystrokes(h.any, "cmd-backspace");
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Yes");
    h.until(cx, "the edits are undone", |p, _| pending(p) == 0);
    assert_eq!(h.text(cx), BEFORE);
    assert_eq!(fs::read_to_string(&file).unwrap(), BEFORE);
}

#[gpui::test]
fn cmd_enter_allows_the_tool(cx: &mut TestAppContext) {
    let h = support::setup_chat(cx, |_| {
        support::steps(json!([
            {"do": "permission", "tool": "t1", "title": "Run ls"},
            {"do": "text", "text": "done"}
        ]))
    });
    send(&h, cx, "list files");
    h.until(cx, "the agent asks", |p, _| {
        p.session().is_some_and(|s| !s.permissions().is_empty())
    });
    assert_eq!(
        h.resolves(cx, "cmd-enter").as_deref(),
        Some("workbench.action.chat.acceptTool")
    );
    cx.simulate_keystrokes(h.any, "cmd-enter");
    h.until(cx, "the turn ends", |p, _| !p.is_busy());
    let panel = h.panel(cx);
    assert_eq!(panel.read_with(cx, |p, _| said(p)), "done");
}
