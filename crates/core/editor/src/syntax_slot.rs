//! The syntax state of one document, shared by every editor (view, split) of its text: one
//! tree, one parse, however many views show the file.
use nv_syntax::{Language, SyntaxState};
use nv_text::{ChangeSet, Rope};
use std::{
    cell::{Cell, RefCell, RefMut},
    rc::Rc,
    sync::Arc,
};

#[derive(Default)]
struct Inner {
    state: RefCell<Option<SyntaxState>>,
    /// The newest buffer version the state has been edited to: a change that every sibling
    /// reads in turn is applied by the first and skipped by the rest.
    applied: Cell<u64>,
}

/// A cheap handle: clones share the one state.
#[derive(Clone, Default)]
pub(crate) struct SyntaxSlot(Rc<Inner>);

impl SyntaxSlot {
    pub(crate) fn new(state: Option<SyntaxState>, version: u64) -> Self {
        let slot = Self::default();
        slot.install(state, version);
        slot
    }

    /// The generation of the state, 0 without one.
    pub(crate) fn generation(&self) -> u64 {
        self.0
            .state
            .borrow()
            .as_ref()
            .map_or(0, SyntaxState::generation)
    }

    /// The state, if the document has one (plain text, a large file and a disabled language
    /// have none).
    pub(crate) fn borrow_mut(&self) -> RefMut<'_, Option<SyntaxState>> {
        self.0.state.borrow_mut()
    }

    pub(crate) fn is_some(&self) -> bool {
        self.0.state.borrow().is_some()
    }

    /// True when both handles are the same state.
    pub(crate) fn same(&self, other: &SyntaxSlot) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    /// Replaces the state; `version` is the buffer version it was built at.
    pub(crate) fn set(&self, state: Option<SyntaxState>, version: u64) {
        self.install(state, version);
    }

    fn install(&self, mut state: Option<SyntaxState>, version: u64) {
        self.0.applied.set(version);
        if let Some(s) = &mut state {
            // Editors that followed an earlier state (generation counts are never reused)
            // must see this as a change.
            s.renew_generation();
            // The budget drops a hidden document's tree through this, without polling it.
            let weak = Rc::downgrade(&self.0);
            s.set_evict_hook(Rc::new(move || {
                if let Some(inner) = weak.upgrade()
                    && let Ok(mut state) = inner.state.try_borrow_mut()
                    && let Some(s) = state.as_mut()
                {
                    s.apply_pending_eviction();
                }
            }));
        }
        // The old state is freed after the swap, with the cell released.
        let old = std::mem::replace(&mut *self.0.state.borrow_mut(), state);
        drop(old);
    }

    /// The buffer version the state is at.
    pub(crate) fn applied(&self) -> u64 {
        self.0.applied.get()
    }

    /// Whether the state already parses `language`.
    pub(crate) fn has_language(&self, language: &Arc<Language>) -> bool {
        self.0
            .state
            .borrow()
            .as_ref()
            .is_some_and(|s| Arc::ptr_eq(s.language(), language))
    }

    /// Edits the state through the change that made the buffer `version`, unless a sibling
    /// already did.
    pub(crate) fn edit(&self, version: u64, changes: &ChangeSet, text_after: &Rope) {
        if version <= self.0.applied.get() {
            return;
        }
        self.0.applied.set(version);
        if let Some(s) = self.0.state.borrow_mut().as_mut() {
            s.edit(changes, text_after);
        }
    }
}
