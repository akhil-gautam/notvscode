use nv_editor_view::cache::{LayoutKey, LineLayoutCache};
use std::cell::Cell;

fn key(version: u64, row: u32) -> LayoutKey {
    LayoutKey {
        version,
        row,
        tab_size: 4,
        marked: None,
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
