use nv_text::{Bias, Rope, RopeBuilder, TextError};
use proptest::prelude::*;

#[test]
fn basic_construction_and_lengths() {
    let r = Rope::from_str("héllo\nworld");
    assert_eq!(r.len_bytes(), 12);
    assert_eq!(r.len_lines(), 2);
    assert_eq!(r.to_string(), "héllo\nworld");
    assert!(Rope::new().is_empty());
    assert_eq!(Rope::new().len_lines(), 1);
}

#[test]
fn line_indexing_lf() {
    let r = Rope::from_str("a\nbb\n\nccc");
    assert_eq!(r.len_lines(), 4);
    assert_eq!(r.line_to_byte(0), 0);
    assert_eq!(r.line_to_byte(1), 2);
    assert_eq!(r.line_to_byte(2), 5);
    assert_eq!(r.line_to_byte(3), 6);
    assert_eq!(r.byte_to_line(0), 0);
    assert_eq!(r.byte_to_line(1), 0);
    assert_eq!(r.byte_to_line(2), 1);
    assert_eq!(r.byte_to_line(9), 3);
    assert_eq!(r.line_range(1), 2..4);
    assert_eq!(r.line_text(1), "bb");
    assert_eq!(r.line_text(2), "");
    assert_eq!(r.line_text(3), "ccc");
}

#[test]
fn trailing_newline_yields_empty_last_line() {
    let r = Rope::from_str("a\n");
    assert_eq!(r.len_lines(), 2);
    assert_eq!(r.line_text(1), "");
    assert_eq!(r.line_range(1), 2..2);
}

#[test]
fn crlf_counts_as_one_line_break() {
    let r = Rope::from_str("a\r\nb\rc");
    assert_eq!(r.len_lines(), 3);
    assert_eq!(r.line_text(0), "a");
    assert_eq!(r.line_range(0), 0..1);
    assert_eq!(r.line_to_byte(1), 3);
    assert_eq!(r.line_text(1), "b");
    assert_eq!(r.line_to_byte(2), 5);
    assert_eq!(r.byte_to_line(2), 0, "the \\n of a CRLF belongs to line 0");
}

#[test]
fn insert_between_cr_and_lf_is_rejected() {
    let mut r = Rope::from_str("a\r\nb");
    assert!(!r.is_boundary(2));
    assert_eq!(r.insert(2, "x"), Err(TextError::InvalidOffset(2)));
    assert_eq!(r.clip(2, Bias::Left), 1);
    assert_eq!(r.clip(2, Bias::Right), 3);
    r.insert(3, "x").unwrap();
    assert_eq!(r.to_string(), "a\r\nxb");
}

#[test]
#[allow(clippy::reversed_empty_ranges)] // 2..1 is the deliberate invalid input
fn offsets_inside_multibyte_chars_are_rejected_and_clipped() {
    let mut r = Rope::from_str("aé");
    assert!(!r.is_boundary(2));
    assert!(r.is_boundary(1));
    assert!(r.is_boundary(3));
    assert_eq!(r.clip(2, Bias::Left), 1);
    assert_eq!(r.clip(2, Bias::Right), 3);
    assert_eq!(r.clip(99, Bias::Right), 3);
    assert_eq!(r.insert(2, "x"), Err(TextError::InvalidOffset(2)));
    assert_eq!(r.remove(1..2), Err(TextError::InvalidRange(1..2)));
    assert_eq!(r.remove(5..6), Err(TextError::InvalidRange(5..6)));
    assert_eq!(r.remove(2..1), Err(TextError::InvalidRange(2..1)));
}

#[test]
fn insert_remove_slice_and_clone_is_independent() {
    let mut r = Rope::from_str("hello world");
    let snapshot = r.clone();
    r.insert(5, ",").unwrap();
    r.remove(0..1).unwrap();
    assert_eq!(r.to_string(), "ello, world");
    assert_eq!(snapshot.to_string(), "hello world");
    assert_eq!(r.slice(0..4), "ello");
    let joined: String = r.chunks_in(0..r.len_bytes()).collect();
    assert_eq!(joined, "ello, world");
}

#[test]
fn builder_streams_chunks() {
    let mut b = RopeBuilder::new();
    b.append("ab");
    b.append("c\nd");
    let r = b.finish();
    assert_eq!(r.to_string(), "abc\nd");
    assert_eq!(r.len_lines(), 2);
}

#[test]
fn write_to_roundtrips() {
    let r = Rope::from_str("x\r\ny");
    let mut out = Vec::new();
    r.write_to(&mut out).unwrap();
    assert_eq!(out, b"x\r\ny");
}

// ---- property tests against a String model ----

fn model_line_count(s: &str) -> usize {
    let b = s.as_bytes();
    let mut n = 1;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\n' => n += 1,
            b'\r' => {
                n += 1;
                if b.get(i + 1) == Some(&b'\n') {
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    n
}

#[derive(Debug, Clone)]
enum Op {
    Insert(usize, String),
    Remove(usize, usize),
}

fn text_strategy() -> impl Strategy<Value = String> {
    proptest::collection::vec(
        prop_oneof![
            Just("a".to_string()),
            Just("é".to_string()),
            Just("\n".to_string()),
            Just("\r".to_string()),
            Just("\r\n".to_string()),
            Just("世".to_string())
        ],
        0..40,
    )
    .prop_map(|v| v.concat())
}

fn ops_strategy() -> impl Strategy<Value = Vec<Op>> {
    proptest::collection::vec(
        prop_oneof![
            (0usize..64, text_strategy()).prop_map(|(at, s)| Op::Insert(at, s)),
            (0usize..64, 0usize..16).prop_map(|(a, n)| Op::Remove(a, n)),
        ],
        0..30,
    )
}

proptest! {
    #[test]
    fn rope_matches_string_model(initial in text_strategy(), ops in ops_strategy()) {
        let mut rope = Rope::from_str(&initial);
        let mut model = initial.clone();
        for op in ops {
            match op {
                Op::Insert(at, s) => {
                    let at = rope.clip(at, Bias::Left);
                    rope.insert(at, &s).unwrap();
                    model.insert_str(at, &s);
                }
                Op::Remove(a, n) => {
                    let start = rope.clip(a, Bias::Left);
                    let end = rope.clip(start.saturating_add(n), Bias::Right);
                    rope.remove(start..end).unwrap();
                    model.replace_range(start..end, "");
                }
            }
            prop_assert_eq!(rope.to_string(), model.clone());
            prop_assert_eq!(rope.len_bytes(), model.len());
            prop_assert_eq!(rope.len_lines(), model_line_count(&model));
            for row in 0..rope.len_lines() {
                let start = rope.line_to_byte(row);
                prop_assert_eq!(rope.byte_to_line(start), row);
                let r = rope.line_range(row);
                prop_assert!(r.start <= r.end && r.end <= model.len());
                prop_assert_eq!(rope.line_text(row), model[r.clone()].to_string());
            }
        }
    }
}

#[test]
#[allow(clippy::reversed_empty_ranges)] // reversed ranges are the deliberate bad input
fn slice_and_chunks_clamp_bad_ranges() {
    let r = Rope::from_str("aé\r\nb");
    let cases: [(std::ops::Range<usize>, &str); 5] = [
        (3..1, ""),
        (2..3, "é"),
        (4..5, "\r\n"),
        (0..99, "aé\r\nb"),
        (99..120, ""),
    ];
    for (range, expected) in cases {
        assert_eq!(r.slice(range.clone()), expected, "slice({range:?})");
        let joined: String = r.chunks_in(range.clone()).collect();
        assert_eq!(joined, expected, "chunks_in({range:?})");
    }
    assert_eq!(Rope::from_str("hello").slice(10..3), "");
    assert_eq!(Rope::from_str("aé").line_text(0), "aé");
}

#[test]
fn degenerate_line_structures() {
    let r = Rope::from_str("\n");
    assert_eq!(r.len_lines(), 2);
    assert_eq!(r.line_range(0), 0..0);
    assert_eq!(r.line_range(1), 1..1);

    let r = Rope::from_str("\r\n");
    assert_eq!(r.len_lines(), 2);
    assert_eq!(r.line_range(0), 0..0);
    assert_eq!(r.line_range(1), 2..2);

    let r = Rope::from_str("a\r\r\nb");
    assert_eq!(r.len_lines(), 3);
    assert_eq!(r.line_range(0), 0..1);
    assert_eq!(r.line_range(1), 2..2);
    assert_eq!(r.line_range(2), 4..5);

    assert_eq!(
        r.line_range(usize::MAX),
        4..5,
        "out-of-range row is the last line"
    );
}

#[test]
fn large_crlf_rope_across_leaf_boundaries() {
    let mut model = "abcdefgh\r\n".repeat(3000);
    let mut rope = Rope::from_str(&model);
    assert_eq!(rope.len_bytes(), 30_000);
    assert_eq!(rope.len_lines(), 3001);
    for row in 0..3000 {
        assert_eq!(rope.line_text(row), "abcdefgh", "row {row}");
    }
    assert_eq!(rope.line_text(3000), "");

    let at = rope.line_to_byte(1500);
    rope.insert(at, "X").unwrap();
    model.insert(at, 'X');

    let start = rope.line_to_byte(1000);
    let end = rope.line_to_byte(1001);
    rope.remove(start..end).unwrap();
    model.replace_range(start..end, "");

    assert_eq!(rope.to_string(), model);
    assert_eq!(rope.len_lines(), 3000);
    assert_eq!(rope.line_text(1499), "Xabcdefgh");
}

fn assert_builder_matches_model(r: &Rope, model: &str) {
    let expected = Rope::from_str(model);
    assert_eq!(
        expected.len_lines(),
        model_line_count(model),
        "from_str line count oracle"
    );
    assert_eq!(r.to_string(), model);
    assert_eq!(r.len_lines(), model_line_count(model), "len_lines mismatch");
    assert_eq!(r.len_lines(), expected.len_lines());
    for row in 0..expected.len_lines() {
        let start = expected.line_to_byte(row);
        assert_eq!(r.line_to_byte(row), start, "line_to_byte({row})");
        assert_eq!(r.byte_to_line(start), row, "byte_to_line({start})");
        assert_eq!(
            r.line_text(row),
            expected.line_text(row),
            "line_text({row})"
        );
    }
}

#[test]
fn builder_keeps_crlf_intact_across_append_boundaries() {
    for pad in [1016usize, 1019, 1020] {
        let mut b = RopeBuilder::new();
        b.append(&("x".repeat(pad) + "\r"));
        b.append("\n");
        b.append("tail");
        let model = format!("{}\r\ntail", "x".repeat(pad));
        assert_builder_matches_model(&b.finish(), &model);
    }

    for pieces in [
        vec!["\r", "\r", "\n"],
        vec!["\r", "", "\n"],
        vec!["a\r", "\r\n"],
        vec!["abc\r", "\n\n"],
        vec!["trailing\r"],
        vec!["trailing\r", "\r"],
    ] {
        let mut b = RopeBuilder::new();
        let mut model = String::new();
        let pad = "p".repeat(1015);
        b.append(&pad);
        model.push_str(&pad);
        for p in pieces {
            b.append(p);
            model.push_str(p);
        }
        assert_builder_matches_model(&b.finish(), &model);
    }

    for pad in (990usize..1035).step_by(3) {
        let mut b = RopeBuilder::new();
        let mut inserted = Rope::new();
        let chunks = [
            format!("{}aé\r\n", "x".repeat(pad)),
            "\r".to_string(),
            "\n".to_string(),
            format!("尾{}", "z\r\n".repeat(900)),
            "\n".to_string(),
        ];
        let mut model = String::new();
        for c in &chunks {
            b.append(c);
            inserted.insert(inserted.len_bytes(), c).unwrap();
            model.push_str(c);
        }
        let built = b.finish();
        assert_eq!(&built, &inserted);
        assert_eq!(built, Rope::from_str(&model));
        assert_builder_matches_model(&built, &model);
    }
}
