//! Two-generation cache for shaped lines. Every frame starts a new generation; entries used
//! in the previous frame move over, the rest are dropped. So memory is bounded by what two
//! consecutive frames showed.
use std::{collections::HashMap, hash::Hash};

/// What a shaped row depends on. Style changes (font, theme) clear the whole cache instead.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LayoutKey {
    pub version: u64,
    pub row: u32,
    pub tab_size: u32,
    /// Marked (IME) text on the row, as text indices: it is drawn underlined.
    pub marked: Option<(usize, usize)>,
}

#[derive(Debug)]
pub struct LineLayoutCache<K, V> {
    current: HashMap<K, V>,
    previous: HashMap<K, V>,
}

impl<K: Hash + Eq, V: Clone> Default for LineLayoutCache<K, V> {
    fn default() -> Self {
        Self {
            current: HashMap::new(),
            previous: HashMap::new(),
        }
    }
}

impl<K: Hash + Eq, V: Clone> LineLayoutCache<K, V> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Start a frame: last frame's entries become the previous generation, and the older
    /// generation's map (emptied) holds this frame's, keeping its allocation.
    pub fn begin_frame(&mut self) {
        std::mem::swap(&mut self.previous, &mut self.current);
        self.current.clear();
    }

    /// Hits return a clone, so `V` should be a cheap handle (gpui's `ShapedLine` is).
    pub fn get_or_insert_with(&mut self, key: K, make: impl FnOnce() -> V) -> V {
        if let Some(v) = self.current.get(&key) {
            return v.clone();
        }
        let v = self.previous.remove(&key).unwrap_or_else(make);
        self.current.insert(key, v.clone());
        v
    }

    pub fn clear(&mut self) {
        self.current.clear();
        self.previous.clear();
    }

    /// Entries in both generations.
    pub fn len(&self) -> usize {
        self.current.len() + self.previous.len()
    }

    /// Allocated slots in both generations.
    pub fn capacity(&self) -> usize {
        self.current.capacity() + self.previous.capacity()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
