#![allow(clippy::single_range_in_vec_init)]
use nv_lsp::debounce::Adaptive;
use nv_lsp::inlay_hint::{
    Hint, HintKind, MAX_DECORATORS, PieceKind, Tooltip, hints_from_response, layout, layout_info,
    layout_keeping, parse_reply, render_mode, request_ranges, truncate_parts,
};
use nv_lsp::lsp::{self, InlayHint, InlayHintLabel, InlayHintLabelPart, Position};
use nv_text::Rope;
use serde_json::json;
use std::time::Duration;

fn lines(text_len: u32) -> impl Fn(u32) -> u32 {
    move |_| text_len
}

fn hint(line: u32, character: u32, label: &str) -> InlayHint {
    InlayHint {
        position: Position::new(line, character),
        label: InlayHintLabel::String(label.to_string()),
        kind: None,
        text_edits: None,
        tooltip: None,
        padding_left: None,
        padding_right: None,
        data: None,
    }
}

#[test]
fn ranges_extend_by_30_lines_and_merge() {
    // 100..120 and 125..140 widen to 70..150 and 95..170: one range 70..170.
    let r = request_ranges(&[100..120, 125..140], 1000, lines(7));
    assert_eq!(r.len(), 1);
    assert_eq!((r[0].start.line, r[0].start.character), (70, 0));
    assert_eq!((r[0].end.line, r[0].end.character), (170, 7));
    // Far apart stay two, in order whatever the order given.
    let r = request_ranges(&[500..510, 100..110], 1000, lines(0));
    let got: Vec<_> = r.iter().map(|r| (r.start.line, r.end.line)).collect();
    assert_eq!(got, [(70, 140), (470, 540)]);
    // Ranges that meet on one line (0..50 and 50..120) merge; one line apart (0..50, 51..) not.
    assert_eq!(request_ranges(&[0..20, 80..90], 1000, lines(0)).len(), 1);
    assert_eq!(request_ranges(&[0..20, 81..90], 1000, lines(0)).len(), 2);
    // The start clamps at 0, the end at the last line.
    let r = request_ranges(&[0..10], 25, lines(3));
    assert_eq!((r[0].start.line, r[0].end.line), (0, 24));
    // A single-line document, and none at all.
    let r = request_ranges(&[0..0], 1, lines(4));
    assert_eq!(
        (r[0].start.line, r[0].end.line, r[0].end.character),
        (0, 0, 4)
    );
    assert!(request_ranges(&[0..0], 0, lines(0)).is_empty());
}

#[test]
fn hints_past_the_end_of_the_line_are_clamped_not_painted_out_of_range() {
    let text = Rope::from_str("0123456789\nabc\n");
    let hints = hints_from_response(
        vec![hint(0, 999, "x"), hint(1, 2, "y"), hint(40, 0, "gone")],
        &text,
        None,
    );
    let got: Vec<_> = hints.iter().map(|h| (h.offset, h.line)).collect();
    // Column 999 of a 10-character line is the line end; line 40 does not exist.
    assert_eq!(got, [(10, 0), (13, 1)]);
}

#[test]
fn a_hint_outside_the_requested_range_is_dropped() {
    let text = Rope::from_str("a\nb\nc\nd\ne\n");
    let range = lsp::Range::new(Position::new(1, 0), Position::new(3, 1));
    let hints = hints_from_response(
        vec![
            hint(0, 0, "no"),
            hint(1, 0, "in"),
            hint(3, 1, "edge"),
            hint(4, 0, "no"),
        ],
        &text,
        Some(&range),
    );
    let labels: Vec<_> = hints.iter().map(|h| h.parts[0].label.as_str()).collect();
    assert_eq!(labels, ["in", "edge"]);
}

#[test]
fn string_and_part_labels_both_convert() {
    let text = Rope::from_str("let x = 1;\n");
    let parts = InlayHint {
        label: InlayHintLabel::LabelParts(vec![
            InlayHintLabelPart {
                value: ": ".into(),
                ..Default::default()
            },
            InlayHintLabelPart {
                value: "Vec".into(),
                tooltip: Some(lsp::InlayHintLabelPartTooltip::String("a vector".into())),
                ..Default::default()
            },
        ]),
        kind: Some(lsp::InlayHintKind::TYPE),
        padding_left: Some(true),
        text_edits: Some(vec![lsp::TextEdit::new(
            lsp::Range::new(Position::new(0, 5), Position::new(0, 5)),
            ": Vec".into(),
        )]),
        ..hint(0, 5, "")
    };
    let hints = hints_from_response(vec![hint(0, 3, ": T"), parts], &text, None);
    assert_eq!(hints.len(), 2);
    assert_eq!(hints[0].parts.len(), 1);
    assert_eq!(hints[0].parts[0].label, ": T");
    let h: &Hint = &hints[1];
    assert_eq!(h.offset, 5);
    assert_eq!(h.kind, Some(HintKind::Type));
    assert!(h.padding_left && !h.padding_right);
    assert_eq!(
        h.parts[1].tooltip,
        Some(Tooltip {
            text: "a vector".into(),
            markdown: false
        })
    );
    assert_eq!(h.text_edits, [(5..5, ": Vec".to_string())]);
    assert!(h.is_editable() && !hints[0].is_editable());
}

#[test]
fn a_hint_at_the_end_of_a_word_stays_with_the_word_before_it() {
    let text = Rope::from_str("let name = f(x);\n");
    let hints = hints_from_response(
        vec![
            hint(0, 0, "start of a word"),
            hint(0, 3, "end of `let`"),
            hint(0, 5, "inside a word"),
            hint(0, 9, "after a space"),
            hint(0, 13, "after `(`"),
        ],
        &text,
        None,
    );
    let after: Vec<_> = hints.iter().map(|h| (h.offset, h.after)).collect();
    assert_eq!(
        after,
        [(0, false), (3, true), (5, true), (9, false), (13, false)]
    );
}

#[test]
fn a_resolved_hint_brings_its_tooltip_edits_and_part_locations() {
    let text = Rope::from_str("let x = 1;\n");
    let mut parts = hint(0, 5, "");
    parts.label = InlayHintLabel::LabelParts(vec![
        InlayHintLabelPart {
            value: ": ".into(),
            ..Default::default()
        },
        InlayHintLabelPart {
            value: "T".into(),
            ..Default::default()
        },
    ]);
    let mut hints = hints_from_response(vec![parts.clone()], &text, None);
    let mut resolved = parts;
    resolved.tooltip = Some(lsp::InlayHintTooltip::MarkupContent(lsp::MarkupContent {
        kind: lsp::MarkupKind::Markdown,
        value: "**T**".into(),
    }));
    if let InlayHintLabel::LabelParts(p) = &mut resolved.label {
        p[1].location = Some(lsp::Location::new(
            "file:///t.rs".parse().unwrap(),
            lsp::Range::default(),
        ));
        p[1].command = Some(lsp::Command::new("go".into(), "go.to".into(), None));
    }
    nv_lsp::inlay_hint::apply_resolved(&mut hints[0], resolved, &text);
    let h = &hints[0];
    assert_eq!(
        h.tooltip,
        Some(Tooltip {
            text: "**T**".into(),
            markdown: true
        })
    );
    assert!(h.parts[0].location.is_none() && h.parts[1].location.is_some());
    assert_eq!(h.parts[1].command.as_ref().unwrap().command, "go.to");
    // An answer with a different number of parts changes only the hint's own fields.
    let mut other = hint(0, 5, "just one");
    other.tooltip = Some(lsp::InlayHintTooltip::String("t".into()));
    nv_lsp::inlay_hint::apply_resolved(&mut hints[0], other, &text);
    assert_eq!(hints[0].tooltip.as_ref().unwrap().text, "t");
    assert!(hints[0].parts[1].location.is_some(), "the parts are kept");
}

#[test]
fn an_empty_label_is_dropped() {
    let text = Rope::from_str("abc\n");
    let empty_parts = InlayHint {
        label: InlayHintLabel::LabelParts(vec![
            InlayHintLabelPart::default(),
            InlayHintLabelPart::default(),
        ]),
        ..hint(0, 1, "")
    };
    let mixed = InlayHint {
        label: InlayHintLabel::LabelParts(vec![
            InlayHintLabelPart::default(),
            InlayHintLabelPart {
                value: "k".into(),
                ..Default::default()
            },
        ]),
        ..hint(0, 2, "")
    };
    let hints = hints_from_response(vec![hint(0, 0, ""), empty_parts, mixed], &text, None);
    assert_eq!(hints.len(), 1);
    assert_eq!(hints[0].parts.len(), 1);
    assert_eq!(hints[0].parts[0].label, "k");
}

#[test]
fn font_size_falls_back_to_the_editors_when_out_of_range() {
    let size = |n| layout_info(n, "", false, 14.0).font_size;
    assert_eq!(size(3), 14.0);
    assert_eq!(size(40), 14.0);
    assert_eq!(size(12), 12.0);
    assert_eq!(size(5), 5.0);
    assert_eq!(size(14), 14.0);
    assert_eq!(size(0), 14.0);
    assert_eq!(layout_info(0, "", true, 14.0).font_family, None);
    assert_eq!(
        layout_info(0, "Fira Code", true, 14.0)
            .font_family
            .as_deref(),
        Some("Fira Code")
    );
    assert!(layout_info(0, "", true, 14.0).padding);
}

fn parts(p: &[&str]) -> Vec<String> {
    p.iter().map(|s| s.to_string()).collect()
}

#[test]
fn truncation_cuts_at_max_length_with_an_ellipsis_and_skips_the_rest_of_the_line() {
    let mut total = 0;
    assert_eq!(
        truncate_parts(&parts(&["abcdef"]), 10, &mut total),
        ["abcdef"]
    );
    assert_eq!(total, 6);
    // 6 + 6 = 12 is 2 over: the part loses its last 2 units and gains the ellipsis.
    assert_eq!(
        truncate_parts(&parts(&["ghijkl"]), 10, &mut total),
        ["ghij\u{2026}"]
    );
    assert_eq!(total, 12);
    // The line is over the limit now: nothing more shows.
    assert!(truncate_parts(&parts(&["mn"]), 10, &mut total).is_empty());
    // 0 is unlimited.
    let mut total = 0;
    assert_eq!(
        truncate_parts(&parts(&["x".repeat(500).as_str()]), 0, &mut total)[0].len(),
        500
    );
}

#[test]
fn a_hint_that_lands_exactly_on_the_limit_does_not_hide_the_next() {
    // Exactly 10: not over, so the next hint is not skipped, and its part is only the ellipsis.
    let mut total = 0;
    assert_eq!(
        truncate_parts(&parts(&["0123456789"]), 10, &mut total),
        ["0123456789"]
    );
    assert_eq!(
        truncate_parts(&parts(&["abc"]), 10, &mut total),
        ["\u{2026}"]
    );
}

#[test]
fn a_cut_part_ends_the_hint_and_lengths_count_utf16_units() {
    let mut total = 0;
    // 3 + 3 = 6 is 1 over 5: the second part loses 1 unit; the third part is not reached.
    let got = truncate_parts(&parts(&["abc", "def", "ghi"]), 5, &mut total);
    assert_eq!(got, ["abc", "de\u{2026}"]);
    // An astral character is two units: "a" + "😀" = 3 units, over 2 by 1, so the emoji is
    // cut whole rather than split.
    let mut total = 0;
    assert_eq!(
        truncate_parts(&parts(&["a\u{1F600}"]), 2, &mut total),
        ["a\u{2026}"]
    );
}

#[test]
fn layout_sums_lengths_per_line_and_marks_the_ends_of_each_hint() {
    let text = Rope::from_str("0123456789\nabc\n");
    let mut with_parts = hint(0, 2, "");
    with_parts.label = InlayHintLabel::LabelParts(vec![
        InlayHintLabelPart {
            value: "aa".into(),
            ..Default::default()
        },
        InlayHintLabelPart {
            value: "bb".into(),
            ..Default::default()
        },
        InlayHintLabelPart {
            value: "cc".into(),
            ..Default::default()
        },
    ]);
    with_parts.padding_left = Some(true);
    with_parts.padding_right = Some(true);
    let hints = hints_from_response(
        vec![with_parts, hint(0, 5, "dddd"), hint(1, 1, "eeee")],
        &text,
        None,
    );
    // Line 0 at limit 8: 6 fits, then 6 + 4 = 10 is 2 over and the second hint is cut.
    let pieces = layout(&hints, 8);
    let shape: Vec<_> = pieces
        .iter()
        .map(|p| (p.hint, p.text.as_str(), p.kind))
        .collect();
    assert_eq!(
        shape,
        [
            (0, "\u{2004}", PieceKind::Spacer),
            (
                0,
                "aa",
                PieceKind::Label {
                    first: true,
                    last: false
                }
            ),
            (
                0,
                "bb",
                PieceKind::Label {
                    first: false,
                    last: false
                }
            ),
            (
                0,
                "cc",
                PieceKind::Label {
                    first: false,
                    last: true
                }
            ),
            (0, "\u{2004}", PieceKind::Spacer),
            (
                1,
                "dd\u{2026}",
                PieceKind::Label {
                    first: true,
                    last: true
                }
            ),
            // Line 1 has its own budget.
            (
                2,
                "eeee",
                PieceKind::Label {
                    first: true,
                    last: true
                }
            ),
        ]
    );
    // Unlimited keeps everything.
    assert_eq!(layout(&hints, 0).len(), 7);
}

#[test]
fn at_most_1500_decorations() {
    let text = Rope::from_str(&"x\n".repeat(3000));
    let hints = hints_from_response((0..2500).map(|l| hint(l, 0, "h")).collect(), &text, None);
    let pieces = layout(&hints, 43);
    // The cap is checked after each hint: 1500 decorations are kept and the hint that
    // crossed it is complete.
    assert_eq!(pieces.len(), MAX_DECORATORS + 1);
    let mut padded = hints.clone();
    padded.iter_mut().for_each(|h| {
        h.padding_left = true;
        h.padding_right = true;
    });
    let pieces = layout(&padded, 43);
    assert!(pieces.len() > MAX_DECORATORS && pieces.len() <= MAX_DECORATORS + 3);
}

#[test]
fn render_mode_follows_ctrl_alt() {
    for (setting, plain, held) in [
        ("on", true, true),
        ("off", false, false),
        ("onUnlessPressed", true, false),
        ("offUnlessPressed", false, true),
    ] {
        assert_eq!(render_mode(setting, false), plain, "{setting}");
        assert_eq!(render_mode(setting, true), held, "{setting} held");
    }
    use nv_lsp::inlay_hint::ctrl_alt_held as held;
    assert!(held(true, true, false, false));
    assert!(!held(true, true, true, false), "shift cancels");
    assert!(!held(true, true, false, true), "meta cancels");
    assert!(!held(true, false, false, false));
    assert!(!held(false, true, false, false));
}

#[test]
fn any_json_reply_converts_without_panicking() {
    let text = Rope::from_str("ab\n");
    for reply in [
        json!(null),
        json!(7),
        json!("x"),
        json!({}),
        json!([]),
        json!([null, 1, "s", {"position": {"line": 0}}]),
        json!([{"position": {"line": 0, "character": 1}, "label": "t"}, {"label": 4}]),
        json!([{"position": {"line": 4000000000u64, "character": 4000000000u64}, "label": [{"value": "p"}]}]),
        json!([{"position": {"line": 0, "character": 1}, "label": [{"value": "p", "location": 3}]}]),
    ] {
        let hints = hints_from_response(parse_reply(reply), &text, None);
        assert!(hints.len() <= 1);
    }
    let ok =
        parse_reply(json!([{"position": {"line": 0, "character": 1}, "label": "t", "kind": 1}]));
    assert_eq!(
        hints_from_response(ok, &text, None)[0].kind,
        Some(HintKind::Type)
    );
}

#[test]
fn the_wait_is_a_sliding_average_of_the_last_six_requests_between_the_limits() {
    let mut d = Adaptive::inlay_hints();
    // Nothing timed yet: 1.5 times the floor.
    assert_eq!(d.delay(), Duration::from_micros(37_500));
    d.record(Duration::from_millis(1));
    assert_eq!(d.delay(), Duration::from_millis(25), "the floor");
    for _ in 0..6 {
        d.record(Duration::from_millis(100));
    }
    assert_eq!(d.delay(), Duration::from_millis(100));
    // Six slow ones push the oldest out; the ceiling holds at 625.
    for _ in 0..6 {
        d.record(Duration::from_secs(5));
    }
    assert_eq!(d.delay(), Duration::from_millis(625));
    // Only the last six count.
    for _ in 0..6 {
        d.record(Duration::from_millis(50));
    }
    assert_eq!(d.delay(), Duration::from_millis(50));
    assert_eq!(Adaptive::links().delay(), Duration::from_millis(1500));
    assert_eq!(Adaptive::code_lens().delay(), Duration::from_millis(375));
    assert_eq!(Adaptive::folding().delay(), Duration::from_millis(300));
}

fn two_part_hint(character: u32, a: &str, b: &str) -> InlayHint {
    let mut h = hint(0, character, "");
    h.label = InlayHintLabel::LabelParts(vec![
        InlayHintLabelPart {
            value: a.into(),
            ..Default::default()
        },
        InlayHintLabelPart {
            value: b.into(),
            ..Default::default()
        },
    ]);
    h
}

#[test]
fn a_hint_that_keeps_its_width_is_cut_or_filled_out() {
    use std::collections::HashMap;
    let text = Rope::from_str("let a = 1;\n");
    let hints = hints_from_response(
        vec![two_part_hint(5, ": ", "Num"), hint(0, 9, "x")],
        &text,
        None,
    );
    let texts = |keep: &HashMap<usize, u32>| -> Vec<(usize, String)> {
        layout_keeping(&hints, 0, keep)
            .into_iter()
            .map(|p| (p.hint, p.text))
            .collect()
    };
    // No width kept: as laid out.
    assert_eq!(
        texts(&HashMap::new()),
        [(0, ": ".into()), (0, "Num".into()), (1, "x".into())]
    );
    // Shorter than the hint (5 units): the part that reaches it is cut, with an ellipsis.
    let cut = texts(&HashMap::from([(0, 4)]));
    assert_eq!(
        cut,
        [(0, ": ".into()), (0, "N\u{2026}".into()), (1, "x".into())]
    );
    // The width of the first part exactly: it reaches the width, so it ends in an ellipsis
    // (`slice(0, -1) + "…"`, as the bundle does) and the second part is gone.
    let first = texts(&HashMap::from([(0, 2)]));
    assert_eq!(first, [(0, ":\u{2026}".into()), (1, "x".into())]);
    // Longer than the hint: thin spaces for the difference, after the labels.
    let filled = texts(&HashMap::from([(0, 8)]));
    assert_eq!(
        filled,
        [
            (0, ": ".into()),
            (0, "Num".into()),
            (0, "\u{200a}\u{200a}\u{200a}".into()),
            (1, "x".into())
        ]
    );
    // The same width as the hint: nothing changes.
    // (`k >= width` cuts the last part at the width: the text keeps its length.)
    let same = texts(&HashMap::from([(0, 5)]));
    assert_eq!(same[0], (0, ": ".into()));
    assert_eq!(same[1].1.encode_utf16().count(), 3);
}
