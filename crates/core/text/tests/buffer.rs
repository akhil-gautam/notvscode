use nv_text::{
    Assoc, Bias, Buffer, LineEnding, Marker, Rope, SelRange, Selections, TextEdit, UndoGroup,
};
use proptest::prelude::*;
use std::time::{Duration, Instant};

fn cursors(offs: &[usize]) -> Selections {
    Selections::from_ranges(offs.iter().map(|&o| SelRange::cursor(o)).collect(), 0)
}

#[test]
fn new_buffer_detects_line_ending() {
    assert_eq!(Buffer::new("a\nb").line_ending(), LineEnding::Lf);
    assert_eq!(Buffer::new("a\r\nb\nc").line_ending(), LineEnding::CrLf);
    assert_eq!(Buffer::new("abc").line_ending(), LineEnding::Lf);
    assert_eq!(LineEnding::CrLf.as_str(), "\r\n");
}

#[test]
fn line_ending_detect_first_break_wins() {
    let detect = |s: &str| LineEnding::detect(&Rope::from_str(s));
    assert_eq!(detect("a\r\nb"), LineEnding::CrLf);
    assert_eq!(detect("a\nb"), LineEnding::Lf);
    assert_eq!(detect("abc"), LineEnding::Lf);
    assert_eq!(detect("\r\n"), LineEnding::CrLf);
    assert_eq!(detect("a\rb"), LineEnding::Cr);
    assert_eq!(detect(""), LineEnding::Lf);
    assert_eq!(detect("a\rb\r\nc"), LineEnding::Cr, "first break wins");
    assert_eq!(detect("a\nb\r\nc"), LineEnding::Lf, "first break wins");
    assert_eq!(LineEnding::Cr.as_str(), "\r");
}

#[test]
fn edit_bumps_version_and_maps_selections() {
    let mut b = Buffer::new("ab");
    let v0 = b.version();
    let (v1, sel) = b
        .edit(&[(1..1, "X")], &cursors(&[1]), UndoGroup::Break)
        .unwrap();
    assert!(v1 > v0);
    assert_eq!(b.text(), "aXb");
    assert_eq!(sel.primary().head, 2);
    assert!(
        b.edit(&[(9..9, "X")], &cursors(&[0]), UndoGroup::Break)
            .is_err(),
        "bad offset is an error, not a panic"
    );
}

#[test]
fn undo_on_empty_history_is_noop() {
    let mut b = Buffer::new("abc");
    assert_eq!(b.undo(), None);
    assert_eq!(b.redo(), None);
    assert_eq!(b.text(), "abc");
}

#[test]
fn undo_restores_text_and_selections_before() {
    let mut b = Buffer::new("hello");
    let before = Selections::single(SelRange::new(0, 5));
    b.edit(&[(0..5, "HELLO")], &before, UndoGroup::Break)
        .unwrap();
    assert_eq!(b.text(), "HELLO");
    let restored = b.undo().unwrap();
    assert_eq!(b.text(), "hello");
    assert_eq!(restored, before);
    let after = b.redo().unwrap();
    assert_eq!(b.text(), "HELLO");
    assert_eq!(after.primary().range(), 0..5);
}

#[test]
fn new_edit_clears_redo() {
    let mut b = Buffer::new("a");
    b.edit(&[(1..1, "b")], &cursors(&[1]), UndoGroup::Break)
        .unwrap();
    b.undo();
    b.edit(&[(1..1, "c")], &cursors(&[1]), UndoGroup::Break)
        .unwrap();
    assert_eq!(b.redo(), None);
    assert_eq!(b.text(), "ac");
}

#[test]
fn multi_cursor_typing_is_one_undo_step() {
    let mut b = Buffer::new("ababab");
    let sel = cursors(&[0, 2, 4]);
    let t0 = Instant::now();
    let (_, sel) = b
        .edit_at(
            t0,
            &[(0..0, "X"), (2..2, "X"), (4..4, "X")],
            &sel,
            UndoGroup::Auto,
        )
        .unwrap();
    let edits: Vec<_> = sel.ranges().iter().map(|r| (r.head..r.head, "Y")).collect();
    b.edit_at(
        t0 + Duration::from_millis(50),
        &edits,
        &sel,
        UndoGroup::Auto,
    )
    .unwrap();
    assert_eq!(b.text(), "XYabXYabXYab");
    b.undo();
    assert_eq!(
        b.text(),
        "ababab",
        "both typing rounds grouped into one step"
    );
}

#[test]
fn typing_groups_within_interval_but_not_after() {
    let mut b = Buffer::new("");
    let t0 = Instant::now();
    b.edit_at(t0, &[(0..0, "a")], &cursors(&[0]), UndoGroup::Auto)
        .unwrap();
    b.edit_at(
        t0 + Duration::from_millis(100),
        &[(1..1, "b")],
        &cursors(&[1]),
        UndoGroup::Auto,
    )
    .unwrap();
    b.edit_at(
        t0 + Duration::from_millis(900),
        &[(2..2, "c")],
        &cursors(&[2]),
        UndoGroup::Auto,
    )
    .unwrap();
    assert_eq!(b.text(), "abc");
    b.undo();
    assert_eq!(b.text(), "ab");
    b.undo();
    assert_eq!(b.text(), "");
}

#[test]
fn newline_and_kind_change_are_undo_stops() {
    let mut b = Buffer::new("");
    let t0 = Instant::now();
    b.edit_at(t0, &[(0..0, "a")], &cursors(&[0]), UndoGroup::Auto)
        .unwrap();
    b.edit_at(t0, &[(1..1, "\n")], &cursors(&[1]), UndoGroup::Auto)
        .unwrap();
    b.edit_at(t0, &[(2..2, "b")], &cursors(&[2]), UndoGroup::Auto)
        .unwrap();
    b.edit_at(t0, &[(2..3, "")], &cursors(&[3]), UndoGroup::Auto)
        .unwrap(); // backspace: delete kind
    b.edit_at(t0, &[(1..2, "")], &cursors(&[2]), UndoGroup::Auto)
        .unwrap(); // backspace again: groups with previous delete
    assert_eq!(b.text(), "a");
    b.undo();
    assert_eq!(b.text(), "a\nb", "two backspaces are one group");
    b.undo();
    assert_eq!(
        b.text(),
        "a",
        "a newline starts a group that the typing after it joins"
    );
    b.undo();
    assert_eq!(b.text(), "");
}

#[test]
fn break_undo_group_forces_new_step() {
    let mut b = Buffer::new("");
    let t0 = Instant::now();
    b.edit_at(t0, &[(0..0, "a")], &cursors(&[0]), UndoGroup::Auto)
        .unwrap();
    b.break_undo_group();
    b.edit_at(t0, &[(1..1, "b")], &cursors(&[1]), UndoGroup::Auto)
        .unwrap();
    b.undo();
    assert_eq!(b.text(), "a");
}

#[test]
fn markers_remap_through_edits() {
    let mut b = Buffer::new("hello world");
    let id = b.markers_mut().insert(Marker {
        range: 6..11,
        start_bias: Assoc::After,
        end_bias: Assoc::Before,
        kind: 1,
    });
    b.edit(&[(0..0, ">> ")], &cursors(&[0]), UndoGroup::Break)
        .unwrap();
    assert_eq!(b.markers().get(id).unwrap().range, 9..14);
    b.edit(&[(9..14, "")], &cursors(&[9]), UndoGroup::Break)
        .unwrap();
    assert_eq!(b.markers().get(id).unwrap().range, 9..9);
    assert!(b.markers_mut().remove(id).is_some());
    assert_eq!(b.markers().len(), 0);
}

#[test]
fn apply_edits_sorts_edits_and_breaks_group() {
    let mut b = Buffer::new("abc");
    let t0 = Instant::now();
    b.edit_at(t0, &[(3..3, "d")], &cursors(&[3]), UndoGroup::Auto)
        .unwrap();
    let edits = vec![
        TextEdit {
            range: 2..3,
            new_text: "C".into(),
        },
        TextEdit {
            range: 0..1,
            new_text: "A".into(),
        },
    ];
    let (_, sel) = b.apply_edits(&edits, &cursors(&[4])).unwrap();
    assert_eq!(b.text(), "AbCd");
    assert_eq!(sel.primary().head, 4);
    b.undo();
    assert_eq!(b.text(), "abcd", "external edit is its own undo step");
}

#[test]
fn replacing_newline_with_cr_edits_and_undoes_cleanly() {
    let mut b = Buffer::new("a\nb");
    b.edit(&[(1..2, "\r")], &cursors(&[0]), UndoGroup::Break)
        .unwrap();
    assert_eq!(b.text(), "a\rb");
    b.undo().unwrap();
    assert_eq!(b.text(), "a\nb");
    b.redo().unwrap();
    assert_eq!(b.text(), "a\rb");
}

#[test]
fn failed_edit_leaves_buffer_unchanged() {
    let mut b = Buffer::new("aé");
    b.edit(&[(0..0, "X")], &cursors(&[0]), UndoGroup::Break)
        .unwrap();
    let id = b.markers_mut().insert(Marker {
        range: 1..2,
        start_bias: Assoc::After,
        end_bias: Assoc::Before,
        kind: 1,
    });
    let (text, version, undo_len) = (b.text(), b.version(), b.history().undo_len());
    let marker = b.markers().get(id).unwrap().range.clone();
    for bad in [(1..3, ""), (9..9, "X"), (3..3, "X")] {
        assert!(
            b.edit(&[(bad.0.clone(), bad.1)], &cursors(&[0]), UndoGroup::Break)
                .is_err(),
            "{bad:?}"
        );
        assert_eq!(b.text(), text);
        assert_eq!(b.version(), version);
        assert_eq!(b.history().undo_len(), undo_len);
        assert_eq!(b.markers().get(id).unwrap().range, marker);
    }
    b.undo().unwrap();
    assert_eq!(
        b.text(),
        "aé",
        "undo after failed edits restores the prior text"
    );
}

#[test]
fn unsorted_or_overlapping_edits_are_rejected() {
    let mut b = Buffer::new("abc");
    assert!(
        b.edit(
            &[(2..2, "X"), (0..0, "Y")],
            &cursors(&[0]),
            UndoGroup::Break
        )
        .is_err()
    );
    assert!(
        b.edit(
            &[(0..2, "X"), (1..3, "Y")],
            &cursors(&[0]),
            UndoGroup::Break
        )
        .is_err()
    );
    assert_eq!(b.text(), "abc");
    assert_eq!(b.version(), 0);
    assert!(!b.history().can_undo());
}

#[test]
fn identity_edit_is_not_recorded() {
    let mut b = Buffer::new("ab");
    b.edit(&[(2..2, "c")], &cursors(&[2]), UndoGroup::Break)
        .unwrap();
    b.undo().unwrap();
    let (version, undo_len, redo_len) =
        (b.version(), b.history().undo_len(), b.history().redo_len());
    assert_eq!(redo_len, 1);
    let empty: [(std::ops::Range<usize>, &str); 0] = [];
    let (v, sel) = b.edit(&empty, &cursors(&[1]), UndoGroup::Auto).unwrap();
    assert_eq!((v, sel), (version, cursors(&[1])));
    b.edit(&[(0..0, "")], &cursors(&[0]), UndoGroup::Auto)
        .unwrap();
    assert_eq!(b.version(), version);
    assert_eq!(b.history().undo_len(), undo_len);
    assert_eq!(
        b.history().redo_len(),
        redo_len,
        "pending redo survives identity edits"
    );
    assert!(b.redo().is_some());
}

// ---- edits that join or split a CR/LF pair ----

/// Every selection end and marker endpoint sits on a boundary that does not split `\r\n`.
fn assert_all_on_boundaries(b: &Buffer, sel: &Selections) {
    let rope = b.rope();
    for r in sel.ranges() {
        assert!(
            rope.is_boundary(r.anchor),
            "anchor {} in {:?}",
            r.anchor,
            rope
        );
        assert!(rope.is_boundary(r.head), "head {} in {:?}", r.head, rope);
    }
    for (_, m) in b.markers().iter() {
        assert!(m.range.start <= m.range.end, "{:?}", m.range);
        assert!(
            rope.is_boundary(m.range.start),
            "{:?} in {:?}",
            m.range,
            rope
        );
        assert!(rope.is_boundary(m.range.end), "{:?} in {:?}", m.range, rope);
    }
}

fn round_trip(initial: &str, edit: (std::ops::Range<usize>, &str), cursor: usize, edited: &str) {
    let mut b = Buffer::new(initial);
    let (_, sel) = b
        .edit(&[edit], &cursors(&[cursor]), UndoGroup::Break)
        .unwrap();
    assert_eq!(b.text(), edited);
    assert_all_on_boundaries(&b, &sel);
    let sel = b.undo().expect("undo");
    assert_eq!(b.text(), initial);
    assert_all_on_boundaries(&b, &sel);
    let sel = b.redo().expect("redo");
    assert_eq!(b.text(), edited);
    assert_all_on_boundaries(&b, &sel);
    let sel = b.undo().expect("second undo");
    assert_eq!(b.text(), initial);
    assert_all_on_boundaries(&b, &sel);
}

#[test]
fn delete_joining_cr_and_lf_undoes() {
    round_trip("a\rX\nb", (2..3, ""), 3, "a\r\nb");
}

#[test]
fn insert_ending_in_cr_before_lf_undoes() {
    round_trip("a\nb", (1..1, "x\r"), 1, "ax\r\nb");
}

#[test]
fn enter_after_lone_cr_undoes() {
    round_trip("a\rb", (2..2, "\n"), 2, "a\r\nb");
}

#[test]
fn replace_between_cr_and_lf_keeps_them_apart() {
    round_trip("a\rX\nb", (2..3, "Y"), 3, "a\rY\nb");
}

#[test]
fn cursor_and_markers_between_cr_and_lf_are_clipped_before_cr() {
    let mut b = Buffer::new("a\rX\nb");
    let empty = b.markers_mut().insert(Marker {
        range: 3..3,
        start_bias: Assoc::Before,
        end_bias: Assoc::After,
        kind: 0,
    });
    let spans = b.markers_mut().insert(Marker {
        range: 0..3,
        start_bias: Assoc::After,
        end_bias: Assoc::Before,
        kind: 0,
    });
    let (_, sel) = b
        .edit(&[(2..3, "")], &cursors(&[3]), UndoGroup::Break)
        .unwrap();
    assert_eq!(b.text(), "a\r\nb");
    assert_eq!(sel.primary().head, 1, "cursor moves before the \\r");
    assert_eq!(b.markers().get(empty).unwrap().range, 1..1);
    assert_eq!(b.markers().get(spans).unwrap().range, 0..1);
    assert_all_on_boundaries(&b, &sel);
    // The next keystroke at the returned cursor succeeds.
    let h = sel.primary().head;
    b.edit(&[(h..h, "Z")], &sel, UndoGroup::Break).unwrap();
    assert_eq!(b.text(), "aZ\r\nb");
}

fn cr_text(max: usize) -> impl Strategy<Value = String> {
    proptest::collection::vec(
        prop_oneof![Just("a"), Just("é"), Just("\r"), Just("\n"), Just("\r\n")],
        0..max,
    )
    .prop_map(|v| v.concat())
}

proptest! {
    #[test]
    fn undo_redo_round_trips_with_cr_lf(
        initial in cr_text(12),
        steps in proptest::collection::vec((0usize..40, 0usize..40, cr_text(4), 0usize..40), 1..20),
        marks in proptest::collection::vec((0usize..40, 0usize..40), 3),
    ) {
        let mut b = Buffer::new(&initial);
        let biases = [
            (Assoc::Before, Assoc::After),
            (Assoc::After, Assoc::Before),
            (Assoc::After, Assoc::After),
        ];
        for ((x, y), (sb, eb)) in marks.iter().zip(biases) {
            let r = b.rope();
            let (s, e) = (r.clip(*x.min(y), Bias::Left), r.clip(*x.max(y), Bias::Right));
            b.markers_mut().insert(Marker { range: s..e, start_bias: sb, end_bias: eb, kind: 0 });
        }
        assert_all_on_boundaries(&b, &cursors(&[0]));
        for (x, y, t, c) in steps {
            let r = b.rope();
            let (s, e) = (r.clip(x.min(y), Bias::Left), r.clip(x.max(y), Bias::Right));
            let c = r.clip(c, Bias::Right);
            let before = Selections::from_ranges(vec![SelRange::new(s, e), SelRange::cursor(c)], 0);
            if let Ok((_, sel)) = b.edit_at(Instant::now(), &[(s..e, t.as_str())], &before, UndoGroup::Break) {
                assert_all_on_boundaries(&b, &sel);
            }
        }
        let edited = b.text();
        while let Some(sel) = b.undo() {
            assert_all_on_boundaries(&b, &sel);
        }
        prop_assert_eq!(b.text(), initial);
        while let Some(sel) = b.redo() {
            assert_all_on_boundaries(&b, &sel);
        }
        prop_assert_eq!(b.text(), edited);
    }
}

/// VS Code's `alternativeVersionId`: undo back to a state gives that state's id again, so a
/// document saved there reads clean; any new edit (or one merged into the saved step) gets
/// a fresh id.
#[test]
fn alternative_version_returns_to_an_undone_state() {
    let mut b = Buffer::new("");
    let t0 = Instant::now();
    assert_eq!(b.alternative_version(), 0);
    b.edit_at(t0, &[(0..0, "a")], &cursors(&[0]), UndoGroup::Auto)
        .unwrap();
    let after_a = b.alternative_version();
    assert_ne!(after_a, 0);
    b.break_undo_group();
    b.edit_at(t0, &[(1..1, "b")], &cursors(&[1]), UndoGroup::Auto)
        .unwrap();
    let after_b = b.alternative_version();
    assert_ne!(after_b, after_a);
    b.undo().unwrap();
    assert_eq!(b.alternative_version(), after_a);
    b.redo().unwrap();
    assert_eq!(b.alternative_version(), after_b);
    b.undo().unwrap();
    b.undo().unwrap();
    assert_eq!(b.alternative_version(), 0);
    b.redo().unwrap();
    // A new edit after an undo is a new state, not the undone one.
    b.edit_at(t0, &[(1..1, "c")], &cursors(&[1]), UndoGroup::Auto)
        .unwrap();
    let after_c = b.alternative_version();
    assert!(![0, after_a, after_b].contains(&after_c));
    // Typing merged into the step also changes the state.
    b.edit_at(t0, &[(2..2, "d")], &cursors(&[2]), UndoGroup::Auto)
        .unwrap();
    assert_ne!(b.alternative_version(), after_c);
    assert_eq!(b.history().undo_len(), 2, "d joined c's step");
}

/// Dirty tracking on top of [`History::alternative_version`]: a document saved at id `saved`
/// is clean exactly when the buffer's id equals it.
#[test]
fn alternative_version_tracks_a_saved_state() {
    let mut b = Buffer::new("");
    let t0 = Instant::now();
    let type_at = |b: &mut Buffer, at: usize, s: &str| {
        b.break_undo_group();
        b.edit_at(t0, &[(at..at, s)], &cursors(&[at]), UndoGroup::Auto)
            .unwrap();
    };
    type_at(&mut b, 0, "a");
    type_at(&mut b, 1, "b");
    let saved = b.alternative_version();
    b.break_undo_group(); // the undo stop a save pushes

    // Undo back to the saved version reports clean.
    type_at(&mut b, 2, "c");
    assert_ne!(b.alternative_version(), saved, "an edit is dirty");
    b.undo().unwrap();
    assert_eq!(b.text(), "ab");
    assert_eq!(b.alternative_version(), saved, "undo to the save is clean");

    // Redo past it reports dirty; undo past it too.
    b.redo().unwrap();
    assert_ne!(
        b.alternative_version(),
        saved,
        "redo past the save is dirty"
    );
    b.undo().unwrap();
    b.undo().unwrap();
    assert_eq!(b.text(), "a");
    assert_ne!(
        b.alternative_version(),
        saved,
        "undo past the save is dirty"
    );

    // An edit after undo is dirty even when it recreates the saved text.
    type_at(&mut b, 1, "b");
    assert_eq!(b.text(), "ab");
    assert_ne!(
        b.alternative_version(),
        saved,
        "same text, new history state"
    );
}
