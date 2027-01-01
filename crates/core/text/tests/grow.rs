//! A file that is still loading: its text grows at the end, without the inserted text in the
//! change log.
use nv_text::{Assoc, Buffer, ChangeSet, Op, Rope, SharedBuffer, TextError};

#[test]
fn growing_maps_offsets_like_an_insert_at_the_end() {
    let (old, more) = ("one\ntwo", "\nthree\n");
    let grown = ChangeSet::grown(old.len(), more.len());
    let insert = ChangeSet::from_edits(old.len(), &[(old.len()..old.len(), more)]);
    assert_eq!(grown.len_before(), insert.len_before());
    assert_eq!(grown.len_after(), insert.len_after());
    assert_eq!(grown.changed_ranges(), insert.changed_ranges());
    for at in 0..=old.len() {
        for assoc in [Assoc::Before, Assoc::After] {
            assert_eq!(
                grown.map(at, assoc),
                insert.map(at, assoc),
                "{at} {assoc:?}"
            );
        }
    }
    let text = Rope::from_str(&format!("{old}{more}"));
    let mut back = text.clone();
    grown.invert(&Rope::from_str(old)).apply(&mut back).unwrap();
    assert_eq!(back.to_string(), old);
}

#[test]
fn a_growing_change_cannot_be_applied_without_its_text() {
    let mut rope = Rope::from_str("one\n");
    assert!(ChangeSet::grown(4, 3).apply(&mut rope).is_err());
    assert_eq!(rope.to_string(), "one\n");
    assert!(ChangeSet::grown(4, 0).is_identity());
}

#[test]
fn a_buffer_grows_without_undo_and_tells_its_readers() {
    let buffer = SharedBuffer::new(Buffer::from_rope(Rope::from_str("one\n")));
    let mut b = buffer.borrow_mut();
    let reader = b.open_reader();
    let (version, clean) = (b.version(), b.alternative_version());
    b.grow_to(Rope::from_str("one\ntwo\n")).unwrap();
    b.grow_to(Rope::from_str("one\ntwo\n")).unwrap();
    assert_eq!(b.version(), version + 1, "the same text again is no change");
    assert_eq!(b.alternative_version(), clean);
    assert!(b.undo().is_none());
    let changes = b.read_changes(reader);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].changes.ops(), [Op::Retain(4), Op::Grow(4)]);
    assert_eq!(changes[0].text_after.to_string(), "one\ntwo\n");
    assert!(matches!(
        b.grow_to(Rope::from_str("one")),
        Err(TextError::LengthMismatch { .. })
    ));
    assert_eq!(b.rope().to_string(), "one\ntwo\n");
}
