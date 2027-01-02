//! Inline injections (inlay hints, the fold placeholder): text painted in a row that the buffer
//! does not have. Each feature owns its items and replaces them as a whole; edits move them.
use crate::Editor;
use nv_display::{InjectSide, Injection};
use nv_text::{Assoc, Bias, ChangeSet, Rope};

/// Who injected the text; [`Editor::set_injections`] replaces one owner's items only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct InjectOwner(pub u32);

impl InjectOwner {
    pub const FOLDING: Self = Self(0);
    pub const INLAY_HINTS: Self = Self(1);
    pub const GIT_BLAME: Self = Self(2);
    pub const EXTENSIONS: Self = Self(3);
}

fn side_rank(side: InjectSide) -> u8 {
    match side {
        InjectSide::After => 0,
        InjectSide::Before => 1,
    }
}

fn clamp_offset(rope: &Rope, offset: usize) -> usize {
    rope.clip(offset.min(rope.len_bytes()), Bias::Left)
}

impl Editor {
    /// Replace everything `owner` injected. Offsets are clamped to the text and to char
    /// boundaries; items are ordered by (offset, side), then in the order given.
    pub fn set_injections(&mut self, owner: InjectOwner, mut items: Vec<Injection>) {
        let rope = self.rope();
        for item in &mut items {
            item.offset = clamp_offset(&rope, item.offset);
        }
        items.sort_by_key(|i| (i.offset, side_rank(i.side)));
        let same = self
            .injections()
            .filter(|(o, _)| *o == owner)
            .map(|(_, i)| i)
            .eq(items.iter());
        if same {
            return;
        }
        let mut pairs = self.take_injections();
        pairs.retain(|(o, _)| *o != owner);
        pairs.extend(items.into_iter().map(|i| (owner, i)));
        self.store_injections(pairs);
        self.injection_generation += 1;
    }

    /// Every injection with its owner, ordered by (offset, side, owner, insertion order).
    pub fn injections(
        &self,
    ) -> impl ExactSizeIterator<Item = (InjectOwner, &Injection)> + Clone + '_ {
        self.injection_owners
            .iter()
            .copied()
            .zip(self.injections.iter())
    }

    /// Bumped by [`Editor::set_injections`] and by edits that move injections; view caches key
    /// on it.
    pub fn injection_generation(&self) -> u64 {
        self.injection_generation
    }

    /// Move the injections through `changes`: a `Before` one stays with the char after it, an
    /// `After` one with the char before it, and a deletion collapses what is inside it.
    pub(crate) fn map_injections(&mut self, changes: &ChangeSet, rope_after: &Rope) {
        if self.injections.is_empty() {
            return;
        }
        let mut moved = false;
        for inj in &mut self.injections {
            let assoc = match inj.side {
                InjectSide::Before => Assoc::After,
                InjectSide::After => Assoc::Before,
            };
            let offset = clamp_offset(rope_after, changes.map(inj.offset, assoc));
            moved |= offset != inj.offset;
            inj.offset = offset;
        }
        if moved {
            let pairs = self.take_injections();
            self.store_injections(pairs);
            self.injection_generation += 1;
        }
    }

    /// The store as (owner, item) pairs, moved out (no text is copied).
    fn take_injections(&mut self) -> Vec<(InjectOwner, Injection)> {
        std::mem::take(&mut self.injection_owners)
            .into_iter()
            .zip(std::mem::take(&mut self.injections))
            .collect()
    }

    /// Order `pairs` by (offset, side, owner) and make them the store.
    fn store_injections(&mut self, mut pairs: Vec<(InjectOwner, Injection)>) {
        pairs.sort_by_key(|(owner, i)| (i.offset, side_rank(i.side), *owner));
        (self.injection_owners, self.injections) = pairs.into_iter().unzip();
    }
}
