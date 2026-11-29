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
