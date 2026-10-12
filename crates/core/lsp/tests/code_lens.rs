use lsp_types::{CodeLens, Command, Position, Range};
use nv_lsp::code_lens::*;
use serde_json::json;

fn lens(line: u32, col: u32, cmd: Option<(&str, &str)>) -> CodeLens {
    CodeLens {
        range: Range::new(Position::new(line, col), Position::new(line, col + 1)),
        command: cmd.map(|(title, id)| Command::new(title.into(), id.into(), None)),
        data: None,
    }
}

#[test]
fn lenses_group_by_line_and_sort() {
    let v = vec![
        lens(5, 0, None),
        lens(1, 9, None),
        lens(1, 2, None),
        lens(3, 0, None),
    ];
    let lenses = lenses_from_response(v, 10);
    let lines: Vec<(u32, u32)> = lenses
        .iter()
        .map(|l| (l.line, l.range.start.character))
        .collect();
    assert_eq!(lines, [(1, 2), (1, 9), (3, 0), (5, 0)]);
    let groups = group_by_line(&lenses);
    assert_eq!(groups.len(), 3);
    assert_eq!(groups[&1], [0, 1]);
    assert_eq!(groups[&5], [3]);
}

#[test]
fn a_lens_on_a_missing_line_is_dropped() {
    let lenses = lenses_from_response(
        vec![lens(2, 0, None), lens(3, 0, None), lens(99, 0, None)],
        3,
    );
    assert_eq!(lenses.len(), 1);
    assert_eq!(lenses[0].line, 2);
}

#[test]
fn titles_are_trimmed_joined_with_nbsp_pipe_nbsp() {
    let a = Command::new("  3 references ".into(), "ref".into(), None);
    let b = Command::new("Run".into(), "run".into(), None);
    let parts = line_text(&[Some(&a), Some(&b)], false);
    assert_eq!(
        parts,
        [
            LensPart::Link {
                title: "3 references".into(),
                lens: 0
            },
            LensPart::Separator,
            LensPart::Link {
                title: "Run".into(),
                lens: 1
            },
        ]
    );
    assert_eq!(SEPARATOR, "\u{a0}|\u{a0}");
}

#[test]
fn a_separator_trails_when_the_entries_after_it_have_no_command() {
    let a = Command::new("A".into(), "a".into(), None);
    let parts = line_text(&[Some(&a), None], false);
    assert_eq!(
        parts,
        [
            LensPart::Link {
                title: "A".into(),
                lens: 0
            },
            LensPart::Separator
        ]
    );
    // A null entry gets no separator after it.
    let parts = line_text(&[None, Some(&a)], false);
    assert_eq!(
        parts,
        [LensPart::Link {
            title: "A".into(),
            lens: 1
        }]
    );
}

#[test]
fn a_command_without_an_id_is_plain_text() {
    let a = Command::new("label".into(), String::new(), None);
    assert_eq!(
        line_text(&[Some(&a)], true),
        [LensPart::Text {
            title: "label".into()
        }]
    );
}

#[test]
fn no_commands_says_no_commands_only_after_a_resolve() {
    assert!(line_text(&[None, None], false).is_empty());
    assert_eq!(
        line_text(&[None, None], true),
        [LensPart::Text {
            title: "no commands".into()
        }]
    );
}

#[test]
fn font_size_under_five_is_ninety_percent_cut_to_a_whole_number() {
    assert_eq!(font_size(0, 14.0), 12.0);
    assert_eq!(font_size(4, 14.0), 12.0);
    assert_eq!(font_size(5, 14.0), 5.0);
    assert_eq!(font_size(20, 14.0), 20.0);
}

#[test]
fn zone_height_follows_the_line_height() {
    // 12 * max(1.3, 19/14) = 12 * 1.357 = 16.28 -> 16
    assert_eq!(zone_height(12.0, 19.0, 14.0), 16.0);
    // A tight line height still gets 1.3: 12 * 1.3 = 15.6 -> 15
    assert_eq!(zone_height(12.0, 14.0, 14.0), 15.0);
}

#[test]
fn titles_split_into_text_and_codicons() {
    use TitlePiece::*;
    assert_eq!(
        title_pieces("$(play) Run $(sync~spin)"),
        [
            Icon {
                name: "play".into(),
                spin: false
            },
            Text(" Run ".into()),
            Icon {
                name: "sync".into(),
                spin: true
            },
        ]
    );
    assert_eq!(title_pieces(r"\$(play) x"), [Text("$(play) x".into())]);
    assert_eq!(
        title_pieces("$(bad name) x"),
        [Text("$(bad name) x".into())]
    );
}

#[test]
fn any_json_reply_converts_without_panicking() {
    for v in [
        json!(null),
        json!(5),
        json!("x"),
        json!({}),
        json!([1, "a", null, {"range": 3}, {"range": {"start": {"line": 1, "character": 0}, "end": {"line": 1, "character": 2}}}]),
    ] {
        let _ = lenses_from_response(parse_reply(v), 4);
    }
    let ok = parse_reply(
        json!([{"range": {"start": {"line": 1, "character": 0}, "end": {"line": 1, "character": 2}}}]),
    );
    assert_eq!(ok.len(), 1);
}
