use agent_client_protocol_schema::v1 as acp;
use nv_threads::{Entry, Part, Stop, Thread, ThreadEvent, ToolContent, ToolKind, ToolStatus};
use std::path::PathBuf;

/// Replays a recorded `opencode acp` session (see crates/core/acp/tests/fixtures) into a
/// thread the way the agent host does.
#[test]
fn a_recorded_opencode_session_becomes_a_thread() {
    let fixture = include_str!("../../acp/tests/fixtures/opencode-edit.jsonl");
    let mut t = Thread::with_id("t".into(), PathBuf::from("/work/demo"), 0);
    t.apply(&ThreadEvent::RunStarted {
        agent_id: "opencode".into(),
        agent_name: "OpenCode".into(),
        at: 0,
    });
    t.apply(&ThreadEvent::UserMessage {
        text: "Add a comment to main.rs".into(),
        at: 1,
    });
    for line in fixture.lines() {
        let msg: serde_json::Value = serde_json::from_str(line).expect("fixture line");
        if msg["method"] == "session/update" {
            let n: acp::SessionNotification =
                serde_json::from_value(msg["params"].clone()).expect("notification");
            if let Some(e) = nv_threads::acp::event(&n.update) {
                t.apply(&e);
            }
        } else if let Some(reason) = msg["result"].get("stopReason") {
            let reason: acp::StopReason = serde_json::from_value(reason.clone()).expect("reason");
            t.apply(&ThreadEvent::TurnEnded {
                stop: nv_threads::acp::stop(reason),
                at: 2,
            });
        }
    }
    assert!(t.commands.iter().any(|c| c == "claude-handoff"));
    let Entry::Agent { parts, stop, .. } = &t.entries[1] else {
        panic!("{:?}", t.entries[1]);
    };
    assert_eq!(stop, &Some(Stop::EndTurn));
    assert_eq!(parts.len(), 5, "{parts:#?}");
    assert_eq!(
        parts[0],
        Part::Text {
            text: "I'll check the file first.".into()
        }
    );
    assert_eq!(
        parts[4],
        Part::Text {
            text: "done".into()
        }
    );
    let tools: Vec<_> = parts
        .iter()
        .filter_map(|p| match p {
            Part::Tool(t) => Some(t),
            _ => None,
        })
        .collect();
    assert_eq!(
        tools.iter().map(|t| t.kind).collect::<Vec<_>>(),
        [ToolKind::Execute, ToolKind::Read, ToolKind::Edit]
    );
    assert!(tools.iter().all(|t| t.status == ToolStatus::Completed));
    assert_eq!(tools[0].title, "ls -la");
    let diff = tools[2].content.iter().find_map(|c| match c {
        ToolContent::Diff { path, .. } => Some(path.clone()),
        _ => None,
    });
    assert_eq!(diff, Some(PathBuf::from("/work/demo/main.rs")));
    assert!(tools[2].raw_input.is_some());
}

#[test]
fn stop_reasons_map_one_to_one() {
    use acp::StopReason as R;
    let cases = [
        (R::EndTurn, Stop::EndTurn),
        (R::MaxTokens, Stop::MaxTokens),
        (R::MaxTurnRequests, Stop::MaxTurnRequests),
        (R::Refusal, Stop::Refusal),
        (R::Cancelled, Stop::Cancelled),
    ];
    for (r, s) in cases {
        assert_eq!(nv_threads::acp::stop(r), s);
    }
}

#[test]
fn non_text_blocks_have_readable_stand_ins() {
    let link: acp::ContentBlock = serde_json::from_value(serde_json::json!({
        "type": "resource_link", "name": "main.rs", "uri": "file:///work/main.rs"
    }))
    .expect("block");
    assert_eq!(
        nv_threads::acp::block_text(&link),
        "[main.rs](file:///work/main.rs)"
    );
    let update: acp::SessionUpdate = serde_json::from_value(serde_json::json!({
        "sessionUpdate": "current_mode_update", "currentModeId": "plan"
    }))
    .expect("update");
    assert_eq!(nv_threads::acp::event(&update), None);
}
