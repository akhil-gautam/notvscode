use nv_threads::{
    Entry, NoticeLevel, Part, PlanItem, PlanStatus, Stop, StoreError, Thread, ThreadEvent,
    ThreadStore, ToolCall, ToolCallPatch, ToolKind, ToolStatus, WorktreeInfo,
};
use std::{fs, io::Write, path::PathBuf};

fn events() -> Vec<ThreadEvent> {
    vec![
        ThreadEvent::Worktree(WorktreeInfo {
            path: "/work/../.notvscode-worktrees/work/t1".into(),
            branch: "notvscode/t1".into(),
            base: "abc123".into(),
        }),
        ThreadEvent::RunStarted {
            agent_id: "fake".into(),
            agent_name: "Fake Agent".into(),
            at: 2,
        },
        ThreadEvent::SessionBound {
            session_id: "fake-1".into(),
        },
        ThreadEvent::Commands {
            names: vec!["init".into()],
        },
        ThreadEvent::UserMessage {
            text: "Fix main.rs".into(),
            at: 3,
        },
        ThreadEvent::AgentThought { text: "Let".into() },
        ThreadEvent::AgentThought { text: " me".into() },
        ThreadEvent::AgentText { text: "On".into() },
        ThreadEvent::AgentText { text: " it".into() },
        ThreadEvent::ToolCall(ToolCall {
            id: "c1".into(),
            title: "Edit main.rs".into(),
            kind: ToolKind::Edit,
            status: ToolStatus::Pending,
            content: Vec::new(),
            locations: Vec::new(),
            raw_input: None,
        }),
        ThreadEvent::ToolCallUpdate(ToolCallPatch {
            id: "c1".into(),
            status: Some(ToolStatus::Completed),
            ..Default::default()
        }),
        ThreadEvent::Plan {
            items: vec![PlanItem {
                content: "Fix it".into(),
                status: PlanStatus::Completed,
            }],
        },
        ThreadEvent::TurnEnded {
            stop: Stop::EndTurn,
            at: 7,
        },
        ThreadEvent::Notice {
            level: NoticeLevel::Warning,
            text: "Fake Agent exited".into(),
            at: 8,
        },
        ThreadEvent::RunStarted {
            agent_id: "other".into(),
            agent_name: "Other".into(),
            at: 9,
        },
        ThreadEvent::UserMessage {
            text: "Continue".into(),
            at: 10,
        },
        ThreadEvent::AgentText {
            text: "Continuing".into(),
        },
    ]
}

fn built(id: &str) -> Thread {
    let mut t = Thread::with_id(id.into(), PathBuf::from("/work"), 1);
    for e in &events() {
        t.apply(e);
    }
    t
}

#[test]
fn compact_events_rebuild_the_same_thread() {
    let t = built("t1");
    let mut again = Thread::with_id("t1".into(), PathBuf::from("/work"), 1);
    let compact = t.events();
    for e in &compact {
        again.apply(e);
    }
    assert_eq!(again, t);
    assert!(compact.len() < events().len() + 1);
}

#[test]
fn appended_events_load_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = ThreadStore::new(dir.path().join("threads"));
    let mut t = Thread::with_id("t1".into(), PathBuf::from("/work"), 1);
    let mut log = store.create(&t).expect("create");
    for e in &events() {
        t.apply(e);
        log.append(e).expect("append");
    }
    drop(log);
    let loaded = store.load("t1").expect("load");
    assert_eq!(loaded, t);
    assert!(loaded.in_turn(), "the second turn was still streaming");
    let first = fs::read_to_string(dir.path().join("threads/t1.jsonl")).expect("read");
    assert_eq!(
        first.lines().next(),
        Some(r#"{"v":1,"id":"t1","cwd":"/work","created_at":1}"#)
    );
}

#[test]
fn rewrite_compacts_the_log() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = ThreadStore::new(dir.path());
    let mut t = Thread::with_id("t1".into(), PathBuf::from("/work"), 1);
    let mut log = store.create(&t).expect("create");
    for e in &events() {
        t.apply(e);
        log.append(e).expect("append");
    }
    let path = log.path().to_path_buf();
    let before = fs::read_to_string(&path).expect("read").lines().count();
    store.rewrite(&t).expect("rewrite");
    let after = fs::read_to_string(&path).expect("read").lines().count();
    assert!(after < before, "{after} < {before}");
    assert_eq!(store.load("t1").expect("load"), t);
    assert!(
        fs::read_dir(dir.path())
            .expect("dir")
            .flatten()
            .all(|e| !e.file_name().to_string_lossy().ends_with(".tmp"))
    );
}

#[test]
fn torn_and_garbage_lines_are_skipped() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = ThreadStore::new(dir.path());
    let t = Thread::with_id("t1".into(), PathBuf::from("/work"), 1);
    let mut log = store.create(&t).expect("create");
    log.append(&ThreadEvent::UserMessage {
        text: "one".into(),
        at: 2,
    })
    .expect("append");
    let path = log.path().to_path_buf();
    drop(log);
    let mut f = fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .expect("open");
    f.write_all(b"{\"t\":\"from_the_future\"}\nnot json\n\n{\"t\":\"user_mess")
        .expect("write");
    drop(f);
    // Appending after a crash terminates the torn line first.
    let mut log = store.open("t1").expect("open");
    log.append(&ThreadEvent::UserMessage {
        text: "two".into(),
        at: 3,
    })
    .expect("append");
    let loaded = store.load("t1").expect("load");
    assert_eq!(loaded.user_messages().collect::<Vec<_>>(), ["one", "two"]);
}

#[test]
fn list_is_newest_first_and_skips_bad_files() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = ThreadStore::new(dir.path());
    let mut old = Thread::with_id("old".into(), PathBuf::from("/a"), 1);
    old.apply(&ThreadEvent::UserMessage {
        text: "Old question".into(),
        at: 5,
    });
    store.rewrite(&old).expect("old");
    let new = built("new");
    store.rewrite(&new).expect("new");
    fs::write(dir.path().join("broken.jsonl"), "garbage\n").expect("broken");
    fs::write(dir.path().join("empty.jsonl"), "").expect("empty");
    fs::write(dir.path().join("notes.txt"), "hi").expect("other");
    let list = store.list();
    let ids: Vec<_> = list.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["new", "old"]);
    assert_eq!(list[0].title, "Fix main.rs");
    assert_eq!(list[0].agent_name.as_deref(), Some("Other"));
    assert_eq!(list[1].agent_name, None);
    assert_eq!(list[1].updated_at, 5);
    assert!(matches!(
        store.load("broken"),
        Err(StoreError::Corrupt { .. })
    ));
    store.delete("new").expect("delete");
    store.delete("new").expect("deleting twice is fine");
    assert_eq!(store.list().len(), 1);
}

#[test]
fn ids_cannot_escape_the_directory() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = ThreadStore::new(dir.path());
    for id in ["../x", "a/b", "", ".hidden", "a b"] {
        assert!(
            matches!(store.load(id), Err(StoreError::BadId(_))),
            "{id:?}"
        );
    }
    assert!(
        ThreadStore::new(dir.path().join("missing"))
            .list()
            .is_empty()
    );
}

#[test]
fn a_header_for_another_thread_is_corrupt() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = ThreadStore::new(dir.path());
    store
        .rewrite(&Thread::with_id("a".into(), "/w".into(), 1))
        .expect("write");
    fs::rename(dir.path().join("a.jsonl"), dir.path().join("b.jsonl")).expect("rename");
    assert!(matches!(store.load("b"), Err(StoreError::Corrupt { .. })));
}

#[test]
fn tool_ids_are_scoped_to_their_turn() {
    let mut t = Thread::with_id("t".into(), "/w".into(), 0);
    let call = |status| {
        ThreadEvent::ToolCall(ToolCall {
            id: "t1".into(),
            title: "ls".into(),
            kind: ToolKind::Execute,
            status,
            content: Vec::new(),
            locations: Vec::new(),
            raw_input: None,
        })
    };
    for e in [
        ThreadEvent::UserMessage {
            text: "a".into(),
            at: 1,
        },
        call(ToolStatus::Completed),
        ThreadEvent::TurnEnded {
            stop: Stop::EndTurn,
            at: 2,
        },
        ThreadEvent::UserMessage {
            text: "b".into(),
            at: 3,
        },
        call(ToolStatus::Pending),
    ] {
        t.apply(&e);
    }
    let tools = |i: usize| match &t.entries[i] {
        Entry::Agent { parts, .. } => parts.iter().filter(|p| matches!(p, Part::Tool(_))).count(),
        _ => 0,
    };
    assert_eq!((tools(1), tools(3)), (1, 1));
    let Entry::Agent { parts, .. } = &t.entries[1] else {
        panic!()
    };
    assert!(matches!(&parts[0], Part::Tool(c) if c.status == ToolStatus::Completed));
}

#[test]
fn a_failed_rewrite_removes_its_temp_file() {
    let dir = tempfile::tempdir().unwrap();
    let store = ThreadStore::new(dir.path());
    let t = Thread::with_id("t1".into(), dir.path().to_path_buf(), 1);
    drop(store.create(&t).expect("create"));
    let log_path = dir.path().join("t1.jsonl");
    fs::remove_file(&log_path).unwrap();
    // A directory at the target path makes the final rename fail after the temp is written.
    fs::create_dir(&log_path).unwrap();

    store
        .rewrite(&t)
        .expect_err("rename over a directory fails");
    let names: Vec<String> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        vec!["t1.jsonl"],
        "no temp file left behind: {names:?}"
    );
}

#[test]
fn two_stores_in_different_directories_with_the_same_id_are_unaffected() {
    let da = tempfile::tempdir().unwrap();
    let db = tempfile::tempdir().unwrap();
    let sa = ThreadStore::new(da.path());
    let sb = ThreadStore::new(db.path());
    let mut ta = Thread::with_id("same-id".into(), da.path().to_path_buf(), 1);
    let mut tb = Thread::with_id("same-id".into(), db.path().to_path_buf(), 1);
    let mut la = sa.create(&ta).unwrap();
    let mut lb = sb.create(&tb).unwrap();
    ta.apply(&ThreadEvent::UserMessage {
        text: "from A".into(),
        at: 2,
    });
    la.append(&ThreadEvent::UserMessage {
        text: "from A".into(),
        at: 2,
    })
    .unwrap();
    tb.apply(&ThreadEvent::UserMessage {
        text: "from B".into(),
        at: 3,
    });
    lb.append(&ThreadEvent::UserMessage {
        text: "from B".into(),
        at: 3,
    })
    .unwrap();
    sa.rewrite(&ta).unwrap();
    sb.rewrite(&tb).unwrap();
    assert_eq!(sa.load("same-id").unwrap().events(), ta.events());
    assert_eq!(sb.load("same-id").unwrap().events(), tb.events());
}
