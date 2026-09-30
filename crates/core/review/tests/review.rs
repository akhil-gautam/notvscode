use nv_review::{FileReview, ReviewAction, ReviewSet, edits_between, hunks};
use nv_text::TextEdit;
use proptest::prelude::*;
use std::path::{Path, PathBuf};

const OLD: &str = "fn main() {\n    let a = 1;\n    let b = 2;\n    println!(\"{a}\");\n}\n";
const NEW: &str = "// entry\nfn main() {\n    let a = 1;\n    println!(\"{a} {b}\");\n}\n";

fn apply(text: &str, edits: &[TextEdit]) -> String {
    let mut out = text.to_string();
    let mut sorted = edits.to_vec();
    sorted.sort_by_key(|e| std::cmp::Reverse(e.range.start));
    for e in sorted {
        out.replace_range(e.range.clone(), &e.new_text);
    }
    out
}

fn file(old: Option<&str>, new: Option<&str>) -> FileReview {
    FileReview {
        path: PathBuf::from("/w/main.rs"),
        baseline: old.map(str::to_string),
        current: new.map(str::to_string),
        opaque: None,
    }
}

#[test]
fn hunks_are_line_regions_with_byte_ranges() {
    let h = hunks(OLD, NEW);
    assert_eq!(h.len(), 2, "{h:#?}");
    assert_eq!(
        (h[0].old_lines.clone(), h[0].new_lines.clone()),
        (0..0, 0..1)
    );
    assert_eq!(h[0].added(NEW), "// entry\n");
    assert_eq!(
        h[1].removed(OLD),
        "    let b = 2;\n    println!(\"{a}\");\n"
    );
    assert_eq!(h[1].added(NEW), "    println!(\"{a} {b}\");\n");
    assert!(hunks(OLD, OLD).is_empty());
    assert_eq!(file(Some(OLD), Some(NEW)).stats(), (2, 2));
}

#[test]
fn a_missing_final_newline_is_a_change() {
    let h = hunks("a\nb", "a\nb\n");
    assert_eq!(h.len(), 1);
    assert_eq!((h[0].removed("a\nb"), h[0].added("a\nb\n")), ("b", "b\n"));
}

#[test]
fn keeping_a_hunk_moves_the_baseline() {
    let mut f = file(Some(OLD), Some(NEW));
    assert!(f.keep(0));
    assert_eq!(f.hunks().len(), 1);
    assert!(
        f.baseline
            .as_deref()
            .is_some_and(|b| b.starts_with("// entry\n"))
    );
    assert_eq!(
        f.current.as_deref(),
        Some(NEW),
        "keeping never touches the file"
    );
    assert!(f.keep(0));
    assert!(f.is_settled());
    assert!(!f.keep(0));
}

#[test]
fn undoing_a_hunk_edits_the_current_text() {
    let mut f = file(Some(OLD), Some(NEW));
    let Some(ReviewAction::Edit { path, edits }) = f.undo(1) else {
        panic!("expected an edit")
    };
    assert_eq!(path, Path::new("/w/main.rs"));
    let reverted = apply(NEW, &edits);
    assert_eq!(f.current.as_deref(), Some(reverted.as_str()));
    assert_eq!(reverted, format!("// entry\n{OLD}"));
    let Some(ReviewAction::Edit { edits, .. }) = f.undo(0) else {
        panic!("expected an edit")
    };
    assert_eq!(apply(&reverted, &edits), OLD);
    assert!(f.is_settled());
}

#[test]
fn created_and_deleted_files_undo_as_a_whole() {
    let mut created = file(None, Some("new file\n"));
    assert!(created.created());
    assert_eq!(created.stats(), (1, 0));
    assert_eq!(
        created.undo(0),
        Some(ReviewAction::Delete {
            path: "/w/main.rs".into()
        })
    );
    assert!(created.is_settled());
    let mut deleted = file(Some(OLD), None);
    assert!(deleted.deleted());
    assert_eq!(
        deleted.undo_all(),
        Some(ReviewAction::Restore {
            path: "/w/main.rs".into(),
            text: OLD.into()
        })
    );
    let mut deleted = file(Some(OLD), None);
    assert!(deleted.keep(0));
    assert!(deleted.is_settled() && deleted.baseline.is_none());
    let mut created = file(None, Some("x\n"));
    created.keep_all();
    assert!(created.is_settled());
}

#[test]
fn the_working_set_keeps_the_first_baseline() {
    let mut set = ReviewSet::default();
    let p = PathBuf::from("/w/main.rs");
    set.record(p.clone(), Some(OLD.into()), Some(NEW.into()));
    set.record(p.clone(), Some(NEW.into()), Some(format!("{NEW}// more\n")));
    let f = set.file(&p).expect("file");
    assert_eq!(f.baseline.as_deref(), Some(OLD));
    assert_eq!(f.hunks().len(), 3);
    set.record("/w/same.rs".into(), Some("x".into()), Some("x".into()));
    assert_eq!(
        set.files.len(),
        1,
        "an edit that changed nothing is not reviewed"
    );
    set.sync_current(&p, Some(OLD.into()));
    assert!(set.is_empty(), "the user reverted by hand");
}

#[test]
fn working_set_decisions() {
    let mut set = ReviewSet::default();
    set.record("/w/a.rs".into(), Some(OLD.into()), Some(NEW.into()));
    set.record("/w/b.rs".into(), None, Some("b\n".into()));
    set.record("/w/c.rs".into(), Some("c\n".into()), None);
    assert!(set.keep_hunk(Path::new("/w/a.rs"), 0));
    assert!(set.undo_hunk(Path::new("/w/a.rs"), 0).is_some());
    assert!(
        set.file(Path::new("/w/a.rs")).is_none(),
        "every hunk decided"
    );
    set.keep_file(Path::new("/w/b.rs"));
    assert_eq!(set.pending().count(), 1);
    let actions = set.undo_all();
    assert_eq!(
        actions,
        [ReviewAction::Restore {
            path: "/w/c.rs".into(),
            text: "c\n".into()
        }]
    );
    assert!(set.is_empty());
    set.record("/w/a.rs".into(), Some(OLD.into()), Some(NEW.into()));
    set.keep_all();
    assert!(set.is_empty());
    assert_eq!(set.undo_hunk(Path::new("/w/none.rs"), 0), None);
}

fn lines() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop::sample::select(vec!["a\n", "b\n", "c\n", "ü\n", "d", "\n"]),
        0..12,
    )
    .prop_map(|v| v.concat())
}

#[test]
fn a_change_that_is_not_text_undoes_to_the_exact_bytes() {
    let mut set = ReviewSet::default();
    let p = PathBuf::from("/w/latin1.txt");
    set.record_bytes(
        p.clone(),
        Some(b"caf\xe9\n".to_vec()),
        Some(b"cafe\n".to_vec()),
    );
    let f = set.file(&p).expect("reviewed");
    assert!(f.is_opaque() && f.hunks().is_empty() && !f.created() && !f.deleted());
    assert_eq!(f.stats(), (0, 0));
    // A later text change keeps the original bytes as the baseline.
    set.record(p.clone(), Some("cafe\n".into()), Some("cafe!\n".into()));
    assert_eq!(
        set.undo_hunk(&p, 0),
        Some(ReviewAction::RestoreBytes {
            path: p.clone(),
            bytes: b"caf\xe9\n".to_vec(),
        })
    );
    assert!(set.is_empty());

    set.record_bytes(p.clone(), None, Some(vec![0xff]));
    assert!(set.file(&p).is_some_and(|f| f.created()));
    set.sync_current(&p, None);
    assert_eq!(set.undo_all(), [ReviewAction::Delete { path: p.clone() }]);

    // Text first, then the agent writes bytes that are not UTF-8.
    set.record_bytes(p.clone(), Some(b"a\n".to_vec()), Some(b"b\n".to_vec()));
    set.record_bytes(p.clone(), Some(b"b\n".to_vec()), Some(vec![0xfe]));
    assert_eq!(
        set.undo_file(&p),
        Some(ReviewAction::RestoreBytes {
            path: p.clone(),
            bytes: b"a\n".to_vec(),
        })
    );
    set.record_bytes(p.clone(), Some(vec![0xfe]), Some(vec![0xfe]));
    assert!(set.is_empty(), "no change, nothing to review");
}

proptest! {
    #[test]
    fn minimal_edits_turn_old_into_new(old in lines(), new in lines()) {
        prop_assert_eq!(apply(&old, &edits_between(&old, &new)), new);
    }

    /// Whatever is kept or undone, in whatever order, the emitted edits track the file and
    /// every decision shrinks what is left to review (the hunks are re-diffed, so their count
    /// may not drop, but the changed lines do).
    #[test]
    fn decisions_track_the_document(old in lines(), new in lines(), picks in prop::collection::vec((any::<bool>(), 0usize..4), 0..12)) {
        let mut f = file(Some(&old), Some(&new));
        let mut doc = new.clone();
        for (keep, i) in picks {
            let n = f.hunks().len();
            if n == 0 { break; }
            let (added, removed) = f.stats();
            let i = i % n;
            if keep {
                prop_assert!(f.keep(i));
            } else {
                match f.undo(i) {
                    Some(ReviewAction::Edit { edits, .. }) => doc = apply(&doc, &edits),
                    other => prop_assert!(false, "{other:?}"),
                }
            }
            prop_assert_eq!(f.current.as_deref(), Some(doc.as_str()));
            let (a, r) = f.stats();
            prop_assert!(a + r < added + removed || f.is_settled());
        }
        if let Some(ReviewAction::Edit { edits, .. }) = f.undo_all() {
            doc = apply(&doc, &edits);
        }
        prop_assert_eq!(f.baseline.as_deref(), Some(doc.as_str()));
        prop_assert!(f.is_settled());
    }
}
