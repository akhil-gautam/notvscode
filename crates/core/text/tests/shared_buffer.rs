use nv_text::{Buffer, SelRange, Selections, SharedBuffer, UndoGroup};

fn cursor(o: usize) -> Selections {
    Selections::single(SelRange::cursor(o))
}

#[test]
fn two_readers_each_see_every_change_once() {
    let shared = SharedBuffer::new(Buffer::new("abc"));
    let (r1, r2) = {
        let mut b = shared.borrow_mut();
        (b.open_reader(), b.open_reader())
    };
    shared
        .borrow_mut()
        .edit(&[(0..0, "X")], &cursor(0), UndoGroup::Break)
        .unwrap();
    assert_eq!(shared.borrow_mut().read_changes(r1).len(), 1);
    assert_eq!(
        shared.borrow_mut().read_changes(r1).len(),
        0,
        "r1 read it already"
    );
    assert_eq!(
        shared.borrow_mut().read_changes(r2).len(),
        1,
        "r2 has its own cursor"
    );
    shared
        .borrow_mut()
        .edit(&[(0..0, "Y")], &cursor(0), UndoGroup::Break)
        .unwrap();
    assert_eq!(shared.borrow_mut().read_changes(r1).len(), 1);
    assert_eq!(shared.borrow_mut().read_changes(r2).len(), 1);
}

#[test]
fn a_reader_opened_late_sees_only_later_changes() {
    let shared = SharedBuffer::new(Buffer::new("abc"));
    let early = shared.borrow_mut().open_reader();
    shared
        .borrow_mut()
        .edit(&[(0..0, "X")], &cursor(0), UndoGroup::Break)
        .unwrap();
    let late = shared.borrow_mut().open_reader();
    assert_eq!(shared.borrow_mut().read_changes(late).len(), 0);
    shared
        .borrow_mut()
        .edit(&[(0..0, "Y")], &cursor(0), UndoGroup::Break)
        .unwrap();
    assert_eq!(shared.borrow_mut().read_changes(late).len(), 1);
    assert_eq!(shared.borrow_mut().read_changes(early).len(), 2);
}

#[test]
fn closing_a_reader_lets_the_log_shrink() {
    let shared = SharedBuffer::new(Buffer::new("abc"));
    let (r1, r2) = {
        let mut b = shared.borrow_mut();
        (b.open_reader(), b.open_reader())
    };
    shared
        .borrow_mut()
        .edit(&[(0..0, "X")], &cursor(0), UndoGroup::Break)
        .unwrap();
    shared.borrow_mut().read_changes(r1);
    assert_eq!(shared.borrow().log_len(), 1, "r2 has not read it");
    shared.borrow_mut().close_reader(r2);
    assert_eq!(shared.borrow().log_len(), 0);
    assert!(
        shared.borrow_mut().read_changes(r2).is_empty(),
        "an unknown reader reads nothing"
    );
}

#[test]
fn a_shared_buffer_has_no_implicit_reader_to_leave_the_log_growing() {
    let shared = SharedBuffer::new(Buffer::new("abc"));
    shared
        .borrow_mut()
        .edit(&[(0..0, "X")], &cursor(0), UndoGroup::Break)
        .unwrap();
    assert_eq!(shared.borrow().log_len(), 0);
}

#[test]
fn undo_through_one_handle_is_visible_through_the_other() {
    let a = SharedBuffer::new(Buffer::new("abc"));
    let b = a.clone();
    assert!(a.ptr_eq(&b));
    a.borrow_mut()
        .edit(&[(3..3, "d")], &cursor(3), UndoGroup::Break)
        .unwrap();
    assert_eq!(b.borrow().text(), "abcd");
    b.borrow_mut().undo().unwrap();
    assert_eq!(a.borrow().text(), "abc");
    assert_eq!(
        a.borrow().alternative_version(),
        b.borrow().alternative_version()
    );
}

#[test]
fn readers_share_one_copy_of_each_change() {
    let shared = SharedBuffer::new(Buffer::new("abc"));
    let (r1, r2) = {
        let mut b = shared.borrow_mut();
        (b.open_reader(), b.open_reader())
    };
    shared
        .borrow_mut()
        .edit(&[(0..0, "a long paste")], &cursor(0), UndoGroup::Break)
        .unwrap();
    let a = shared.borrow_mut().read_changes(r1);
    let b = shared.borrow_mut().read_changes(r2);
    assert!(
        std::rc::Rc::ptr_eq(&a[0].changes, &b[0].changes),
        "the inserted text is not copied per reader"
    );
}

#[test]
fn a_reader_that_never_reads_is_named_once_the_log_outgrows_the_warning_length() {
    use nv_text::LOG_WARN_LEN;
    let shared = SharedBuffer::new(Buffer::new(""));
    let (reads, never) = {
        let mut b = shared.borrow_mut();
        (b.open_reader(), b.open_reader())
    };
    for i in 0..LOG_WARN_LEN + 5 {
        let mut b = shared.borrow_mut();
        b.edit(&[(0..0, "x")], &cursor(0), UndoGroup::Break)
            .unwrap();
        b.read_changes(reads);
        if i + 1 < LOG_WARN_LEN {
            assert!(b.lagging_readers(LOG_WARN_LEN).is_empty(), "not yet");
        }
        if i + 1 == LOG_WARN_LEN {
            // The instant the warning fires, it has to name the reader.
            assert_eq!(b.lagging_readers(LOG_WARN_LEN), [never]);
        }
    }
    let b = shared.borrow();
    assert!(b.log_len() > LOG_WARN_LEN, "the idle reader pins the log");
    assert_eq!(b.lagging_readers(LOG_WARN_LEN), [never]);
}
