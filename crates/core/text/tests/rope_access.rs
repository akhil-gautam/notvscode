use nv_text::{Point, Rope};

#[test]
fn bytes_from_never_clips_and_is_empty_past_end() {
    let r = Rope::from_str("a\r\nb");
    assert_eq!(r.bytes_from(2), b"\nb", "between CR and LF is allowed");
    assert_eq!(r.bytes_from(0), b"a\r\nb");
    assert_eq!(r.bytes_from(4), b"");
    assert_eq!(r.bytes_from(99), b"");
}

#[test]
#[allow(clippy::reversed_empty_ranges)] // 50..10 is the deliberate inverted input
fn byte_chunks_concatenate_to_the_clamped_range() {
    let text = "x".repeat(5000) + "é" + &"y".repeat(5000);
    let r = Rope::from_str(&text);
    let got: Vec<u8> = r.byte_chunks(100..9000).flatten().copied().collect();
    assert_eq!(got, text.as_bytes()[100..9000]);
    let tail: Vec<u8> = r.byte_chunks(9990..1_000_000).flatten().copied().collect();
    assert_eq!(tail, text.as_bytes()[9990..]);
    assert_eq!(r.byte_chunks(50..10).count(), 0);
}

#[test]
fn points_round_trip_and_clamp() {
    let r = Rope::from_str("ab\r\ncdé\nx");
    assert_eq!(r.offset_to_point(0), Point::new(0, 0));
    assert_eq!(r.offset_to_point(4), Point::new(1, 0));
    assert_eq!(r.offset_to_point(8), Point::new(1, 4));
    assert_eq!(r.point_to_offset(Point::new(1, 2)), 6);
    assert_eq!(
        r.point_to_offset(Point::new(1, 99)),
        8,
        "column clamps to line end"
    );
    assert_eq!(
        r.point_to_offset(Point::new(1, 3)),
        6,
        "mid-char clips left"
    );
    assert_eq!(
        r.point_to_offset(Point::new(9, 0)),
        9,
        "row clamps to last row"
    );
    assert_eq!(r.offset_to_point(999), Point::new(2, 1));
    assert_eq!(
        r.point_to_offset(Point::new(1, usize::MAX)),
        8,
        "a usize::MAX column clamps to line end without overflow"
    );
    assert_eq!(r.point_to_offset(Point::new(usize::MAX, usize::MAX)), 10);
}

#[test]
fn byte_to_utf16_clips_a_mid_char_offset_left() {
    let r = Rope::from_str("a😀bé");
    for mid in 2..5 {
        assert_eq!(r.byte_to_utf16(mid), 1, "byte {mid} is inside the emoji");
    }
    assert_eq!(r.byte_to_utf16(5), 3);
    assert_eq!(r.byte_to_utf16(7), 4, "byte 7 is inside é");
    assert_eq!(r.byte_to_utf16(8), 5);
}

#[test]
fn utf16_conversions_handle_surrogates_and_clamp() {
    let r = Rope::from_str("a😀b");
    assert_eq!(r.len_utf16(), 4);
    assert_eq!(r.byte_to_utf16(1), 1);
    assert_eq!(r.byte_to_utf16(5), 3);
    assert_eq!(r.utf16_to_byte(3), 5);
    assert_eq!(
        r.utf16_to_byte(2),
        1,
        "inside a surrogate pair maps to the char start"
    );
    assert_eq!(r.utf16_to_byte(99), 6);
    assert_eq!(r.byte_to_utf16(99), 4);
}

#[test]
fn byte_to_char_counts_code_points_and_clips_left() {
    // A surrogate pair is one char, CRLF two.
    let r = Rope::from_str("a😀\r\né");
    assert_eq!(r.byte_to_char(0), 0);
    assert_eq!(r.byte_to_char(1), 1);
    assert_eq!(r.byte_to_char(3), 1, "byte 3 is inside the emoji");
    assert_eq!(r.byte_to_char(5), 2);
    assert_eq!(r.byte_to_char(7), 4);
    assert_eq!(r.byte_to_char(8), 4, "byte 8 is inside é");
    assert_eq!(r.byte_to_char(9), 5);
    assert_eq!(r.byte_to_char(99), 5);
}
