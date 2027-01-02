//! One document's semantic tokens and diagnostic decorations, shared by every split of
//! its buffer (like [`crate::syntax_slot::SyntaxSlot`]). A change in the buffer's log is
//! mapped into the shared arrays by the first split to apply it; siblings that read the
//! same change later skip it by version.
use crate::diagnostics::{DiagnosticDecoration, max_end_tree};
use crate::painted::Painted;
use crate::semantic::SemanticToken;
use nv_text::{Assoc, ChangeSet};
use std::{
    cell::{Cell, Ref, RefCell, RefMut},
    rc::Rc,
};

pub(crate) struct MarksData {
    pub diagnostics: Vec<DiagnosticDecoration>,
    pub diag_max_end: Vec<usize>,
    pub semantic: Vec<SemanticToken>,
    pub painted: Vec<Painted>,
}

struct Inner {
    data: RefCell<MarksData>,
    /// Newest buffer version the arrays have been mapped to.
    applied: Cell<u64>,
    diag_gen: Cell<u64>,
    sem_gen: Cell<u64>,
    painted_gen: Cell<u64>,
}

#[derive(Clone)]
pub(crate) struct MarksSlot(Rc<Inner>);

impl MarksSlot {
    pub fn new(version: u64) -> Self {
        Self(Rc::new(Inner {
            data: RefCell::new(MarksData {
                diagnostics: Vec::new(),
                diag_max_end: Vec::new(),
                semantic: Vec::new(),
                painted: Vec::new(),
            }),
            applied: Cell::new(version),
            diag_gen: Cell::new(0),
            sem_gen: Cell::new(0),
            painted_gen: Cell::new(0),
        }))
    }

    pub fn data(&self) -> Ref<'_, MarksData> {
        self.0.data.borrow()
    }

    pub fn diagnostics(&self) -> Ref<'_, [DiagnosticDecoration]> {
        Ref::map(self.0.data.borrow(), |d| d.diagnostics.as_slice())
    }

    pub fn semantic(&self) -> Ref<'_, [SemanticToken]> {
        Ref::map(self.0.data.borrow(), |d| d.semantic.as_slice())
    }

    pub fn painted(&self) -> Ref<'_, [Painted]> {
        Ref::map(self.0.data.borrow(), |d| d.painted.as_slice())
    }

    pub fn painted_gen(&self) -> u64 {
        self.0.painted_gen.get()
    }

    pub fn set_painted(&self, painted: Vec<Painted>) {
        self.0.data.borrow_mut().painted = painted;
        self.0.painted_gen.set(self.0.painted_gen.get() + 1);
    }

    pub fn diag_gen(&self) -> u64 {
        self.0.diag_gen.get()
    }

    pub fn sem_gen(&self) -> u64 {
        self.0.sem_gen.get()
    }

    pub fn set_diagnostics(&self, decorations: Vec<DiagnosticDecoration>) {
        let tree = max_end_tree(&decorations);
        {
            let mut data = self.0.data.borrow_mut();
            data.diagnostics = decorations;
            data.diag_max_end = tree;
        }
        self.0.diag_gen.set(self.0.diag_gen.get() + 1);
    }

    pub fn set_semantic(&self, tokens: Vec<SemanticToken>) {
        self.0.data.borrow_mut().semantic = tokens;
        self.0.sem_gen.set(self.0.sem_gen.get() + 1);
    }

    /// Map the shared arrays through the change that produced buffer `version`, unless a
    /// sibling already mapped it. True when this call did the mapping.
    pub fn map_edits(&self, version: u64, changes: &ChangeSet) -> bool {
        if version <= self.0.applied.get() {
            return false;
        }
        self.0.applied.set(version);
        let mut data: RefMut<'_, MarksData> = self.0.data.borrow_mut();
        for d in &mut data.diagnostics {
            let start = changes.map(d.range.start, Assoc::After);
            let end = changes.map(d.range.end, Assoc::Before).max(start);
            d.range = start..end;
        }
        data.diag_max_end = max_end_tree(&data.diagnostics);
        for t in &mut data.semantic {
            let start = changes.map(t.range.start, Assoc::After);
            let end = changes.map(t.range.end, Assoc::Before).max(start);
            t.range = start..end;
        }
        data.semantic.retain(|t| t.range.start < t.range.end);
        // These take in what is typed at their edges (`AlwaysGrowsWhenTypingAtEdges`).
        for p in &mut data.painted {
            let start = changes.map(p.range.start, Assoc::Before);
            let end = changes.map(p.range.end, Assoc::After).max(start);
            p.range = start..end;
        }
        true
    }
}
