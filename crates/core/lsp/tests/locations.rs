use nv_lsp::lsp::{GotoDefinitionResponse, Location, LocationLink, Position, Range, Uri};
use nv_lsp::{ReferencesModel, path_to_uri};
use std::path::PathBuf;
use std::str::FromStr;

fn p(name: &str) -> PathBuf {
    PathBuf::from("/ws").join(name)
}

fn r(line: u32, a: u32, b: u32) -> Range {
    Range::new(Position::new(line, a), Position::new(line, b))
}

fn loc(name: &str, range: Range) -> Location {
    Location {
        uri: path_to_uri(&p(name)),
        range,
    }
}

#[test]
fn locations_sort_by_file_and_range_drop_duplicates_and_keep_the_first() {
    let model = ReferencesModel::from_response(Some(GotoDefinitionResponse::Array(vec![
        loc("b.rs", r(3, 0, 1)),
        loc("a.rs", r(9, 0, 1)),
        loc("a.rs", r(2, 4, 5)),
        loc("b.rs", r(3, 0, 1)),
        Location {
            uri: Uri::from_str("untitled:Untitled-1").unwrap(),
            range: r(0, 0, 1),
        },
    ])));
    let order: Vec<(String, u32)> = model
        .references
        .iter()
        .map(|x| {
            (
                x.path.file_name().unwrap().to_string_lossy().into(),
                x.range.start.line,
            )
        })
        .collect();
    assert_eq!(
        order,
        vec![("a.rs".into(), 2), ("a.rs".into(), 9), ("b.rs".into(), 3)]
    );
    // The server's first answer is what Go to Definition opens.
    assert_eq!(model.first_reference().unwrap().path, p("b.rs"));
    let groups: Vec<usize> = model.groups().iter().map(|(_, refs)| refs.len()).collect();
    assert_eq!(groups, vec![2, 1]);
}

#[test]
fn links_go_to_their_selection_range_and_reference_at_finds_the_origin() {
    let model =
        ReferencesModel::from_response(Some(GotoDefinitionResponse::Link(vec![LocationLink {
            origin_selection_range: None,
            target_uri: path_to_uri(&p("a.rs")),
            target_range: r(1, 0, 20),
            target_selection_range: r(1, 3, 6),
        }])));
    let first = model.first_reference().unwrap();
    assert_eq!((first.range, first.full_range), (r(1, 3, 6), r(1, 0, 20)));
    assert!(
        model
            .reference_at(&p("a.rs"), Position::new(1, 6))
            .is_some()
    );
    assert!(
        model
            .reference_at(&p("a.rs"), Position::new(1, 7))
            .is_none()
    );
    assert!(
        model
            .reference_at(&p("b.rs"), Position::new(1, 4))
            .is_none()
    );
    assert!(ReferencesModel::from_response(None).is_empty());
    assert!(
        ReferencesModel::from_locations(Some(vec![]))
            .first_reference()
            .is_none()
    );
}

#[test]
fn nearest_prefers_the_same_file_then_the_closest_and_next_wraps_across_files() {
    let model = ReferencesModel::from_locations(Some(vec![
        loc("a.rs", r(1, 0, 1)),
        loc("a.rs", r(8, 0, 1)),
        loc("b.rs", r(0, 0, 1)),
        loc("b.rs", r(5, 0, 1)),
        loc("c.rs", r(2, 0, 1)),
    ]));
    assert_eq!(
        model.nearest_reference(&p("b.rs"), Position::new(4, 0)),
        Some(3)
    );
    assert_eq!(
        model.nearest_reference(&p("a.rs"), Position::new(4, 0)),
        Some(0)
    );
    assert_eq!(model.next_or_previous(0, true), Some(1));
    assert_eq!(
        model.next_or_previous(1, true),
        Some(2),
        "on to the next file"
    );
    assert_eq!(model.next_or_previous(4, true), Some(0), "round the list");
    assert_eq!(
        model.next_or_previous(2, false),
        Some(1),
        "the previous file's last"
    );
    assert_eq!(model.next_or_previous(0, false), Some(4));
    let one_file = ReferencesModel::from_locations(Some(vec![
        loc("a.rs", r(1, 0, 1)),
        loc("a.rs", r(2, 0, 1)),
    ]));
    assert_eq!(one_file.next_or_previous(1, true), Some(0));
    assert_eq!(one_file.next_or_previous(9, true), None);
}

#[test]
fn the_view_picks_the_location_at_the_cursor_else_the_next_else_the_last() {
    let model = ReferencesModel::from_locations(Some(vec![
        loc("a.rs", r(2, 4, 7)),
        loc("a.rs", r(5, 0, 3)),
        loc("src/b.rs", r(1, 0, 3)),
        loc("src/c.rs", r(1, 0, 3)),
    ]));
    let at = |name: &str, line, ch| model.view_nearest(&p(name), Position::new(line, ch));
    assert_eq!(at("a.rs", 2, 7), Some(0), "inside, at its end");
    assert_eq!(at("a.rs", 3, 0), Some(1), "the first ending after");
    assert_eq!(at("a.rs", 9, 0), Some(1), "the file's last");
    // Another file: the last file sharing more of the URI than the first file does.
    assert_eq!(at("src/d.rs", 0, 0), Some(3));
    assert_eq!(at("z.rs", 0, 0), Some(0));
    assert_eq!(
        ReferencesModel::default().view_nearest(&p("a.rs"), Position::new(0, 0)),
        None
    );
}
