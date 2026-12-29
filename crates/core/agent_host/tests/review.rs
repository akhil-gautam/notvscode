//! Keep and Undo in the working set, against files the scripted agent changed.
// Every git this binary runs is isolated from the real config, before `main` (G-03).
mod support;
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
        // A document with unsaved changes takes the edit and stays unsaved (the shell's
        // `edit_open`); a clean one is saved.
        if self.dirty.iter().any(|p| p == path) {
            return Ok(());
        }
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
        let dir = tempfile::tempdir().expect("tempdir");
        let cwd = dir.path().canonicalize().expect("canonical");
        for (name, text) in files {
            fs::write(cwd.join(name), text).expect("write");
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

/// VS Code's `_doReject` undoes in the model even when the user has typed since, by reverting
/// the agent's hunks against the live text, and saves only when `allEditsAreFromUs`: the
/// user's typing outside the hunks stays, and nothing is written for a dirty document.
fn typed_in_the_editor(h: &mut Harness, line: &str, typed: &str) -> PathBuf {
    let a = h.path("a.txt");
    let text = h.docs.open[&a].replacen(line, typed, 1);
    h.docs.open.insert(a.clone(), text);
    h.docs.dirty.push(a.clone());
    a
}

fn agent_changed_an_open_file() -> Harness {
    let mut h = Harness::new(
        &[("a.txt", BEFORE)],
        |cwd| json!([{"do": "write", "path": cwd.join("a.txt"), "content": AFTER}]),
    );
    let a = h.path("a.txt");
    h.docs.open.insert(a.clone(), BEFORE.into());
    h.turn();
    assert_eq!(h.docs.open[&a], AFTER);
    h
}

#[test]
fn undo_after_the_user_typed_elsewhere_keeps_their_typing_and_saves_nothing() {
    let mut h = agent_changed_an_open_file();
    let a = typed_in_the_editor(&mut h, "four", "four!");
    h.session
        .review_decision(ReviewDecision::UndoFile(a.clone()), &mut h.docs)
        .expect("undo is not refused");
    assert_eq!(
        h.docs.open[&a], "one\ntwo\nthree\nfour!\nfive\nsix\nseven\n",
        "the agent's hunks are gone, the user's typing is not"
    );
    assert_eq!(h.read("a.txt"), AFTER, "the document was not saved");
    assert!(h.session.review().is_empty());
}

#[test]
fn undoing_one_hunk_finds_it_again_after_the_user_typed_before_it() {
    let mut h = agent_changed_an_open_file();
    // The user's line comes between the hunks: the agent's hunk 1 is still hunk 1 of the
    // agent's change, and lands at its new place in the live text.
    let a = typed_in_the_editor(&mut h, "three", "three, typed\nand more");
    h.session
        .review_decision(ReviewDecision::UndoHunk(a.clone(), 1), &mut h.docs)
        .expect("undo");
    assert_eq!(
        h.docs.open[&a],
        "ONE\ntwo\nthree, typed\nand more\nfour\nfive\nsix\nseven\n"
    );
    assert_eq!(h.read("a.txt"), AFTER, "not saved");
    // The other hunk is still the agent's to decide.
    assert_eq!(
        h.session.review().file(&a).map(|f| f.hunks().len()),
        Some(1)
    );
    h.session
        .review_decision(ReviewDecision::UndoHunk(a.clone(), 0), &mut h.docs)
        .expect("undo");
    assert_eq!(
        h.docs.open[&a],
        "one\ntwo\nthree, typed\nand more\nfour\nfive\nsix\nseven\n"
    );
}

#[test]
fn typing_inside_the_agents_hunk_goes_back_with_it() {
    let mut h = agent_changed_an_open_file();
    let a = typed_in_the_editor(&mut h, "ONE", "ONE and mine");
    h.session
        .review_decision(ReviewDecision::UndoFile(a.clone()), &mut h.docs)
        .expect("undo");
    assert_eq!(h.docs.open[&a], BEFORE);
    assert_eq!(h.read("a.txt"), AFTER, "not saved");
}

#[test]
fn undo_all_with_one_typed_edit_between_two_hunks_is_an_error_not_a_guess() {
    let mut h = Harness::new(
        &[("a.txt", "a\nx\nb\n")],
        |cwd| json!([{"do": "write", "path": cwd.join("a.txt"), "content": "A\nx\nB\n"}]),
    );
    let a = h.path("a.txt");
    h.docs.open.insert(a.clone(), "a\nx\nb\n".into());
    h.turn();
    // One typed region that spans the line between the hunks and both of their lines.
    h.docs.open.insert(a.clone(), "mine\n".into());
    h.docs.dirty.push(a.clone());
    let err = h
        .session
        .review_decision(ReviewDecision::UndoFile(a.clone()), &mut h.docs)
        .expect_err("cannot be placed");
    assert!(err.contains("edited since"), "{err}");
    assert_eq!(h.docs.open[&a], "mine\n", "untouched");
    assert!(h.session.review().file(&a).is_some(), "still to be decided");
}

#[test]
fn an_undo_of_a_clean_open_file_is_saved() {
    let mut h = agent_changed_an_open_file();
    let a = h.path("a.txt");
    h.session
        .review_decision(ReviewDecision::UndoFile(a.clone()), &mut h.docs)
        .expect("undo");
    assert_eq!(h.docs.open[&a], BEFORE);
    assert_eq!(h.read("a.txt"), BEFORE, "every edit was the agent's: saved");
}

/// A file moved in the app (the shell tells the session) is reviewed at its new path.
#[test]
fn undo_follows_a_file_the_user_moved_in_the_app() {
    let mut h = Harness::new(
        &[("a.txt", BEFORE)],
        |cwd| json!([{"do": "write", "path": cwd.join("a.txt"), "content": AFTER}]),
    );
    h.turn();
    let (a, moved) = (h.path("a.txt"), h.path("moved.txt"));
    fs::rename(&a, &moved).expect("rename");
    h.session.path_moved(&a, &moved);
    assert!(h.session.review().file(&a).is_none());
    assert!(h.session.review().file(&moved).is_some());
    h.session
        .review_decision(ReviewDecision::UndoAll, &mut h.docs)
        .expect("undo");
    assert_eq!(fs::read_to_string(&moved).expect("read"), BEFORE);
    assert!(!a.exists(), "the old name is not recreated");
}

/// X1 re-review M-C: the review is keyed by canonical paths, while the Explorer moves paths as
/// the user sees them. A workspace opened through a symlink still follows the move.
#[test]
fn undo_follows_a_move_made_through_a_symlinked_workspace() {
    let mut h = Harness::new(
        &[("a.txt", BEFORE)],
        |cwd| json!([{"do": "write", "path": cwd.join("a.txt"), "content": AFTER}]),
    );
    h.turn();
    let links = tempfile::tempdir().expect("tempdir");
    let link = links.path().join("project");
    std::os::unix::fs::symlink(&h.cwd, &link).expect("symlink");
    let (seen_from, seen_to) = (link.join("a.txt"), link.join("moved.txt"));
    fs::rename(h.path("a.txt"), h.path("moved.txt")).expect("rename");
    h.session.path_moved(&seen_from, &seen_to);
    h.session
        .review_decision(ReviewDecision::UndoAll, &mut h.docs)
        .expect("undo");
    assert_eq!(h.read("moved.txt"), BEFORE, "the moved file is reverted");
    assert!(!h.path("a.txt").exists(), "the old name is not recreated");
}

#[test]
fn undo_follows_a_folder_the_user_moved_in_the_app() {
    let mut h = Harness::new(
        &[],
        |cwd| json!([{"do": "write", "path": cwd.join("d/a.txt"), "content": "new\n"}]),
    );
    fs::create_dir(h.path("d")).expect("dir");
    h.turn();
    let (d, e) = (h.path("d"), h.path("e"));
    fs::rename(&d, &e).expect("rename");
    h.session.path_moved(&d, &e);
    h.session
        .review_decision(ReviewDecision::UndoAll, &mut h.docs)
        .expect("undo");
    assert!(
        !e.join("a.txt").exists(),
        "the file the agent created is gone"
    );
    assert!(!d.exists());
}

/// X1-M4: a file moved outside the app (the session is not told) is not recreated at its old
/// name by Undo, nor taken for a file the agent deleted.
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

/// A file the agent deleted while it stayed open, clean, in the editor: the editor still
/// holds `BEFORE`, but on disk the file is gone and the review entry's `current` is `None`.
fn deleted_open_clean(h: &mut Harness, name: &str) -> PathBuf {
    let p = h.path(name);
    fs::write(&p, BEFORE).unwrap();
    h.docs.open.insert(p.clone(), BEFORE.to_string());
    fs::remove_file(&p).unwrap();
    h.session
        .review_mut()
        .record(p.clone(), Some(BEFORE.to_string()), None);
    p
}

#[test]
fn undo_file_restores_a_deleted_file_still_open_clean() {
    let mut h = Harness::new(&[], |_| json!([]));
    let a = deleted_open_clean(&mut h, "a.txt");
    assert!(!a.exists() && h.docs.open.contains_key(&a));

    let changed = h
        .session
        .review_decision(ReviewDecision::UndoFile(a.clone()), &mut h.docs)
        .expect("undo restores the deleted file");
    assert_eq!(changed, std::slice::from_ref(&a));
    assert_eq!(h.read("a.txt"), BEFORE, "the file is back on disk");
    assert!(
        h.session.review().file(&a).is_none(),
        "the entry is settled"
    );
}

#[test]
fn undo_all_restores_a_deleted_file_still_open_clean() {
    let mut h = Harness::new(&[("b.txt", BEFORE)], |_| json!([]));
    let _a = deleted_open_clean(&mut h, "a.txt");
    let b = h.path("b.txt");
    fs::write(&b, AFTER).unwrap();
    h.session
        .review_mut()
        .record(b.clone(), Some(BEFORE.to_string()), Some(AFTER.to_string()));

    h.session
        .review_decision(ReviewDecision::UndoAll, &mut h.docs)
        .expect("undo all restores");
    assert_eq!(h.read("a.txt"), BEFORE);
    assert_eq!(h.read("b.txt"), BEFORE);
    assert!(h.session.review().is_empty(), "every entry settled");
}

#[test]
fn keep_and_hunk_decisions_on_a_deleted_open_clean_file_match_disk() {
    let mut h = Harness::new(&[], |_| json!([]));
    let keep = deleted_open_clean(&mut h, "keep.txt");
    h.session
        .review_decision(ReviewDecision::KeepFile(keep.clone()), &mut h.docs)
        .expect("keep file");
    assert!(!keep.exists(), "keeping a deletion leaves it deleted");
    assert!(h.session.review().file(&keep).is_none());

    let undo_hunk = deleted_open_clean(&mut h, "hunk.txt");
    h.session
        .review_decision(ReviewDecision::UndoHunk(undo_hunk.clone(), 0), &mut h.docs)
        .expect("undo hunk on a deletion restores it");
    assert_eq!(h.read("hunk.txt"), BEFORE);
    assert!(h.session.review().file(&undo_hunk).is_none());

    let keep_hunk = deleted_open_clean(&mut h, "keep_hunk.txt");
    h.session
        .review_decision(ReviewDecision::KeepHunk(keep_hunk.clone(), 0), &mut h.docs)
        .expect("keep hunk on a deletion");
    assert!(!keep_hunk.exists());
    assert!(h.session.review().file(&keep_hunk).is_none());
}

#[test]
fn a_failed_undo_of_a_deleted_open_clean_file_keeps_its_entry() {
    use std::os::unix::fs::PermissionsExt;
    let mut h = Harness::new(&[], |_| json!([]));
    let a = deleted_open_clean(&mut h, "a.txt");
    fs::set_permissions(&h.cwd, fs::Permissions::from_mode(0o555)).expect("chmod");
    let result = h
        .session
        .review_decision(ReviewDecision::UndoFile(a.clone()), &mut h.docs);
    fs::set_permissions(&h.cwd, fs::Permissions::from_mode(0o755)).expect("chmod");
    result.expect_err("a restore into an unwritable folder fails");
    let entry = h
        .session
        .review()
        .file(&a)
        .expect("failed undo leaves the entry in the review set");
    assert_eq!(entry.baseline.as_deref(), Some(BEFORE));
    assert_eq!(entry.current.as_deref(), None);
    assert!(!a.exists());

    h.session
        .review_decision(ReviewDecision::KeepFile(a.clone()), &mut h.docs)
        .expect("the user can still keep it");
    assert!(h.session.review().file(&a).is_none());
}
