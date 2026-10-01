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

/// One document's part of a workspace edit.
#[derive(Clone, Debug, PartialEq)]
pub struct DocumentEdits {
    pub path: PathBuf,
    /// The version of the document the edits were computed for (`TextDocumentEdit`'s
    /// `version`), when the server gave one.
    pub version: Option<i32>,
    pub edits: Vec<TextEdit>,
}

/// The text edits of a workspace edit, per file, in the edit's order (`documentChanges`
/// wins over `changes`, as in vscode-languageclient). Several entries for one file are
/// joined. File operations are not supported.
pub fn workspace_edit_files(
    edit: &WorkspaceEdit,
) -> Result<Vec<(PathBuf, Vec<TextEdit>)>, EditError> {
    Ok(workspace_edit_documents(edit)?
        .into_iter()
        .map(|d| (d.path, d.edits))
        .collect())
}

/// [`workspace_edit_files`] with each document's expected version.
pub fn workspace_edit_documents(edit: &WorkspaceEdit) -> Result<Vec<DocumentEdits>, EditError> {
    let mut out: Vec<DocumentEdits> = Vec::new();
    let mut push = |uri: &lsp_types::Uri,
                    version: Option<i32>,
                    edits: Vec<TextEdit>|
     -> Result<(), EditError> {
        let path = uri_to_path(uri).ok_or_else(|| EditError::NotAFile(uri.as_str().to_string()))?;
        match out.iter_mut().find(|d| d.path == path) {
            Some(d) => {
                d.version = d.version.or(version);
                d.edits.extend(edits);
            }
            None => out.push(DocumentEdits {
                path,
                version,
                edits,
            }),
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
                push(
                    &e.text_document.uri,
                    e.text_document.version,
                    plain(&e.edits),
                )?;
            }
        }
        Some(DocumentChanges::Operations(ops)) => {
            for op in ops {
                match op {
                    DocumentChangeOperation::Edit(e) => push(
                        &e.text_document.uri,
                        e.text_document.version,
                        plain(&e.edits),
                    )?,
                    DocumentChangeOperation::Op(_) => return Err(EditError::ResourceOperation),
                }
            }
        }
        None => {
            // `changes` is a map: order the files by path so the result is stable.
            let mut changes: Vec<_> = edit.changes.iter().flatten().collect();
            changes.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
            for (uri, edits) in changes {
                push(uri, None, edits.clone())?;
            }
        }
    }
    Ok(out)
}

/// `rope` with `edits` applied, for a file that is not open. Same-position inserts keep the
/// array order, exactly as `Buffer::apply_edits` does for an open document; overlapping
/// edits are refused.
pub fn apply_text_edits(rope: &Rope, edits: &[TextEdit]) -> Result<String, String> {
    let mut byte_edits = text_edits(rope, edits);
    byte_edits.sort_by_key(|e| (e.range.start, e.range.end));
    for w in byte_edits.windows(2) {
        if w[0].range.end > w[1].range.start {
            return Err("overlapping edits".to_string());
        }
    }
    let text = rope.to_string();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for e in &byte_edits {
        let (start, end) = (e.range.start, e.range.end);
        let (Some(kept), true) = (text.get(at..start), text.is_char_boundary(end)) else {
            return Err("an edit does not fall on character boundaries".to_string());
        };
        out.push_str(kept);
        out.push_str(&e.new_text);
        at = end;
    }
    out.push_str(&text[at..]);
    Ok(out)
}
