use nv_chat::mention::{
    Mention, SpecialItem, Trigger, active_mention, rank, remove_mention, special_items,
};
use std::path::PathBuf;

fn m(trigger: Trigger, start: usize, query: &str) -> Option<Mention> {
    Some(Mention {
        trigger,
        start,
        query: query.into(),
    })
}

#[test]
fn active_mention_finds_hash_and_at() {
    assert_eq!(active_mention("see #ma", 7), m(Trigger::Hash, 4, "ma"));
    assert_eq!(active_mention("@", 1), m(Trigger::At, 0, ""));
    assert_eq!(active_mention("a@b.c", 5), None, "an email");
    assert_eq!(active_mention("#a b", 4), None);
    assert_eq!(active_mention("#a b", 2), m(Trigger::Hash, 0, "a"));
    assert_eq!(active_mention("x #é", 5), m(Trigger::Hash, 2, "é"));
    assert_eq!(active_mention("x #é", 4), None, "inside a char");
    assert_eq!(active_mention("x", 9), None);
    assert_eq!(active_mention("line\n#q", 7), m(Trigger::Hash, 5, "q"));
}

#[test]
fn remove_mention_returns_the_new_cursor() {
    let mention = active_mention("see #ma now", 7).unwrap();
    assert_eq!(
        remove_mention("see #ma now", &mention, 7),
        ("see  now".to_string(), 4)
    );
}

#[test]
fn rank_orders_prefix_then_substring_then_subsequence() {
    // The prefix match has the longest path: the class decides before the length.
    let c: Vec<PathBuf> = [
        "crates/app/src/main.rs",
        "src/domain.rs",
        "docs/m_a_i_n.md",
        "README.md",
    ]
    .iter()
    .map(PathBuf::from)
    .collect();
    assert_eq!(rank("ma", &c, 8), vec![0, 1, 2]);
    assert_eq!(rank("MA", &c, 8), vec![0, 1, 2], "case-insensitive");
    assert_eq!(rank("ma", &c, 2), vec![0, 1]);
    assert_eq!(
        rank("", &c, 3),
        vec![0, 1, 2],
        "an empty query keeps the order"
    );
}

#[test]
fn rank_ties_go_to_the_shorter_path() {
    let c: Vec<PathBuf> = ["deep/dir/main.rs", "main.rs"]
        .iter()
        .map(PathBuf::from)
        .collect();
    assert_eq!(rank("main", &c, 8), vec![1, 0]);
}

#[cfg(unix)]
#[test]
fn rank_never_panics_on_odd_paths() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let odd = PathBuf::from(OsStr::from_bytes(b"src/\xff\xfe.rs"));
    let _ = rank("rs", &[odd], 8);
    assert!(rank("x", &[], 8).is_empty());
}

#[test]
fn special_items_filter_by_prefix() {
    assert_eq!(
        special_items(""),
        vec![SpecialItem::Selection, SpecialItem::Problems]
    );
    assert_eq!(special_items("sel"), vec![SpecialItem::Selection]);
    assert_eq!(special_items("P"), vec![SpecialItem::Problems]);
    assert!(special_items("x").is_empty());
    assert!(
        special_items("lect").is_empty(),
        "a prefix, not a substring"
    );
}
