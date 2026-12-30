//! Semantic tokens: a language server's styles over the syntax highlighting, kept in place
//! while the text is edited until the server answers again (VS Code
//! `SparseMultilineTokens`). The owner resolves each token's style to a number; the view
//! paints it. One copy per document, shared by its splits (`MarksSlot`).
use crate::Editor;
use std::{cell::Ref, ops::Range};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemanticToken {
    pub range: Range<usize>,
    /// The owner's style number.
    pub style: u32,
}

impl Editor {
    /// Replace the semantic tokens: sorted, and without empty tokens, tokens past the text
    /// or tokens overlapping an earlier one.
    pub fn set_semantic_tokens(&mut self, mut tokens: Vec<SemanticToken>) {
        let len = self.rope().len_bytes();
        tokens.retain(|t| t.range.start < t.range.end && t.range.end <= len);
        tokens.sort_by_key(|t| t.range.start);
        let mut end = 0;
        tokens.retain(|t| {
            let keep = t.range.start >= end;
            if keep {
                end = t.range.end;
            }
            keep
        });
        self.marks.set_semantic(tokens);
    }

    pub fn semantic_tokens(&self) -> Ref<'_, [SemanticToken]> {
        self.marks.semantic()
    }

    /// Bumped by [`Editor::set_semantic_tokens`] on any split (edits bump the version).
    pub fn semantic_generation(&self) -> u64 {
        self.marks.sem_gen()
    }
}
