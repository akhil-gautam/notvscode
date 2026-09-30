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
