mod common;

use common::is_model_boundary;
use nv_text::{Assoc, Bias, Buffer, ChangeSet, Rope, SelRange, Selections, UndoGroup};
use proptest::prelude::*;
use std::ops::Range;

fn char_boundaries(s: &str) -> Vec<usize> {
    s.char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(s.len()))
        .collect()
}

fn rope_boundaries(s: &str) -> Vec<usize> {
    s.char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(s.len()))
        .filter(|&b| {
            !(b > 0 && b < s.len() && s.as_bytes()[b - 1] == b'\r' && s.as_bytes()[b] == b'\n')
        })
        .collect()
}

type RawEdits = Vec<(usize, usize, String)>;

fn normalize(s: &str, raw: &RawEdits, char_only: bool) -> Vec<(Range<usize>, String)> {
    let bounds = if char_only {
        char_boundaries(s)
    } else {
        rope_boundaries(s)
    };
    let n = bounds.len();
    let mut out: Vec<(Range<usize>, String)> = raw
        .iter()
        .map(|(a, b, text)| {
            let (ia, ib) = ((*a % n).min(*b % n), (*a % n).max(*b % n));
            (bounds[ia]..bounds[ib], text.clone())
        })
        .collect();
    out.sort_by_key(|(r, _)| (r.start, r.end));
    let mut kept: Vec<(Range<usize>, String)> = Vec::new();
    for e in out {
        if kept.last().is_none_or(|last| last.0.end <= e.0.start) {
            kept.push(e);
        }
    }
    kept
}

fn model_after(s: &str, edits: &[(Range<usize>, String)]) -> String {
    let mut out = s.to_string();
    for (r, text) in edits.iter().rev() {
        out.replace_range(r.clone(), text);
    }
    out
}

fn raw_edits() -> impl Strategy<Value = RawEdits> {
    proptest::collection::vec((0usize..48, 0usize..48, common::text(5)), 0..6)
}

fn cursor0() -> Selections {
    Selections::single(SelRange::cursor(0))
}

proptest! {
    #![proptest_config(common::config("apply_equals_model", 256))]

    #[test]
    fn apply_equals_model(text in common::text(24), raw in raw_edits()) {
        let edits = normalize(&text, &raw, true);
        let refs: Vec<(Range<usize>, &str)> = edits.iter().map(|(r, t)| (r.clone(), t.as_str())).collect();
        let cs = ChangeSet::from_edits(text.len(), &refs);
        let expected = model_after(&text, &edits);
        let mut rope = Rope::from_str(&text);
        cs.apply(&mut rope).unwrap();
        prop_assert_eq!(cs.len_before(), text.len());
        prop_assert_eq!(cs.len_after(), expected.len());
        prop_assert_eq!(rope.len_bytes(), expected.len());
        prop_assert!(rope.to_string() == expected);
    }
}

proptest! {
    #![proptest_config(common::config("invert_roundtrips", 256))]

    #[test]
    fn invert_roundtrips(text in common::text(24), raw in raw_edits()) {
        let edits = normalize(&text, &raw, true);
        let refs: Vec<(Range<usize>, &str)> = edits.iter().map(|(r, t)| (r.clone(), t.as_str())).collect();
        let before = Rope::from_str(&text);
        let cs = ChangeSet::from_edits(before.len_bytes(), &refs);
        let mut after = before.clone();
        cs.apply(&mut after).unwrap();
        cs.invert(&before).apply(&mut after).unwrap();
        prop_assert!(after.to_string() == text);
        prop_assert_eq!(&after, &before);
    }
}

proptest! {
    #![proptest_config(common::config("compose_equals_sequential_apply", 256))]

    #[test]
    fn compose_equals_sequential_apply(
        text in common::text(20),
        raw1 in raw_edits(),
        raw2 in raw_edits(),
    ) {
        let edits1 = normalize(&text, &raw1, true);
        let refs1: Vec<(Range<usize>, &str)> = edits1.iter().map(|(r, t)| (r.clone(), t.as_str())).collect();
        let a = ChangeSet::from_edits(text.len(), &refs1);
        let s0 = Rope::from_str(&text);
        let mut s1 = s0.clone();
        a.apply(&mut s1).unwrap();

        let mid_text = s1.to_string();
        let edits2 = normalize(&mid_text, &raw2, true);
        let refs2: Vec<(Range<usize>, &str)> = edits2.iter().map(|(r, t)| (r.clone(), t.as_str())).collect();
        let b = ChangeSet::from_edits(s1.len_bytes(), &refs2);

        let mut sequential = s1.clone();
        b.apply(&mut sequential).unwrap();

        let mut composed = s0.clone();
        let ab = a.compose(&b);
        ab.apply(&mut composed).unwrap();
        prop_assert_eq!(&composed, &sequential);
        prop_assert_eq!(ab.len_before(), a.len_before());
        prop_assert_eq!(ab.len_after(), b.len_after());
    }
}

proptest! {
    #![proptest_config(common::config("map_is_monotonic_and_in_range", 256))]

    #[test]
    fn map_is_monotonic_and_in_range(
        text in common::text(24),
        raw in raw_edits(),
        extra_offsets in proptest::collection::vec(0usize..120, 0..24),
    ) {
        let edits = normalize(&text, &raw, true);
        let refs: Vec<(Range<usize>, &str)> = edits.iter().map(|(r, t)| (r.clone(), t.as_str())).collect();
        let cs = ChangeSet::from_edits(text.len(), &refs);
        let mut offsets: Vec<usize> = (0..=text.len()).collect();
        offsets.extend(extra_offsets.into_iter().map(|o| o.min(text.len() + 4)));
        offsets.sort_unstable();

        for assoc in [Assoc::Before, Assoc::After] {
            let mut prev = 0usize;
            for &off in &offsets {
                let mapped = cs.map(off, assoc);
                prop_assert!(mapped >= prev, "non-monotonic {:?} at {}: {} < {}", assoc, off, mapped, prev);
                prop_assert!(mapped <= cs.len_after(), "out of range at {off}: {mapped} > {}", cs.len_after());
                prev = mapped;
            }
        }
        for &off in &offsets {
            prop_assert!(cs.map(off, Assoc::Before) <= cs.map(off, Assoc::After));
        }
    }
}

fn corrupt_edits(s: &str, seed: u8, count: usize) -> Vec<(Range<usize>, String)> {
    let len = s.len();
    let mut out: Vec<(Range<usize>, String)> = Vec::new();
    match seed % 5 {
        0 => {
            if len >= 2 {
                let bounds = rope_boundaries(s);
                if bounds.len() >= 3 {
                    out.push((bounds[2]..bounds[2], "x".into()));
                    out.push((bounds[0]..bounds[2], "y".into()));
                } else {
                    out.push((0..1.min(len), "x".into()));
                    out.push((0..len, "y".into()));
                }
            } else {
                out.push((len + 2..len + 5, "z".into()));
            }
        }
        1 => {
            out.push((len + 1..len + 4, "q".into()));
            out.push((0..(len + 3).max(len + 1), "w".into()));
        }
        2 => {
            if len >= 1 {
                out.push((len.min(4)..1.min(len), "rev".into()));
            }
            out.push((len..len.saturating_sub(1), "r".into()));
        }
        3 => {
            let mid = (0..len)
                .find(|&b| {
                    !s.is_char_boundary(b)
                        || (b > 0 && s.as_bytes()[b - 1] == b'\r' && s.as_bytes()[b] == b'\n')
                })
                .unwrap_or(len + 1);
            out.push((mid..mid, "split".into()));
            out.push((0..mid.saturating_add(1).min(len + 5), "a".into()));
        }
        _ => {
            for k in 0..count {
                let a = (seed as usize * 7 + k * 13) % (len + 8);
                let b = (seed as usize * 11 + k * 5 + 1) % (len + 8);
                out.push((a..b, "m".into()));
            }
        }
    }
    out
}

proptest! {
    #![proptest_config(common::config("invalid_edits_are_errors", 256))]

    #[test]
    fn invalid_edits_are_errors(
        text in common::text(24),
        seed in any::<u8>(),
        count in 1usize..5,
        raw_valid in raw_edits(),
        use_valid in any::<bool>(),
    ) {
        let mut buf = Buffer::new(&text);
        let candidates = if use_valid {
            normalize(&text, &raw_valid, false)
        } else {
            corrupt_edits(&text, seed, count)
        };
        let refs: Vec<(Range<usize>, &str)> =
            candidates.iter().map(|(r, t)| (r.clone(), t.as_str())).collect();

        let rope = buf.rope();
        let mut prev_end = 0;
        let mut expected_ok = true;
        for (r, _) in &refs {
            if r.start > r.end
                || r.start < prev_end
                || r.end > rope.len_bytes()
                || !is_model_boundary(&text, r.start)
                || !is_model_boundary(&text, r.end)
            {
                expected_ok = false;
            }
            prev_end = prev_end.max(r.end);
        }

        let version_before = buf.version();
        let res = buf.edit(&refs, &cursor0(), UndoGroup::Break);
        prop_assert_eq!(res.is_ok(), expected_ok, "edits {:?} expected_ok={}", refs, expected_ok);
        if !expected_ok {
            prop_assert!(buf.text() == text, "failed edit must leave text unchanged");
            prop_assert_eq!(buf.version(), version_before);
        } else {
            let model_edits: Vec<(Range<usize>, String)> =
                candidates.into_iter().map(|(r, t)| (r, t.to_string())).collect();
            prop_assert!(buf.text() == model_after(&text, &model_edits));
        }
    }
}

proptest! {
    #![proptest_config(common::config("buffer_undo_redo_roundtrip", 256))]

    #[test]
    fn buffer_undo_redo_roundtrip(text in common::text(24), raw_steps in proptest::collection::vec(raw_edits(), 1..24)) {
        let mut buf = Buffer::new(&text);
        let mut model = text.clone();
        let mut sel = cursor0();
        let mut applied = 0usize;

        for step in raw_steps {
            let edits = normalize(&model, &step, false);
            let refs: Vec<(Range<usize>, &str)> =
                edits.iter().map(|(r, t)| (r.clone(), t.as_str())).collect();
            let before_version = buf.version();
            let (ver, after_sel) = buf.edit(&refs, &sel, UndoGroup::Break).expect("valid Buffer::edit");
            prop_assert_eq!(ver, buf.version());
            prop_assert!(buf.text() == model_after(&model, &edits));
            if buf.version() != before_version {
                applied += 1;
                model = model_after(&model, &edits);
            }
            sel = after_sel;

            if step.len() % 3 == 0 {
                let bad = [(model.len() + 1..model.len() + 3, "bad")];
                prop_assert!(buf.edit(&bad, &sel, UndoGroup::Break).is_err());
                prop_assert!(buf.text() == model, "invalid edit left text unchanged");
            }
        }
        let final_text = buf.text();

        for i in 0..applied {
            prop_assert!(buf.undo().is_some(), "undo #{i} of {applied} must succeed");
        }
        prop_assert!(buf.undo().is_none(), "history empty after {applied} undos");
        prop_assert!(buf.text() == text, "undo all restores original text");

        for i in 0..applied {
            prop_assert!(buf.redo().is_some(), "redo #{i} of {applied} must succeed");
        }
        prop_assert!(buf.redo().is_none(), "redo history exhausted after {applied} redos");
        prop_assert!(buf.text() == final_text, "redo all restores final text");
    }
}

fn clip_char(s: &str, off: usize, right: bool) -> usize {
    let mut b = off.min(s.len());
    while !s.is_char_boundary(b) {
        if right {
            b += 1;
        } else {
            b -= 1;
        }
    }
    b
}

#[derive(Debug, Clone)]
struct LargeEditSpec {
    off: common::OffSpec,
    span: usize,
    text: String,
}

fn large_edit_specs(max_exclusive: usize) -> impl Strategy<Value = Vec<LargeEditSpec>> {
    let spec = (
        common::off_spec(),
        prop_oneof![1 => 0usize..48, 3 => 1_200usize..12_000],
        common::insert_text(),
    )
        .prop_map(|(off, span, text)| LargeEditSpec { off, span, text });
    proptest::collection::vec(spec, 2..max_exclusive)
}

/// Resolve offset specs against current chunk boundaries into sorted, non-overlapping edits.
/// `char_only` allows splitting CRLF pairs (ChangeSet semantics); otherwise CRLF boundaries apply.
fn resolve_large(
    s: &str,
    rope: &Rope,
    specs: &[LargeEditSpec],
    char_only: bool,
) -> Vec<(Range<usize>, String)> {
    let cb = common::chunk_bounds(rope);
    let len = s.len();
    let mut out: Vec<(Range<usize>, String)> = specs
        .iter()
        .map(|spec| {
            let raw = common::resolve_off(spec.off, len, &cb);
            let a = if char_only {
                clip_char(s, raw, false)
            } else {
                common::model_clip(s, raw, Bias::Left)
            };
            let raw_end = raw.saturating_add(spec.span).min(len).max(a);
            let b = if char_only {
                clip_char(s, raw_end, true)
            } else {
                common::model_clip(s, raw_end, Bias::Right)
            };
            (a..b, spec.text.clone())
        })
        .collect();
    out.sort_by_key(|(r, _)| (r.start, r.end));
    let mut kept: Vec<(Range<usize>, String)> = Vec::new();
    for e in out {
        if kept.last().is_none_or(|last| last.0.end <= e.0.start) {
            kept.push(e);
        }
    }
    kept
}

fn refs_of(edits: &[(Range<usize>, String)]) -> Vec<(Range<usize>, &str)> {
    edits.iter().map(|(r, t)| (r.clone(), t.as_str())).collect()
}

fn large_cs(text: &str, specs: &[LargeEditSpec]) -> (ChangeSet, Vec<(Range<usize>, String)>, Rope) {
    let before = Rope::from_str(text);
    let edits = resolve_large(text, &before, specs, true);
    let cs = ChangeSet::from_edits(text.len(), &refs_of(&edits));
    (cs, edits, before)
}

#[test]
fn apply_equals_model_large() {
    common::run_prop(
        "apply_equals_model_large",
        16,
        32,
        (common::large_text(), large_edit_specs(7)),
        |(text, specs)| {
            let (cs, edits, mut rope) = large_cs(&text, &specs);
            prop_assert!(
                common::chunk_bounds(&rope).len() - 1 > 1,
                "initial rope must be multi-chunk"
            );
            let expected = model_after(&text, &edits);
            cs.apply(&mut rope).unwrap();
            prop_assert_eq!(cs.len_before(), text.len());
            prop_assert_eq!(cs.len_after(), expected.len());
            prop_assert_eq!(rope.len_bytes(), expected.len());
            prop_assert!(rope.to_string() == expected, "apply large text mismatch");
            prop_assert_eq!(rope.len_utf16(), expected.encode_utf16().count());
            if rope.len_bytes() > 1024 {
                prop_assert!(
                    common::chunk_bounds(&rope).len() - 1 > 1,
                    "applied rope must be multi-chunk"
                );
            }
            common::check_chunk_edges(&rope, &expected)
        },
    );
}

#[test]
fn invert_roundtrips_large() {
    common::run_prop(
        "invert_roundtrips_large",
        16,
        32,
        (common::large_text(), large_edit_specs(7)),
        |(text, specs)| {
            let (cs, edits, before) = large_cs(&text, &specs);
            prop_assert!(
                common::chunk_bounds(&before).len() - 1 > 1,
                "initial rope must be multi-chunk"
            );
            let expected = model_after(&text, &edits);
            let mut after = before.clone();
            cs.apply(&mut after).unwrap();
            prop_assert!(
                after.to_string() == expected,
                "apply before invert matches model"
            );
            prop_assert!(after.len_bytes() == cs.len_after());
            cs.invert(&before).apply(&mut after).unwrap();
            prop_assert!(
                after.to_string() == text,
                "invert after apply restores text"
            );
            prop_assert_eq!(&after, &before);
            prop_assert_eq!(after.len_lines(), before.len_lines());
            prop_assert_eq!(after.len_utf16(), before.len_utf16());
            Ok(())
        },
    );
}

#[test]
fn compose_equals_sequential_apply_large() {
    common::run_prop(
        "compose_equals_sequential_apply_large",
        16,
        32,
        (
            common::large_text(),
            large_edit_specs(6),
            large_edit_specs(6),
        ),
        |(text, specs1, specs2)| {
            let (a, edits1, s0) = large_cs(&text, &specs1);
            prop_assert!(
                common::chunk_bounds(&s0).len() - 1 > 1,
                "initial rope must be multi-chunk"
            );
            let mid_model = model_after(&text, &edits1);
            let mut s1 = s0.clone();
            a.apply(&mut s1).unwrap();
            prop_assert!(s1.to_string() == mid_model, "first apply matches model");

            let edits2 = resolve_large(&mid_model, &s1, &specs2, true);
            let b = ChangeSet::from_edits(s1.len_bytes(), &refs_of(&edits2));
            let model_final = model_after(&mid_model, &edits2);
            let mut sequential = s1.clone();
            b.apply(&mut sequential).unwrap();
            prop_assert!(
                sequential.to_string() == model_final,
                "sequential apply matches model"
            );

            let mut composed = s0.clone();
            let ab = a.compose(&b);
            ab.apply(&mut composed).unwrap();
            prop_assert_eq!(&composed, &sequential);
            prop_assert!(
                composed.to_string() == model_final,
                "composed matches model"
            );
            prop_assert_eq!(ab.len_before(), a.len_before());
            prop_assert_eq!(ab.len_after(), b.len_after());
            prop_assert!(composed.len_bytes() == ab.len_after());
            if composed.len_bytes() > 1024 {
                prop_assert!(
                    common::chunk_bounds(&composed).len() - 1 > 1,
                    "composed rope must be multi-chunk"
                );
            }
            common::check_chunk_edges(&composed, &model_final)
        },
    );
}

#[test]
fn map_is_monotonic_and_in_range_large() {
    common::run_prop(
        "map_is_monotonic_and_in_range_large",
        16,
        32,
        (
            common::large_text(),
            large_edit_specs(7),
            proptest::collection::vec(common::off_spec(), 0..16),
        ),
        |(text, specs, extra_specs)| {
            let (cs, _edits, before) = large_cs(&text, &specs);
            let cb = common::chunk_bounds(&before);
            prop_assert!(cb.len() - 1 > 1, "initial rope must be multi-chunk");
            let len = text.len();
            let mut offsets: Vec<usize> = (0..=50).map(|k| len * k / 50).collect();
            let step = (cb.len() / 64).max(1);
            for &b in cb.iter().step_by(step) {
                offsets.extend([
                    b.saturating_sub(3).min(len),
                    b.saturating_sub(1).min(len),
                    b.min(len),
                    (b + 1).min(len),
                    (b + 3).min(len),
                ]);
            }
            for spec in extra_specs {
                offsets.push(common::resolve_off(spec, len, &cb).min(len));
            }
            offsets.sort_unstable();
            offsets.dedup();

            for assoc in [Assoc::Before, Assoc::After] {
                let mut prev = 0usize;
                for &off in &offsets {
                    let mapped = cs.map(off, assoc);
                    prop_assert!(
                        mapped >= prev,
                        "non-monotonic {:?} at {}: {} < {}",
                        assoc,
                        off,
                        mapped,
                        prev
                    );
                    prop_assert!(
                        mapped <= cs.len_after(),
                        "out of range at {}: {} > {}",
                        off,
                        mapped,
                        cs.len_after()
                    );
                    prev = mapped;
                }
            }
            for &off in &offsets {
                prop_assert!(cs.map(off, Assoc::Before) <= cs.map(off, Assoc::After));
            }
            Ok(())
        },
    );
}

fn corrupt_large(
    text: &str,
    rope: &Rope,
    cb: &[usize],
    specs: &[LargeEditSpec],
    seed: u8,
) -> Vec<(Range<usize>, String)> {
    match seed % 5 {
        0 => {
            let b = cb[1];
            vec![
                (b..b.saturating_add(1500), "overlap-a".into()),
                (
                    b.saturating_add(300)..b.saturating_add(2600),
                    "overlap-b".into(),
                ),
            ]
        }
        1 => {
            let len = text.len();
            let mut found = None;
            for &c in &cb[1..cb.len() - 1] {
                for cand in [c.saturating_sub(2), c.saturating_sub(1), c, c + 1, c + 2] {
                    if cand < len && !is_model_boundary(text, cand) {
                        found = Some(cand);
                        break;
                    }
                }
                if found.is_some() {
                    break;
                }
            }
            let off = found.unwrap_or(len + 1);
            vec![
                (off..off, "split".into()),
                (off..off.saturating_add(1800), "span".into()),
            ]
        }
        2 => vec![(cb[2]..cb[1], "reversed".into())],
        3 => {
            let len = text.len();
            vec![
                (0..0, "x".repeat(1800)),
                (
                    len.saturating_add(1)..len.saturating_add(1800),
                    "oob".into(),
                ),
            ]
        }
        _ => {
            let mut out = resolve_large(text, rope, specs, false);
            if out.len() >= 2 {
                out.reverse();
            } else {
                out = vec![
                    (cb[1]..cb[1].saturating_add(1200), "x".repeat(1500)),
                    (0..3, "y".into()),
                ];
            }
            out
        }
    }
}

#[test]
fn invalid_edits_are_errors_large() {
    common::run_prop(
        "invalid_edits_are_errors_large",
        16,
        32,
        (
            common::large_text(),
            any::<u8>(),
            large_edit_specs(6),
            any::<bool>(),
        ),
        |(text, seed, raw_specs, use_valid)| {
            let mut buf = Buffer::new(&text);
            let cb = common::chunk_bounds(buf.rope());
            prop_assert!(cb.len() - 1 > 1, "initial rope must be multi-chunk");
            let candidates = if use_valid {
                resolve_large(&text, buf.rope(), &raw_specs, false)
            } else {
                corrupt_large(&text, buf.rope(), &cb, &raw_specs, seed)
            };
            let refs = refs_of(&candidates);

            let mut prev_end = 0;
            let mut expected_ok = true;
            for (r, _) in &refs {
                if r.start > r.end
                    || r.start < prev_end
                    || r.end > buf.rope().len_bytes()
                    || !is_model_boundary(&text, r.start)
                    || !is_model_boundary(&text, r.end)
                {
                    expected_ok = false;
                }
                prev_end = prev_end.max(r.end);
            }

            let version_before = buf.version();
            let res = buf.edit(&refs, &cursor0(), UndoGroup::Break);
            prop_assert_eq!(
                res.is_ok(),
                expected_ok,
                "large edits {:?} expected_ok={}",
                refs,
                expected_ok
            );
            if !expected_ok {
                prop_assert!(buf.text() == text, "failed edit must leave text unchanged");
                prop_assert_eq!(buf.version(), version_before);
            } else {
                prop_assert!(buf.text() == model_after(&text, &candidates));
                if buf.text().len() > 1024 {
                    prop_assert!(
                        common::chunk_bounds(buf.rope()).len() - 1 > 1,
                        "edited rope must be multi-chunk"
                    );
                }
            }
            Ok(())
        },
    );
}

#[test]
fn buffer_undo_redo_roundtrip_large() {
    common::run_prop(
        "buffer_undo_redo_roundtrip_large",
        16,
        32,
        (
            common::large_text(),
            proptest::collection::vec(large_edit_specs(4), 4..10),
        ),
        |(text, raw_steps)| {
            let mut buf = Buffer::new(&text);
            prop_assert!(
                common::chunk_bounds(buf.rope()).len() - 1 > 1,
                "initial rope must be multi-chunk"
            );
            let mut model = text.clone();
            let mut sel = cursor0();
            let mut stack = vec![text.clone()];

            for (step_idx, specs) in raw_steps.into_iter().enumerate() {
                let edits = resolve_large(&model, buf.rope(), &specs, false);
                let before_version = buf.version();
                let (ver, after_sel) = buf
                    .edit(&refs_of(&edits), &sel, UndoGroup::Break)
                    .expect("valid large Buffer::edit");
                prop_assert_eq!(ver, buf.version());
                let next_model = model_after(&model, &edits);
                prop_assert!(buf.text() == next_model, "large Buffer::edit matches model");
                if buf.version() != before_version {
                    model = next_model;
                    stack.push(model.clone());
                }
                sel = after_sel;

                if step_idx % 3 == 0 {
                    let v = buf.version();
                    let bad = [(model.len() + 1..model.len() + 1800, "bad".to_string())];
                    let res = buf.edit(
                        &[(bad[0].0.clone(), bad[0].1.as_str())],
                        &sel,
                        UndoGroup::Break,
                    );
                    prop_assert!(res.is_err(), "out-of-range large edit must be rejected");
                    prop_assert!(buf.text() == model, "invalid edit left text unchanged");
                    prop_assert_eq!(buf.version(), v, "invalid edit left version unchanged");
                    common::check_chunk_edges(buf.rope(), &model)?;
                }
            }
            let applied = stack.len() - 1;
            let final_text = buf.text();

            for i in 0..applied {
                prop_assert!(
                    buf.undo().is_some(),
                    "undo #{} of {} must succeed",
                    i,
                    applied
                );
                let expected = &stack[applied - 1 - i];
                prop_assert!(
                    buf.text() == expected.as_str(),
                    "undo #{} matches model snapshot",
                    i
                );
            }
            prop_assert!(
                buf.undo().is_none(),
                "history empty after {} undos",
                applied
            );
            prop_assert!(buf.text() == text, "undo all restores original text");
            prop_assert!(
                common::chunk_bounds(buf.rope()).len() - 1 > 1,
                "restored original rope is multi-chunk"
            );

            for i in 0..applied {
                prop_assert!(
                    buf.redo().is_some(),
                    "redo #{} of {} must succeed",
                    i,
                    applied
                );
                prop_assert!(
                    buf.text() == stack[i + 1],
                    "redo #{} matches model snapshot",
                    i
                );
            }
            prop_assert!(
                buf.redo().is_none(),
                "redo history exhausted after {} redos",
                applied
            );
            prop_assert!(buf.text() == final_text, "redo all restores final text");
            if buf.rope().len_bytes() > 1024 {
                prop_assert!(
                    common::chunk_bounds(buf.rope()).len() - 1 > 1,
                    "redone rope is multi-chunk"
                );
            }
            Ok(())
        },
    );
}
