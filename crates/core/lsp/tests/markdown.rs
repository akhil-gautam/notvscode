//! The Markdown subset hovers render.
use nv_lsp::lsp::{HoverContents, LanguageString, MarkedString, MarkupContent, MarkupKind};
use nv_lsp::markdown::{Block, Inline, hover_contents, inlines, parse, plain};

fn text(s: &str) -> Inline {
    Inline::Text(s.into())
}

#[test]
fn blocks_code_fences_headings_rules_and_lists() {
    let md = "# Title\n\nSome *text*\nwrapped.\n\n```rust\nfn main() {}\n  indented\n```\n---\n- one\n- two\n  more\n\n1. first\n2. second\n> quoted";
    assert_eq!(
        parse(md),
        vec![
            Block::Heading(1, vec![text("Title")]),
            Block::Paragraph(vec![
                text("Some "),
                Inline::Emphasis(vec![text("text")]),
                text(" wrapped."),
            ]),
            Block::Code {
                language: Some("rust".into()),
                text: "fn main() {}\n  indented".into(),
            },
            Block::Rule,
            Block::List {
                start: None,
                items: vec![
                    vec![Block::Paragraph(vec![text("one")])],
                    vec![Block::Paragraph(vec![text("two more")])],
                ],
            },
            Block::List {
                start: Some(1),
                items: vec![
                    vec![Block::Paragraph(vec![text("first")])],
                    vec![Block::Paragraph(vec![text("second")])],
                ],
            },
            Block::Quote(vec![Block::Paragraph(vec![text("quoted")])]),
        ]
    );
    // An unclosed fence runs to the end.
    assert_eq!(
        parse("~~~\nopen"),
        vec![Block::Code {
            language: None,
            text: "open".into()
        }]
    );
}

#[test]
fn inline_code_strong_emphasis_links_and_escapes() {
    assert_eq!(
        inlines("a `b*c*` **d** _e_ [f](https://x.y \"t\") \\*g\\* snake_case <https://z>"),
        vec![
            text("a "),
            Inline::Code("b*c*".into()),
            text(" "),
            Inline::Strong(vec![text("d")]),
            text(" "),
            Inline::Emphasis(vec![text("e")]),
            text(" "),
            Inline::Link {
                text: vec![text("f")],
                target: "https://x.y".into()
            },
            text(" *g* snake_case "),
            Inline::Link {
                text: vec![text("https://z")],
                target: "https://z".into()
            },
        ]
    );
    assert_eq!(
        inlines("line  \nbreak\\\nagain"),
        vec![
            text("line"),
            Inline::Break,
            text("break"),
            Inline::Break,
            text("again")
        ]
    );
    // Unmatched markers are text.
    assert_eq!(inlines("2 * 3 and `x"), vec![text("2 * 3 and `x")]);
}

#[test]
fn hover_contents_are_parts_and_plain_text_keeps_its_lines() {
    let array = HoverContents::Array(vec![
        MarkedString::LanguageString(LanguageString {
            language: "rust".into(),
            value: "fn f()".into(),
        }),
        MarkedString::String("docs".into()),
        MarkedString::String(String::new()),
    ]);
    assert_eq!(
        hover_contents(&array),
        vec![
            vec![Block::Code {
                language: Some("rust".into()),
                text: "fn f()".into()
            }],
            vec![Block::Paragraph(vec![text("docs")])],
        ]
    );
    let plain_markup = HoverContents::Markup(MarkupContent {
        kind: MarkupKind::PlainText,
        value: "a *b*\nc".into(),
    });
    assert_eq!(
        hover_contents(&plain_markup),
        vec![vec![Block::Paragraph(vec![
            text("a *b*"),
            Inline::Break,
            text("c")
        ])]]
    );
    assert_eq!(plain("\n\n"), vec![]);
}

#[test]
fn any_text_parses_without_panicking() {
    let pieces = [
        "*", "**", "_", "`", "``", "[", "]", "(", ")", "#", "# ", "-", "- ", "1. ", ">", "\\",
        "\n", "\n\n", "  ", "```", "~~~", "é", "<", ">", "http://", "a", " ", "\t", "---",
    ];
    let mut seed = 3u64;
    for _ in 0..3000 {
        let mut t = String::new();
        for _ in 0..16 {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            t.push_str(pieces[(seed >> 33) as usize % pieces.len()]);
        }
        let _ = parse(&t);
    }
}
