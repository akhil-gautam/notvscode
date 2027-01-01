use nv_editor_view::cache::{LayoutKey, LineLayoutCache};
use std::cell::Cell;

fn key(version: u64, row: u32) -> LayoutKey {
    LayoutKey {
        version,
        row,
        tab_size: 4,
        marked: None,
        inline: Vec::new(),
        find_text: Vec::new(),
        injections: 0,
        display: 0,
    }
}

#[test]
fn entries_survive_one_unused_frame_then_drop() {
    let made = Cell::new(0);
    let mut cache: LineLayoutCache<LayoutKey, u32> = LineLayoutCache::new();
    let get = |cache: &mut LineLayoutCache<LayoutKey, u32>, k| {
        cache.get_or_insert_with(k, || {
            made.set(made.get() + 1);
            7
        })
    };
    cache.begin_frame();
    get(&mut cache, key(1, 0));
    get(&mut cache, key(1, 0));
    assert_eq!(made.get(), 1, "same frame hits");
    cache.begin_frame();
    get(&mut cache, key(1, 0));
    assert_eq!(made.get(), 1, "next frame reuses the previous generation");
    cache.begin_frame();
    cache.begin_frame();
    get(&mut cache, key(1, 0));
    assert_eq!(made.get(), 2, "evicted after a frame without use");
    get(&mut cache, key(2, 0));
    assert_eq!(made.get(), 3, "a new buffer version misses");
}

#[test]
fn memory_is_bounded_by_two_frames() {
    let mut cache: LineLayoutCache<LayoutKey, u32> = LineLayoutCache::new();
    for frame in 0..10u64 {
        cache.begin_frame();
        for row in 0..50 {
            cache.get_or_insert_with(key(frame, row), || row);
        }
    }
    assert_eq!(cache.len(), 100);
    cache.clear();
    assert!(cache.is_empty());
}

#[test]
fn a_new_frame_reuses_the_older_generation_s_allocation() {
    let mut cache: LineLayoutCache<LayoutKey, u32> = LineLayoutCache::new();
    for frame in 0..2u64 {
        cache.begin_frame();
        for row in 0..50 {
            cache.get_or_insert_with(key(frame, row), || row);
        }
    }
    cache.begin_frame();
    assert!(cache.capacity() >= 100, "capacity {}", cache.capacity());
}

#[test]
fn minimap_rows_are_kept_across_scrolls_and_dropped_far_away() {
    use nv_display::{ColumnRun, ColumnRuns};
    use nv_editor_view::cache::{MinimapRows, MinimapRowsKey};
    let key = MinimapRowsKey {
        version: 1,
        tab_size: 4,
        columns: 112,
        display: 0,
    };
    let calls = std::cell::RefCell::new(Vec::new());
    let build = |r: std::ops::Range<u32>| {
        calls.borrow_mut().push(r.clone());
        r.map(|row| {
            ColumnRuns::from_slice(&[ColumnRun {
                start: row,
                len: 1,
                highlight: None,
            }])
        })
        .collect::<Vec<_>>()
    };
    let mut rows = MinimapRows::new();
    let got = rows.rows(key, 0..10, build);
    assert_eq!(got[3][0].start, 3);
    let got = rows.rows(key, 2..12, build);
    assert_eq!((got[0][0].start, got[9][0].start), (2, 11));
    assert_eq!(
        calls.borrow().as_slice(),
        [0..10, 10..12],
        "only the new rows"
    );
    assert_eq!(rows.built(), 12);
    rows.rows(key, 100..110, build);
    assert_eq!(rows.len(), 10, "rows a window away are dropped");
    rows.rows(MinimapRowsKey { version: 2, ..key }, 100..110, build);
    assert_eq!(rows.built(), 32, "a new version builds again");
    // A short build (rows past the document) leaves those rows empty.
    let got = rows.rows(MinimapRowsKey { version: 3, ..key }, 0..3, |_| Vec::new());
    assert!(got.iter().all(|r| r.is_empty()));
}

/// Rows of a text, coloured by `colour` of a line, counting the rows built.
struct Lines {
    lines: Vec<&'static str>,
    colour: fn(usize) -> u32,
    built: Vec<u32>,
}

impl nv_editor_view::cache::MinimapSource for Lines {
    fn runs(&mut self, rows: std::ops::Range<u32>) -> Vec<nv_display::ColumnRuns> {
        rows.filter(|r| (*r as usize) < self.lines.len())
            .map(|r| {
                self.built.push(r);
                nv_display::ColumnRuns::from_slice(&[nv_display::ColumnRun {
                    start: (self.colour)(r as usize),
                    len: self.lines[r as usize].len() as u32,
                    highlight: None,
                }])
            })
            .collect()
    }

    fn texts(&mut self, rows: std::ops::Range<u32>) -> Vec<u64> {
        use std::hash::{DefaultHasher, Hash, Hasher};
        rows.filter_map(|r| self.lines.get(r as usize))
            .map(|l| {
                let mut h = DefaultHasher::new();
                l.hash(&mut h);
                h.finish()
            })
            .collect()
    }
}

#[test]
fn an_edit_builds_only_the_minimap_rows_whose_text_changed() {
    use nv_editor_view::cache::{MinimapRows, MinimapRowsKey};
    let key = |version, display| MinimapRowsKey {
        version,
        tab_size: 4,
        columns: 112,
        display,
    };
    let mut rows = MinimapRows::new();
    let mut src = Lines {
        lines: vec!["a", "bb", "ccc", "dddd"],
        colour: |_| 0,
        built: Vec::new(),
    };
    let shown: Vec<u32> = (0..4).collect();
    rows.rows_after_edits(key(1, 0), &shown, &mut src);
    assert_eq!(std::mem::take(&mut src.built), [0, 1, 2, 3]);
    // One line typed into, then a line added above the rest, which move down.
    src.lines[1] = "bbx";
    let got = rows.rows_after_edits(key(2, 0), &shown, &mut src);
    assert_eq!(std::mem::take(&mut src.built), [1]);
    assert_eq!(
        got.iter().map(|r| r[0].len).collect::<Vec<_>>(),
        [1, 3, 3, 4]
    );
    src.lines.insert(1, "newline");
    let got = rows.rows_after_edits(key(3, 0), &shown, &mut src);
    assert_eq!(std::mem::take(&mut src.built), [1]);
    assert_eq!(
        got.iter().map(|r| r[0].len).collect::<Vec<_>>(),
        [1, 7, 3, 3]
    );
    // The row that left the window is built when it comes back.
    rows.rows_after_edits(key(3, 0), &[1, 2, 3, 4], &mut src);
    assert_eq!(std::mem::take(&mut src.built), [4]);
    // Another key than the version, or a clear, keeps nothing.
    rows.rows_after_edits(key(4, 1), &shown, &mut src);
    assert_eq!(std::mem::take(&mut src.built), [0, 1, 2, 3]);
    rows.clear();
    rows.rows_after_edits(key(5, 1), &shown, &mut src);
    assert_eq!(std::mem::take(&mut src.built), [0, 1, 2, 3]);
}

#[test]
fn minimap_rows_of_one_text_in_different_colours_are_built_not_guessed() {
    use nv_editor_view::cache::{MinimapRows, MinimapRowsKey};
    let key = |version| MinimapRowsKey {
        version,
        tab_size: 4,
        columns: 112,
        display: 0,
    };
    let mut rows = MinimapRows::new();
    // "same" is a comment on row 0 and code on row 2.
    let mut src = Lines {
        lines: vec!["same", "other", "same"],
        colour: |r| r as u32,
        built: Vec::new(),
    };
    rows.rows_after_edits(key(1), &[0, 1, 2], &mut src);
    src.built.clear();
    let got = rows.rows_after_edits(key(2), &[0, 1, 2], &mut src);
    assert_eq!(src.built, [0, 2]);
    assert_eq!(
        got.iter().map(|r| r[0].start).collect::<Vec<_>>(),
        [0, 1, 2]
    );
}

/// A finished parse colours the whole minimap: a part of it in each frame, the rest in the old
/// colours meanwhile.
#[test]
fn recolouring_the_minimap_builds_a_part_of_it_in_each_frame() {
    use nv_editor_view::cache::{MinimapRows, MinimapRowsKey, RECOLOUR_ROWS};
    let key = |version| MinimapRowsKey {
        version,
        tab_size: 4,
        columns: 112,
        display: 0,
    };
    let part = RECOLOUR_ROWS as u32;
    let total = part * 2 + 10;
    let shown: Vec<u32> = (0..total).collect();
    let mut rows = MinimapRows::new();
    let mut src = Lines {
        lines: vec!["line"; total as usize + 5],
        colour: |_| 1,
        built: Vec::new(),
    };
    rows.rows_after_edits(key(1), &shown, &mut src);
    assert!(!rows.recolouring());
    src.built.clear();
    src.colour = |_| 2;
    rows.recolour();
    let mut frame = |shown: &[u32], version: u64| {
        let got = rows.rows_after_edits(key(version), shown, &mut src);
        let new = got.iter().filter(|r| r[0].start == 2).count() as u32;
        (
            new,
            std::mem::take(&mut src.built).len() as u32,
            rows.recolouring(),
        )
    };
    assert_eq!(frame(&shown, 1), (part, part, true));
    assert_eq!(frame(&shown, 1), (part * 2, part, true));
    assert_eq!(frame(&shown, 1), (total, 10, false));
    assert_eq!(frame(&shown, 1), (total, 0, false));

    // Rows that left the minimap are not built for nothing, and come back in the new colours.
    rows.recolour();
    src.colour = |_| 3;
    let some: Vec<u32> = (0..10).collect();
    rows.rows_after_edits(key(1), &some, &mut src);
    assert_eq!(std::mem::take(&mut src.built).len(), 10);
    assert!(!rows.recolouring());
    let got = rows.rows_after_edits(key(1), &shown, &mut src);
    assert!(got.iter().all(|r| r[0].start == 3));
}
