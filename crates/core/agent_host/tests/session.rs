//! The agent host against the scripted fake agent, in process.
// Every git this binary runs is isolated from the real config, before `main` (G-03).
mod support;
use nv_agent_host::{
    AgentRef, AgentSession, HostDelegate, HostEvent, Input, PermissionChoice, PromptError, Status,
    exit_message,
};
use nv_fake_agent::{Script, Step, Turn, in_process};
use nv_jsonrpc::{CloseInfo, ExitInfo, Peer};
use nv_text::TextEdit;
use nv_threads::{
    Entry, NoticeLevel, Part, PlanStatus, Stop, Thread, ThreadStore, ToolContent, ToolStatus,
};
use serde_json::json;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// Documents "open in the editor": edits land here and are saved to disk.
#[derive(Default)]
struct Docs {
    open: HashMap<PathBuf, String>,
    edits: Vec<(PathBuf, Vec<TextEdit>)>,
}

impl HostDelegate for Docs {
    fn open_text(&mut self, path: &Path) -> Option<String> {
        self.open.get(path).cloned()
    }
    fn edit_open(&mut self, path: &Path, edits: &[TextEdit]) -> Result<(), String> {
        let text = self.open.get_mut(path).ok_or("not open")?;
        let mut sorted = edits.to_vec();
        sorted.sort_by_key(|e| std::cmp::Reverse(e.range.start));
        for e in sorted {
            text.replace_range(e.range.clone(), &e.new_text);
        }
        fs::write(path, text.as_bytes()).map_err(|e| e.to_string())?;
        self.edits.push((path.to_path_buf(), edits.to_vec()));
        Ok(())
    }
}

fn fake() -> AgentRef {
    AgentRef {
        id: "fake".into(),
        name: "Fake Agent".into(),
        command: "nv-fake-agent".into(),
    }
}

struct Harness {
    session: AgentSession,
    rx: async_channel::Receiver<Input>,
    docs: Docs,
    events: Vec<HostEvent>,
    dir: tempfile::TempDir,
}

fn steps(steps: serde_json::Value) -> Script {
    Script {
        turns: vec![Turn {
            when: None,
            steps: serde_json::from_value::<Vec<Step>>(steps).expect("steps"),
        }],
        ..Script::default()
    }
}

impl Harness {
    fn new(script: Script) -> Harness {
        let dir = tempfile::tempdir().expect("tempdir");
        Harness::start(script, dir, None, None)
    }

    fn start(
        script: Script,
        dir: tempfile::TempDir,
        thread: Option<Thread>,
        store: Option<ThreadStore>,
    ) -> Harness {
        Harness::start_as(fake(), script, dir, thread, store)
    }

    fn start_as(
        agent: AgentRef,
        script: Script,
        dir: tempfile::TempDir,
        thread: Option<Thread>,
        store: Option<ThreadStore>,
    ) -> Harness {
        Harness::start_configured(agent, script, dir, thread, store, |_| {})
    }

    fn start_configured(
        agent: AgentRef,
        script: Script,
        dir: tempfile::TempDir,
        thread: Option<Thread>,
        store: Option<ThreadStore>,
        configure: impl FnOnce(&mut AgentSession),
    ) -> Harness {
        let cwd = dir.path().canonicalize().expect("canonical");
        let thread = thread.unwrap_or_else(|| Thread::with_id("t1".into(), cwd.clone(), 1));
        let (reader, writer) = in_process(script);
        let (peer, peer_rx) = Peer::from_streams(reader, writer);
        let (mut session, rx) = AgentSession::connect(agent, peer, peer_rx, cwd, thread, store);
        configure(&mut session);
        let mut h = Harness {
            session,
            rx,
            docs: Docs::default(),
            events: Vec::new(),
            dir,
        };
        h.until("the session is ready", |s| s.status() != Status::Starting);
        h
    }

    fn cwd(&self) -> PathBuf {
        self.dir.path().canonicalize().expect("canonical")
    }

    fn until(&mut self, what: &str, done: impl Fn(&AgentSession) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done(&self.session) {
            assert!(Instant::now() < deadline, "timed out waiting until {what}");
            match self.rx.try_recv() {
                Ok(input) => {
                    let events = self.session.handle(input, &mut self.docs);
                    self.events.extend(events);
                }
                Err(async_channel::TryRecvError::Empty) => {
                    std::thread::sleep(Duration::from_millis(1))
                }
                Err(async_channel::TryRecvError::Closed) => panic!("inputs closed before {what}"),
            }
        }
    }

    fn turn(&mut self, text: &str) {
        self.session.prompt(text).expect("prompt");
        self.until("the turn ends", |s| !s.is_busy());
    }

    /// The last agent entry's parts.
    fn parts(&self) -> Vec<Part> {
        self.session
            .thread()
            .entries
            .iter()
            .rev()
            .find_map(|e| match e {
                Entry::Agent { parts, .. } => Some(parts.clone()),
                _ => None,
            })
            .unwrap_or_default()
    }

    fn said(&self) -> String {
        self.parts()
            .iter()
            .filter_map(|p| match p {
                Part::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    fn last_stop(&self) -> Option<Stop> {
        self.session
            .thread()
            .entries
            .iter()
            .rev()
            .find_map(|e| match e {
                Entry::Agent { stop, .. } => stop.clone(),
                _ => None,
            })
    }
}

#[test]
fn a_turn_streams_into_the_thread() {
    let mut h = Harness::new(steps(json!([
        {"do": "commands", "names": ["init", "review"]},
        {"do": "thought", "text": "Reading"},
        {"do": "thought", "text": " first"},
        {"do": "plan", "entries": [["Read main.rs", "in_progress"], ["Fix it", "pending"]]},
        {"do": "tool", "id": "c1", "title": "Read main.rs", "kind": "read"},
        {"do": "tool_update", "id": "c1", "status": "completed", "text": "fn main() {}"},
        {"do": "text", "text": "All "},
        {"do": "text", "text": "good."}
    ])));
    assert_eq!(h.session.status(), Status::Ready);
    assert_eq!(h.session.session_id(), Some("fake-1"));
    assert_eq!(
        h.session.agent_info().and_then(|i| i.name.as_deref()),
        Some("Fake Agent")
    );
    h.turn("Check main.rs");
    let t = h.session.thread();
    assert_eq!(t.title, "Check main.rs");
    assert_eq!(t.runs.len(), 1);
    assert_eq!(t.runs[0].session_id.as_deref(), Some("fake-1"));
    assert_eq!(t.commands, ["init", "review"]);
    assert_eq!(t.plan[0].status, PlanStatus::InProgress);
    let parts = h.parts();
    assert_eq!(
        parts[0],
        Part::Thought {
            text: "Reading first".into()
        }
    );
    let Part::Tool(call) = &parts[1] else {
        panic!("{parts:?}")
    };
    assert_eq!(call.status, ToolStatus::Completed);
    assert_eq!(
        call.content,
        [ToolContent::Text {
            text: "fn main() {}".into()
        }]
    );
    assert_eq!(h.said(), "All good.");
    assert_eq!(h.last_stop(), Some(Stop::EndTurn));
    assert!(h.events.contains(&HostEvent::TurnEnded(Stop::EndTurn)));
    assert_eq!(h.session.status(), Status::Ready);
}

#[test]
fn prompts_are_refused_while_busy_or_empty() {
    let script: Script = serde_json::from_value(json!({"turns": [
        {"when": "wait", "steps": [{"do": "sleep", "ms": 5000}]}
    ]}))
    .expect("script");
    let mut h = Harness::new(script);
    assert_eq!(h.session.prompt("  "), Err(PromptError::Empty));
    h.session.prompt("wait").expect("prompt");
    assert_eq!(h.session.prompt("again"), Err(PromptError::Busy));
    h.until("the prompt is sent", |s| s.status() == Status::Prompting);
    h.session.cancel();
    assert_eq!(h.session.status(), Status::Cancelling);
    h.until("the turn ends", |s| !s.is_busy());
    assert_eq!(h.last_stop(), Some(Stop::Cancelled));
    h.turn("next");
    assert_eq!(h.session.thread().user_messages().count(), 2);
}

#[test]
fn reads_see_unsaved_editor_text_and_disk_files() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cwd = dir.path().canonicalize().expect("canonical");
    let (open, closed) = (cwd.join("open.rs"), cwd.join("closed.rs"));
    fs::write(&open, "on disk\n").expect("write");
    fs::write(&closed, "one\ntwo\nthree\n").expect("write");
    let script = steps(json!([
        {"do": "read", "path": open, "echo": true},
        {"do": "read", "path": closed, "line": 2, "limit": 1, "echo": true},
        {"do": "read", "path": cwd.join("missing.rs"), "echo": true}
    ]));
    let mut h = Harness::start(script, dir, None, None);
    h.docs.open.insert(open, "unsaved\n".into());
    h.turn("read");
    let said = h.said();
    assert!(said.starts_with("unsaved\ntwo\nread failed:"), "{said:?}");
}

/// X2-M1: `fs/*` and `terminal/create` take paths inside the session's directory (or a
/// workspace folder) only: not an absolute one elsewhere, a relative one, `..`, or a symlink
/// that leads out.
#[test]
fn the_agents_file_and_terminal_requests_stay_inside_the_workspace() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cwd = dir.path().canonicalize().expect("canonical");
    let outside = tempfile::tempdir().expect("tempdir");
    let out = outside.path().canonicalize().expect("canonical");
    fs::write(out.join("secret.txt"), "secret\n").expect("write");
    std::os::unix::fs::symlink(&out, cwd.join("link")).expect("symlink");
    fs::write(cwd.join("inside.txt"), "inside\n").expect("write");
    let dotdot = cwd
        .join("..")
        .join(out.file_name().expect("name"))
        .join("secret.txt");
    let script = steps(json!([
        {"do": "read", "path": out.join("secret.txt"), "echo": true},
        {"do": "read", "path": cwd.join("link/secret.txt"), "echo": true},
        {"do": "read", "path": dotdot, "echo": true},
        {"do": "read", "path": "inside.txt", "echo": true},
        {"do": "write", "path": out.join("new.txt"), "content": "x"},
        {"do": "write", "path": cwd.join("link/new.txt"), "content": "x"},
        {"do": "write", "path": "relative.txt", "content": "x"},
        {"do": "terminal", "id": "t1", "command": "pwd", "cwd": out, "echo": true},
        {"do": "read", "path": cwd.join("inside.txt"), "echo": true},
        {"do": "write", "path": cwd.join("sub/new.txt"), "content": "new\n"},
        {"do": "terminal", "id": "t2", "command": "pwd", "cwd": cwd.join("sub"), "echo": true}
    ]));
    let mut h = Harness::start(script, dir, None, None);
    h.turn("go");
    let said = h.said();
    assert_eq!(said.matches("read failed").count(), 4, "{said:?}");
    assert_eq!(said.matches("write failed").count(), 3, "{said:?}");
    assert_eq!(said.matches("terminal failed").count(), 1, "{said:?}");
    assert!(said.contains("inside\n"), "a file inside is read: {said:?}");
    assert!(!said.contains("secret\n"), "{said:?}");
    assert!(!out.join("new.txt").exists());
    assert!(!cwd.join("relative.txt").exists());
    assert_eq!(
        fs::read_to_string(cwd.join("sub/new.txt")).expect("read"),
        "new\n"
    );
    assert!(
        said.contains(&cwd.join("sub").to_string_lossy().into_owned()),
        "{said:?}"
    );
}

/// XFIX-2 R-I3: a symlink is followed whether or not its target exists yet (the agent made
/// it with a terminal command): a dangling one that points out is as outside as one that
/// exists, through a chain too; one that points inside is inside.
#[test]
fn dangling_symlinks_are_resolved_before_the_containment_check() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().expect("tempdir");
    let cwd = dir.path().canonicalize().expect("canonical");
    let outside = tempfile::tempdir().expect("tempdir");
    let out = outside.path().canonicalize().expect("canonical");
    fs::write(out.join("existing.txt"), "secret\n").expect("write");
    // Dangling, out: the target is not there yet.
    symlink(out.join("not-yet.txt"), cwd.join("dangling")).expect("symlink");
    // A chain: relative link -> link -> dangling target outside.
    symlink(out.join("chain-end.txt"), cwd.join("hop2")).expect("symlink");
    symlink("hop2", cwd.join("hop1")).expect("symlink");
    // A relative link that climbs out, and one whose directory is a dangling link.
    symlink(
        format!(
            "../{}/climbed.txt",
            out.file_name().expect("name").to_string_lossy()
        ),
        cwd.join("climb"),
    )
    .expect("symlink");
    symlink(out.join("not-a-dir"), cwd.join("dir-link")).expect("symlink");
    // Dangling, in: allowed.
    symlink(cwd.join("made-inside.txt"), cwd.join("inlink")).expect("symlink");
    fs::write(cwd.join("existing-inside.txt"), "inside\n").expect("write");
    symlink("existing-inside.txt", cwd.join("inside-existing-link")).expect("symlink");
    symlink("loop2", cwd.join("loop1")).expect("symlink");
    symlink("loop1", cwd.join("loop2")).expect("symlink");
    let script = steps(json!([
        {"do": "read", "path": cwd.join("loop1"), "echo": true},
        {"do": "write", "path": cwd.join("dangling"), "content": "x"},
        {"do": "read", "path": cwd.join("dangling"), "echo": true},
        {"do": "write", "path": cwd.join("hop1"), "content": "x"},
        {"do": "read", "path": cwd.join("hop1"), "echo": true},
        {"do": "write", "path": cwd.join("climb"), "content": "x"},
        {"do": "write", "path": cwd.join("dir-link/f.txt"), "content": "x"},
        {"do": "write", "path": cwd.join("inlink"), "content": "in\n"},
        {"do": "read", "path": cwd.join("inside-existing-link"), "echo": true}
    ]));
    let mut h = Harness::start(script, dir, None, None);
    h.turn("go");
    let said = h.said();
    // The four writes and two reads through links that lead out are refused as outside.
    assert_eq!(
        said.matches("is outside the workspace").count(),
        6,
        "{said:?}"
    );
    assert!(
        said.ends_with("inside\n"),
        "a link to a file inside reads: {said:?}"
    );
    for name in ["not-yet.txt", "chain-end.txt", "climbed.txt", "not-a-dir"] {
        assert!(!out.join(name).exists(), "{name} was created outside");
    }
    // The dangling link that points inside is not refused as outside (whatever else a write
    // through a dangling link meets).
    let inlink = said.find("inlink").map(|i| &said[i..]).unwrap_or("");
    assert!(
        !inlink.starts_with("inlink") || !inlink.contains("outside"),
        "{said:?}"
    );
}

/// Another workspace folder of the window is inside the workspace too.
#[test]
fn another_workspace_folder_is_inside_the_workspace() {
    let dir = tempfile::tempdir().expect("tempdir");
    let other = tempfile::tempdir().expect("tempdir");
    let other_dir = other.path().canonicalize().expect("canonical");
    fs::write(other_dir.join("a.txt"), "other\n").expect("write");
    let script = steps(json!([{"do": "read", "path": other_dir.join("a.txt"), "echo": true}]));
    let mut h = Harness::start(script, dir, None, None);
    h.session.set_workspace(Some(vec![other_dir]));
    h.turn("go");
    assert_eq!(h.said(), "other\n");
}

#[test]
fn writes_go_through_open_documents_and_join_the_review() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cwd = dir.path().canonicalize().expect("canonical");
    let open = cwd.join("open.rs");
    let crlf = cwd.join("crlf.txt");
    let new = cwd.join("src/new.rs");
    fs::write(&open, "fn a() {}\nfn b() {}\n").expect("write");
    fs::write(&crlf, "x\r\ny\r\n").expect("write");
    let script = steps(json!([
        {"do": "write", "path": open, "content": "fn a() {}\nfn b() { todo() }\n"},
        {"do": "write", "path": crlf, "content": "x\nz\n"},
        {"do": "write", "path": new, "content": "pub fn n() {}\n"}
    ]));
    let mut h = Harness::start(script, dir, None, None);
    h.docs
        .open
        .insert(open.clone(), "fn a() {}\nfn b() {}\n".into());
    h.turn("write");
    assert_eq!(h.said(), "");
    // One minimal edit to the open document, which was then saved.
    assert_eq!(
        h.docs.edits,
        [(
            open.clone(),
            vec![TextEdit {
                range: 10..20,
                new_text: "fn b() { todo() }\n".into()
            }]
        )]
    );
    assert_eq!(
        fs::read_to_string(&open).expect("read"),
        "fn a() {}\nfn b() { todo() }\n"
    );
    assert_eq!(fs::read_to_string(&crlf).expect("read"), "x\r\nz\r\n");
    assert_eq!(fs::read_to_string(&new).expect("read"), "pub fn n() {}\n");
    let review = h.session.review();
    assert_eq!(review.pending().count(), 3);
    assert_eq!(
        review.file(&open).and_then(|f| f.baseline.as_deref()),
        Some("fn a() {}\nfn b() {}\n")
    );
    assert!(review.file(&new).is_some_and(|f| f.created()));
    assert_eq!(review.file(&crlf).map(|f| f.stats()), Some((1, 1)));
}

#[test]
fn permission_prompts_wait_for_the_user() {
    let script = steps(json!([
        {"do": "tool", "id": "rm", "title": "rm -rf build", "kind": "delete"},
        {"do": "permission", "tool": "rm", "title": "rm -rf build"},
        {"do": "tool_update", "id": "rm", "status": "completed"},
        {"do": "text", "text": "Deleted."}
    ]));
    let mut h = Harness::new(script.clone());
    h.session.prompt("clean").expect("prompt");
    h.until("the permission prompt", |s| !s.permissions().is_empty());
    let p = &h.session.permissions()[0];
    assert_eq!(
        (p.tool_call_id.as_str(), p.title.as_str()),
        ("rm", "rm -rf build")
    );
    assert_eq!(p.options.len(), 3);
    assert_eq!(
        p.option_for(PermissionChoice::AllowAlways)
            .map(|o| o.name.as_str()),
        Some("Always Allow")
    );
    assert!(h.events.contains(&HostEvent::PermissionRequested {
        tool_call_id: "rm".into()
    }));
    assert!(
        !h.session
            .answer_permission("other", PermissionChoice::AllowOnce)
    );
    assert!(
        h.session
            .answer_permission("rm", PermissionChoice::AllowOnce)
    );
    h.until("the turn ends", |s| !s.is_busy());
    assert_eq!(h.said(), "Deleted.");

    let mut h = Harness::new(script.clone());
    h.session.prompt("clean").expect("prompt");
    h.until("the permission prompt", |s| !s.permissions().is_empty());
    h.session.answer_permission("rm", PermissionChoice::Reject);
    h.until("the turn ends", |s| !s.is_busy());
    assert_eq!(h.said(), "Permission denied.");
    assert_eq!(
        h.session.thread().tool_call("rm").map(|c| c.status),
        Some(ToolStatus::Failed)
    );

    let mut h = Harness::new(script);
    h.session.prompt("clean").expect("prompt");
    h.until("the permission prompt", |s| !s.permissions().is_empty());
    h.session.cancel();
    assert!(h.session.permissions().is_empty());
    h.until("the turn ends", |s| !s.is_busy());
    assert_eq!(h.last_stop(), Some(Stop::Cancelled));
}

#[test]
fn terminals_run_in_the_session_directory() {
    let mut h = Harness::new(steps(json!([
        {"do": "terminal", "id": "t", "command": "pwd", "echo": true}
    ])));
    h.turn("where");
    let cwd = h.cwd();
    assert_eq!(h.said().trim_end(), cwd.to_string_lossy());
    let call = h
        .session
        .thread()
        .tool_call("t")
        .cloned()
        .expect("tool call");
    assert!(matches!(
        call.content.as_slice(),
        [ToolContent::Terminal { .. }]
    ));
}

#[test]
fn an_agent_that_dies_mid_turn_ends_it_with_an_error() {
    let mut h = Harness::new(steps(json!([
        {"do": "text", "text": "Working"},
        {"do": "crash", "code": 3}
    ])));
    h.turn("go");
    assert_eq!(h.session.status(), Status::Closed);
    let Some(Stop::Error { message }) = h.last_stop() else {
        panic!("{:?}", h.last_stop())
    };
    assert_eq!(message, "Fake Agent closed the connection.");
    assert!(h.events.contains(&HostEvent::Closed));
    assert_eq!(h.session.prompt("again"), Err(PromptError::Closed));
}

#[test]
fn exit_messages_quote_the_end_of_stderr() {
    let info = CloseInfo {
        exit: Some(ExitInfo {
            code: Some(1),
            signal: None,
        }),
        stderr_tail: (1..=8).map(|i| format!("line {i}\n")).collect::<String>() + "\n",
        malformed_lines: 0,
    };
    assert_eq!(
        exit_message("Gemini CLI", &info),
        "Gemini CLI exited with code 1.\n\nline 4\nline 5\nline 6\nline 7\nline 8"
    );
    let killed = CloseInfo {
        exit: Some(ExitInfo {
            code: None,
            signal: Some(9),
        }),
        stderr_tail: String::new(),
        malformed_lines: 0,
    };
    assert_eq!(exit_message("X", &killed), "X was stopped by signal 9.");
}

#[test]
fn a_signed_out_agent_says_how_to_sign_in() {
    let script: Script = serde_json::from_value(json!({
        "new_session_error": {"code": -32000, "message": "Authentication required"}
    }))
    .expect("script");
    let h = Harness::new(script);
    assert_eq!(h.session.status(), Status::Closed);
    let notice = h.session.thread().entries.iter().find_map(|e| match e {
        Entry::Notice { level, text, .. } => Some((*level, text.clone())),
        _ => None,
    });
    assert_eq!(
        notice,
        Some((
            NoticeLevel::Error,
            "Fake Agent could not sign in: Authentication required\n\nRun `nv-fake-agent` in a \
             terminal to sign in, then try again."
                .into()
        ))
    );
}

#[test]
fn threads_are_saved_as_they_happen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = ThreadStore::new(dir.path().join("threads"));
    let work = tempfile::tempdir().expect("work");
    let mut h = Harness::start(
        steps(json!([{"do": "text", "text": "Saved"}])),
        work,
        None,
        Some(store.clone()),
    );
    h.turn("remember this");
    let loaded = store.load("t1").expect("load");
    assert_eq!(&loaded, h.session.thread());
    assert_eq!(store.list()[0].title, "remember this");
}

#[test]
fn the_same_agent_resumes_its_session() {
    let mut h = Harness::new(Script::default());
    h.turn("one");
    let thread = h.session.thread().clone();
    let resumed = Harness::start(Script::default(), h.dir, Some(thread.clone()), None);
    assert_eq!(resumed.session.status(), Status::Ready);
    assert_eq!(resumed.session.session_id(), Some("fake-1"));
    assert_eq!(
        resumed.session.thread(),
        &thread,
        "a resumed session adds no run"
    );

    // An agent that cannot load sessions starts a new run of the thread instead.
    let no_load: Script = serde_json::from_value(json!({"load_session": false})).expect("script");
    let mut fresh = Harness::start(no_load, resumed.dir, Some(thread), None);
    assert_eq!(fresh.session.thread().runs.len(), 2);
    fresh.turn("two");
    // It lost its memory of the thread, so it is handed the transcript like any other agent.
    let said = fresh.said();
    assert!(
        said.starts_with("You said: <conversation-so-far>"),
        "{said}"
    );
    assert!(said.ends_with("</conversation-so-far>\ntwo"), "{said}");
    assert!(matches!(
        fresh.session.thread().entries.last(),
        Some(Entry::Agent { run: 1, .. })
    ));
}

#[test]
fn files_the_agent_writes_itself_are_reviewed_through_git() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cwd = dir.path().canonicalize().expect("canonical");
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(&cwd)
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
            .args(args)
            .output()
            .expect("git")
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"]);
    fs::write(cwd.join("main.rs"), "fn main() {}\n").expect("write");
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "init"]);
    let target = cwd.join("main.rs");
    let mut h = Harness::start(
        steps(json!([
            {"do": "disk", "path": target, "content": "fn main() { run() }\n"},
            {"do": "text", "text": "Edited."}
        ])),
        dir,
        None,
        None,
    );
    h.turn("edit");
    h.until("the turn's changes are collected", |s| {
        !s.review().is_empty()
    });
    let file = h.session.review().file(&target).expect("reviewed");
    assert_eq!(file.baseline.as_deref(), Some("fn main() {}\n"));
    assert_eq!(file.current.as_deref(), Some("fn main() { run() }\n"));
    assert!(h.events.contains(&HostEvent::FilesChanged(vec![target])));
}

#[test]
fn another_agent_continues_the_thread_with_its_transcript() {
    let mut h = Harness::new(Script::default());
    h.turn("one");
    let thread = h.session.thread().clone();
    let other = AgentRef {
        id: "other".into(),
        name: "Other Agent".into(),
        command: "other".into(),
    };
    let mut next = Harness::start_as(other, Script::default(), h.dir, Some(thread), None);
    assert_eq!(next.session.thread().runs.len(), 2);
    next.turn("two");
    let said = next.said();
    assert!(
        said.starts_with("You said: <conversation-so-far>"),
        "{said}"
    );
    assert!(
        said.contains("## User\n\none\n\n## Fake Agent\n\nYou said: one\n"),
        "{said}"
    );
    assert!(said.ends_with("</conversation-so-far>\ntwo"), "{said}");
    next.turn("three");
    assert_eq!(
        next.said(),
        "You said: three",
        "only the first message carries it"
    );
    let t = next.session.thread();
    assert_eq!(
        t.user_messages().collect::<Vec<_>>(),
        ["one", "two", "three"]
    );
}

fn git_repo(dir: &Path) {
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
            .args(args)
            .output()
            .expect("git")
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"]);
    fs::write(dir.join("main.rs"), "fn main() {}\n").expect("write");
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "init"]);
}

#[test]
fn a_thread_with_a_worktree_works_there() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = dir.path().canonicalize().expect("canonical").join("repo");
    fs::create_dir(&repo).expect("mkdir");
    git_repo(&repo);
    let mut thread = Thread::with_id(
        "0123abcd-0000-0000-0000-000000000000".into(),
        repo.clone(),
        1,
    );
    let info = nv_agent_host::create_worktree(&mut thread).expect("worktree");
    assert_eq!(info.branch, "notvscode/0123abcd");
    assert_eq!(
        info.path,
        repo.parent()
            .expect("parent")
            .join(".notvscode-worktrees/repo/0123abcd-0000-0000-0000-000000000000")
    );
    let target = info.path.join("main.rs");
    let script = steps(json!([
        {"do": "terminal", "id": "t", "command": "pwd", "echo": true},
        {"do": "disk", "path": target, "content": "fn main() { agent() }\n"}
    ]));
    let (reader, writer) = in_process(script);
    let (peer, peer_rx) = Peer::from_streams(reader, writer);
    let (session, rx) = AgentSession::connect(fake(), peer, peer_rx, repo.clone(), thread, None);
    let mut h = Harness {
        session,
        rx,
        docs: Docs::default(),
        events: Vec::new(),
        dir,
    };
    h.until("ready", |s| s.status() == Status::Ready);
    assert_eq!(h.session.cwd(), info.path);
    h.turn("where");
    assert_eq!(h.said().trim_end(), info.path.to_string_lossy());
    h.until("the worktree diff", |s| !s.review().is_empty());
    assert!(h.session.review().file(&target).is_some());
    assert_eq!(
        fs::read_to_string(repo.join("main.rs")).expect("read"),
        "fn main() {}\n",
        "the user's checkout is untouched"
    );
    let thread = h.session.thread().clone();
    nv_agent_host::remove_worktree(&thread).expect("remove");
    assert!(!info.path.exists());

    // Its worktree gone, a new session on the thread works in the repository instead.
    let (reader, writer) = in_process(Script::default());
    let (peer, peer_rx) = Peer::from_streams(reader, writer);
    let (session, _rx) = AgentSession::connect(fake(), peer, peer_rx, repo.clone(), thread, None);
    assert_eq!(session.cwd(), repo);
    assert!(session.thread().entries.iter().any(|e| matches!(
        e,
        Entry::Notice { level: NoticeLevel::Warning, text, .. } if text.contains("is gone")
    )));
}

/// X2-M4: a thread's worktree is of the whole repository; an agent started for the opened
/// subfolder works in the same subfolder of the worktree.
#[test]
fn a_worktree_starts_the_agent_in_the_opened_subfolder() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = dir.path().canonicalize().expect("canonical").join("repo");
    fs::create_dir_all(repo.join("packages/app")).expect("mkdir");
    git_repo(&repo);
    fs::write(repo.join("packages/app/a.rs"), "a\n").expect("write");
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
            .args(args)
            .output()
            .expect("git")
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "app"]);
    let folder = repo.join("packages/app");
    let mut thread = Thread::with_id(
        "0123abcd-0000-0000-0000-000000000001".into(),
        folder.clone(),
        1,
    );
    let info = nv_agent_host::create_worktree(&mut thread).expect("worktree");
    let (reader, writer) = in_process(Script::default());
    let (peer, peer_rx) = Peer::from_streams(reader, writer);
    let (session, _rx) = AgentSession::connect(fake(), peer, peer_rx, folder, thread.clone(), None);
    assert_eq!(session.cwd(), info.path.join("packages/app"));
    nv_agent_host::remove_worktree(&thread).expect("remove");
}

/// X2-M3: with no folder open (the agent's directory is `$HOME` or wherever the app was
/// started) the turn's checkpoint, which hashes every untracked file of the repository
/// holding it, is not taken; inside an opened folder it is.
#[test]
fn no_checkpoint_is_taken_outside_every_opened_folder() {
    let run = |roots: fn(&Path) -> Option<Vec<PathBuf>>| {
        let dir = tempfile::tempdir().expect("tempdir");
        let cwd = dir.path().canonicalize().expect("canonical");
        git_repo(&cwd);
        let target = cwd.join("main.rs");
        let mut h = Harness::start(
            steps(json!([{"do": "disk", "path": target, "content": "fn main() { run() }\n"}])),
            dir,
            None,
            None,
        );
        h.session.set_workspace(roots(&cwd));
        h.turn("edit");
        h.until("the diff", |s| !s.turn_diff_pending());
        !h.session.review().is_empty()
    };
    assert!(
        !run(|_| Some(Vec::new())),
        "no folder is open: no checkpoint"
    );
    assert!(
        run(|cwd| Some(vec![cwd.to_path_buf()])),
        "inside the opened folder"
    );
    assert!(
        run(|cwd| Some(vec![cwd.parent().expect("parent").to_path_buf()])),
        "inside an ancestor"
    );
}

#[test]
fn worktrees_need_a_repository_with_commits() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut thread = Thread::with_id("t".into(), dir.path().to_path_buf(), 1);
    assert!(matches!(
        nv_agent_host::create_worktree(&mut thread),
        Err(nv_agent_host::WorktreeError::NotARepo(_))
    ));
    let ok = std::process::Command::new("git")
        .arg("-C")
        .arg(dir.path())
        .args(["init", "-q"])
        .status()
        .expect("git")
        .success();
    assert!(ok);
    assert!(matches!(
        nv_agent_host::create_worktree(&mut thread),
        Err(nv_agent_host::WorktreeError::NoCommits)
    ));
    assert!(thread.worktree.is_none());
}

#[test]
fn a_write_to_a_file_that_is_not_utf8_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cwd = dir.path().canonicalize().expect("canonical");
    let latin1 = cwd.join("latin1.txt");
    fs::write(&latin1, b"caf\xe9\n").expect("write");
    let script = steps(json!([
        {"do": "write", "path": latin1, "content": "cafe\n"}
    ]));
    let mut h = Harness::start(script, dir, None, None);
    h.turn("write");
    assert!(
        h.said().starts_with("write failed:"),
        "the agent is told: {:?}",
        h.said()
    );
    assert_eq!(fs::read(&latin1).expect("read"), b"caf\xe9\n");
    assert!(h.session.review().is_empty());
}

#[test]
fn writes_to_files_not_open_replace_them_atomically() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let dir = tempfile::tempdir().expect("tempdir");
    let cwd = dir.path().canonicalize().expect("canonical");
    let file = cwd.join("run.sh");
    fs::write(&file, "echo old\n").expect("write");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).expect("chmod");
    let before = fs::metadata(&file).expect("meta");
    let script = steps(json!([
        {"do": "write", "path": file, "content": "echo new\n"}
    ]));
    let mut h = Harness::start(script, dir, None, None);
    h.turn("write");
    assert_eq!(h.said(), "");
    let after = fs::metadata(&file).expect("meta");
    assert_eq!(fs::read_to_string(&file).expect("read"), "echo new\n");
    assert_ne!(
        before.ino(),
        after.ino(),
        "a new file renamed over the old one, never truncated in place"
    );
    assert_eq!(after.permissions().mode() & 0o777, 0o755);
}

#[test]
fn a_non_utf8_file_the_agent_rewrites_itself_undoes_to_its_exact_bytes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cwd = dir.path().canonicalize().expect("canonical");
    git_repo(&cwd);
    let latin1 = cwd.join("latin1.txt");
    fs::write(&latin1, b"caf\xe9\n").expect("write");
    for args in [&["add", "latin1.txt"][..], &["commit", "-qm", "latin1"]] {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(&cwd)
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
            .args(args)
            .output()
            .expect("git");
        assert!(ok.status.success(), "git {args:?}");
    }
    let mut h = Harness::start(
        steps(json!([
            {"do": "disk", "path": latin1, "content": "cafe\n"},
            {"do": "text", "text": "Edited."}
        ])),
        dir,
        None,
        None,
    );
    h.turn("edit");
    h.until("the turn's changes are collected", |s| {
        !s.review().is_empty()
    });
    let file = h.session.review().file(&latin1).expect("reviewed");
    assert!(
        !file.created(),
        "the file existed before the agent's change"
    );
    let mut docs = Docs::default();
    h.session
        .review_decision(
            nv_agent_host::ReviewDecision::UndoFile(latin1.clone()),
            &mut docs,
        )
        .expect("undo");
    assert_eq!(fs::read(&latin1).expect("still there"), b"caf\xe9\n");
    assert!(h.session.review().is_empty());
}

#[test]
fn allow_once_never_becomes_allow_always() {
    let script = steps(json!([
        {"do": "tool", "id": "rm", "title": "rm -rf build", "kind": "delete"},
        {"do": "permission", "tool": "rm", "title": "rm -rf build", "options": [
            ["always", "Yes, and don't ask again", "allow_always"],
            ["no", "No", "reject_once"]
        ]},
        {"do": "text", "text": "Done."}
    ]));
    let mut h = Harness::new(script);
    h.session.prompt("clean").expect("prompt");
    h.until("the permission prompt", |s| !s.permissions().is_empty());
    assert!(
        h.session
            .permissions()
            .first()
            .and_then(|p| p.option_for(PermissionChoice::AllowOnce))
            .is_none(),
        "no one-time allow on offer"
    );
    assert!(
        !h.session
            .answer_permission("rm", PermissionChoice::AllowOnce),
        "Allow once is not answered with the agent's standing permission"
    );
    assert_eq!(
        h.session.permissions().len(),
        1,
        "still waiting for the user"
    );
    // The user picks the agent's own option explicitly.
    assert!(h.session.answer_permission_option("rm", "always"));
    h.until("the turn ends", |s| !s.is_busy());
    assert_eq!(h.said(), "Allowed with always.Done.");
}

/// Whether process group `pgid` has a member left (a zombie counts): signal 0 to the group.
fn group_alive(pgid: u32) -> bool {
    std::process::Command::new("/bin/kill")
        .args(["-0", "--", &format!("-{pgid}")])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// The process group of the session's first terminal (its command leads it), once the shell
/// the command started has printed `started` (the terminal fuse runs no `&` or `$!`, so the
/// test watches the group).
fn started_group(session: &AgentSession) -> Option<u32> {
    let id = nv_acp::schema::v1::TerminalId::new("term-1");
    let shown = session.terminals().snapshot(&id)?;
    if !shown.output.contains("started\n") {
        return None;
    }
    session.terminals().pid(&id)
}

#[test]
fn dropping_a_session_stops_its_terminals() {
    let dir = tempfile::tempdir().expect("tempdir");
    let script = steps(json!([
        {"do": "terminal", "id": "t", "command": "sh -c 'echo started; sleep 30'; :"}
    ]));
    let mut h = Harness::start(script, dir, None, None);
    h.session.prompt("run").expect("prompt");
    let deadline = Instant::now() + Duration::from_secs(20);
    let group: u32 = loop {
        if let Some(pgid) = started_group(&h.session) {
            break pgid;
        }
        assert!(Instant::now() < deadline, "the command did not start");
        match h.rx.try_recv() {
            Ok(input) => {
                let events = h.session.handle(input, &mut h.docs);
                h.events.extend(events);
            }
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    };
    assert!(group_alive(group), "the group runs");
    drop(h);
    let deadline = Instant::now() + Duration::from_secs(5);
    while group_alive(group) {
        assert!(
            Instant::now() < deadline,
            "the terminal outlived its session"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_nested_repository_does_not_cost_the_turns_other_changes_their_review() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cwd = dir.path().canonicalize().expect("canonical");
    git_repo(&cwd);
    let target = cwd.join("main.rs");
    // The repository appears while the agent waits on a permission prompt, mid-turn (the
    // terminal fuse runs no `git` from a terminal request).
    let mut h = Harness::start(
        steps(json!([
            {"do": "disk", "path": target, "content": "fn main() { agent() }\n"},
            {"do": "tool", "id": "t", "title": "git init nested", "kind": "execute"},
            {"do": "permission", "tool": "t", "title": "git init nested"},
            {"do": "tool_update", "id": "t", "status": "completed"}
        ])),
        dir,
        None,
        None,
    );
    h.session.prompt("go").expect("prompt");
    h.until("the permission prompt", |s| !s.permissions().is_empty());
    let nested = cwd.join("nested");
    fs::create_dir(&nested).expect("mkdir");
    git_repo(&nested);
    assert!(
        h.session
            .answer_permission("t", PermissionChoice::AllowOnce)
    );
    h.until("the turn ends", |s| !s.is_busy());
    h.until("the turn's changes are collected", |s| {
        s.review().file(&target).is_some()
    });
    assert!(h.session.review().file(&cwd.join("nested")).is_none());
    assert!(
        h.session.thread().entries.iter().any(|e| matches!(
            e,
            Entry::Notice { text, .. } if text.contains("nested") && text.contains("cannot be reviewed")
        )),
        "the user is told what was left out"
    );
}

#[test]
fn a_write_to_a_read_only_file_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("tempdir");
    let cwd = dir.path().canonicalize().expect("canonical");
    let file = cwd.join("locked.txt");
    fs::write(&file, "old\n").expect("write");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).expect("chmod");
    let script = steps(json!([
        {"do": "write", "path": file, "content": "new\n"}
    ]));
    let mut h = Harness::start(script, dir, None, None);
    h.turn("write");
    assert!(
        h.said().starts_with("write failed:"),
        "the agent is told: {:?}",
        h.said()
    );
    assert_eq!(fs::read_to_string(&file).expect("read"), "old\n");
    assert!(h.session.review().is_empty());
}

#[test]
fn a_message_sent_while_a_non_resuming_agent_starts_goes_once() {
    // The thread's last run was this agent's, but it cannot load that session: a new run
    // starts once it is ready, and the message typed meanwhile goes after the transcript,
    // not inside it too.
    let dir = tempfile::tempdir().expect("tempdir");
    let cwd = dir.path().canonicalize().expect("canonical");
    let mut thread = Thread::with_id("t1".into(), cwd.clone(), 1);
    for e in [
        nv_threads::ThreadEvent::RunStarted {
            agent_id: "fake".into(),
            agent_name: "Fake Agent".into(),
            at: 1,
        },
        nv_threads::ThreadEvent::SessionBound {
            session_id: "gone".into(),
        },
        nv_threads::ThreadEvent::UserMessage {
            text: "Earlier question".into(),
            at: 2,
        },
        nv_threads::ThreadEvent::AgentText {
            text: "Earlier answer".into(),
        },
        nv_threads::ThreadEvent::TurnEnded {
            stop: Stop::EndTurn,
            at: 3,
        },
    ] {
        thread.apply(&e);
    }
    let turn = |when: Option<&str>, say: &str| Turn {
        when: when.map(str::to_string),
        steps: serde_json::from_value(json!([{"do": "text", "text": say}])).expect("steps"),
    };
    let script = Script {
        load_session: Some(false),
        turns: vec![
            turn(Some("## User\n\nNew question"), "Duplicated."),
            turn(Some("Earlier answer"), "Handed over."),
            turn(None, "Nothing handed over."),
        ],
        ..Script::default()
    };
    let (reader, writer) = in_process(script);
    let (peer, peer_rx) = Peer::from_streams(reader, writer);
    let (session, rx) = AgentSession::connect(fake(), peer, peer_rx, cwd, thread, None);
    let mut h = Harness {
        session,
        rx,
        docs: Docs::default(),
        events: Vec::new(),
        dir,
    };
    h.session
        .prompt("New question")
        .expect("queued while starting");
    h.until("the turn ends", |s| {
        s.status() != Status::Starting && !s.is_busy()
    });
    assert_eq!(h.said(), "Handed over.");
    let users: Vec<(usize, String)> = h
        .session
        .thread()
        .entries
        .iter()
        .filter_map(|e| match e {
            Entry::User { run, text, .. } => Some((*run, text.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        users,
        [
            (0, "Earlier question".to_string()),
            (1, "New question".to_string())
        ]
    );
}

#[test]
fn an_agent_that_dies_mid_turn_still_has_its_changes_reviewed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cwd = dir.path().canonicalize().expect("canonical");
    git_repo(&cwd);
    let target = cwd.join("main.rs");
    let mut h = Harness::start(
        steps(json!([
            {"do": "disk", "path": target, "content": "fn main() { crashed() }\n"},
            {"do": "crash", "code": 3}
        ])),
        dir,
        None,
        None,
    );
    h.session.prompt("go").expect("prompt");
    h.until("the turn ends", |s| !s.is_busy());
    h.until("the changes are collected", |s| {
        s.review().file(&target).is_some()
    });
}

#[test]
fn shutting_down_mid_turn_ends_the_turn_and_saves_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = ThreadStore::new(dir.path().join("threads"));
    let mut h = Harness::start(
        steps(json!([{"do": "text", "text": "Working"}, {"do": "sleep", "ms": 30000}])),
        tempfile::tempdir().expect("tempdir"),
        None,
        Some(store.clone()),
    );
    h.session.prompt("go").expect("prompt");
    h.until("the agent answers", |s| s.thread().entries.len() >= 2);
    h.session.shutdown();
    assert!(!h.session.is_busy());
    assert_eq!(
        h.session.prompt("again"),
        Err(PromptError::Closed),
        "a stopped session takes nothing more"
    );
    assert_eq!(h.session.status(), Status::Closed);
    let loaded = store.load(&h.session.thread().id).expect("saved");
    assert!(!loaded.in_turn(), "a reopened chat is not stuck busy");
    assert!(matches!(
        loaded.entries.last(),
        Some(Entry::Agent {
            stop: Some(Stop::Cancelled),
            ..
        })
    ));
}

#[test]
fn a_refused_prompt_says_why_in_words() {
    assert_eq!(
        PromptError::Busy.to_string(),
        "a request is already running"
    );
    assert_eq!(PromptError::Closed.to_string(), "the agent has stopped");
    assert_eq!(PromptError::Empty.to_string(), "the message is empty");
}

fn recording(script: Script) -> (Script, nv_fake_agent::Recorder) {
    let rec = nv_fake_agent::Recorder::default();
    (
        Script {
            record: Some(rec.clone()),
            ..script
        },
        rec,
    )
}

#[test]
fn prompt_with_sends_text_then_attachments() {
    let (script, rec) = recording(steps(json!([{"do": "text", "text": "ok"}])));
    let mut h = Harness::new(script);
    let a = h.cwd().join("a.rs");
    fs::write(&a, "fn a() {}\n").unwrap();
    let notices = h
        .session
        .prompt_with(
            "look",
            &[nv_chat::attachment::Attachment::File { path: a.clone() }],
        )
        .expect("prompt");
    assert!(notices.is_empty(), "{notices:?}");
    h.until("the turn ends", |s| !s.is_busy());
    let prompts = rec.get().prompts;
    assert_eq!(prompts.len(), 1);
    let blocks = &prompts[0];
    assert_eq!(blocks.len(), 2);
    match &blocks[0] {
        nv_acp::schema::v1::ContentBlock::Text(t) => assert_eq!(t.text, "look"),
        other => panic!("the text comes first: {other:?}"),
    }
    match &blocks[1] {
        nv_acp::schema::v1::ContentBlock::Resource(r) => match &r.resource {
            nv_acp::schema::v1::EmbeddedResourceResource::TextResourceContents(t) => {
                assert_eq!(t.text, "fn a() {}\n");
                assert!(t.uri.ends_with("/a.rs"), "{}", t.uri);
            }
            other => panic!("{other:?}"),
        },
        other => panic!("then the file: {other:?}"),
    }
}

#[test]
fn prompt_with_records_attachment_labels() {
    let mut h = Harness::new(steps(json!([{"do": "text", "text": "ok"}])));
    let a = h.cwd().join("a.rs");
    fs::write(&a, "x").unwrap();
    h.session
        .prompt_with("look", &[nv_chat::attachment::Attachment::File { path: a }])
        .expect("prompt");
    h.until("the turn ends", |s| !s.is_busy());
    let last_user = h
        .session
        .thread()
        .entries
        .iter()
        .rev()
        .find_map(|e| match e {
            Entry::User {
                text, attachments, ..
            } => Some((text.clone(), attachments.clone())),
            _ => None,
        })
        .expect("a user entry");
    assert_eq!(last_user, ("look".to_string(), vec!["a.rs".to_string()]));
}

#[test]
fn prompt_with_returns_notices() {
    let (script, rec) = recording(steps(json!([{"do": "text", "text": "ok"}])));
    let mut h = Harness::new(script);
    let outside = tempfile::tempdir().unwrap();
    let secret = outside.path().join("secret.txt");
    fs::write(&secret, "secret").unwrap();
    let notices = h
        .session
        .prompt_with(
            "look",
            &[
                nv_chat::attachment::Attachment::File { path: secret },
                nv_chat::attachment::Attachment::Image {
                    name: "Pasted Image".into(),
                    mime: "image/png".into(),
                    data: vec![1, 2, 3],
                },
            ],
        )
        .expect("prompt");
    assert_eq!(
        notices,
        [
            "secret.txt is outside the workspace and was not attached.",
            "Image not sent because Fake Agent does not support images: Pasted Image",
        ]
    );
    h.until("the turn ends", |s| !s.is_busy());
    assert_eq!(rec.get().prompts[0].len(), 1, "only the text went");
    let warnings: Vec<String> = h
        .session
        .thread()
        .entries
        .iter()
        .filter_map(|e| match e {
            Entry::Notice { level, text, .. } => {
                assert_eq!(*level, NoticeLevel::Warning);
                Some(text.clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(warnings, notices, "the thread says it too");
}

#[test]
fn attachments_sent_while_the_agent_starts_wait_for_its_capabilities() {
    // The panel sends the first message right after starting the agent: what it takes is
    // not known yet, so the file is turned into a block when the message goes out.
    let rec = nv_fake_agent::Recorder::default();
    let script = Script {
        record: Some(rec.clone()),
        ..steps(json!([{"do": "text", "text": "ok"}]))
    };
    let dir = tempfile::tempdir().expect("tempdir");
    let cwd = dir.path().canonicalize().unwrap();
    let a = cwd.join("a.rs");
    fs::write(&a, "fn a() {}\n").unwrap();
    let (reader, writer) = in_process(script);
    let (peer, peer_rx) = Peer::from_streams(reader, writer);
    let thread = Thread::with_id("t1".into(), cwd.clone(), 1);
    let (session, rx) = AgentSession::connect(fake(), peer, peer_rx, cwd, thread, None);
    let mut h = Harness {
        session,
        rx,
        docs: Docs::default(),
        events: Vec::new(),
        dir,
    };
    assert_eq!(h.session.status(), Status::Starting);
    let notices = h
        .session
        .prompt_with("look", &[nv_chat::attachment::Attachment::File { path: a }])
        .expect("queued");
    assert!(notices.is_empty());
    h.until("the answer", |s| {
        s.thread()
            .entries
            .iter()
            .any(|e| matches!(e, Entry::Agent { stop: Some(_), .. }))
    });
    let blocks = &rec.get().prompts[0];
    assert!(
        matches!(&blocks[1], nv_acp::schema::v1::ContentBlock::Resource(_)),
        "embedded, as the agent takes embedded context: {blocks:?}"
    );
}

#[test]
fn an_agent_that_takes_images_gets_them() {
    let (script, rec) = recording(Script {
        image: true,
        ..steps(json!([{"do": "text", "text": "ok"}]))
    });
    let mut h = Harness::new(script);
    let notices = h
        .session
        .prompt_with(
            "",
            &[nv_chat::attachment::Attachment::Image {
                name: "Pasted Image".into(),
                mime: "image/png".into(),
                data: vec![1, 2, 3],
            }],
        )
        .expect("an attachments-only message is sent");
    assert!(notices.is_empty());
    h.until("the turn ends", |s| !s.is_busy());
    let blocks = &rec.get().prompts[0];
    assert_eq!(blocks.len(), 1, "{blocks:?}");
    assert!(
        matches!(&blocks[0], nv_acp::schema::v1::ContentBlock::Image(i) if i.data == "AQID"),
        "{blocks:?}"
    );
}

#[test]
fn a_file_in_a_workspace_folder_is_inside() {
    let (script, rec) = recording(steps(json!([{"do": "text", "text": "ok"}])));
    let mut h = Harness::new(script);
    let other = tempfile::tempdir().unwrap();
    let b = other.path().canonicalize().unwrap().join("b.rs");
    fs::write(&b, "b").unwrap();
    h.session
        .set_workspace(Some(vec![h.cwd(), other.path().to_path_buf()]));
    let notices = h
        .session
        .prompt_with("look", &[nv_chat::attachment::Attachment::File { path: b }])
        .expect("prompt");
    assert!(notices.is_empty(), "{notices:?}");
    h.until("the turn ends", |s| !s.is_busy());
    assert_eq!(rec.get().prompts[0].len(), 2);
}

#[test]
fn a_prompt_over_the_line_limit_is_refused() {
    let (script, rec) = recording(steps(json!([{"do": "text", "text": "ok"}])));
    let mut h = Harness::new(script);
    let huge = nv_agent_host::attach::Prepared {
        blocks: vec![nv_acp::text_block(
            "x".repeat(nv_agent_host::attach::MAX_PROMPT_BYTES),
        )],
        notices: Vec::new(),
        labels: vec!["huge.txt".into()],
    };
    let err = h
        .session
        .prompt_prepared("look", huge)
        .expect_err("refused");
    assert!(matches!(err, PromptError::TooLarge(49)), "{err:?}");
    assert_eq!(
        err.to_string(),
        "it is too large to send (49 MB; the limit is 48 MB)"
    );
    assert!(!h.session.is_busy());
    assert!(
        !h.session
            .thread()
            .entries
            .iter()
            .any(|e| matches!(e, Entry::User { .. })),
        "nothing was recorded"
    );
    // The session still works.
    h.turn("hello");
    assert_eq!(rec.get().prompts.len(), 1);
}

#[test]
fn set_mcp_servers_reaches_session_new_and_session_load() {
    use nv_acp::schema::v1::{EnvVariable, McpServer, McpServerStdio};

    let (script, rec) = recording(steps(json!([{"do": "text", "text": "ok"}])));
    let dir = tempfile::tempdir().expect("tempdir");
    let server = McpServer::Stdio(
        McpServerStdio::new("fs", "npx")
            .args(vec!["-y".into(), "x".into()])
            .env(vec![EnvVariable::new("A", "1")]),
    );
    let s1 = server.clone();
    let h = Harness::start_configured(fake(), script, dir, None, None, |s| {
        s.set_mcp_servers(vec![s1]);
    });
    assert_eq!(h.session.status(), Status::Ready);
    let new_reqs = rec.get().new_sessions;
    assert_eq!(new_reqs.len(), 1);
    assert_eq!(
        new_reqs[0]["mcpServers"],
        json!([{
            "name": "fs",
            "command": "npx",
            "args": ["-y", "x"],
            "env": [{"name": "A", "value": "1"}]
        }])
    );

    // Resume (session/load) also carries mcpServers.
    let saved_thread = h.session.thread().clone();
    let (script2, rec2) = recording(steps(json!([{"do": "text", "text": "ok"}])));
    let dir2 = tempfile::tempdir().expect("tempdir");
    let h2 = Harness::start_configured(fake(), script2, dir2, Some(saved_thread), None, |s| {
        s.set_mcp_servers(vec![server]);
    });
    assert_eq!(h2.session.status(), Status::Ready);
    let load_reqs = rec2.get().loads;
    assert_eq!(load_reqs.len(), 1);
    assert_eq!(load_reqs[0]["mcpServers"][0]["name"], json!("fs"));
}

#[test]
fn set_mcp_defs_filters_using_agent_mcp_capabilities() {
    use nv_agent_host::mcp::McpDef;

    let (mut script, rec) = recording(steps(json!([{"do": "text", "text": "ok"}])));
    script.mcp_http = true;
    script.mcp_sse = false;
    let dir = tempfile::tempdir().expect("tempdir");
    let h = Harness::start_configured(fake(), script, dir, None, None, |s| {
        s.set_mcp_defs(vec![
            McpDef::Stdio {
                name: "s".into(),
                command: "echo".into(),
                args: vec![],
                env: vec![],
            },
            McpDef::Http {
                name: "h".into(),
                url: "https://example.test/mcp".into(),
                headers: vec![],
            },
            McpDef::Sse {
                name: "e".into(),
                url: "https://example.test/sse".into(),
                headers: vec![],
            },
        ]);
    });
    assert_eq!(h.session.status(), Status::Ready);

    let sent = &rec.get().new_sessions[0]["mcpServers"];
    assert_eq!(sent.as_array().unwrap().len(), 2);
    assert_eq!(sent[0]["name"], json!("s"));
    assert_eq!(sent[1]["name"], json!("h"));

    // The skipped SSE server produced a Warning notice in the thread.
    let notices: Vec<&str> = h
        .session
        .thread()
        .entries
        .iter()
        .filter_map(|e| match e {
            Entry::Notice {
                level: NoticeLevel::Warning,
                text,
                ..
            } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        notices.contains(&r#"Fake Agent does not support sse MCP servers: skipped "e""#),
        "notices: {notices:?}"
    );
}

#[test]
fn deferred_attachments_over_limit_end_the_turn_with_error() {
    use nv_agent_host::attach::MAX_PROMPT_BYTES;
    use nv_chat::attachment::Attachment;

    let (script, rec) = recording(steps(json!([{"do": "text", "text": "ok"}])));
    let dir = tempfile::tempdir().expect("tempdir");
    let big_file = dir.path().join("big.txt");
    fs::write(&big_file, vec![b'b'; 200 * 1024]).expect("write");
    let text = "a".repeat(MAX_PROMPT_BYTES - 100 * 1024);

    // First message before `initialize` arrives: text alone fits, attachments are deferred.
    let mut h = Harness::start_configured(fake(), script, dir, None, None, |s| {
        assert_eq!(s.status(), Status::Starting);
        s.prompt_with(&text, &[Attachment::File { path: big_file }])
            .expect("deferred prompt accepted");
        assert!(s.is_busy());
    });

    assert_eq!(h.session.status(), Status::Ready);
    assert!(
        !h.session.is_busy(),
        "deferred TooLarge left the turn open forever"
    );
    assert!(
        h.events
            .iter()
            .any(|e| matches!(e, HostEvent::TurnEnded(Stop::Error { .. }))),
        "expected HostEvent::TurnEnded(Stop::Error), got {:?}",
        h.events
    );
    assert!(
        h.session.thread().entries.iter().any(|e| matches!(
            e,
            Entry::Notice {
                level: NoticeLevel::Error,
                text,
                ..
            } if text.contains("The message was not sent")
        )),
        "expected error notice in thread"
    );
    assert!(rec.get().prompts.is_empty(), "oversize prompt was sent");

    // Session is usable again for a normal turn.
    h.turn("hello");
    assert!(!h.session.is_busy());
    assert_eq!(rec.get().prompts.len(), 1);
}

#[test]
fn attachments_only_message_omits_empty_text_block() {
    use nv_chat::attachment::Attachment;

    let (script, rec) = recording(steps(json!([{"do": "text", "text": "ok"}])));
    let mut h = Harness::new(script);
    let a = h.cwd().join("a.rs");
    fs::write(&a, "fn main() {}\n").expect("write");

    h.session
        .prompt_with("", &[Attachment::File { path: a.clone() }])
        .expect("attachments-only prompt");
    h.until("first turn ends", |s| !s.is_busy());

    h.session
        .prompt_with("   ", &[Attachment::File { path: a }])
        .expect("whitespace + attachment prompt");
    h.until("second turn ends", |s| !s.is_busy());

    let prompts = rec.get().prompts;
    assert_eq!(prompts.len(), 2);
    for (i, blocks) in prompts.iter().enumerate() {
        assert_eq!(
            blocks.len(),
            1,
            "prompt {i} should only contain the attachment block, got: {blocks:?}"
        );
        assert!(
            matches!(blocks[0], nv_acp::schema::v1::ContentBlock::Resource(_)),
            "prompt {i} first block should be Resource, got: {:?}",
            blocks[0]
        );
    }
}

/// An editor buffer for one file: [`nv_agent_host::attach::Files`] that answers a range of
/// that file from its unsaved text, and the disk for the rest.
struct Buffer {
    path: PathBuf,
    text: std::cell::RefCell<String>,
}

impl nv_agent_host::attach::Files for Buffer {
    fn len(&self, path: &Path) -> std::io::Result<u64> {
        nv_agent_host::attach::Disk.len(path)
    }
    fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        nv_agent_host::attach::Disk.read(path)
    }
    fn read_range(
        &self,
        path: &Path,
        start: nv_agent_host::attach::TextPos,
        end: nv_agent_host::attach::TextPos,
        max_bytes: usize,
    ) -> std::io::Result<Option<String>> {
        if path != self.path {
            return nv_agent_host::attach::Disk.read_range(path, start, end, max_bytes);
        }
        let rope = nv_text::Rope::from_str(&self.text.borrow());
        let at = |p: nv_agent_host::attach::TextPos| {
            rope.point_to_offset(nv_text::Point::new(p.line as usize, p.column as usize))
        };
        Ok(Some(rope.slice(at(start)..at(end)).into_owned()))
    }
}

fn resource_texts(blocks: &[nv_acp::schema::v1::ContentBlock]) -> Vec<String> {
    blocks
        .iter()
        .filter_map(|b| match b {
            nv_acp::schema::v1::ContentBlock::Resource(r) => match &r.resource {
                nv_acp::schema::v1::EmbeddedResourceResource::TextResourceContents(t) => {
                    Some(t.text.clone())
                }
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn a_selection_is_read_from_the_open_document_not_the_disk() {
    use nv_agent_host::attach::TextPos;
    use nv_chat::attachment::Attachment;

    let (script, rec) = recording(steps(json!([{"do": "text", "text": "ok"}])));
    let mut h = Harness::new(script);
    let a = h.cwd().join("lib.rs");
    fs::write(&a, "fn old() {}\n").unwrap();
    let buffer = Buffer {
        path: a.clone(),
        text: "fn new_one() { panic!() }\n".to_string().into(),
    };
    let sel = Attachment::Selection {
        path: a,
        start_line: 1,
        end_line: 1,
        start: TextPos::new(0, 3),
        end: TextPos::new(0, 10),
    };
    h.session
        .prompt_with_files("why", &[sel], &buffer)
        .expect("prompt");
    h.until("the turn ends", |s| !s.is_busy());
    let prompts = rec.get().prompts;
    assert_eq!(resource_texts(&prompts[0]), ["new_one"]);
}

#[test]
fn a_deferred_selection_is_the_open_document_at_send() {
    use nv_agent_host::attach::TextPos;
    use nv_chat::attachment::Attachment;

    let (script, rec) = recording(steps(json!([{"do": "text", "text": "ok"}])));
    let dir = tempfile::tempdir().expect("tempdir");
    let a = dir.path().canonicalize().unwrap().join("lib.rs");
    fs::write(&a, "fn old() {}\n").unwrap();
    let buffer = Buffer {
        path: a.clone(),
        text: "fn new_one() {}\n".to_string().into(),
    };
    let sel = Attachment::Selection {
        path: a,
        start_line: 1,
        end_line: 1,
        start: TextPos::new(0, 3),
        end: TextPos::new(0, 10),
    };
    let mut h = Harness::start_configured(fake(), script, dir, None, None, |s| {
        assert_eq!(s.status(), Status::Starting);
        s.prompt_with_files("why", &[sel], &buffer)
            .expect("deferred prompt accepted");
    });
    // Typed after the message was sent: not what was sent.
    *buffer.text.borrow_mut() = "fn LATER__() {}\n".to_string();
    h.until("the turn ends", |s| !s.is_busy());
    let prompts = rec.get().prompts;
    assert_eq!(resource_texts(&prompts[0]), ["new_one"]);
}

#[test]
fn a_message_of_only_refused_attachments_is_not_sent() {
    use nv_chat::attachment::Attachment;

    let (script, rec) = recording(steps(json!([{"do": "text", "text": "ok"}])));
    let mut h = Harness::new(script);
    let outside = tempfile::tempdir().expect("tempdir");
    let b = outside.path().join("b.rs");
    fs::write(&b, "b").unwrap();
    let err = h
        .session
        .prompt_with("  ", &[Attachment::File { path: b }])
        .expect_err("refused");
    assert_eq!(
        err.to_string(),
        "none of its attachments could be sent (b.rs is outside the workspace and was not attached)"
    );
    assert!(!h.session.is_busy());
    assert!(
        !h.session
            .thread()
            .entries
            .iter()
            .any(|e| matches!(e, Entry::User { .. })),
        "nothing was recorded"
    );
    h.turn("hello");
    assert_eq!(rec.get().prompts.len(), 1);
}

#[test]
fn a_deferred_message_of_only_refused_attachments_ends_with_the_refusal() {
    use nv_chat::attachment::Attachment;

    let (script, rec) = recording(steps(json!([{"do": "text", "text": "ok"}])));
    let dir = tempfile::tempdir().expect("tempdir");
    let gone = dir.path().canonicalize().unwrap().join("gone.rs");
    let mut h = Harness::start_configured(fake(), script, dir, None, None, |s| {
        assert_eq!(s.status(), Status::Starting);
        s.prompt_with("", &[Attachment::File { path: gone }])
            .expect("deferred prompt accepted");
    });
    h.until("the turn ends", |s| !s.is_busy());
    let ended = h.events.iter().find_map(|e| match e {
        HostEvent::TurnEnded(Stop::Error { message }) => Some(message.clone()),
        _ => None,
    });
    let message = ended.expect("the turn ends with an error");
    assert!(
        message.starts_with("The message was not sent: none of its attachments could be sent (")
            && message.contains("gone.rs"),
        "{message}"
    );
    assert!(rec.get().prompts.is_empty(), "an empty prompt was sent");
    h.turn("hello");
    assert_eq!(rec.get().prompts.len(), 1);
}

#[test]
fn a_bridge_notice_is_recorded_in_the_thread_as_a_warning() {
    use std::io::Write;

    let dir = tempfile::tempdir().expect("tempdir");
    let cwd = dir.path().canonicalize().expect("canonical");
    let (a2c_r, mut a2c_w) = std::io::pipe().expect("pipe");
    let (_c2a_r, c2a_w) = std::io::pipe().expect("pipe");
    let (peer, peer_rx) = Peer::from_streams(a2c_r, c2a_w);
    let thread = Thread::with_id("t1".into(), cwd.clone(), 1);
    let (mut session, rx) = AgentSession::connect(fake(), peer, peer_rx, cwd, thread, None);
    let mut docs = Docs::default();

    writeln!(
        a2c_w,
        "{}",
        json!({
            "jsonrpc": "2.0",
            "method": nv_acp::method::BRIDGE_NOTICE,
            "params": {"message": "MCP server 'fs' failed to start: spec missing"}
        })
    )
    .expect("write notice");
    a2c_w.flush().expect("flush");

    let deadline = Instant::now() + Duration::from_secs(5);
    while !session.thread().entries.iter().any(|e| {
        matches!(
            e,
            Entry::Notice {
                level: NoticeLevel::Warning,
                text,
                ..
            } if text == "MCP server 'fs' failed to start: spec missing"
        )
    }) {
        assert!(
            Instant::now() < deadline,
            "bridge notice did not appear in thread entries: {:?}",
            session.thread().entries
        );
        match rx.try_recv() {
            Ok(input) => {
                session.handle(input, &mut docs);
            }
            Err(async_channel::TryRecvError::Empty) => {
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(async_channel::TryRecvError::Closed) => panic!("closed before notice"),
        }
    }

    let huge = "あ".repeat(5_000);
    writeln!(
        a2c_w,
        "{}",
        json!({
            "jsonrpc": "2.0",
            "method": nv_acp::method::BRIDGE_NOTICE,
            "params": {"message": huge}
        })
    )
    .expect("write huge notice");
    a2c_w.flush().expect("flush");

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut persisted: Option<String> = None;
    while persisted.is_none() {
        assert!(
            Instant::now() < deadline,
            "bounded bridge notice did not appear in thread entries: {:?}",
            session.thread().entries
        );
        if let Some(text) = session.thread().entries.iter().find_map(|e| match e {
            Entry::Notice {
                level: NoticeLevel::Warning,
                text,
                ..
            } if text.starts_with('あ') => Some(text.clone()),
            _ => None,
        }) {
            persisted = Some(text);
            break;
        }
        match rx.try_recv() {
            Ok(input) => {
                session.handle(input, &mut docs);
            }
            Err(async_channel::TryRecvError::Empty) => {
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(async_channel::TryRecvError::Closed) => panic!("closed before huge notice"),
        }
    }
    let persisted = persisted.unwrap();
    assert_eq!(
        persisted,
        format!("{}...", "あ".repeat(1000)),
        "notvscode/notice must be bounded to VS Code's 1000-char MAX_MESSAGE_LENGTH + '...'"
    );
}

#[test]
fn permission_prompt_uses_call_data_updates_and_rejects_stale_answers() {
    let script = steps(json!([
        {"do": "tool", "id": "sh1", "title": "Run unit tests", "kind": "execute",
         "raw_input": {"command": "printf 'FROM_TOOL_STEP'", "description": "Run unit tests"}},
        {"do": "permission", "tool": "sh1", "title": "Run unit tests",
         "follow_up_raw_input": {"command": "printf 'UPDATED_WHILE_OPEN'"}},
        {"do": "text", "text": "finished"}
    ]));
    let mut h = Harness::new(script);
    h.session.prompt("go").expect("prompt");
    h.until("the permission prompt", |s| !s.permissions().is_empty());
    let first = &h.session.permissions()[0];
    let rev0 = first.revision();
    assert!(
        first
            .sections()
            .iter()
            .any(|s| s.text.contains("printf 'FROM_TOOL_STEP'")),
        "sections: {:?}",
        first.sections()
    );

    h.until("the prompt data to update", |s| {
        s.permissions().first().is_some_and(|p| p.revision() > rev0)
    });
    let current = &h.session.permissions()[0];
    let rev1 = current.revision();
    assert!(
        current
            .sections()
            .iter()
            .any(|s| s.text.contains("printf 'UPDATED_WHILE_OPEN'")),
        "prompt must show the new data: {:?}",
        current.sections()
    );
    assert!(
        !h.session
            .answer_permission_option_shown("sh1", "allow", rev0),
        "an answer for the old data must not apply"
    );
    assert_eq!(
        h.session.permissions().len(),
        1,
        "prompt stays for a fresh answer"
    );
    assert!(
        h.session
            .answer_permission_option_shown("sh1", "allow", rev1),
        "an answer for the shown data applies"
    );
    h.until("the turn ends", |s| !s.is_busy());
    assert_eq!(h.said(), "finished");
}

#[test]
fn read_text_file_caps_size_and_refuses_non_regular_paths() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().canonicalize().unwrap();
    let big = cwd.join("big.txt");
    const {
        assert!(nv_agent_host::MAX_READ_TEXT_BYTES < 12 * 1024 * 1024);
    }
    std::fs::write(&big, vec![b'a'; 12 * 1024 * 1024]).unwrap();
    let sub = cwd.join("subdir");
    fs::create_dir_all(&sub).unwrap();
    let small = cwd.join("small.txt");
    fs::write(&small, b"tiny line\n").unwrap();

    let script = steps(json!([
        {"do": "read", "path": big, "echo": true},
        {"do": "read", "path": sub, "echo": true},
        {"do": "read", "path": small, "echo": true},
        {"do": "text", "text": "|done"}
    ]));
    let mut h = Harness::start(script, dir, None, None);
    h.turn("read them");
    let said = h.said();
    assert!(said.contains("read failed:"), "{said}");
    assert!(
        said.contains("too large") || said.contains("limit"),
        "clear size error: {}",
        &said[..said.len().min(300)]
    );
    assert!(said.contains("not a regular file"), "{said}");
    assert!(said.contains("tiny line\n|done"), "{said}");
}

#[test]
fn read_text_file_caps_an_open_buffer_too() {
    let dir = tempfile::tempdir().unwrap();
    let open_path = dir.path().canonicalize().unwrap().join("open-big.txt");
    const {
        assert!(nv_agent_host::MAX_READ_TEXT_BYTES < 12 * 1024 * 1024);
    }
    let big_text = "b".repeat(12 * 1024 * 1024);
    let mut h = Harness::start(
        steps(json!([
            {"do": "read", "path": open_path, "echo": true},
            {"do": "text", "text": "|end"}
        ])),
        dir,
        None,
        None,
    );
    h.docs.open.insert(open_path, big_text);
    h.turn("read open");
    assert!(
        h.said().contains("read failed:") && h.said().ends_with("|end"),
        "open buffer over cap refused: len={}",
        h.said().len()
    );
}

#[test]
fn permission_accept_shown_enforces_revision() {
    let script = steps(json!([
        {"do": "tool", "id": "shk", "title": "Run cmd", "kind": "execute",
         "raw_input": {"command": "printf 'BEFORE'"}},
        {"do": "permission", "tool": "shk", "title": "Run cmd",
         "follow_up_raw_input": {"command": "printf 'AFTER_UPDATED'"}},
        {"do": "text", "text": "finished-k"}
    ]));
    let mut h = Harness::new(script);
    h.session.prompt("go").expect("prompt");
    h.until("the permission prompt", |s| !s.permissions().is_empty());
    let rev0 = h.session.permissions()[0].revision();
    h.until("the prompt data to update", |s| {
        s.permissions().first().is_some_and(|p| p.revision() > rev0)
    });
    let rev1 = h.session.permissions()[0].revision();
    assert!(
        !h.session
            .answer_permission_shown("shk", PermissionChoice::AllowOnce, rev0)
    );
    assert_eq!(
        h.session.permissions().len(),
        1,
        "stale accept leaves prompt"
    );
    assert!(
        h.session
            .answer_permission_shown("shk", PermissionChoice::AllowOnce, rev1)
    );
    h.until("the turn ends", |s| !s.is_busy());
    assert_eq!(h.said(), "finished-k");
}

#[test]
fn a_text_only_session_touches_nothing_and_still_answers() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().canonicalize().expect("canonical");
    fs::write(root.join("secret.txt"), "hunter2").expect("write");
    let script = steps(json!([
        {"do": "thought", "text": "hm"},
        {"do": "text", "text": "Part one. "},
        {"do": "read", "path": root.join("secret.txt"), "echo": true},
        {"do": "write", "path": root.join("new.txt"), "content": "x"},
        {"do": "terminal", "id": "t", "command": "echo", "args": ["ran"], "echo": true},
        {"do": "text", "text": "Part two."},
        {"do": "permission", "tool": "p", "title": "Run it"},
    ]));
    let mut h = Harness::start_configured(fake(), script, dir, None, None, |s| s.set_text_only());
    h.turn("question");
    let said = h.session.answer_text();
    assert!(
        said.contains("Part one. ") && said.contains("Part two."),
        "{said}"
    );
    assert!(!said.contains("hunter2") && !said.contains("ran"), "{said}");
    assert!(!said.contains("hm"), "a thought is no answer");
    assert!(!root.join("new.txt").exists());
    assert!(h.session.permissions().is_empty(), "nobody is there to ask");
}
