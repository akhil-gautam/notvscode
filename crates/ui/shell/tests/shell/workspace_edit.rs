//! Workspace edits as VS Code's bulk edit applies them.
#![allow(clippy::mutable_key_type)]
use crate::support;

use gpui::TestAppContext;
use nv_lsp::lsp::{
    CreateFile, DeleteFile, DeleteFileOptions, DocumentChangeOperation, DocumentChanges, OneOf,
    OptionalVersionedTextDocumentIdentifier, Position, Range, RenameFile, ResourceOp,
    TextDocumentEdit, TextEdit, WorkspaceEdit,
};
use nv_shell::hot_exit::install_backups;
use nv_workspace::backup::{BackupKey, BackupStore};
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
            Some(wb.doc(id)?.primary_view().read(cx).editor().text())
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
                let view = wb.doc(id).unwrap().primary_view().clone();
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

/// X1-M5: a server's rename over a file that has a document closes the replaced file's
/// document (one document per file), as Explorer's drop-Replace does; one with unsaved
/// changes is not replaced.
#[gpui::test]
fn a_rename_over_an_open_file_closes_the_replaced_document(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "a\n");
    let b = h.file("b.rs", "b\n");
    h.open(cx, &b);
    h.open(cx, &a);
    ready(&h, cx);
    assert_eq!(h.tabs(cx), 2);
    let overwrite = DocumentChangeOperation::Op(ResourceOp::Rename(RenameFile {
        old_uri: nv_lsp::path_to_uri(&a),
        new_uri: nv_lsp::path_to_uri(&b),
        options: Some(nv_lsp::lsp::RenameFileOptions {
            overwrite: Some(true),
            ignore_if_exists: None,
        }),
        annotation_id: None,
    }));
    // Unsaved changes in the replaced file's document: it is not replaced.
    h.open(cx, &b);
    cx.simulate_input(h.any, "typed ");
    let reason = apply_edit(&h, cx, &operations(vec![overwrite.clone()])).expect_err("dirty");
    assert!(reason.contains("unsaved changes"), "{reason}");
    assert!(a.exists());
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert_eq!(apply_edit(&h, cx, &operations(vec![overwrite])), Ok(()));
    assert!(!a.exists());
    assert_eq!(h.tabs(cx), 1, "one document for the one file");
    assert_eq!(text_of(&h, cx, &b).as_deref(), Some("a\n"));
}

/// The carried edit of step 4 (INT-7 C2): a move that starts while the edit waits for a file
/// to load (the load is held by hand) still refuses a file nobody had open, whole.
#[gpui::test]
fn a_move_that_starts_while_the_edit_waits_for_a_load_refuses_the_file(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let open = h.file("o.rs", "o\n");
    h.open(cx, &open);
    ready(&h, cx);
    let id = h
        .window
        .update(cx, |wb, _, _| wb.active_document().unwrap().id)
        .unwrap();
    let created = h.dir.join("made.rs");
    let edit = operations(vec![
        edit_of(&open, "X"),
        DocumentChangeOperation::Op(ResourceOp::Create(CreateFile {
            uri: nv_lsp::path_to_uri(&created),
            options: None,
            annotation_id: None,
        })),
        edit_of(&created, "fresh\n"),
    ]);
    // The text of `o.rs` has not arrived: the edit waits for it.
    h.window
        .update(cx, |wb, _, _| wb.hold_load_for_test(id, true))
        .unwrap();
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    h.window
        .update(cx, |wb, window, cx| {
            wb.apply_workspace_edit(
                &edit,
                Box::new(move |_, result, _, _| *out.borrow_mut() = Some(result)),
                window,
                cx,
            )
        })
        .unwrap();
    cx.run_until_parked();
    assert!(slot.borrow().is_none(), "still waiting for the load");
    // The move of the created file starts now, in the middle of the wait.
    let key = created.clone();
    h.window
        .update(cx, |wb, _, _| {
            wb.begin_move_for_test(&created, &key);
        })
        .unwrap();
    h.window
        .update(cx, |wb, _, _| wb.hold_load_for_test(id, false))
        .unwrap();
    until(cx, "the edit", |_| slot.borrow().is_some());
    let reason = slot
        .borrow()
        .clone()
        .unwrap()
        .expect_err("made.rs is being moved");
    assert!(reason.contains("being moved"), "{reason}");
    assert!(!has_document(&h, cx, &created));
    assert!(!created.exists(), "nothing was created");
    assert_eq!(text_of(&h, cx, &open), Some("o\n".into()), "all or nothing");
}

/// X1-I2: a server's own file rename re-keys the document at the server too.
#[gpui::test]
fn a_server_rename_reopens_the_document_at_the_new_uri(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "a\n");
    let b = h.dir.join("b.rs");
    h.open(cx, &a);
    ready(&h, cx);
    assert_eq!(
        apply_edit(&h, cx, &operations(vec![rename_op(&a, &b)])),
        Ok(())
    );
    until(cx, "the server to know the new name", |cx| {
        support::fake::server_text(&h, cx, &b).as_deref() == Some("a\n")
    });
    assert_eq!(support::fake::server_text(&h, cx, &a), None);
}

fn refactor(h: &Harness, cx: &mut TestAppContext, edit: &WorkspaceEdit) -> Result<(), String> {
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    h.window
        .update(cx, |wb, window, cx| {
            wb.apply_refactoring_edit(
                edit,
                Box::new(move |_, result, _, _| *out.borrow_mut() = Some(result)),
                window,
                cx,
            )
        })
        .unwrap();
    until(cx, "the refactoring", |_| slot.borrow().is_some());
    cx.run_until_parked();
    slot.borrow_mut().take().unwrap()
}

/// X1-M1: a rename or code action over several files saves them (`files.refactoring.autoSave`,
/// on by default); over one file it leaves the document dirty, as any edit does.
#[gpui::test]
fn a_refactoring_over_several_files_saves_them(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "a\n");
    let b = h.file("b.rs", "b\n");
    let c = h.file("c.rs", "c\n");
    h.open(cx, &a);
    ready(&h, cx);
    assert_eq!(
        refactor(&h, cx, &changes(vec![(&a, vec![insert("X")])])),
        Ok(())
    );
    assert!(dirty(&h, cx, &a), "one file: left dirty");
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\n");
    let edit = changes(vec![
        (&a, vec![insert("Y")]),
        (&b, vec![insert("Y")]),
        (&c, vec![insert("Y")]),
    ]);
    assert_eq!(refactor(&h, cx, &edit), Ok(()));
    for (p, was) in [(&a, "a"), (&b, "b"), (&c, "c")] {
        assert!(!dirty(&h, cx, p), "{p:?} is saved");
        let text = std::fs::read_to_string(p).unwrap();
        assert!(text.contains('Y') && text.contains(was), "{text}");
    }
    assert!(!h.edited(cx));
}

#[gpui::test]
fn the_setting_turns_the_refactoring_save_off(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "a\n");
    let b = h.file("b.rs", "b\n");
    h.open(cx, &a);
    ready(&h, cx);
    h.window
        .update(cx, |wb, _, _| {
            wb.settings
                .set_user(Some(r#"{ "files.refactoring.autoSave": false }"#))
                .unwrap()
        })
        .unwrap();
    let edit = changes(vec![(&a, vec![insert("Y")]), (&b, vec![insert("Y")])]);
    assert_eq!(refactor(&h, cx, &edit), Ok(()));
    assert!(dirty(&h, cx, &a) && dirty(&h, cx, &b));
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "b\n");
}

/// P7C-F2R-N2: a server may spell a file's URI with dot segments; the document is found by
/// the cleaned path, so the edit lands in the open tab instead of failing.
#[gpui::test]
fn an_edit_spelled_with_dot_segments_lands_in_the_open_document(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "a\n");
    h.open(cx, &a);
    ready(&h, cx);
    let spelled = a.parent().unwrap().join("gone").join("..").join("a.rs");
    let edit = changes(vec![(spelled.as_path(), vec![insert("x ")])]);
    assert_eq!(apply_edit(&h, cx, &edit), Ok(()));
    assert_eq!(text_of(&h, cx, &a).as_deref(), Some("x a\n"));
    assert_eq!(h.tabs(cx), 1, "no second document for the same file");
}

fn delete_op(path: &Path, recursive: bool) -> DocumentChangeOperation {
    DocumentChangeOperation::Op(ResourceOp::Delete(DeleteFile {
        uri: nv_lsp::path_to_uri(path),
        options: Some(DeleteFileOptions {
            recursive: recursive.then_some(true),
            ignore_if_not_exists: None,
            annotation_id: None,
        }),
    }))
}

#[gpui::test]
fn delete_of_a_dirty_open_file_is_refused_and_keeps_its_backup(cx: &mut TestAppContext) {
    let backup_root = tempfile::tempdir().unwrap();
    let root = backup_root.path().join("Backups");
    let r = root.clone();
    let config = support::fake::fake_config(&[]);
    let h = support::setup_with(cx, move |cx| {
        install_backups(cx, r, true);
        cx.set_global(config);
    });
    cx.executor().allow_parking();
    let a = h.file("a.rs", "disk\n");
    h.open(cx, &a);
    ready(&h, cx);
    cx.simulate_input(h.any, "typed ");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(1100));
    cx.run_until_parked();
    assert!(dirty(&h, cx, &a));
    let id = h
        .window
        .update(cx, |wb, _, _| wb.backup_id().to_string())
        .unwrap();
    let store = BackupStore::new(root);
    assert!(
        store.read(&id, &BackupKey::File(a.clone())).is_some(),
        "the backup was written before the delete"
    );

    let reason = apply_edit(&h, cx, &operations(vec![delete_op(&a, false)]))
        .expect_err("a dirty open file is not deleted");
    assert_eq!(
        reason, "a.rs has unsaved changes, so it was not deleted.",
        "the refusal names the dirty file"
    );
    assert!(a.exists(), "the file is still on disk");
    assert_eq!(text_of(&h, cx, &a).as_deref(), Some("typed disk\n"));
    assert!(has_document(&h, cx, &a), "the tab stays open");
    assert!(
        store.read(&id, &BackupKey::File(a.clone())).is_some(),
        "the hot-exit backup still exists"
    );
}

#[gpui::test]
fn delete_of_a_folder_with_a_dirty_open_file_is_refused(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    std::fs::create_dir_all(h.dir.join("dir/sub")).unwrap();
    let a = h.file("dir/sub/a.rs", "disk\n");
    h.open(cx, &a);
    ready(&h, cx);
    cx.simulate_input(h.any, "mine ");
    assert!(dirty(&h, cx, &a));

    let dir = h.dir.join("dir");
    let reason = apply_edit(&h, cx, &operations(vec![delete_op(&dir, true)]))
        .expect_err("a folder with a dirty open file is not deleted");
    assert_eq!(reason, "a.rs has unsaved changes, so it was not deleted.");
    assert!(a.exists(), "the file under the folder is still on disk");
    assert!(has_document(&h, cx, &a), "the tab stays open");
    assert_eq!(text_of(&h, cx, &a).as_deref(), Some("mine disk\n"));
}

#[gpui::test]
fn delete_of_a_file_dirty_in_another_window_is_refused(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "disk\n");
    let second = cx.add_window(nv_shell::Workbench::new);
    second
        .update(cx, |wb, window, cx| wb.open_path(a.clone(), window, cx))
        .unwrap();
    cx.run_until_parked();
    second
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    cx.simulate_input(second.into(), "other ");
    cx.run_until_parked();
    let second_dirty = second
        .update(cx, |wb, _, cx| {
            let id = wb.doc_for_any_path(&a).unwrap();
            wb.doc(id).unwrap().is_dirty(cx)
        })
        .unwrap();
    assert!(second_dirty, "dirty in the second window");

    let reason = apply_edit(&h, cx, &operations(vec![delete_op(&a, false)]))
        .expect_err("dirty in another window refuses the delete");
    assert_eq!(reason, "a.rs has unsaved changes, so it was not deleted.");
    assert!(a.exists());
    let still_there = second
        .update(cx, |wb, _, _| wb.doc_for_any_path(&a).is_some())
        .unwrap();
    assert!(still_there, "the second window's tab stays open");
}

#[gpui::test]
fn delete_of_a_clean_open_file_still_deletes_it(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "disk\n");
    h.open(cx, &a);
    ready(&h, cx);

    assert_eq!(
        apply_edit(&h, cx, &operations(vec![delete_op(&a, false)])),
        Ok(())
    );
    assert!(!a.exists());
    assert!(!has_document(&h, cx, &a), "the deleted file's tab closed");
}

#[gpui::test]
fn a_refused_dirty_delete_applies_nothing_earlier_in_the_edit(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "dirty disk\n");
    let b = h.file("b.rs", "b\n");
    h.open(cx, &a);
    ready(&h, cx);
    cx.simulate_input(h.any, "user ");
    assert!(dirty(&h, cx, &a));
    h.open(cx, &b);
    ready(&h, cx);
    let made = h.dir.join("made.rs");
    let edit = operations(vec![
        edit_of(&b, "X"),
        DocumentChangeOperation::Op(ResourceOp::Create(CreateFile {
            uri: nv_lsp::path_to_uri(&made),
            options: None,
            annotation_id: None,
        })),
        delete_op(&a, false),
    ]);
    let reason = apply_edit(&h, cx, &edit).expect_err("a is dirty");
    assert_eq!(reason, "a.rs has unsaved changes, so it was not deleted.");
    assert!(a.exists() && b.exists());
    assert!(!made.exists(), "an earlier Create was not run");
    assert_eq!(
        text_of(&h, cx, &b).as_deref(),
        Some("b\n"),
        "b's buffer unchanged"
    );
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "b\n");
    assert_eq!(text_of(&h, cx, &a).as_deref(), Some("user dirty disk\n"));
}

#[gpui::test]
fn unsaved_changes_the_edit_itself_makes_do_not_block_a_delete(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "body\n");
    h.open(cx, &a);
    ready(&h, cx);
    let edit = operations(vec![edit_of(&a, "edit "), delete_op(&a, false)]);
    assert_eq!(apply_edit(&h, cx, &edit), Ok(()));
    assert!(
        !a.exists(),
        "the edit's own dirtying of a did not block its delete"
    );
    assert!(!has_document(&h, cx, &a));
}

#[gpui::test]
fn apply_edit_file_operations_run_off_the_ui_thread(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let old = h.file("old.rs", "body\n");
    let renamed = h.dir.join("renamed.rs");
    h.open(cx, &old);
    ready(&h, cx);

    // Rename followed by an edit at the new path: while the rename's disk work has landed
    // but its UI turn has not run yet, neither the document's path nor the following edit
    // may have moved on (`tick()` runs one task step at a time).
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    let edit = operations(vec![rename_op(&old, &renamed), edit_of(&renamed, "after ")]);
    h.window
        .update(cx, |wb, window, cx| {
            wb.apply_workspace_edit(
                &edit,
                Box::new(move |_, result, _, _| *out.borrow_mut() = Some(result)),
                window,
                cx,
            )
        })
        .unwrap();

    let mut spins = 0;
    while old.exists() && cx.executor().tick() {
        spins += 1;
        assert!(spins < 100_000, "rename disk work ran");
    }
    assert!(!old.exists(), "the disk rename happened");
    assert!(renamed.exists());
    h.window
        .update(cx, |wb, _, cx| {
            assert!(
                wb.doc_for_any_path(&old).is_some(),
                "document still at its old path: the UI turn of the rename has not run"
            );
            let id = wb.doc_for_any_path(&old).unwrap();
            assert_eq!(
                wb.doc(id).unwrap().primary_view().read(cx).editor().text(),
                "body\n",
                "the following edit did not overtake the file operation"
            );
        })
        .unwrap();

    until(cx, "the workspace edit to finish", |_| {
        slot.borrow().is_some()
    });
    assert_eq!(slot.borrow_mut().take(), Some(Ok(())));
    assert!(text_of(&h, cx, &old).is_none());
    assert_eq!(text_of(&h, cx, &renamed).as_deref(), Some("after body\n"));
    assert_eq!(std::fs::read_to_string(&renamed).unwrap(), "body\n");
}

#[gpui::test]
fn apply_edit_edits_never_overtake_the_file_operations_they_follow(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let other = h.file("other.rs", "two\n");
    h.open(cx, &other);
    ready(&h, cx);
    let dir_a = h.dir.join("dir_a");
    std::fs::create_dir_all(&dir_a).unwrap();
    let created = dir_a.join("made.rs");
    let renamed = h.dir.join("renamed.rs");
    let again = h.dir.join("again.rs");

    let edit = operations(vec![
        DocumentChangeOperation::Op(ResourceOp::Create(CreateFile {
            uri: nv_lsp::path_to_uri(&created),
            options: None,
            annotation_id: None,
        })),
        edit_of(&created, "hello"),
        rename_op(&created, &renamed),
        edit_of(&renamed, " world"),
        rename_op(&renamed, &again),
        delete_op(&other, false),
    ]);
    assert_eq!(apply_edit(&h, cx, &edit), Ok(()));
    assert!(!created.exists() && !renamed.exists() && !other.exists());
    // Text edits to an opened file are in-memory (dirty); renames move the file on disk and
    // carry the dirty document along. If an edit overtook a rename it would have landed in
    // a fresh document or been lost.
    assert_eq!(std::fs::read_to_string(&again).unwrap(), "");
    assert_eq!(text_of(&h, cx, &again).as_deref(), Some(" worldhello"));
    assert!(dirty(&h, cx, &again));
    assert!(text_of(&h, cx, &created).is_none());
    assert!(text_of(&h, cx, &renamed).is_none());
}

/// Start `edit` without waiting for it; the slot holds its result once it is done.
fn start_edit(
    h: &Harness,
    cx: &mut TestAppContext,
    edit: &WorkspaceEdit,
) -> std::rc::Rc<std::cell::RefCell<Option<Result<(), String>>>> {
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    h.window
        .update(cx, |wb, window, cx| {
            wb.apply_workspace_edit(
                edit,
                Box::new(move |_, result, _, _| *out.borrow_mut() = Some(result)),
                window,
                cx,
            )
        })
        .unwrap();
    slot
}

/// Run one task step at a time until `done`.
fn step_until(
    cx: &mut TestAppContext,
    what: &str,
    mut done: impl FnMut(&mut TestAppContext) -> bool,
) {
    let mut steps = 0;
    while !done(cx) {
        assert!(cx.executor().tick(), "{what}: nothing left to run");
        steps += 1;
        assert!(steps < 100_000, "{what}");
    }
}

fn type_into(h: &Harness, cx: &mut TestAppContext, path: &Path, text: &str) {
    h.window
        .update(cx, |wb, _, cx| {
            let id = wb.doc_for_any_path(path).expect("a document");
            let view = wb.doc(id).unwrap().primary_view().clone();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    let edits = nv_lsp::text_edits(&ed.rope(), &[insert(text)]);
                    ed.apply_edits(&edits).unwrap();
                })
            });
        })
        .unwrap();
}

/// The loaded files of a rename change in one turn, with no gap for typing between them.
#[gpui::test]
fn text_edits_of_several_files_land_in_one_turn(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let files: Vec<PathBuf> = (0..4)
        .map(|i| h.file(&format!("f{i}.rs"), "old\n"))
        .collect();
    for f in &files {
        h.open(cx, f);
    }
    ready(&h, cx);
    let edit = operations(files.iter().map(|f| edit_of(f, "new ")).collect());
    let slot = start_edit(&h, cx, &edit);
    let changed = |cx: &mut TestAppContext| {
        files
            .iter()
            .filter(|f| text_of(&h, cx, f).as_deref() == Some("new old\n"))
            .count()
    };
    step_until(cx, "the first change", |cx| changed(cx) > 0);
    assert_eq!(changed(cx), 4, "all files changed in the same turn");
    until(cx, "the edit", |_| slot.borrow().is_some());
    assert_eq!(slot.borrow_mut().take(), Some(Ok(())));
}

/// Text typed while the file is on its way to the Trash has nowhere else to live: the tab
/// stays, with the text.
#[gpui::test]
fn text_typed_while_a_delete_runs_is_kept(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "disk\n");
    h.open(cx, &a);
    ready(&h, cx);
    let slot = start_edit(&h, cx, &operations(vec![delete_op(&a, false)]));
    step_until(cx, "the delete", |_| !a.exists());
    assert!(has_document(&h, cx, &a), "its tab is closed a turn later");
    type_into(&h, cx, &a, "typed ");
    until(cx, "the edit", |_| slot.borrow().is_some());
    assert_eq!(slot.borrow_mut().take(), Some(Ok(())));
    assert_eq!(text_of(&h, cx, &a).as_deref(), Some("typed disk\n"));
    assert!(dirty(&h, cx, &a));
}

/// The document a rename replaces is closed before the disk work, while it is known to have
/// no unsaved text: nothing can be typed into it and then thrown away.
#[gpui::test]
fn a_replaced_document_takes_no_text_while_the_rename_runs(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "a\n");
    let b = h.file("b.rs", "b\n");
    h.open(cx, &b);
    h.open(cx, &a);
    ready(&h, cx);
    let overwrite = DocumentChangeOperation::Op(ResourceOp::Rename(RenameFile {
        old_uri: nv_lsp::path_to_uri(&a),
        new_uri: nv_lsp::path_to_uri(&b),
        options: Some(nv_lsp::lsp::RenameFileOptions {
            overwrite: Some(true),
            ignore_if_exists: None,
        }),
        annotation_id: None,
    }));
    let slot = start_edit(&h, cx, &operations(vec![overwrite]));
    step_until(cx, "the rename", |_| !a.exists());
    assert!(!has_document(&h, cx, &b), "the replaced document is closed");
    until(cx, "the edit", |_| slot.borrow().is_some());
    assert_eq!(slot.borrow_mut().take(), Some(Ok(())));
    assert_eq!(text_of(&h, cx, &b).as_deref(), Some("a\n"));
}
