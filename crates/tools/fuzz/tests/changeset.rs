mod common;

use nv_text::{Assoc, Buffer, ChangeSet, Rope, SelRange, Selections, UndoGroup};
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
        prop_assert_eq!(after, before);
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
        prop_assert_eq!(composed, sequential);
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
                prop_assert!(mapped >= prev, "non-monotonic {assoc:?} at {off}: {mapped} < {prev}");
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

fn is_model_boundary(s: &str, off: usize) -> bool {
    off <= s.len()
        && s.is_char_boundary(off)
        && !(off > 0
            && off < s.len()
            && s.as_bytes()[off - 1] == b'\r'
            && s.as_bytes()[off] == b'\n')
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
