//! Server edits (`TextEdit`s and `WorkspaceEdit`s) as byte-range edits of the text.
use crate::position::to_byte_range;
use crate::uri::uri_to_path;
use lsp_types::{DocumentChangeOperation, DocumentChanges, OneOf, TextEdit, WorkspaceEdit};
use nv_text::Rope;
use std::path::PathBuf;

/// `edits` as byte-range edits of `rope`, in the order given.
pub fn text_edits(rope: &Rope, edits: &[TextEdit]) -> Vec<nv_text::TextEdit> {
    edits
        .iter()
        .map(|e| nv_text::TextEdit {
            range: to_byte_range(rope, &e.range),
            new_text: e.new_text.clone(),
        })
        .collect()
}

/// Why a workspace edit cannot be applied.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum EditError {
    #[error("the edit creates, renames or deletes files")]
    ResourceOperation,
    #[error("the edit changes a document that is not a file: {0}")]
    NotAFile(String),
}

/// The text edits of a workspace edit, per file, in the edit's order (`documentChanges`
/// wins over `changes`, as in vscode-languageclient). Several entries for one file are
/// joined. File operations are not supported.
pub fn workspace_edit_files(
    edit: &WorkspaceEdit,
) -> Result<Vec<(PathBuf, Vec<TextEdit>)>, EditError> {
    let mut out: Vec<(PathBuf, Vec<TextEdit>)> = Vec::new();
    let mut push = |uri: &lsp_types::Uri, edits: Vec<TextEdit>| -> Result<(), EditError> {
        let path = uri_to_path(uri).ok_or_else(|| EditError::NotAFile(uri.as_str().to_string()))?;
        match out.iter_mut().find(|(p, _)| *p == path) {
            Some((_, e)) => e.extend(edits),
            None => out.push((path, edits)),
        }
        Ok(())
    };
    let plain = |edits: &[OneOf<TextEdit, lsp_types::AnnotatedTextEdit>]| -> Vec<TextEdit> {
        edits
            .iter()
            .map(|e| match e {
                OneOf::Left(t) => t.clone(),
                OneOf::Right(a) => a.text_edit.clone(),
            })
            .collect()
    };
    match &edit.document_changes {
        Some(DocumentChanges::Edits(edits)) => {
            for e in edits {
                push(&e.text_document.uri, plain(&e.edits))?;
            }
        }
        Some(DocumentChanges::Operations(ops)) => {
            for op in ops {
                match op {
                    DocumentChangeOperation::Edit(e) => {
                        push(&e.text_document.uri, plain(&e.edits))?
                    }
                    DocumentChangeOperation::Op(_) => return Err(EditError::ResourceOperation),
                }
            }
        }
        None => {
            // `changes` is a map: order the files by path so the result is stable.
            let mut changes: Vec<_> = edit.changes.iter().flatten().collect();
            changes.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
            for (uri, edits) in changes {
                push(uri, edits.clone())?;
            }
        }
    }
    Ok(out)
}
