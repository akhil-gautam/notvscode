//! Two-generation cache for shaped lines. Every frame starts a new generation; entries used
//! in the previous frame move over, the rest are dropped. So memory is bounded by what two
//! consecutive frames showed. The minimap keeps its rows by row instead ([`MinimapRows`]).
use nv_display::{ColumnRun, ColumnRuns};
use std::{collections::HashMap, hash::Hash, ops::Range, rc::Rc};

/// What a shaped row depends on. Style changes (font, theme) clear the whole cache instead.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LayoutKey {
    pub version: u64,
    pub row: u32,
    pub tab_size: u32,
    /// Marked (IME) text on the row, as text indices: it is drawn underlined.
    pub marked: Option<(usize, usize)>,
    /// Diagnostics' faded and struck-through text on the row, as text indices.
    pub inline: Vec<(usize, usize, nv_editor::InlineStyle)>,
    /// The row's own text and injected spans ([`row_injections`]): a decoration that changed on
    /// another row leaves this row's shaping alone.
    pub injections: u64,
    /// The rows shown changed with no edit ([`nv_editor::Editor::display_generation`]).
    pub display: u64,
}

/// A hash of what the row shows besides the buffer: its text (injected text is in it) and its
/// injected spans. Rows with the same hash shape alike.
pub fn row_injections(line: &nv_display::DisplayLine) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    line.text.hash(&mut h);
    for span in &line.injected {
        span.text_range.hash(&mut h);
        span.buffer_col.hash(&mut h);
        span.side.hash(&mut h);
        span.style.hash(&mut h);
        span.id.hash(&mut h);
    }
    h.finish()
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

/// What a minimap row's runs depend on besides the row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MinimapRowsKey {
    pub version: u64,
    pub tab_size: u32,
    /// The minimap's char columns: text past them is not built.
    pub columns: u32,
    /// The display rows changed with no edit: a fold, an unfold, a rewrap
    /// ([`nv_editor::Editor::display_generation`]).
    pub display: u64,
}

/// The minimap's rows as column runs, built once per key and kept while they are near the
/// rows shown, so a scroll step builds only the rows it brings in. Runs are in columns, not
/// pixels, so a resize that moves the minimap keeps them.
#[derive(Debug, Default)]
pub struct MinimapRows {
    key: Option<MinimapRowsKey>,
    rows: HashMap<u32, Rc<[ColumnRun]>>,
    built: usize,
}

impl MinimapRows {
    pub fn new() -> Self {
        Self::default()
    }

    /// The runs of `rows`, in order. Rows not kept are built by `build`, one call per
    /// contiguous range of them (a row it returns nothing for is empty); rows more than
    /// `rows.len()` away from `rows` are dropped.
    pub fn rows(
        &mut self,
        key: MinimapRowsKey,
        rows: Range<u32>,
        mut build: impl FnMut(Range<u32>) -> Vec<ColumnRuns>,
    ) -> Vec<Rc<[ColumnRun]>> {
        if self.key != Some(key) {
            self.key = Some(key);
            self.rows.clear();
        }
        let mut built_any = false;
        let mut row = rows.start;
        while row < rows.end {
            if self.rows.contains_key(&row) {
                row += 1;
                continue;
            }
            let start = row;
            while row < rows.end && !self.rows.contains_key(&row) {
                row += 1;
            }
            let mut runs = build(start..row).into_iter();
            for r in start..row {
                let r_runs = runs
                    .next()
                    .map_or_else(|| Rc::from([]), |v| Rc::from(&v[..]));
                self.rows.insert(r, r_runs);
            }
            self.built += (row - start) as usize;
            built_any = true;
        }
        if built_any {
            let span = rows.end - rows.start;
            let keep = rows.start.saturating_sub(span)..rows.end.saturating_add(span);
            self.rows.retain(|r, _| keep.contains(r));
        }
        rows.map(|r| self.rows.get(&r).cloned().unwrap_or_else(|| Rc::from([])))
            .collect()
    }

    /// [`MinimapRows::rows`] for rows that are not consecutive (a sampled minimap shows every
    /// n-th display row): `rows` ascending, consecutive ones are built in one call.
    pub fn rows_of(
        &mut self,
        key: MinimapRowsKey,
        rows: &[u32],
        mut build: impl FnMut(Range<u32>) -> Vec<ColumnRuns>,
    ) -> Vec<Rc<[ColumnRun]>> {
        if self.key != Some(key) {
            self.key = Some(key);
            self.rows.clear();
        }
        let mut built_any = false;
        let mut i = 0;
        while i < rows.len() {
            if self.rows.contains_key(&rows[i]) {
                i += 1;
                continue;
            }
            // A run of missing rows that follow one another.
            let first = i;
            while i + 1 < rows.len()
                && rows[i + 1] == rows[i] + 1
                && !self.rows.contains_key(&rows[i + 1])
            {
                i += 1;
            }
            i += 1;
            let range = rows[first]..rows[i - 1] + 1;
            let mut runs = build(range.clone()).into_iter();
            for r in range.clone() {
                let r_runs = runs
                    .next()
                    .map_or_else(|| Rc::from([]), |v| Rc::from(&v[..]));
                self.rows.insert(r, r_runs);
            }
            self.built += (range.end - range.start) as usize;
            built_any = true;
        }
        if built_any && let (Some(&lo), Some(&hi)) = (rows.first(), rows.last()) {
            let span = (hi - lo).max(rows.len() as u32);
            let keep = lo.saturating_sub(span)..hi.saturating_add(span).saturating_add(1);
            self.rows.retain(|r, _| keep.contains(r));
        }
        rows.iter()
            .map(|r| self.rows.get(r).cloned().unwrap_or_else(|| Rc::from([])))
            .collect()
    }

    pub fn clear(&mut self) {
        self.key = None;
        self.rows.clear();
    }

    /// Rows built so far.
    pub fn built(&self) -> usize {
        self.built
    }

    /// Rows kept.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}
