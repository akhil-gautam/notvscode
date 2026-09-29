use nv_text::{Assoc, Buffer, Marker, SelRange, Selections, TextError, UndoGroup};

fn sel(anchor: usize, head: usize) -> Selections {
    Selections::single(SelRange::new(anchor, head))
}

#[test]
fn selections_inside_a_char_or_a_crlf_pair_are_rejected() {
    let mut b = Buffer::new("é\r\nx");
    for bad in [1, 3, 9] {
        assert_eq!(
            b.edit(&[(0..0, "a")], &sel(bad, bad), UndoGroup::Break),
            Err(TextError::InvalidOffset(bad)),
            "offset {bad}"
        );
    }
    assert_eq!(b.text(), "é\r\nx", "rejected edits change nothing");
    assert_eq!(b.version(), 0);
    assert!(b.edit(&[(0..0, "a")], &sel(0, 4), UndoGroup::Break).is_ok());
}

#[test]
fn inserted_markers_are_checked() {
    let mut b = Buffer::new("é\r\nx");
    let marker = |range: std::ops::Range<usize>| Marker {
        range,
        start_bias: Assoc::Before,
        end_bias: Assoc::After,
        kind: 0,
    };
    // 1..2 and 3..4 start inside a char / CRLF pair, 0..9 runs past the end, 4..2 is reversed.
    let reversed = std::ops::Range { start: 4, end: 2 };
    for bad in [1..2, 3..4, 0..9, reversed] {
        assert_eq!(
            b.insert_marker(marker(bad.clone())),
            Err(TextError::InvalidRange(bad))
        );
    }
    assert!(b.markers().is_empty());
    let id = b.insert_marker(marker(2..4)).unwrap();
    assert_eq!(b.markers().get(id).unwrap().range, 2..4);
}
