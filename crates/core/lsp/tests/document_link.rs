use nv_lsp::document_link::*;
use nv_text::Rope;
use serde_json::json;
use std::path::{Path, PathBuf};

fn file(target: &str) -> LinkAction {
    action_for(target, None)
}

#[test]
fn file_targets_read_line_and_column_fragments() {
    let at = |line, column| LinkAction::OpenFile {
        path: PathBuf::from("/a/b.rs"),
        line,
        column,
    };
    assert_eq!(file("file:///a/b.rs#L12,5"), at(Some(12), Some(5)));
    assert_eq!(file("file:///a/b.rs#12,5"), at(Some(12), Some(5)));
    assert_eq!(file("file:///a/b.rs#L12"), at(Some(12), Some(1)));
    assert_eq!(file("file:///a/b.rs#L12,5-L20,3"), at(Some(12), Some(5)));
    assert_eq!(file("file:///a/b.rs"), at(None, None));
    assert_eq!(file("file:///a/b.rs#nonsense"), at(None, None));
}

#[test]
fn a_dot_path_is_relative_to_the_document() {
    assert_eq!(
        action_for("file:///./x/y.rs#3", Some(Path::new("/proj/src"))),
        LinkAction::OpenFile {
            path: PathBuf::from("/proj/src/x/y.rs"),
            line: Some(3),
            column: Some(1)
        }
    );
}

#[test]
fn an_absolute_path_stays_absolute_beside_a_document() {
    assert_eq!(
        action_for("file:///a/b.rs#L2", Some(Path::new("/proj/src"))),
        LinkAction::OpenFile {
            path: PathBuf::from("/a/b.rs"),
            line: Some(2),
            column: Some(1)
        }
    );
}

#[test]
fn http_and_mailto_are_external() {
    for t in ["http://a.b/c", "https://a.b", "mailto:a@b.c", "vsls:/x"] {
        assert_eq!(file(t), LinkAction::OpenExternal(t.to_string()));
    }
}

#[test]
fn command_links_decode_their_query_as_arguments() {
    assert_eq!(
        file("command:my.cmd?%5B1%2C%22a%22%5D"),
        LinkAction::Command {
            id: "my.cmd".into(),
            args: vec![json!(1), json!("a")]
        }
    );
    assert_eq!(
        file("command:my.cmd"),
        LinkAction::Command {
            id: "my.cmd".into(),
            args: vec![]
        }
    );
    assert_eq!(
        file("command:c?%7B%22a%22%3A1%7D"),
        LinkAction::Command {
            id: "c".into(),
            args: vec![json!({"a": 1})]
        }
    );
}

#[test]
fn other_schemes_are_invalid_with_the_message() {
    for t in ["ftp://x", "nonsense", "1ab:x", ""] {
        assert_eq!(file(t), LinkAction::Invalid(t.to_string()));
    }
    assert_eq!(
        not_well_formed("zz"),
        "Failed to open this link because it is not well-formed: zz"
    );
    assert_eq!(
        MISSING,
        "Failed to open this link because its target is missing."
    );
}

#[test]
fn links_clamp_to_the_text_and_overlaps_are_kept() {
    let text = Rope::from_str("0123456789\nabc\n");
    let r = |sl, sc, el, ec| json!({"start": {"line": sl, "character": sc}, "end": {"line": el, "character": ec}});
    let v = json!([
        {"range": r(1, 1, 1, 99), "target": "http://x"},
        {"range": r(0, 0, 0, 4), "target": "http://a"},
        {"range": r(0, 4, 0, 6), "target": "http://touches"},
        {"range": r(0, 2, 0, 3), "target": "http://inside"},
        {"range": r(0, 8, 0, 9)},
        {"range": r(0, 3, 0, 3), "target": "http://empty"},
        {"nope": 1},
    ]);
    let links = links_from_value(&v, &text);
    let spans: Vec<_> = links.iter().map(|l| l.range.clone()).collect();
    assert_eq!(spans, [0..4, 2..3, 4..6, 8..9, 12..14]);
    assert_eq!(links[3].target, None);
    // The first link by start that holds the offset wins.
    assert_eq!(
        link_at(&links, 2).unwrap().target.as_deref(),
        Some("http://a")
    );
    assert_eq!(
        link_at(&links, 5).unwrap().target.as_deref(),
        Some("http://touches")
    );
    assert!(link_at(&links, 7).is_none());
}

#[test]
fn any_json_reply_converts_without_panicking() {
    let text = Rope::from_str("abc");
    for v in [
        json!(null),
        json!(7),
        json!("s"),
        json!([1, null, {"range": 9}, {"range": {"start": 1}}]),
    ] {
        let _ = links_from_value(&v, &text);
    }
}
