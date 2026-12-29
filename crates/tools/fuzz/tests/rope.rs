mod common;

use common::{is_model_boundary as is_boundary, model_clip};
use nv_text::{Bias, Point, Rope, RopeBuilder};
use proptest::prelude::*;

fn line_starts(s: &str) -> Vec<usize> {
    let b = s.as_bytes();
    let mut starts = vec![0];
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\r' {
            if b.get(i + 1) == Some(&b'\n') {
                i += 2;
            } else {
                i += 1;
            }
            starts.push(i);
        } else if b[i] == b'\n' {
            i += 1;
            starts.push(i);
        } else {
            i += 1;
        }
    }
    starts
}

fn expected_line<'a>(s: &'a str, starts: &[usize], row: usize) -> &'a str {
    let start = starts[row];
    let mut end = if row + 1 < starts.len() {
        starts[row + 1]
    } else {
        s.len()
    };
    if row + 1 < starts.len() {
        let bytes = s.as_bytes();
        if end > start && bytes[end - 1] == b'\n' {
            end -= 1;
        }
        if end > start && bytes[end - 1] == b'\r' {
            end -= 1;
        }
    }
    &s[start..end]
}

fn check_row(r: &Rope, s: &str, starts: &[usize], row: usize) -> Result<(), TestCaseError> {
    prop_assert_eq!(r.line_to_byte(row), starts[row], "line_to_byte({})", row);
    prop_assert_eq!(
        r.byte_to_line(starts[row]),
        row,
        "byte_to_line of start of {}",
        row
    );
    let text = r.line_text(row);
    prop_assert!(
        text.as_ref() == expected_line(s, starts, row),
        "line_text({}) mismatch",
        row
    );
    Ok(())
}

fn check_boundary(r: &Rope, s: &str, b: usize) -> Result<(), TestCaseError> {
    let p = r.offset_to_point(b);
    let starts = line_starts(s);
    let expected_row = starts.partition_point(|&start| start <= b) - 1;
    prop_assert_eq!(p.row, expected_row, "offset_to_point row at {}", b);
    prop_assert_eq!(
        r.point_to_offset(p),
        b,
        "point_to_offset(offset_to_point({})) round trip",
        b
    );
    let u16_idx = r.byte_to_utf16(b);
    prop_assert_eq!(
        u16_idx,
        s[..b].encode_utf16().count(),
        "byte_to_utf16({}) against model",
        b
    );
    prop_assert_eq!(
        r.utf16_to_byte(u16_idx),
        b,
        "utf16_to_byte(byte_to_utf16({})) round trip",
        b
    );
    Ok(())
}

fn check_invariants(r: &Rope, model: &str, full: bool) -> Result<(), TestCaseError> {
    let len = r.len_bytes();
    prop_assert_eq!(len, model.len(), "len_bytes");
    let sliced = r.slice(0..len);
    prop_assert!(sliced.as_ref() == model, "slice(0..len) mismatch");
    prop_assert!(r.to_string() == model, "to_string mismatch");
    let starts = line_starts(model);
    prop_assert_eq!(r.len_lines(), starts.len(), "len_lines");
    prop_assert_eq!(
        r.len_utf16(),
        model.encode_utf16().count(),
        "len_utf16 matches model"
    );

    if full {
        for row in 0..starts.len() {
            check_row(r, model, &starts, row)?;
        }
        for b in (0..=model.len()).filter(|&b| is_boundary(model, b)) {
            check_boundary(r, model, b)?;
        }
    } else {
        let rows = [0, starts.len() / 2, starts.len() - 1];
        for row in rows {
            check_row(r, model, &starts, row)?;
        }
        for k in 0..4 {
            let b = model_clip(model, (k * len) / 4, Bias::Left);
            check_boundary(r, model, b)?;
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
enum Op {
    InsertClipped(usize, bool, String),
    RemoveClipped(usize, usize, bool),
    InsertRaw(usize, String),
    RemoveRaw(usize, usize),
}

fn chunk() -> impl Strategy<Value = String> {
    common::text(6)
}

fn raw_off() -> impl Strategy<Value = usize> {
    prop_oneof![
        4 => 0usize..64,
        1 => Just(usize::MAX),
        1 => Just(usize::MAX - 1),
        1 => 0usize..600,
    ]
}

fn ops() -> impl Strategy<Value = Vec<Op>> {
    proptest::collection::vec(
        prop_oneof![
            3 => (raw_off(), any::<bool>(), chunk()).prop_map(|(a, right, s)| Op::InsertClipped(a, right, s)),
            3 => (raw_off(), raw_off(), any::<bool>()).prop_map(|(a, b, right)| Op::RemoveClipped(a, b, right)),
            2 => (raw_off(), chunk()).prop_map(|(a, s)| Op::InsertRaw(a, s)),
            2 => (raw_off(), raw_off()).prop_map(|(a, b)| Op::RemoveRaw(a, b)),
        ],
        0..200,
    )
}

proptest! {
    #![proptest_config(common::config("rope_matches_a_string_model", 256))]

    #[test]
    fn rope_matches_a_string_model(init in common::text(24), steps in ops()) {
        let mut rope = Rope::from_str(&init);
        let mut model = init;
        for op in steps {
            match op {
                Op::InsertClipped(raw, right, text) => {
                    let bias = if right { Bias::Right } else { Bias::Left };
                    let at = model_clip(&model, raw, bias);
                    prop_assert_eq!(rope.clip(raw, bias), at, "clip");
                    rope.insert(at, &text).expect("clipped boundary insert");
                    model.insert_str(at, &text);
                }
                Op::RemoveClipped(raw_a, raw_b, right) => {
                    let bias = if right { Bias::Right } else { Bias::Left };
                    let a = model_clip(&model, raw_a, bias);
                    let b = model_clip(&model, raw_b, bias);
                    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                    rope.remove(lo..hi).expect("clipped range remove");
                    model.replace_range(lo..hi, "");
                }
                Op::InsertRaw(raw, text) => {
                    let expected_ok = is_boundary(&model, raw);
                    prop_assert_eq!(rope.is_boundary(raw), expected_ok, "is_boundary({})", raw);
                    let res = rope.insert(raw, &text);
                    prop_assert_eq!(res.is_ok(), expected_ok, "insert at {} result", raw);
                    if expected_ok {
                        model.insert_str(raw, &text);
                    }
                }
                Op::RemoveRaw(raw_a, raw_b) => {
                    let expected_ok = raw_a <= raw_b
                        && is_boundary(&model, raw_a)
                        && is_boundary(&model, raw_b);
                    let res = rope.remove(raw_a..raw_b);
                    prop_assert_eq!(res.is_ok(), expected_ok, "remove {}..{} result", raw_a, raw_b);
                    if expected_ok {
                        model.replace_range(raw_a..raw_b, "");
                    }
                }
            }
            check_invariants(&rope, &model, false)?;
        }
        check_invariants(&rope, &model, true)?;
    }
}

proptest! {
    #![proptest_config(common::config("rope_never_panics_on_arbitrary_offsets", 256))]

    #[test]
    fn rope_never_panics_on_arbitrary_offsets(
        init in common::text(24),
        offsets in proptest::collection::vec(
            prop_oneof![
                Just(usize::MAX),
                Just(usize::MAX - 1),
                Just(0),
                Just(1),
                0usize..256,
                (0usize..64).prop_map(|k| k * 7919),
            ],
            0..40,
        ),
        extra in (0usize..64, 0usize..64),
    ) {
        let rope = Rope::from_str(&init);
        let all = offsets.into_iter().chain(std::iter::once(extra.0).chain([
            usize::MAX,
            usize::MAX - 1,
        ]));
        for off in all {
            let _ = rope.slice(off..off.saturating_add(7)).len();
            let _ = rope.slice(extra.1..off);
            for ch in rope.chunks_in(off..off.saturating_add(32)) {
                prop_assert!(ch.len() <= rope.len_bytes());
            }
            let lb = rope.line_to_byte(off);
            prop_assert!(lb <= rope.len_bytes());
            prop_assert!(rope.byte_to_line(off) < rope.len_lines());
            let range = rope.line_range(off);
            prop_assert!(range.start <= range.end && range.end <= rope.len_bytes());
            let _ = rope.line_text(off);
            let p = rope.offset_to_point(off);
            prop_assert!(rope.point_to_offset(p) <= rope.len_bytes());
            let _ = rope.point_to_offset(Point::new(off, extra.1));
            let u16v = rope.byte_to_utf16(off);
            prop_assert!(u16v <= rope.len_utf16());
            prop_assert!(rope.utf16_to_byte(off) <= rope.len_bytes());
            prop_assert!(rope.byte_to_char(off) <= rope.len_bytes());
            prop_assert!(rope.bytes_from(off).len() <= rope.len_bytes());
            let collected: Vec<u8> = rope.byte_chunks(extra.1..off).flatten().copied().collect();
            prop_assert!(collected.len() <= rope.len_bytes());
            for bias in [Bias::Left, Bias::Right] {
                let c = rope.clip(off, bias);
                prop_assert!(c <= rope.len_bytes() && rope.is_boundary(c));
            }
        }
    }
}

proptest! {
    #![proptest_config(common::config("builder_equals_insert", 256))]

    #[test]
    fn builder_equals_insert(chunks in proptest::collection::vec(common::text(6), 0..40)) {
        let mut builder = RopeBuilder::new();
        let mut inserted = Rope::new();
        let mut model = String::new();
        for c in &chunks {
            builder.append(c);
            inserted.insert(inserted.len_bytes(), c).unwrap();
            model.push_str(c);
        }
        let built = builder.finish();
        prop_assert!(built.to_string() == model);
        prop_assert_eq!(&built, &inserted);
        prop_assert_eq!(&built, &Rope::from_str(&model));
        prop_assert_eq!(built.len_lines(), line_starts(&model).len());
    }
}

fn large_span() -> impl Strategy<Value = usize> {
    prop_oneof![1 => 0usize..48, 3 => 1_200usize..8_000]
}

#[derive(Debug, Clone)]
enum LargeOp {
    InsertClipped(common::OffSpec, bool, String),
    RemoveClipped(common::OffSpec, usize, bool),
    InsertRaw(common::OffSpec, String),
    RemoveRaw(common::OffSpec, usize),
}

fn large_ops() -> impl Strategy<Value = Vec<LargeOp>> {
    proptest::collection::vec(
        prop_oneof![
            3 => (common::off_spec(), any::<bool>(), common::insert_text()).prop_map(|(o, r, s)| LargeOp::InsertClipped(o, r, s)),
            3 => (common::off_spec(), large_span(), any::<bool>()).prop_map(|(o, sp, r)| LargeOp::RemoveClipped(o, sp, r)),
            2 => (common::off_spec(), common::insert_text()).prop_map(|(o, s)| LargeOp::InsertRaw(o, s)),
            2 => (common::off_spec(), large_span()).prop_map(|(o, sp)| LargeOp::RemoveRaw(o, sp)),
        ],
        8..20,
    )
}

#[test]
fn rope_matches_a_string_model_large() {
    common::run_prop(
        "rope_matches_a_string_model_large",
        16,
        32,
        (common::large_text(), large_ops()),
        |(init, steps)| {
            let mut rope = Rope::from_str(&init);
            let mut model = init;
            prop_assert!(
                common::chunk_bounds(&rope).len() - 1 > 1,
                "initial rope must have multiple chunks"
            );
            for op in steps {
                let cb = common::chunk_bounds(&rope);
                let len = model.len();
                match op {
                    LargeOp::InsertClipped(spec, right, text) => {
                        let raw = common::resolve_off(spec, len, &cb);
                        let bias = if right { Bias::Right } else { Bias::Left };
                        let at = model_clip(&model, raw, bias);
                        prop_assert_eq!(rope.clip(raw, bias), at, "clip({}, {:?})", raw, bias);
                        rope.insert(at, &text).expect("clipped boundary insert");
                        model.insert_str(at, &text);
                    }
                    LargeOp::RemoveClipped(spec, span, right) => {
                        let raw_a = common::resolve_off(spec, len, &cb);
                        let raw_b = raw_a.saturating_add(span);
                        let bias = if right { Bias::Right } else { Bias::Left };
                        let a = model_clip(&model, raw_a, bias);
                        let b = model_clip(&model, raw_b, bias);
                        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                        rope.remove(lo..hi).expect("clipped range remove");
                        model.replace_range(lo..hi, "");
                    }
                    LargeOp::InsertRaw(spec, text) => {
                        let raw = common::resolve_off(spec, len, &cb);
                        let expected_ok = is_boundary(&model, raw);
                        prop_assert_eq!(rope.is_boundary(raw), expected_ok, "is_boundary({})", raw);
                        let res = rope.insert(raw, &text);
                        prop_assert_eq!(res.is_ok(), expected_ok, "insert at {} result", raw);
                        if expected_ok {
                            model.insert_str(raw, &text);
                        }
                    }
                    LargeOp::RemoveRaw(spec, span) => {
                        let raw_a = common::resolve_off(spec, len, &cb);
                        let raw_b = raw_a.saturating_add(span);
                        let expected_ok = raw_a <= raw_b
                            && is_boundary(&model, raw_a)
                            && is_boundary(&model, raw_b);
                        let res = rope.remove(raw_a..raw_b);
                        prop_assert_eq!(
                            res.is_ok(),
                            expected_ok,
                            "remove {}..{} result",
                            raw_a,
                            raw_b
                        );
                        if expected_ok {
                            model.replace_range(raw_a..raw_b, "");
                        }
                    }
                }
                check_large_step(&rope, &model)?;
            }
            check_large_end(&rope, &model)?;
            if model.len() > 1024 {
                prop_assert!(
                    common::chunk_bounds(&rope).len() - 1 > 1,
                    "final rope must still be multi-chunk"
                );
            }
            Ok(())
        },
    );
}

fn check_large_step(r: &Rope, model: &str) -> Result<(), TestCaseError> {
    prop_assert_eq!(r.len_bytes(), model.len(), "len_bytes");
    prop_assert!(r.to_string() == model, "to_string matches model");
    let starts = line_starts(model);
    prop_assert_eq!(r.len_lines(), starts.len(), "len_lines");
    prop_assert_eq!(r.len_utf16(), model.encode_utf16().count(), "len_utf16");
    let n = starts.len();
    for row in [0, n / 2, n - 1] {
        check_row(r, model, &starts, row)?;
    }
    for b in [model.len() / 3, model.len() * 2 / 3] {
        check_boundary(r, model, model_clip(model, b, Bias::Left))?;
    }
    common::check_chunk_edges(r, model)
}

fn check_large_end(r: &Rope, model: &str) -> Result<(), TestCaseError> {
    prop_assert!(
        r.slice(0..model.len()).as_ref() == model,
        "full slice matches model"
    );
    let starts = line_starts(model);
    let rows = starts.len();
    if rows <= 2_000 {
        for row in 0..rows {
            check_row(r, model, &starts, row)?;
        }
    } else {
        for k in 0..2_000 {
            check_row(r, model, &starts, (k * rows) / 2_000)?;
        }
    }
    let len = model.len();
    for k in 0..256 {
        check_boundary(r, model, model_clip(model, (k * len) / 256, Bias::Left))?;
    }
    common::check_chunk_edges(r, model)
}

#[test]
fn rope_never_panics_on_arbitrary_offsets_large() {
    common::run_prop(
        "rope_never_panics_on_arbitrary_offsets_large",
        16,
        32,
        (
            common::large_text(),
            proptest::collection::vec(common::off_spec(), 0..24),
            (0usize..2000, 0usize..64),
        ),
        |(init, specs, extra)| {
            let rope = Rope::from_str(&init);
            let cb = common::chunk_bounds(&rope);
            prop_assert!(cb.len() - 1 > 1, "initial rope must have multiple chunks");
            let len = init.len();
            let mut offsets: Vec<usize> = specs
                .into_iter()
                .map(|s| common::resolve_off(s, len, &cb))
                .collect();
            offsets.extend(cb.iter().copied());
            offsets.extend([extra.0 * 7919, extra.1, usize::MAX, usize::MAX - 1]);

            for off in offsets {
                prop_assert_eq!(
                    rope.is_boundary(off),
                    is_boundary(&init, off),
                    "is_boundary({})",
                    off
                );
                for bias in [Bias::Left, Bias::Right] {
                    let c = rope.clip(off, bias);
                    prop_assert_eq!(c, model_clip(&init, off, bias), "clip({}, {:?})", off, bias);
                    prop_assert!(c <= len && rope.is_boundary(c));
                }
                let sa = model_clip(&init, off.min(len), Bias::Left);
                let se = model_clip(&init, off.saturating_add(9).min(len).max(sa), Bias::Right);
                prop_assert!(
                    rope.slice(off..off.saturating_add(9)).as_ref() == &init[sa..se],
                    "slice mismatch at {}",
                    off
                );
                let via_chunks: String = rope.chunks_in(off..off.saturating_add(9)).collect();
                prop_assert!(via_chunks == init[sa..se], "chunks_in mismatch at {}", off);

                let _ = rope.slice(off..off.saturating_add(7)).len();
                let _ = rope.slice(extra.1..off);
                for ch in rope.chunks_in(off..off.saturating_add(32)) {
                    prop_assert!(ch.len() <= rope.len_bytes());
                }
                let lb = rope.line_to_byte(off);
                prop_assert!(lb <= rope.len_bytes());
                prop_assert!(rope.byte_to_line(off) < rope.len_lines());
                let range = rope.line_range(off);
                prop_assert!(range.start <= range.end && range.end <= rope.len_bytes());
                let _ = rope.line_text(off);
                let p = rope.offset_to_point(off);
                prop_assert!(rope.point_to_offset(p) <= rope.len_bytes());
                let _ = rope.point_to_offset(Point::new(off, extra.1));
                let u16v = rope.byte_to_utf16(off);
                prop_assert!(u16v <= rope.len_utf16());
                prop_assert!(rope.utf16_to_byte(off) <= rope.len_bytes());
                prop_assert!(rope.byte_to_char(off) <= rope.len_bytes());
                prop_assert!(rope.bytes_from(off).len() <= rope.len_bytes());
                let ba = extra.1.min(off);
                let collected: Vec<u8> = rope.byte_chunks(ba..off).flatten().copied().collect();
                let bs = ba.min(len);
                let be = off.min(len).max(bs);
                prop_assert!(
                    collected.as_slice() == &init.as_bytes()[bs..be],
                    "byte_chunks bytes mismatch"
                );
            }
            Ok(())
        },
    );
}

#[test]
fn builder_equals_insert_large() {
    common::run_prop(
        "builder_equals_insert_large",
        16,
        32,
        (
            common::large_text(),
            proptest::collection::vec(
                prop_oneof![
                    3 => common::large_insert(),
                    2 => common::text(8),
                    1 => Just("\r".to_string()),
                    1 => Just("\n".to_string()),
                ],
                3..10,
            ),
        ),
        |(init, chunks)| {
            let mut builder = RopeBuilder::new();
            let mut inserted = Rope::new();
            let mut model = String::new();
            for c in std::iter::once(&init).chain(chunks.iter()) {
                builder.append(c);
                inserted.insert(inserted.len_bytes(), c).unwrap();
                model.push_str(c);
            }
            let built = builder.finish();
            prop_assert!(built.to_string() == model);
            prop_assert_eq!(&built, &inserted);
            prop_assert_eq!(&built, &Rope::from_str(&model));
            prop_assert_eq!(built.len_lines(), line_starts(&model).len());
            prop_assert_eq!(built.len_utf16(), model.encode_utf16().count());
            prop_assert!(
                common::chunk_bounds(&built).len() - 1 > 1,
                "built rope must be multi-chunk"
            );
            prop_assert!(
                common::chunk_bounds(&inserted).len() - 1 > 1,
                "inserted rope must be multi-chunk"
            );
            common::check_chunk_edges(&built, &model)
        },
    );
}
