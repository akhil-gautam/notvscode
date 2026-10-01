//! Workspace edits as VS Code's bulk edit applies them.
#![allow(clippy::mutable_key_type)]
mod support;

use gpui::TestAppContext;
use nv_lsp::lsp::{
    CreateFile, DocumentChangeOperation, DocumentChanges, OneOf,
    OptionalVersionedTextDocumentIdentifier, Position, Range, RenameFile, ResourceOp,
    TextDocumentEdit, TextEdit, WorkspaceEdit,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use support::Harness;
use support::fake::{apply_edit, ready, setup, until};

fn insert(text: &str) -> TextEdit {
    let at = Position::new(0, 0);
    TextEdit::new(Range::new(at, at), text.into())
}

fn changes(files: Vec<(&Path, Vec<TextEdit>)>) -> WorkspaceEdit {
    let mut map = HashMap::new();
    for (path, edits) in files {
        map.insert(nv_lsp::path_to_uri(path), edits);
    }
    WorkspaceEdit {
        changes: Some(map),
        ..Default::default()
    }
}

fn edit_of(path: &Path, text: &str) -> DocumentChangeOperation {
    DocumentChangeOperation::Edit(TextDocumentEdit {
        text_document: OptionalVersionedTextDocumentIdentifier {
            uri: nv_lsp::path_to_uri(path),
            version: None,
        },
        edits: vec![OneOf::Left(insert(text))],
    })
}

fn rename_op(from: &Path, to: &Path) -> DocumentChangeOperation {
    DocumentChangeOperation::Op(ResourceOp::Rename(RenameFile {
        old_uri: nv_lsp::path_to_uri(from),
        new_uri: nv_lsp::path_to_uri(to),
        options: None,
        annotation_id: None,
    }))
}

fn operations(ops: Vec<DocumentChangeOperation>) -> WorkspaceEdit {
    WorkspaceEdit {
        document_changes: Some(DocumentChanges::Operations(ops)),
        ..Default::default()
    }
}

fn text_of(h: &Harness, cx: &mut TestAppContext, path: &Path) -> Option<String> {
    h.window
        .update(cx, |wb, _, cx| {
            let id = wb.doc_for_any_path(path)?;
            Some(wb.doc(id)?.view.read(cx).editor().text())
        })
        .unwrap()
}

fn dirty(h: &Harness, cx: &mut TestAppContext, path: &Path) -> bool {
    h.window
        .update(cx, |wb, _, cx| {
            let id = wb.doc_for_any_path(path).expect("a document");
            wb.doc(id).unwrap().is_dirty(cx)
        })
        .unwrap()
}

#[gpui::test]
fn a_twelve_file_edit_where_the_seventh_is_invalid_changes_nothing(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let files: Vec<PathBuf> = (0..12)
        .map(|i| h.file(&format!("f{i}.rs"), &format!("file {i}\n")))
        .collect();
    // Half of them are open.
    for f in files.iter().step_by(2) {
        h.open(cx, f);
    }
    ready(&h, cx);
    let overlapping = vec![
        TextEdit::new(
            Range::new(Position::new(0, 0), Position::new(0, 4)),
            "A".into(),
        ),
        TextEdit::new(
            Range::new(Position::new(0, 2), Position::new(0, 6)),
            "B".into(),
        ),
    ];
    let edit = changes(
        files
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let edits = if i == 6 {
                    overlapping.clone()
                } else {
                    vec![insert("// ")]
                };
                (f.as_path(), edits)
            })
            .collect(),
    );
    let reason = apply_edit(&h, cx, &edit).expect_err("the seventh file refuses its edits");
    assert!(reason.contains("f6.rs"), "{reason}");
    for (i, f) in files.iter().enumerate() {
        // Documents opened to look at the file are clean and as they were.
        if let Some(text) = text_of(&h, cx, f) {
            assert_eq!(text, format!("file {i}\n"), "file {i}");
            assert!(!dirty(&h, cx, f), "file {i} is clean");
        }
        assert_eq!(
            std::fs::read_to_string(f).unwrap(),
            format!("file {i}\n"),
            "file {i} on disk"
        );
    }
    assert!(!h.edited(cx));
}

#[gpui::test]
fn a_rename_over_unopened_files_leaves_them_dirty_and_disk_unchanged(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let files: Vec<PathBuf> = (0..5)
        .map(|i| h.file(&format!("f{i}.rs"), &format!("old {i}\n")))
        .collect();
    h.open(cx, &files[0]);
    ready(&h, cx);
    let edit = changes(
        files
            .iter()
            .map(|f| (f.as_path(), vec![insert("new ")]))
            .collect(),
    );
    assert_eq!(apply_edit(&h, cx, &edit), Ok(()));
    for (i, f) in files.iter().enumerate() {
        assert_eq!(
            text_of(&h, cx, f),
            Some(format!("new old {i}\n")),
            "file {i}"
        );
        assert!(dirty(&h, cx, f), "file {i} is dirty");
        assert_eq!(std::fs::read_to_string(f).unwrap(), format!("old {i}\n"));
    }
    assert_eq!(h.tabs(cx), 5);
    assert!(h.edited(cx));
    // The user is still in the file they were in.
    assert_eq!(h.text(cx), "new old 0\n");
}

#[gpui::test]
fn an_edit_for_a_document_still_loading_waits_for_the_text(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "original\n");
    let edit = changes(vec![(p.as_path(), vec![insert("X")])]);
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    h.window
        .update(cx, |wb, window, cx| {
            // The document exists but its text has not arrived.
            wb.open_path(p.clone(), window, cx);
            assert!(wb.active_document().unwrap().loading);
            wb.apply_workspace_edit(
                &edit,
                Box::new(move |_, result, _, _| *out.borrow_mut() = Some(result)),
                window,
                cx,
            );
        })
        .unwrap();
    until(cx, "the edit", |_| slot.borrow().is_some());
    assert_eq!(slot.borrow().clone(), Some(Ok(())));
    assert_eq!(h.text(cx), "Xoriginal\n");
}

#[gpui::test]
fn file_operations_run_in_order_between_the_text_edits(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let old = h.file("old.rs", "body\n");
    let created = h.dir.join("made.rs");
    let renamed = h.dir.join("moved.rs");
    h.open(cx, &old);
    ready(&h, cx);
    let edit = operations(vec![
        edit_of(&old, "before "),
        DocumentChangeOperation::Op(ResourceOp::Create(CreateFile {
            uri: nv_lsp::path_to_uri(&created),
            options: None,
            annotation_id: None,
        })),
        edit_of(&created, "fresh\n"),
        rename_op(&old, &renamed),
        edit_of(&renamed, "after "),
    ]);
    assert_eq!(apply_edit(&h, cx, &edit), Ok(()));
    // The open document followed the rename and has both edits; the created file is a
    // dirty document that is empty on disk.
    assert!(!old.exists());
    assert_eq!(std::fs::read_to_string(&renamed).unwrap(), "body\n");
    assert_eq!(
        text_of(&h, cx, &renamed).as_deref(),
        Some("after before body\n")
    );
    assert_eq!(std::fs::read_to_string(&created).unwrap(), "");
    assert_eq!(text_of(&h, cx, &created).as_deref(), Some("fresh\n"));
    assert!(dirty(&h, cx, &created));
}

#[gpui::test]
fn a_rename_onto_an_existing_file_is_refused_before_anything_changes(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "a\n");
    let b = h.file("b.rs", "b\n");
    h.open(cx, &a);
    ready(&h, cx);
    let edit = operations(vec![edit_of(&a, "X"), rename_op(&a, &b)]);
    let reason = apply_edit(&h, cx, &edit).expect_err("the target exists");
    assert!(reason.contains("already exists"), "{reason}");
    assert_eq!(h.text(cx), "a\n");
    assert!(a.exists());
}

/// Two edits over the same text: the file refuses them.
fn overlapping_edit_of(path: &Path) -> DocumentChangeOperation {
    let first = TextEdit::new(
        Range::new(Position::new(0, 0), Position::new(0, 2)),
        "A".into(),
    );
    let second = TextEdit::new(
        Range::new(Position::new(0, 1), Position::new(0, 3)),
        "B".into(),
    );
    DocumentChangeOperation::Edit(TextDocumentEdit {
        text_document: OptionalVersionedTextDocumentIdentifier {
            uri: nv_lsp::path_to_uri(path),
            version: None,
        },
        edits: vec![OneOf::Left(first), OneOf::Left(second)],
    })
}

fn has_document(h: &Harness, cx: &mut TestAppContext, path: &Path) -> bool {
    h.window
        .update(cx, |wb, _, _| wb.doc_for_any_path(path).is_some())
        .unwrap()
}

/// The edits of a file an operation of the same edit moved are checked up front too: when
/// they are refused, the earlier edits and the rename itself do not happen.
#[gpui::test]
fn bad_edits_to_a_renamed_file_change_nothing(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "abcdef\n");
    let b = h.dir.join("b.rs");
    let c = h.file("c.rs", "c\n");
    h.open(cx, &a);
    ready(&h, cx);
    let edit = operations(vec![
        edit_of(&c, "X"),
        edit_of(&a, "Y"),
        rename_op(&a, &b),
        overlapping_edit_of(&b),
    ]);
    let reason = apply_edit(&h, cx, &edit).expect_err("the renamed file refuses its edits");
    assert!(reason.contains("overlapping"), "{reason}");
    assert!(a.exists() && !b.exists(), "no rename");
    assert_eq!(h.text(cx), "abcdef\n", "the open document is as it was");
    assert!(
        !has_document(&h, cx, &c),
        "the file only looked at is closed"
    );
    assert_eq!(std::fs::read_to_string(&c).unwrap(), "c\n");
}

/// The text a created file will have when its later edits come is known up front.
#[gpui::test]
fn bad_edits_to_a_created_then_moved_file_create_nothing(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "a\n");
    let made = h.dir.join("made.rs");
    let moved = h.dir.join("moved.rs");
    h.open(cx, &a);
    ready(&h, cx);
    let edit = operations(vec![
        DocumentChangeOperation::Op(ResourceOp::Create(CreateFile {
            uri: nv_lsp::path_to_uri(&made),
            options: None,
            annotation_id: None,
        })),
        edit_of(&made, "hello"),
        rename_op(&made, &moved),
        overlapping_edit_of(&moved),
    ]);
    let reason = apply_edit(&h, cx, &edit).expect_err("the moved file refuses its edits");
    assert!(reason.contains("overlapping"), "{reason}");
    assert!(!made.exists() && !moved.exists());
}

/// A document that changed since the server looked (the user typed while files loaded)
/// refuses the whole edit; files opened to apply it are closed again.
#[gpui::test]
fn a_stale_version_fails_the_whole_edit_and_closes_the_tabs_it_opened(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "a\n");
    let others: Vec<PathBuf> = (0..3)
        .map(|i| h.file(&format!("o{i}.rs"), &format!("o{i}\n")))
        .collect();
    h.open(cx, &a);
    ready(&h, cx);
    let stale = DocumentChangeOperation::Edit(TextDocumentEdit {
        text_document: OptionalVersionedTextDocumentIdentifier {
            uri: nv_lsp::path_to_uri(&a),
            version: Some(999),
        },
        edits: vec![OneOf::Left(insert("Z"))],
    });
    let mut ops: Vec<_> = others.iter().map(|o| edit_of(o, "X")).collect();
    ops.push(stale);
    let reason = apply_edit(&h, cx, &operations(ops)).expect_err("a changed in the meantime");
    assert!(reason.contains("changed in the meantime"), "{reason}");
    assert_eq!(h.text(cx), "a\n");
    for o in &others {
        assert!(!has_document(&h, cx, o), "{} was closed", o.display());
    }
    assert_eq!(h.tabs(cx), 1);
}

/// One undo per document takes a workspace edit back, background-opened files included.
#[gpui::test]
fn undoing_a_workspace_edit_restores_every_document(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let files: Vec<PathBuf> = (0..3)
        .map(|i| h.file(&format!("f{i}.rs"), &format!("f{i}\n")))
        .collect();
    h.open(cx, &files[0]);
    ready(&h, cx);
    let edit = changes(
        files
            .iter()
            .map(|f| (f.as_path(), vec![insert("// ")]))
            .collect(),
    );
    assert_eq!(apply_edit(&h, cx, &edit), Ok(()));
    for f in &files {
        assert!(dirty(&h, cx, f));
    }
    for f in &files {
        h.window
            .update(cx, |wb, _, cx| {
                let id = wb.doc_for_any_path(f).unwrap();
                let view = wb.doc(id).unwrap().view.clone();
                view.update(cx, |v, cx| {
                    v.update_editor(cx, |e| e.run("undo", &nv_command::Args::none()).unwrap())
                });
            })
            .unwrap();
    }
    for (i, f) in files.iter().enumerate() {
        assert_eq!(text_of(&h, cx, f), Some(format!("f{i}\n")));
        assert!(!dirty(&h, cx, f), "file {i} is clean again");
    }
}

/// Opening a file for an edit while an Explorer move is carrying it (or a folder above it)
/// away would make a document at the old name, which the move never repoints and a save
/// would write back: the edit is refused, nothing changes, and it applies once the move is
/// over (as Replace All skips such a file).
#[gpui::test]
fn a_text_edit_of_a_file_in_the_middle_of_a_move_is_refused(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let dir = h.dir.join("dir");
    std::fs::create_dir(&dir).unwrap();
    let moving = dir.join("m.rs");
    std::fs::write(&moving, "m\n").unwrap();
    let other = h.file("o.rs", "o\n");
    h.open(cx, &other);
    ready(&h, cx);
    let key = dir.canonicalize().unwrap();
    let before = h
        .window
        .update(cx, |wb, _, _| wb.begin_move_for_test(&dir, &key))
        .unwrap();
    // The move has not happened: the old path is still what the edit names. One edit names
    // an open file as well, and that one must not be applied either (all or nothing).
    let edit = changes(vec![
        (other.as_path(), vec![insert("X")]),
        (moving.as_path(), vec![insert("Y")]),
    ]);
    let reason = apply_edit(&h, cx, &edit).expect_err("m.rs is being moved");
    assert!(reason.contains("being moved"), "{reason}");
    assert!(
        !has_document(&h, cx, &moving),
        "no document at the old path"
    );
    assert_eq!(text_of(&h, cx, &other), Some("o\n".into()));
    assert_eq!(std::fs::read_to_string(&moving).unwrap(), "m\n");
    h.window
        .update(cx, |wb, window, cx| {
            wb.end_move_for_test(&dir, &before, window, cx)
        })
        .unwrap();
    assert_eq!(apply_edit(&h, cx, &edit), Ok(()));
    assert_eq!(text_of(&h, cx, &moving), Some("Ym\n".into()));
    assert_eq!(text_of(&h, cx, &other), Some("Xo\n".into()));
}

/// A file that is open follows the move, so a text edit to it in the middle of one is kept
/// in its document, which ends up at the new path; the old path is not written.
#[gpui::test]
fn a_text_edit_of_an_open_file_in_the_middle_of_a_move_follows_the_file(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "a\n");
    let b = h.dir.join("b.rs");
    h.open(cx, &a);
    ready(&h, cx);
    let key = a.canonicalize().unwrap();
    let before = h
        .window
        .update(cx, |wb, _, _| wb.begin_move_for_test(&a, &key))
        .unwrap();
    assert_eq!(
        apply_edit(&h, cx, &changes(vec![(&a, vec![insert("Z")])])),
        Ok(())
    );
    std::fs::rename(&a, &b).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.repoint_documents_for_test(&a, &key, &b, &before, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(text_of(&h, cx, &b), Some("Za\n".into()));
    assert!(!has_document(&h, cx, &a));
    assert!(!a.exists(), "nothing was written back to the old name");
}
