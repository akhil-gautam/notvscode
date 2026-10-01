//! Keep and Undo in the working set, against files the scripted agent changed.
use nv_agent_host::{
    AgentRef, AgentSession, HostDelegate, Input, ReviewDecision, Status, apply_text_edits,
};
use nv_fake_agent::{Script, Step, Turn, in_process};
use nv_jsonrpc::Peer;
use nv_text::TextEdit;
use nv_threads::Thread;
use serde_json::json;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Default)]
struct Docs {
    open: HashMap<PathBuf, String>,
    dirty: Vec<PathBuf>,
}

impl HostDelegate for Docs {
    fn open_text(&mut self, path: &Path) -> Option<String> {
        self.open.get(path).cloned()
    }
    fn edit_open(&mut self, path: &Path, edits: &[TextEdit]) -> Result<(), String> {
        let text = self.open.get_mut(path).ok_or("not open")?;
        *text = apply_text_edits(text, edits)?;
        fs::write(path, text.as_bytes()).map_err(|e| e.to_string())
    }
    fn is_dirty(&mut self, path: &Path) -> bool {
        self.dirty.iter().any(|p| p == path)
    }
}

struct Harness {
    session: AgentSession,
    rx: async_channel::Receiver<Input>,
    docs: Docs,
    cwd: PathBuf,
    _dir: tempfile::TempDir,
}

impl Harness {
    /// A session whose one turn runs `steps` in a directory holding `files`.
    fn new(files: &[(&str, &str)], steps: impl Fn(&Path) -> serde_json::Value) -> Harness {
        Self::build(files, steps, false)
    }

    /// [`Harness::new`] in a git repository, so the changes the agent makes on disk with its
    /// own tools are found at the end of the turn.
    fn in_repo(files: &[(&str, &str)], steps: impl Fn(&Path) -> serde_json::Value) -> Harness {
        Self::build(files, steps, true)
    }

    fn build(
        files: &[(&str, &str)],
        steps: impl Fn(&Path) -> serde_json::Value,
        repo: bool,
    ) -> Harness {
        let dir = tempfile::tempdir().expect("tempdir");
        let cwd = dir.path().canonicalize().expect("canonical");
        for (name, text) in files {
            fs::write(cwd.join(name), text).expect("write");
        }
        if repo {
            for args in [
                &["init", "-q"][..],
                &["add", "-A"],
                &[
                    "-c",
                    "user.name=T",
                    "-c",
                    "user.email=t@example.com",
                    "commit",
                    "-q",
                    "-m",
                    "init",
                ],
            ] {
                let out = std::process::Command::new("git")
                    .arg("-C")
                    .arg(&cwd)
                    .args(args)
                    .output()
                    .expect("git");
                assert!(out.status.success(), "git {args:?}");
            }
        }
        let script = Script {
            turns: vec![Turn {
                when: None,
                steps: serde_json::from_value::<Vec<Step>>(steps(&cwd)).expect("steps"),
            }],
            ..Script::default()
        };
        let (reader, writer) = in_process(script);
        let (peer, peer_rx) = Peer::from_streams(reader, writer);
        let agent = AgentRef {
            id: "fake".into(),
            name: "Fake Agent".into(),
            command: "nv-fake-agent".into(),
        };
        let thread = Thread::with_id("t1".into(), cwd.clone(), 1);
        let (session, rx) = AgentSession::connect(agent, peer, peer_rx, cwd.clone(), thread, None);
        let mut h = Harness {
            session,
            rx,
            docs: Docs::default(),
            cwd,
            _dir: dir,
        };
        h.until(|s| s.status() != Status::Starting);
        h
    }

    fn until(&mut self, done: impl Fn(&AgentSession) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done(&self.session) {
            assert!(Instant::now() < deadline, "timed out");
            match self.rx.try_recv() {
                Ok(input) => {
                    self.session.handle(input, &mut self.docs);
                }
                Err(_) => std::thread::sleep(Duration::from_millis(1)),
            }
        }
    }

    fn turn(&mut self) {
        self.session.prompt("go").expect("prompt");
        self.until(|s| !s.is_busy());
    }

    fn path(&self, name: &str) -> PathBuf {
        self.cwd.join(name)
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.path(name)).unwrap_or_else(|_| "<missing>".into())
    }
}

const BEFORE: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven\n";
const AFTER: &str = "ONE\ntwo\nthree\nfour\nfive\nsix\nSEVEN\n";

#[test]
fn undoing_one_hunk_puts_back_only_that_part_of_the_file() {
    let mut h = Harness::new(
        &[("a.txt", BEFORE)],
        |cwd| json!([{"do": "write", "path": cwd.join("a.txt"), "content": AFTER}]),
    );
    h.turn();
    let a = h.path("a.txt");
    assert_eq!(
        h.session.review().file(&a).map(|f| f.hunks().len()),
        Some(2)
    );
    let changed = h
        .session
        .review_decision(ReviewDecision::UndoHunk(a.clone(), 1), &mut h.docs)
        .expect("undo");
    assert_eq!(changed, std::slice::from_ref(&a));
    assert_eq!(h.read("a.txt"), "ONE\ntwo\nthree\nfour\nfive\nsix\nseven\n");
    // The other hunk is still pending; keeping it settles the file.
    h.session
        .review_decision(ReviewDecision::KeepHunk(a.clone(), 0), &mut h.docs)
        .expect("keep");
    assert!(h.session.review().is_empty());
    assert_eq!(h.read("a.txt"), "ONE\ntwo\nthree\nfour\nfive\nsix\nseven\n");
}

#[test]
fn undo_in_an_open_editor_is_an_edit_of_the_document() {
    let mut h = Harness::new(
        &[("a.txt", BEFORE)],
        |cwd| json!([{"do": "write", "path": cwd.join("a.txt"), "content": AFTER}]),
    );
    let a = h.path("a.txt");
    h.docs.open.insert(a.clone(), BEFORE.into());
    h.turn();
    assert_eq!(h.docs.open[&a], AFTER);
    let changed = h
        .session
        .review_decision(ReviewDecision::UndoFile(a.clone()), &mut h.docs)
        .expect("undo");
    assert!(changed.is_empty(), "the editor did it: nothing to reload");
    assert_eq!(h.docs.open[&a], BEFORE);
    assert_eq!(h.read("a.txt"), BEFORE);
}

/// An editor with the user's unsaved typing is not the agent's text: a decision does not read
/// it as the file's current text, and an undo does not touch it (X1-I4).
#[test]
fn a_dirty_editor_is_not_read_as_the_agents_text_and_is_not_undone() {
    let mut h = Harness::in_repo(
        &[("a.txt", BEFORE)],
        |cwd| json!([{"do": "disk", "path": cwd.join("a.txt"), "content": AFTER}]),
    );
    let a = h.path("a.txt");
    // Open with the user's typing on the first line; the agent's own tool rewrites the disk.
    h.docs.open.insert(a.clone(), format!("typed {BEFORE}"));
    h.docs.dirty.push(a.clone());
    h.turn();
    h.until(|s| !s.review().is_empty());
    let err = h
        .session
        .review_decision(ReviewDecision::UndoFile(a.clone()), &mut h.docs)
        .expect_err("refused");
    assert!(err.contains("unsaved changes"), "{err}");
    assert_eq!(
        h.docs.open[&a],
        format!("typed {BEFORE}"),
        "the editor is as it was"
    );
    assert_eq!(h.read("a.txt"), AFTER, "nothing was written");
    let file = h.session.review().file(&a).expect("still to review");
    assert_eq!(file.baseline.as_deref(), Some(BEFORE));
    assert_eq!(
        file.current.as_deref(),
        Some(AFTER),
        "the agent's text, not the editor's"
    );
    // Saved, it is clean: the same undo now puts the file back.
    h.docs.dirty.clear();
    h.docs.open.insert(a.clone(), AFTER.into());
    h.session
        .review_decision(ReviewDecision::UndoFile(a.clone()), &mut h.docs)
        .expect("undo");
    assert_eq!(h.docs.open[&a], BEFORE);
}

/// X1-M4: a file the user moved after the agent changed it is not recreated at its old name
/// by Undo, nor taken for a file the agent deleted.
#[test]
fn undo_of_a_file_the_user_moved_is_refused() {
    let mut h = Harness::new(
        &[("a.txt", BEFORE)],
        |cwd| json!([{"do": "write", "path": cwd.join("a.txt"), "content": AFTER}]),
    );
    h.turn();
    let (a, moved) = (h.path("a.txt"), h.path("moved.txt"));
    fs::rename(&a, &moved).expect("rename");
    let err = h
        .session
        .review_decision(ReviewDecision::UndoAll, &mut h.docs)
        .expect_err("refused");
    assert!(err.contains("moved or deleted"), "{err}");
    assert!(!a.exists(), "the old name is not recreated");
    assert_eq!(fs::read_to_string(&moved).expect("read"), AFTER);
    let file = h.session.review().file(&a).expect("still to review");
    assert_eq!(
        file.current.as_deref(),
        Some(AFTER),
        "not taken for a deletion"
    );
    // Keep still settles it.
    h.session
        .review_decision(ReviewDecision::KeepAll, &mut h.docs)
        .expect("keep");
    assert!(h.session.review().is_empty());
}

#[test]
fn undo_all_deletes_created_files_and_keep_all_settles_everything() {
    let mut h = Harness::new(&[("a.txt", BEFORE)], |cwd| {
        json!([
            {"do": "write", "path": cwd.join("a.txt"), "content": AFTER},
            {"do": "write", "path": cwd.join("new.txt"), "content": "new\n"}
        ])
    });
    h.turn();
    assert_eq!(h.session.review().pending().count(), 2);
    let mut changed = h
        .session
        .review_decision(ReviewDecision::UndoAll, &mut h.docs)
        .expect("undo all");
    changed.sort();
    assert_eq!(changed, [h.path("a.txt"), h.path("new.txt")]);
    assert_eq!(h.read("a.txt"), BEFORE);
    assert_eq!(h.read("new.txt"), "<missing>");
    assert!(h.session.review().is_empty());

    let mut h = Harness::new(
        &[("a.txt", BEFORE)],
        |cwd| json!([{"do": "write", "path": cwd.join("a.txt"), "content": AFTER}]),
    );
    h.turn();
    h.session
        .review_decision(ReviewDecision::KeepAll, &mut h.docs)
        .expect("keep all");
    assert!(h.session.review().is_empty());
    assert_eq!(h.read("a.txt"), AFTER);
}

#[test]
fn a_decision_applies_to_what_the_user_sees_now() {
    let mut h = Harness::new(
        &[("a.txt", BEFORE)],
        |cwd| json!([{"do": "write", "path": cwd.join("a.txt"), "content": AFTER}]),
    );
    h.turn();
    // The user fixed the last line themselves: one hunk is left, and undoing it keeps theirs.
    fs::write(h.path("a.txt"), "ONE\ntwo\nthree\nfour\nfive\nsix\nseven\n").expect("write");
    let a = h.path("a.txt");
    h.session
        .review_decision(ReviewDecision::UndoHunk(a, 0), &mut h.docs)
        .expect("undo");
    assert_eq!(h.read("a.txt"), BEFORE);
    assert!(h.session.review().is_empty());
}

#[test]
fn text_edits_apply_in_order_and_bad_ranges_are_errors() {
    let edits = [
        TextEdit {
            range: 4..7,
            new_text: "TWO".into(),
        },
        TextEdit {
            range: 0..3,
            new_text: "1".into(),
        },
    ];
    assert_eq!(apply_text_edits("one two", &edits).as_deref(), Ok("1 TWO"));
    let bad = [TextEdit {
        range: 5..99,
        new_text: String::new(),
    }];
    assert!(apply_text_edits("one", &bad).is_err());
    let split = [TextEdit {
        range: 1..2,
        new_text: String::new(),
    }];
    assert!(apply_text_edits("é", &split).is_err());
}

#[test]
fn a_failed_undo_keeps_the_file_in_the_working_set() {
    use std::os::unix::fs::PermissionsExt;
    let mut h = Harness::new(
        &[("a.txt", BEFORE)],
        |cwd| json!([{"do": "write", "path": cwd.join("a.txt"), "content": AFTER}]),
    );
    h.turn();
    let a = h.path("a.txt");
    // Neither the folder nor the file can be written now.
    fs::set_permissions(&a, fs::Permissions::from_mode(0o444)).expect("chmod");
    fs::set_permissions(&h.cwd, fs::Permissions::from_mode(0o555)).expect("chmod");
    let result = h
        .session
        .review_decision(ReviewDecision::UndoFile(a.clone()), &mut h.docs);
    fs::set_permissions(&h.cwd, fs::Permissions::from_mode(0o755)).expect("chmod");
    let err = result.expect_err("the undo could not be written");
    assert!(err.contains("a.txt"), "{err}");
    assert_eq!(h.read("a.txt"), AFTER);
    let file = h
        .session
        .review()
        .file(&a)
        .expect("still in the working set");
    assert_eq!(file.baseline.as_deref(), Some(BEFORE));
    assert_eq!(file.current.as_deref(), Some(AFTER));
}
