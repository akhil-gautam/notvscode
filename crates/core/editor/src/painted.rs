//! Ranges others paint on the text (an extension's decorations), kept in place while it is
//! edited. The owner gives each a number, which the view paints. One copy per document, shared
//! by its splits (`MarksSlot`).
use crate::Editor;
use nv_text::Bias;
use std::{cell::Ref, ops::Range, sync::Arc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Painted {
    pub range: Range<usize>,
    /// The owner's number for how it looks.
    pub paint: u32,
    /// What a hover says over it, in Markdown.
    pub note: Option<Arc<str>>,
}

impl Editor {
    /// Replace the painted ranges. They are put in order and cut to the text.
    pub fn set_painted(&mut self, mut painted: Vec<Painted>) {
        let rope = self.rope();
        let clip = |at: usize| rope.clip(at.min(rope.len_bytes()), Bias::Left);
        for p in &mut painted {
            let start = clip(p.range.start);
            p.range = start..clip(p.range.end).max(start);
        }
        painted.sort_by_key(|p| p.range.start);
        self.marks.set_painted(painted);
    }

    /// The painted ranges, by their start; they may overlap.
    pub fn painted(&self) -> Ref<'_, [Painted]> {
        self.marks.painted()
    }

    /// Bumped by [`Editor::set_painted`] on any split (edits bump the version).
    pub fn painted_generation(&self) -> u64 {
        self.marks.painted_gen()
    }
}
