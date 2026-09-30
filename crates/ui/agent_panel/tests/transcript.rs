//! How a response renders: markdown, working sections, tool output, the todo list.
mod support;

use gpui::TestAppContext;
use serde_json::json;
use support::*;

fn send(h: &mut Harness, text: &str) {
    h.type_text(text);
    h.keys("enter");
}

#[gpui::test]
fn markdown_renders_blocks(cx: &mut TestAppContext) {
    let mut h = setup(
        cx,
        steps(json!([
            {"do": "text", "text": "# Plan\n\nChange **one** line in `main.rs`:\n\n"},
            {"do": "text", "text": "```rust\nfn main() {}\n```\n\n- first\n- second\n"}
        ])),
    );
    send(&mut h, "Explain");
    h.until("the turn ends", |p, _| {
        !p.is_busy() && said(p).contains("second")
    });
    let code = h.bounds("chat-code-block").expect("a code block");
    let response = h.bounds("chat-response").unwrap();
    assert!(code.top() > response.top() && code.bottom() < response.bottom());
    // One 18 px line of code, 8 px padding above and below, 1 px borders.
    assert_eq!(f32::from(code.size.height), 18. + 16. + 2.);
}

#[gpui::test]
fn working_sections_fold_when_the_agent_moves_on(cx: &mut TestAppContext) {
    let mut h = setup(
        cx,
        steps(json!([
            {"do": "thought", "text": "Looking around"},
            {"do": "tool", "id": "c1", "title": "Read main.rs", "kind": "read"},
            {"do": "sleep", "ms": 300},
            {"do": "tool_update", "id": "c1", "status": "completed"},
            {"do": "text", "text": "All good."}
        ])),
    );
    send(&mut h, "Check");
    h.until("the tool runs", |p, _| p.thread().tool_call("c1").is_some());
    assert!(
        h.bounds("chat-working-steps").is_some(),
        "open while working"
    );
    assert!(h.bounds("chat-tool").is_some());
    h.until("the turn ends", |p, _| !p.is_busy());
    assert!(h.bounds("chat-working-header").is_some());
    assert!(h.bounds("chat-working-steps").is_none(), "folded once done");
    h.click("chat-working-header");
    assert!(
        h.bounds("chat-working-steps").is_some(),
        "a click unfolds it"
    );
    h.click("chat-working-header");
    assert!(h.bounds("chat-working-steps").is_none());
}

#[gpui::test]
fn terminal_output_shows_under_its_tool(cx: &mut TestAppContext) {
    let mut h = setup(
        cx,
        steps(json!([
            {"do": "terminal", "id": "t1", "command": "echo", "args": ["hello from the shell"]},
            {"do": "text", "text": "Ran it."}
        ])),
    );
    send(&mut h, "Run echo");
    h.until("the turn ends", |p, _| !p.is_busy() && said(p) == "Ran it.");
    h.click("chat-working-header");
    assert!(h.bounds("chat-tool-output").is_some());
}

#[gpui::test]
fn the_plan_is_a_todo_list_on_the_input(cx: &mut TestAppContext) {
    let mut h = setup(
        cx,
        steps(json!([
            {"do": "plan", "entries": [["Read", "completed"], ["Fix", "in_progress"], ["Test", "pending"]]},
            {"do": "text", "text": "On it."}
        ])),
    );
    send(&mut h, "Plan it");
    h.until("the turn ends", |p, _| !p.is_busy() && said(p) == "On it.");
    let todo = h.bounds("chat-todo").expect("the todo list");
    let input = h.bounds("chat-input-container").unwrap();
    assert_eq!(todo.bottom(), input.top(), "stacked on the input");
    assert!(
        h.bounds("chat-todo-item").is_none(),
        "folded to the current task"
    );
    h.click("chat-todo-toggle");
    assert!(h.bounds("chat-todo-item").is_some());
}

#[gpui::test]
fn a_failed_turn_says_why(cx: &mut TestAppContext) {
    let mut h = setup(
        cx,
        steps(json!([{"do": "fail", "code": -32603, "message": "Model overloaded"}])),
    );
    send(&mut h, "Hi");
    h.until("the turn ends", |p, _| !p.is_busy());
    assert!(h.bounds("chat-stop-notice").is_some());
    let stop = h.read(|p, _| match p.thread().entries.last() {
        Some(nv_threads::Entry::Agent { stop, .. }) => stop.clone(),
        _ => None,
    });
    assert!(
        matches!(stop, Some(nv_threads::Stop::Error { message }) if message.contains("Model overloaded"))
    );
}

#[gpui::test]
fn deeply_nested_markdown_renders_without_overflowing(cx: &mut TestAppContext) {
    let lists: String = (0..1_000)
        .map(|i| format!("{}- {}\n", "  ".repeat(i), "> ".repeat(i % 3)))
        .collect();
    let deep = format!("{}bottom\n\n{lists}", "> ".repeat(10_000));
    let mut h = setup(cx, steps(json!([{"do": "text", "text": deep}])));
    send(&mut h, "nest");
    h.until("the turn ends", |p, _| !p.is_busy());
    assert!(h.bounds("chat-response").is_some());
}
