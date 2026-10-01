// WorkspaceEdit's `changes` is a HashMap keyed by lsp-types' Uri, which clippy counts as
// mutable (it caches its parse); nothing mutates a key.
#![allow(clippy::mutable_key_type)]

use nv_lsp::lsp::{
    self, AnnotatedTextEdit, DocumentChangeOperation, DocumentChanges, OneOf,
    OptionalVersionedTextDocumentIdentifier, Position, ResourceOp, TextDocumentEdit, TextEdit,
    WorkspaceEdit,
};
use nv_lsp::{EditError, path_to_uri, text_edits, workspace_edit_files};
use nv_text::Rope;
use std::path::PathBuf;

fn edit(l0: u32, c0: u32, l1: u32, c1: u32, text: &str) -> TextEdit {
    TextEdit::new(
        lsp::Range::new(Position::new(l0, c0), Position::new(l1, c1)),
        text.into(),
    )
}

#[test]
fn text_edits_become_byte_ranges_in_utf16_columns() {
    let rope = Rope::from_str("😀ab\ncd");
    let edits = text_edits(&rope, &[edit(0, 2, 0, 3, "X"), edit(1, 0, 1, 99, "")]);
    assert_eq!(edits[0].range, 4..5);
    assert_eq!(edits[0].new_text, "X");
    assert_eq!(edits[1].range, 7..9, "past the line end clamps");
}

fn doc_edit(path: &str, edits: Vec<OneOf<TextEdit, AnnotatedTextEdit>>) -> TextDocumentEdit {
    TextDocumentEdit {
        text_document: OptionalVersionedTextDocumentIdentifier {
            uri: path_to_uri(std::path::Path::new(path)),
            version: None,
        },
        edits,
    }
}

#[test]
fn document_changes_are_grouped_per_file_in_order() {
    let annotated = AnnotatedTextEdit {
        text_edit: edit(0, 0, 0, 0, "b"),
        annotation_id: "x".into(),
    };
    let we = WorkspaceEdit {
        document_changes: Some(DocumentChanges::Operations(vec![
            DocumentChangeOperation::Edit(doc_edit(
                "/w/a.rs",
                vec![OneOf::Left(edit(0, 0, 0, 0, "a"))],
            )),
            DocumentChangeOperation::Edit(doc_edit("/w/b.rs", vec![OneOf::Right(annotated)])),
            DocumentChangeOperation::Edit(doc_edit(
                "/w/a.rs",
                vec![OneOf::Left(edit(1, 0, 1, 0, "c"))],
            )),
        ])),
        ..Default::default()
    };
    let files = workspace_edit_files(&we).unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].0, PathBuf::from("/w/a.rs"));
    assert_eq!(
        files[0]
            .1
            .iter()
            .map(|e| e.new_text.as_str())
            .collect::<Vec<_>>(),
        ["a", "c"]
    );
    assert_eq!(files[1].1[0].new_text, "b");
}

#[test]
fn changes_maps_are_ordered_by_file_and_file_operations_are_refused() {
    let mut changes = std::collections::HashMap::new();
    changes.insert(
        path_to_uri(std::path::Path::new("/w/z.rs")),
        vec![edit(0, 0, 0, 0, "z")],
    );
    changes.insert(
        path_to_uri(std::path::Path::new("/w/a.rs")),
        vec![edit(0, 0, 0, 0, "a")],
    );
    let we = WorkspaceEdit {
        changes: Some(changes),
        ..Default::default()
    };
    let files = workspace_edit_files(&we).unwrap();
    assert_eq!(files[0].0, PathBuf::from("/w/a.rs"));
    assert_eq!(files[1].0, PathBuf::from("/w/z.rs"));

    let create = WorkspaceEdit {
        document_changes: Some(DocumentChanges::Operations(vec![
            DocumentChangeOperation::Op(ResourceOp::Create(lsp::CreateFile {
                uri: path_to_uri(std::path::Path::new("/w/new.rs")),
                options: None,
                annotation_id: None,
            })),
        ])),
        ..Default::default()
    };
    assert_eq!(
        workspace_edit_files(&create),
        Err(EditError::ResourceOperation)
    );
    let untitled = WorkspaceEdit {
        document_changes: Some(DocumentChanges::Edits(vec![TextDocumentEdit {
            text_document: OptionalVersionedTextDocumentIdentifier {
                uri: "untitled:Untitled-1".parse().unwrap(),
                version: None,
            },
            edits: vec![],
        }])),
        ..Default::default()
    };
    assert!(matches!(
        workspace_edit_files(&untitled),
        Err(EditError::NotAFile(_))
    ));
}

#[test]
fn the_expected_version_of_each_document_is_kept() {
    use nv_lsp::workspace_edit_documents;
    let mut a = doc_edit("/w/a.rs", vec![OneOf::Left(edit(0, 0, 0, 0, "a"))]);
    a.text_document.version = Some(7);
    let b = doc_edit("/w/b.rs", vec![OneOf::Left(edit(0, 0, 0, 0, "b"))]);
    let we = WorkspaceEdit {
        document_changes: Some(DocumentChanges::Edits(vec![a, b])),
        ..Default::default()
    };
    let docs = workspace_edit_documents(&we).unwrap();
    assert_eq!(docs[0].version, Some(7));
    assert_eq!(docs[1].version, None);
}

/// A file written to disk gets the same text as an open document: same-position inserts
/// keep the array order (LSP), in every order the edits arrive in.
#[test]
fn disk_and_editor_paths_apply_edits_identically() {
    use nv_lsp::apply_text_edits;
    use nv_text::{Buffer, SelRange, Selections};
    let text = "alpha\nbeta\ngamma\n";
    let cases: Vec<Vec<TextEdit>> = vec![
        vec![edit(0, 0, 0, 0, "A"), edit(0, 0, 0, 0, "B")],
        vec![
            edit(1, 2, 1, 2, "X"),
            edit(0, 0, 0, 0, "A"),
            edit(1, 2, 1, 2, "Y"),
        ],
        vec![
            edit(0, 5, 1, 0, " "),
            edit(1, 0, 1, 0, "[1]"),
            edit(1, 0, 1, 0, "[2]"),
            edit(1, 0, 1, 4, "BETA"),
        ],
        vec![
            edit(2, 5, 2, 5, "!"),
            edit(2, 5, 2, 5, "?"),
            edit(2, 0, 2, 0, "> "),
        ],
    ];
    for edits in cases {
        let rope = Rope::from_str(text);
        let disk = apply_text_edits(&rope, &edits);
        let mut buffer = Buffer::new(text);
        let applied = buffer.apply_edits(
            &text_edits(&rope, &edits),
            &Selections::single(SelRange::new(0, 0)),
        );
        match (disk, applied) {
            (Ok(disk), Ok(_)) => assert_eq!(disk, buffer.rope().to_string(), "{edits:?}"),
            (Err(_), Err(_)) => {}
            (disk, applied) => panic!("{edits:?}: {disk:?} vs {applied:?}"),
        }
    }
    let rope = Rope::from_str("ab");
    let both = apply_text_edits(&rope, &[edit(0, 0, 0, 0, "1"), edit(0, 0, 0, 0, "2")]).unwrap();
    assert_eq!(both, "12ab", "array order");
    assert!(apply_text_edits(&rope, &[edit(0, 0, 0, 2, "x"), edit(0, 1, 0, 2, "y")]).is_err());
}

/// A server's `\n` text takes the file's line ending, in the editor path and on disk.
#[test]
fn edits_take_the_line_endings_of_the_text_they_change() {
    use nv_lsp::apply_text_edits;
    let crlf = Rope::from_str("one\r\ntwo\r\n");
    let edits = vec![edit(1, 0, 1, 3, "2a\n2b\r3c\r\n")];
    assert_eq!(text_edits(&crlf, &edits)[0].new_text, "2a\r\n2b\r\n3c\r\n");
    assert_eq!(
        apply_text_edits(&crlf, &edits).unwrap(),
        "one\r\n2a\r\n2b\r\n3c\r\n\r\n"
    );
    // LF text stays LF, and a text with no line break is not touched.
    let lf = Rope::from_str("one\ntwo\n");
    assert_eq!(text_edits(&lf, &edits)[0].new_text, "2a\n2b\n3c\n");
    assert_eq!(text_edits(&crlf, &[edit(0, 0, 0, 0, "x")])[0].new_text, "x");
}

#[test]
fn changes_keep_the_order_of_edits_and_file_operations() {
    use nv_lsp::lsp::{
        CreateFile, DeleteFile, DocumentChangeOperation, DocumentChanges, OneOf,
        OptionalVersionedTextDocumentIdentifier, RenameFile, ResourceOp, TextDocumentEdit,
        WorkspaceEdit,
    };
    use nv_lsp::{Change, FileOp};
    let uri = |p: &str| path_to_uri(std::path::Path::new(p));
    let edit_of = |p: &str, text: &str| {
        DocumentChangeOperation::Edit(TextDocumentEdit {
            text_document: OptionalVersionedTextDocumentIdentifier {
                uri: uri(p),
                version: Some(3),
            },
            edits: vec![OneOf::Left(TextEdit::new(
                lsp::Range::new(Position::new(0, 0), Position::new(0, 0)),
                text.into(),
            ))],
        })
    };
    let edit = WorkspaceEdit {
        document_changes: Some(DocumentChanges::Operations(vec![
            edit_of("/w/a", "1"),
            edit_of("/w/b", "2"),
            edit_of("/w/a", "3"),
            DocumentChangeOperation::Op(ResourceOp::Create(CreateFile {
                uri: uri("/w/c"),
                options: None,
                annotation_id: None,
            })),
            edit_of("/w/a", "4"),
            DocumentChangeOperation::Op(ResourceOp::Rename(RenameFile {
                old_uri: uri("/w/a"),
                new_uri: uri("/w/d"),
                options: None,
                annotation_id: None,
            })),
            DocumentChangeOperation::Op(ResourceOp::Delete(DeleteFile {
                uri: uri("/w/b"),
                options: None,
            })),
        ])),
        ..Default::default()
    };
    let steps = nv_lsp::workspace_edit_changes(&edit).unwrap();
    let shape: Vec<String> = steps
        .iter()
        .map(|s| match s {
            Change::Edits(d) => format!("edit {} x{}", d.path.display(), d.edits.len()),
            Change::Op(FileOp::Create { path, .. }) => format!("create {}", path.display()),
            Change::Op(FileOp::Rename { from, to, .. }) => {
                format!("rename {} {}", from.display(), to.display())
            }
            Change::Op(FileOp::Delete { path, .. }) => format!("delete {}", path.display()),
        })
        .collect();
    // The two entries for /w/a before the create are one step; the one after is another.
    assert_eq!(
        shape,
        [
            "edit /w/a x2",
            "edit /w/b x1",
            "create /w/c",
            "edit /w/a x1",
            "rename /w/a /w/d",
            "delete /w/b"
        ]
    );
}

#[test]
fn check_text_edits_refuses_what_apply_would() {
    let rope = Rope::from_str("héllo\n");
    let at = |c| Position::new(0, c);
    let edit = |a, b| TextEdit::new(lsp::Range::new(at(a), at(b)), "x".into());
    assert!(nv_lsp::check_text_edits(&rope, &[edit(0, 1), edit(2, 3)]).is_ok());
    assert!(nv_lsp::check_text_edits(&rope, &[edit(0, 3), edit(2, 4)]).is_err());
}
