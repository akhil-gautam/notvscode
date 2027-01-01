//! Two-generation cache for shaped lines. Every frame starts a new generation; entries used
//! in the previous frame move over, the rest are dropped. So memory is bounded by what two
//! consecutive frames showed. The minimap keeps its rows by row instead ([`MinimapRows`]).
use nv_display::{ColumnRun, ColumnRuns};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    hash::Hash,
    ops::Range,
    rc::Rc,
};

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
    /// Find match spans on the row (line text indices and kind), when find text colours apply.
    pub find_text: Vec<(usize, usize, crate::plan::FindMatchText)>,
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
    /// A hash of each kept row's text ([`MinimapRows::rows_after_edits`]).
    texts: HashMap<u32, u64>,
    /// Kept rows whose colours are out of date ([`MinimapRows::recolour`]).
    old_colours: BTreeSet<u32>,
    built: usize,
}

/// Rows in old colours that one call builds again: a whole minimap is several hundred, which
/// together take most of a frame.
pub const RECOLOUR_ROWS: usize = 100;

/// Where [`MinimapRows::rows_after_edits`] reads rows.
pub trait MinimapSource {
    fn runs(&mut self, rows: Range<u32>) -> Vec<ColumnRuns>;
    /// A hash of what each row's runs depend on besides its colours.
    fn texts(&mut self, rows: Range<u32>) -> Vec<u64>;
}

/// The runs of numbers that follow one another in `rows` (ascending).
fn contiguous(rows: &[u32]) -> impl Iterator<Item = Range<u32>> {
    rows.chunk_by(|a, b| *b == a + 1)
        .filter_map(|c| Some(*c.first()?..c.last()? + 1))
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

    /// [`MinimapRows::rows_of`] that keeps rows across edits: when only the text's version
    /// changed, a row whose text some kept row had keeps that row's runs, wherever the edit
    /// moved it. Its colours are then as old as those runs, so the owner clears this once the
    /// text rests. Rows of one text in different colours are built, not guessed.
    pub fn rows_after_edits(
        &mut self,
        key: MinimapRowsKey,
        rows: &[u32],
        source: &mut impl MinimapSource,
    ) -> Vec<Rc<[ColumnRun]>> {
        let edited = self.key.is_some_and(|old| {
            old != key
                && MinimapRowsKey {
                    version: key.version,
                    ..old
                } == key
        });
        if edited {
            let mut by_text: HashMap<u64, Option<Rc<[ColumnRun]>>> = HashMap::new();
            for (row, runs) in self.rows.drain() {
                if let Some(text) = self.texts.get(&row) {
                    by_text
                        .entry(*text)
                        .and_modify(|r| *r = r.take().filter(|r| *r == runs))
                        .or_insert(Some(runs));
                }
            }
            self.texts.clear();
            // The edit's own recolouring is still to come, for every row.
            self.old_colours.clear();
            for range in contiguous(rows) {
                for (row, text) in range.clone().zip(source.texts(range)) {
                    self.texts.insert(row, text);
                    if let Some(Some(runs)) = by_text.get(&text) {
                        self.rows.insert(row, runs.clone());
                    }
                }
            }
            self.key = Some(key);
        } else if self.key != Some(key) {
            self.texts.clear();
            self.old_colours.clear();
        }
        if !self.old_colours.is_empty() {
            let shown: HashSet<u32> = rows.iter().copied().collect();
            let mut left = RECOLOUR_ROWS;
            let kept = &mut self.rows;
            self.old_colours.retain(|row| {
                let wait = shown.contains(row) && left == 0;
                if !wait {
                    kept.remove(row);
                    left -= usize::from(shown.contains(row));
                }
                wait
            });
        }
        let out = self.rows_of(key, rows, |rows| source.runs(rows));
        let new: Vec<u32> = rows
            .iter()
            .copied()
            .filter(|r| !self.texts.contains_key(r))
            .collect();
        for range in contiguous(&new) {
            self.texts.extend(range.clone().zip(source.texts(range)));
        }
        self.texts.retain(|r, _| self.rows.contains_key(r));
        out
    }

    /// The colours changed, the text did not: the kept rows are built again,
    /// [`RECOLOUR_ROWS`] of them per [`MinimapRows::rows_after_edits`], and are shown in their
    /// old colours until then.
    pub fn recolour(&mut self) {
        self.old_colours = self.rows.keys().copied().collect();
    }

    /// Rows still wait for their new colours: another frame is needed.
    pub fn recolouring(&self) -> bool {
        !self.old_colours.is_empty()
    }

    pub fn clear(&mut self) {
        self.key = None;
        self.old_colours.clear();
        self.rows.clear();
        self.texts.clear();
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
