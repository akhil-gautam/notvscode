use nv_threads::{
    Entry, NoticeLevel, Part, PlanItem, PlanStatus, Stop, Thread, ThreadEvent, ToolCall,
    ToolCallPatch, ToolContent, ToolKind, ToolStatus, title_from,
};
use std::path::PathBuf;

fn thread(events: &[ThreadEvent]) -> Thread {
    let mut t = Thread::with_id("t1".into(), PathBuf::from("/work"), 1);
    for e in events {
        t.apply(e);
    }
    t
}

fn started() -> ThreadEvent {
    ThreadEvent::RunStarted {
        agent_id: "fake".into(),
        agent_name: "Fake Agent".into(),
        at: 2,
    }
}

fn user(text: &str) -> ThreadEvent {
    ThreadEvent::UserMessage {
        text: text.into(),
        at: 3,
    }
}

fn text(text: &str) -> ThreadEvent {
    ThreadEvent::AgentText { text: text.into() }
}

fn ended(stop: Stop) -> ThreadEvent {
    ThreadEvent::TurnEnded { stop, at: 9 }
}

fn call(id: &str, status: ToolStatus) -> ToolCall {
    ToolCall {
        id: id.into(),
        title: "Read main.rs".into(),
        kind: ToolKind::Read,
        status,
        content: Vec::new(),
        locations: Vec::new(),
        raw_input: None,
    }
}

fn agent_parts(t: &Thread, index: usize) -> &[Part] {
    match &t.entries[index] {
        Entry::Agent { parts, .. } => parts,
        other => panic!("entry {index} is not an agent entry: {other:?}"),
    }
}

#[test]
fn chunks_of_one_kind_join_into_one_part() {
    let t = thread(&[
        started(),
        user("hi"),
        text("Hel"),
        text("lo"),
        ThreadEvent::AgentThought { text: "hmm".into() },
        text("!"),
        ended(Stop::EndTurn),
    ]);
    assert_eq!(t.entries.len(), 2);
    assert_eq!(
        agent_parts(&t, 1),
        [
            Part::Text {
                text: "Hello".into()
            },
            Part::Thought { text: "hmm".into() },
            Part::Text { text: "!".into() },
        ]
    );
    assert!(!t.in_turn());
    assert_eq!(t.updated_at, 9);
}

#[test]
fn the_first_message_titles_the_thread() {
    let t = thread(&[
        started(),
        user("\n  Fix the build\nit fails on CI"),
        user("again"),
    ]);
    assert_eq!(t.title, "Fix the build");
    assert_eq!(t.user_messages().collect::<Vec<_>>().len(), 2);
    let long = "x".repeat(80);
    let title = title_from(&long);
    assert_eq!(title.chars().count(), 50);
    assert!(title.ends_with('…'));
    let renamed = thread(&[
        user("hi"),
        ThreadEvent::Titled {
            title: "Renamed".into(),
        },
    ]);
    assert_eq!(renamed.title, "Renamed");
}

#[test]
fn a_user_message_starts_a_turn() {
    let t = thread(&[started(), user("hi")]);
    assert!(t.in_turn());
    let t = thread(&[started(), user("hi"), text("yo")]);
    assert!(t.in_turn());
}

#[test]
fn tool_updates_patch_the_call_in_place() {
    let t = thread(&[
        started(),
        user("read it"),
        ThreadEvent::ToolCall(call("c1", ToolStatus::Pending)),
        ThreadEvent::ToolCallUpdate(ToolCallPatch {
            id: "c1".into(),
            status: Some(ToolStatus::Completed),
            content: Some(vec![ToolContent::Text { text: "ok".into() }]),
            ..Default::default()
        }),
        ended(Stop::EndTurn),
    ]);
    let c = t.tool_call("c1").expect("call");
    assert_eq!(c.status, ToolStatus::Completed);
    assert_eq!(c.title, "Read main.rs");
    assert_eq!(c.content, [ToolContent::Text { text: "ok".into() }]);
    assert_eq!(agent_parts(&t, 1).len(), 1);
}

#[test]
fn an_update_for_an_unknown_call_creates_it() {
    let t = thread(&[
        started(),
        user("go"),
        ThreadEvent::ToolCallUpdate(ToolCallPatch {
            id: "c9".into(),
            title: Some("ls".into()),
            status: Some(ToolStatus::InProgress),
            ..Default::default()
        }),
    ]);
    let c = t.tool_call("c9").expect("call");
    assert_eq!((c.title.as_str(), c.status), ("ls", ToolStatus::InProgress));
    assert_eq!(c.kind, ToolKind::Other);
}

#[test]
fn a_cancelled_turn_fails_its_unfinished_calls() {
    let t = thread(&[
        started(),
        user("go"),
        ThreadEvent::ToolCall(call("done", ToolStatus::Completed)),
        ThreadEvent::ToolCall(call("open", ToolStatus::InProgress)),
        ended(Stop::Cancelled),
    ]);
    assert_eq!(
        t.tool_call("done").map(|c| c.status),
        Some(ToolStatus::Completed)
    );
    assert_eq!(
        t.tool_call("open").map(|c| c.status),
        Some(ToolStatus::Failed)
    );
    match &t.entries[1] {
        Entry::Agent { stop, .. } => assert_eq!(stop, &Some(Stop::Cancelled)),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_turn_that_ends_without_output_still_gets_an_agent_entry() {
    let t = thread(&[
        started(),
        user("go"),
        ended(Stop::Error {
            message: "agent exited".into(),
        }),
    ]);
    assert_eq!(t.entries.len(), 2);
    assert!(agent_parts(&t, 1).is_empty());
    assert!(!t.in_turn());
}

#[test]
fn runs_track_agents_and_sessions() {
    let t = thread(&[
        started(),
        ThreadEvent::SessionBound {
            session_id: "s-1".into(),
        },
        ThreadEvent::Commands {
            names: vec!["init".into()],
        },
        user("one"),
        text("a"),
        ended(Stop::EndTurn),
        ThreadEvent::RunStarted {
            agent_id: "other".into(),
            agent_name: "Other".into(),
            at: 10,
        },
        user("two"),
        text("b"),
        ended(Stop::EndTurn),
    ]);
    assert_eq!(t.runs.len(), 2);
    assert_eq!(t.runs[0].session_id.as_deref(), Some("s-1"));
    assert_eq!(t.runs[1].session_id, None);
    assert_eq!(
        t.current_agent().map(|r| r.agent_id.as_str()),
        Some("other")
    );
    assert!(t.commands.is_empty(), "a new agent brings its own commands");
    assert!(matches!(t.entries[2], Entry::User { run: 1, .. }));
    assert!(matches!(t.entries[3], Entry::Agent { run: 1, .. }));
}

#[test]
fn plans_are_replaced_and_notices_recorded() {
    let item = |s: &str, status| PlanItem {
        content: s.into(),
        status,
    };
    let t = thread(&[
        started(),
        ThreadEvent::Plan {
            items: vec![
                item("a", PlanStatus::Pending),
                item("b", PlanStatus::Pending),
            ],
        },
        ThreadEvent::Plan {
            items: vec![item("a", PlanStatus::Completed)],
        },
        ThreadEvent::Notice {
            level: NoticeLevel::Warning,
            text: "Fake Agent exited (code 3)".into(),
            at: 5,
        },
    ]);
    assert_eq!(t.plan, [item("a", PlanStatus::Completed)]);
    assert!(matches!(
        &t.entries[0],
        Entry::Notice {
            run: Some(0),
            level: NoticeLevel::Warning,
            ..
        }
    ));
}

#[test]
fn events_round_trip_through_json() {
    let events = vec![
        started(),
        user("hi"),
        ThreadEvent::ToolCall(ToolCall {
            content: vec![ToolContent::Diff {
                path: "/work/a.rs".into(),
                old_text: None,
                new_text: "fn main() {}\n".into(),
            }],
            raw_input: Some(serde_json::json!({"path": "a.rs"})),
            ..call("c1", ToolStatus::Completed)
        }),
        ended(Stop::Error {
            message: "boom".into(),
        }),
    ];
    for e in &events {
        let line = serde_json::to_string(e).expect("serialize");
        let back: ThreadEvent = serde_json::from_str(&line).expect(&line);
        assert_eq!(&back, e);
    }
    assert_eq!(
        serde_json::to_string(&events[1]).expect("serialize"),
        r#"{"t":"user_message","text":"hi","at":3}"#
    );
}

#[test]
fn unknown_tool_kinds_read_as_other() {
    let c: ToolCall =
        serde_json::from_str(r#"{"id":"c","title":"x","kind":"teleport","status":"pending"}"#)
            .expect("parse");
    assert_eq!(c.kind, ToolKind::Other);
}

#[test]
fn a_notice_during_a_turn_does_not_end_or_split_it() {
    let notice = ThreadEvent::Notice {
        level: NoticeLevel::Warning,
        text: "could not resume the session; started a new one".into(),
        at: 4,
    };
    let mut t = thread(&[
        started(),
        user("go"),
        text("a"),
        ThreadEvent::ToolCall(call("c1", ToolStatus::InProgress)),
        notice,
        text("b"),
    ]);
    assert!(t.in_turn(), "the agent is still working");
    t.apply(&ended(Stop::Cancelled));
    assert!(!t.in_turn());
    let agents: Vec<usize> = t
        .entries
        .iter()
        .enumerate()
        .filter(|(_, e)| matches!(e, Entry::Agent { .. }))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(agents.len(), 1, "one agent entry: {:?}", t.entries);
    let Entry::Agent { stop, parts, .. } = &t.entries[agents[0]] else {
        unreachable!()
    };
    assert_eq!(stop, &Some(Stop::Cancelled));
    assert!(
        matches!(&parts[..], [Part::Text { text: a }, Part::Tool(_), Part::Text { text: b }] if a == "a" && b == "b"),
        "the text after the notice joins the same response: {parts:?}"
    );
    assert!(
        parts
            .iter()
            .all(|p| !matches!(p, Part::Tool(c) if !c.status.is_done())),
        "every call failed: {parts:?}"
    );
}

#[test]
fn a_message_sent_while_the_next_agent_starts_belongs_to_its_run() {
    let t = thread(&[
        started(),
        user("first"),
        text("done"),
        ended(Stop::EndTurn),
        user("queued"),
        ThreadEvent::RunStarted {
            agent_id: "other".into(),
            agent_name: "Other".into(),
            at: 5,
        },
    ]);
    assert!(matches!(t.entries.last(), Some(Entry::User { run: 1, .. })));
    assert!(t.in_turn());
    // The compacted log agrees.
    let replayed = thread(&t.events());
    assert_eq!(replayed.entries, t.entries);
}

#[test]
fn attachments_event_decorates_the_last_user_entry() {
    let labels = vec!["a.rs".to_string(), "a.rs:12-20".to_string()];
    let t = thread(&[
        started(),
        user("first"),
        text("ok"),
        ended(Stop::EndTurn),
        user("second"),
        ThreadEvent::Attachments {
            labels: labels.clone(),
        },
        text("ok"),
    ]);
    let users: Vec<&Vec<String>> = t
        .entries
        .iter()
        .filter_map(|e| match e {
            Entry::User { attachments, .. } => Some(attachments),
            _ => None,
        })
        .collect();
    assert_eq!(users, [&Vec::<String>::new(), &labels]);
    // The labels survive a save and a load (the event list a log replays).
    assert_eq!(thread(&t.events()).entries, t.entries);
    assert!(
        t.events()
            .iter()
            .any(|e| matches!(e, ThreadEvent::Attachments { labels: l } if *l == labels))
    );
}

#[test]
fn old_logs_load_unchanged() {
    // A log written before attachments existed: no `attachments` field, no event.
    let line = r#"{"t":"user_message","text":"hi","at":3}"#;
    let e: ThreadEvent = serde_json::from_str(line).expect("parse");
    let t = thread(&[started(), e]);
    match &t.entries[0] {
        Entry::User { attachments, .. } => assert!(attachments.is_empty()),
        other => panic!("{other:?}"),
    }
    // A user entry without attachments serializes as before.
    let json = serde_json::to_string(&t.entries[0]).expect("serialize");
    assert!(!json.contains("attachments"), "{json}");
    assert_eq!(
        serde_json::to_string(&ThreadEvent::Attachments {
            labels: vec!["a.rs".into()]
        })
        .expect("serialize"),
        r#"{"t":"attachments","labels":["a.rs"]}"#
    );
}
