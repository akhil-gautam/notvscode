//! The view-state memento: per file and group, bounded.
use nv_workspace::{
    GroupId,
    session::ViewState,
    view_memento::{MAX_REMEMBERED_FILES, ViewMemento},
};
use std::path::PathBuf;

fn state(top: f32) -> ViewState {
    ViewState {
        scroll_top: top,
        ..ViewState::default()
    }
}

fn p(name: &str) -> PathBuf {
    PathBuf::from(format!("/w/{name}"))
}

#[test]
fn a_state_is_kept_per_file_and_group() {
    let mut m = ViewMemento::default();
    m.save(p("a"), GroupId(1), state(10.0));
    m.save(p("a"), GroupId(2), state(20.0));
    assert_eq!(m.get(&p("a"), GroupId(1)).unwrap().scroll_top, 10.0);
    assert_eq!(m.get(&p("a"), GroupId(2)).unwrap().scroll_top, 20.0);
    assert!(m.get(&p("a"), GroupId(3)).is_none());
    m.save(p("a"), GroupId(1), state(11.0));
    assert_eq!(m.get(&p("a"), GroupId(1)).unwrap().scroll_top, 11.0);
    assert_eq!(m.len(), 1);
}

#[test]
fn at_most_a_hundred_files_are_remembered_and_the_least_recently_saved_goes() {
    let mut m = ViewMemento::default();
    for n in 0..MAX_REMEMBERED_FILES + 5 {
        m.save(p(&n.to_string()), GroupId(1), state(n as f32));
    }
    assert_eq!(m.len(), MAX_REMEMBERED_FILES);
    assert!(m.get(&p("0"), GroupId(1)).is_none());
    assert!(m.get(&p("5"), GroupId(1)).is_some());
    // Saving again makes a file the newest.
    m.save(p("5"), GroupId(1), state(0.0));
    m.save(p("new"), GroupId(1), state(0.0));
    assert!(m.get(&p("5"), GroupId(1)).is_some());
    assert!(m.get(&p("6"), GroupId(1)).is_none());
}

#[test]
fn deleting_forgets_and_renaming_follows() {
    let mut m = ViewMemento::default();
    m.save(p("d/a"), GroupId(1), state(1.0));
    m.save(p("b"), GroupId(1), state(2.0));
    m.rename(&p("d"), &p("e"));
    assert!(m.get(&p("d/a"), GroupId(1)).is_none());
    assert_eq!(m.get(&p("e/a"), GroupId(1)).unwrap().scroll_top, 1.0);
    m.forget_path(&p("e"));
    assert!(m.get(&p("e/a"), GroupId(1)).is_none());
    assert_eq!(m.len(), 1);
}

#[test]
fn a_closed_group_forgets_its_states() {
    let mut m = ViewMemento::default();
    m.save(p("a"), GroupId(1), state(1.0));
    m.save(p("a"), GroupId(2), state(2.0));
    m.forget_group(GroupId(1));
    assert!(m.get(&p("a"), GroupId(1)).is_none());
    assert!(m.get(&p("a"), GroupId(2)).is_some());
    m.forget_group(GroupId(2));
    assert!(m.is_empty());
}
