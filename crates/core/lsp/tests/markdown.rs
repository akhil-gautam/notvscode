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

fn block_depth(blocks: &[Block]) -> usize {
    blocks
        .iter()
        .map(|b| match b {
            Block::Quote(inner) => 1 + block_depth(inner),
            Block::List { items, .. } => {
                1 + items.iter().map(|i| block_depth(i)).max().unwrap_or(0)
            }
            Block::Paragraph(i) | Block::Heading(_, i) => inline_depth(i),
            _ => 0,
        })
        .max()
        .unwrap_or(0)
}

fn inline_depth(inlines: &[Inline]) -> usize {
    inlines
        .iter()
        .map(|i| match i {
            Inline::Strong(inner) | Inline::Emphasis(inner) => 1 + inline_depth(inner),
            Inline::Link { text, .. } => 1 + inline_depth(text),
            _ => 0,
        })
        .max()
        .unwrap_or(0)
}

/// Junk of every shape finishes quickly and nests only so far: no stack to overflow, no
/// scan that is quadratic in the input. The bound is generous for a debug build; the
/// quadratic versions of these take minutes.
#[test]
fn hostile_markdown_is_bounded_in_depth_and_time() {
    let n = 200_000;
    let cases: Vec<(&str, String)> = vec![
        ("nested quotes", ">".repeat(n)),
        (
            "nested quotes with text",
            format!("{}x", "> ".repeat(n / 2)),
        ),
        ("nested lists", "- ".repeat(n / 2)),
        ("nested numbered lists", "1. ".repeat(n / 3)),
        ("unmatched brackets", "[".repeat(n)),
        (
            "nested links",
            format!("{}a{}", "[".repeat(n / 8), "](x)".repeat(n / 8)),
        ),
        ("unclosed links", "[a](".repeat(n / 4)),
        ("unmatched emphasis", "*a ".repeat(n / 3)),
        ("unmatched underscores", "_a ".repeat(n / 3)),
        (
            "nested emphasis",
            format!("{}a{}", "*_".repeat(n / 8), "_*".repeat(n / 8)),
        ),
        ("unclosed autolinks", "<a".repeat(n / 2)),
        (
            "mixed backticks",
            (1..400).map(|i| "`".repeat(i) + " ").collect(),
        ),
    ];
    for (name, md) in cases {
        let start = std::time::Instant::now();
        let blocks = parse(&md);
        let elapsed = start.elapsed();
        assert!(elapsed.as_secs_f32() < 5.0, "{name}: {elapsed:?}");
        assert!(
            block_depth(&blocks) <= 40,
            "{name}: nesting {}",
            block_depth(&blocks)
        );
    }
}

#[test]
fn markdown_over_the_cap_is_cut() {
    let md = "word ".repeat(100_000);
    let blocks = parse(&md);
    let chars: usize = blocks
        .iter()
        .map(|b| match b {
            Block::Paragraph(i) => i
                .iter()
                .map(|i| {
                    if let Inline::Text(t) = i {
                        t.chars().count()
                    } else {
                        0
                    }
                })
                .sum(),
            _ => 0,
        })
        .sum();
    assert!(chars <= nv_lsp::markdown::MAX_MARKDOWN_CHARS, "{chars}");
    assert!(chars > nv_lsp::markdown::MAX_MARKDOWN_CHARS - 10);
}

#[test]
fn nesting_within_the_cap_renders_as_before() {
    let md = "> > quoted\n\n- a\n  - b\n\n*one **two** three* [l](http://x)";
    let blocks = parse(md);
    assert_eq!(block_depth(&blocks), 2);
}

#[test]
fn underscore_closers_inside_words_are_not_rescanned_by_every_opener() {
    // Every `_a` opener finds the same `_` in `a_b`, which is inside a word and so no
    // closer: one failed search is enough for all of them.
    let md = format!("{}_a_b", "_a ".repeat(30_000));
    let start = std::time::Instant::now();
    let blocks = parse(&md);
    let took = start.elapsed();
    assert!(!blocks.is_empty());
    assert!(took.as_secs_f32() < 1.0, "{took:?}");
}

#[test]
fn plain_text_and_code_hovers_are_cut_like_markdown() {
    let big = "x".repeat(5_000_000);
    let chars = |blocks: &[Block]| -> usize {
        blocks
            .iter()
            .map(|b| match b {
                Block::Paragraph(i) => i
                    .iter()
                    .map(|i| match i {
                        Inline::Text(t) => t.chars().count(),
                        _ => 0,
                    })
                    .sum(),
                Block::Code { text, .. } => text.chars().count(),
                _ => 0,
            })
            .sum()
    };
    assert!(chars(&plain(&big)) <= nv_lsp::markdown::MAX_MARKDOWN_CHARS);
    let contents = HoverContents::Scalar(MarkedString::LanguageString(LanguageString {
        language: "rust".into(),
        value: big,
    }));
    let parts = hover_contents(&contents);
    assert!(chars(&parts[0]) <= nv_lsp::markdown::MAX_MARKDOWN_CHARS);
}
