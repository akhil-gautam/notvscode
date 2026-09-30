//! Semantic tokens: a language server's styles over the syntax highlighting, kept in place
//! while the text is edited until the server answers again (VS Code
//! `SparseMultilineTokens`). The owner resolves each token's style to a number; the view
//! paints it.
use crate::Editor;
use nv_text::{Assoc, ChangeSet};
use std::ops::Range;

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
        self.semantic_tokens = tokens;
        self.semantic_generation += 1;
    }

    pub fn semantic_tokens(&self) -> &[SemanticToken] {
        &self.semantic_tokens
    }

    /// Bumped by [`Editor::set_semantic_tokens`] (edits bump the version instead).
    pub fn semantic_generation(&self) -> u64 {
        self.semantic_generation
    }

    /// Move the tokens with an edit; they never grow when typing at their edges, and a
    /// token whose text is all deleted goes.
    pub(crate) fn map_semantic_tokens(&mut self, changes: &ChangeSet) {
        for t in &mut self.semantic_tokens {
            let start = changes.map(t.range.start, Assoc::After);
            let end = changes.map(t.range.end, Assoc::Before).max(start);
            t.range = start..end;
        }
        self.semantic_tokens.retain(|t| t.range.start < t.range.end);
    }
}
