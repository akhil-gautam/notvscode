use nv_chat::{
    transcript::{Item, ResponseBlock, Step, duration_label, items, status_icon, stop_notice},
    working_set::{changed_files, title, totals},
};
use nv_review::ReviewSet;
use nv_threads::{Stop, Thread, ThreadEvent, ToolCall, ToolKind, ToolStatus};
use std::path::{Path, PathBuf};

fn tool(id: &str, status: ToolStatus) -> ThreadEvent {
    ThreadEvent::ToolCall(ToolCall {
        id: id.into(),
        title: format!("Read {id}"),
        kind: ToolKind::Read,
        status,
        content: Vec::new(),
        locations: Vec::new(),
        raw_input: None,
    })
}

fn thread(events: &[ThreadEvent]) -> Thread {
    let mut t = Thread::with_id("t".into(), PathBuf::from("/w"), 1);
    t.apply(&ThreadEvent::RunStarted {
        agent_id: "claude".into(),
        agent_name: "Claude Code".into(),
        at: 1,
    });
    for e in events {
        t.apply(e);
    }
    t
}

#[test]
fn thinking_and_tools_between_text_form_working_sections() {
    let t = thread(&[
        ThreadEvent::UserMessage {
            text: "fix it".into(),
            at: 2,
        },
        ThreadEvent::AgentThought {
            text: "Look first.".into(),
        },
        tool("a", ToolStatus::Completed),
        tool("b", ToolStatus::Completed),
        ThreadEvent::AgentText {
            text: "Fixed.".into(),
        },
        ThreadEvent::TurnEnded {
            stop: Stop::EndTurn,
            at: 9,
        },
    ]);
    let items = items(&t);
    assert_eq!(
        items[0],
        Item::Request {
            text: "fix it",
            at: 2
        }
    );
    let Item::Response(r) = &items[1] else {
        panic!("{items:?}")
    };
    assert_eq!(r.agent, "Claude Code");
    assert_eq!(r.stop, Some(&Stop::EndTurn));
    let [ResponseBlock::Working(w), ResponseBlock::Markdown("Fixed.")] = &r.blocks[..] else {
        panic!("{:?}", r.blocks)
    };
    assert!(!w.active);
    assert!(matches!(w.steps[0], Step::Thought("Look first.")));
    assert_eq!(w.tool_count(), 2);
    assert_eq!(w.title(), "Finished with 2 steps");
}

#[test]
fn the_section_the_turn_is_in_is_active() {
    let t = thread(&[
        ThreadEvent::UserMessage {
            text: "go".into(),
            at: 2,
        },
        ThreadEvent::AgentThought { text: "Hmm".into() },
    ]);
    let Item::Response(r) = &items(&t)[1] else {
        panic!()
    };
    let [ResponseBlock::Working(w)] = &r.blocks[..] else {
        panic!("{:?}", r.blocks)
    };
    assert!(w.active);
    assert_eq!(w.title(), "Thinking");

    let t = thread(&[
        ThreadEvent::UserMessage {
            text: "go".into(),
            at: 2,
        },
        tool("a", ToolStatus::InProgress),
    ]);
    let Item::Response(r) = &items(&t)[1] else {
        panic!()
    };
    let [ResponseBlock::Working(w)] = &r.blocks[..] else {
        panic!()
    };
    assert_eq!(w.title(), "Working");
    assert_eq!(r.stop, None);
}

#[test]
fn labels_follow_vs_code() {
    assert_eq!(status_icon(ToolStatus::InProgress), Some("loading"));
    assert_eq!(status_icon(ToolStatus::Failed), Some("error"));
    assert_eq!(duration_label(4_200), "4s");
    assert_eq!(duration_label(125_000), "2m 5s");
    assert_eq!(stop_notice(&Stop::EndTurn), None);
    assert_eq!(stop_notice(&Stop::Cancelled).as_deref(), Some("Canceled"));
    assert_eq!(title(1), "1 file changed");
    assert_eq!(title(3), "3 files changed");
}

#[test]
fn the_working_set_lists_pending_files_with_their_counts() {
    let mut review = ReviewSet::default();
    review.record(
        "/w/src/a.rs".into(),
        Some("a\nb\n".into()),
        Some("a\nB\nc\n".into()),
    );
    review.record("/w/new.txt".into(), None, Some("x\n".into()));
    review.record("/w/same.txt".into(), Some("s".into()), Some("s".into()));
    let files = changed_files(&review, Path::new("/w"));
    assert_eq!(files.len(), 2);
    assert_eq!(
        (files[0].name.as_str(), files[0].folder.as_str()),
        ("a.rs", "src")
    );
    assert_eq!((files[0].added, files[0].removed), (2, 1));
    assert!(files[1].created);
    assert_eq!(files[1].folder, "");
    assert_eq!(totals(&files), (3, 1));
}
