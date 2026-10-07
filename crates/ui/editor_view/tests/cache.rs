use nv_editor_view::cache::{LayoutKey, LineLayoutCache};
use std::cell::Cell;

fn key(version: u64, row: u32) -> LayoutKey {
    LayoutKey {
        version,
        row,
        tab_size: 4,
        marked: None,
        inline: Vec::new(),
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
