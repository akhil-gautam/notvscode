use nv_chat::markdown::{Block, ListItem, Span, parse, plain};

fn span(text: &str) -> Span {
    Span {
        text: text.into(),
        ..Span::default()
    }
}

#[test]
fn paragraphs_keep_inline_styles_and_links() {
    let blocks =
        parse("Use **bold**, *it*, ~~gone~~ and `code`.\nSame [link](https://x.dev) para.");
    let [Block::Paragraph(spans)] = &blocks[..] else {
        panic!("{blocks:?}")
    };
    assert_eq!(plain(spans), "Use bold, it, gone and code. Same link para.");
    let styled = |t: &str| spans.iter().find(|s| s.text == t).unwrap();
    assert!(styled("bold").bold);
    assert!(styled("it").italic);
    assert!(styled("gone").strike);
    assert!(styled("code").code);
    assert_eq!(styled("link").link.as_deref(), Some("https://x.dev"));
}

#[test]
fn headings_code_rules_and_quotes() {
    let blocks = parse("## Plan\n\n```rust title\nfn a() {}\n```\n\n---\n\n> quoted\n");
    assert_eq!(
        blocks,
        [
            Block::Heading {
                level: 2,
                spans: vec![span("Plan")]
            },
            Block::Code {
                lang: Some("rust".into()),
                text: "fn a() {}\n".into()
            },
            Block::Rule,
            Block::Quote(vec![Block::Paragraph(vec![span("quoted")])]),
        ]
    );
}

#[test]
fn a_reply_cut_off_in_a_code_fence_is_still_a_code_block() {
    let blocks = parse("Here:\n\n```js\nlet a = 1;\nlet b");
    assert_eq!(
        blocks[1],
        Block::Code {
            lang: Some("js".into()),
            text: "let a = 1;\nlet b".into()
        }
    );
}

#[test]
fn lists_nest_and_task_items_are_checked() {
    let blocks = parse("1. one\n2. two\n   - [x] done\n   - [ ] todo\n");
    let Block::List { start, items } = &blocks[0] else {
        panic!("{blocks:?}")
    };
    assert_eq!(*start, Some(1));
    assert_eq!(items[0].blocks, [Block::Paragraph(vec![span("one")])]);
    let Block::List {
        start,
        items: inner,
    } = &items[1].blocks[1]
    else {
        panic!("{:?}", items[1])
    };
    assert_eq!(*start, None);
    assert_eq!(
        inner[..],
        [
            ListItem {
                checked: Some(true),
                blocks: vec![Block::Paragraph(vec![span("done")])]
            },
            ListItem {
                checked: Some(false),
                blocks: vec![Block::Paragraph(vec![span("todo")])]
            }
        ]
    );
}

#[test]
fn tables_have_a_header_and_rows() {
    let blocks = parse("| a | b |\n|---|---|\n| 1 | **2** |\n");
    let Block::Table { header, rows } = &blocks[0] else {
        panic!("{blocks:?}")
    };
    assert_eq!(
        header.iter().map(|c| plain(c)).collect::<Vec<_>>(),
        ["a", "b"]
    );
    assert_eq!(rows.len(), 1);
    assert!(rows[0][1][0].bold);
}

#[test]
fn empty_and_odd_input_does_not_panic() {
    assert!(parse("").is_empty());
    for text in ["*", "```", "> - [", "|a|\n|-", "<div>", "1.", "\u{0}"] {
        let _ = parse(text);
    }
}

/// How many containers (quotes, lists) deep `blocks` go.
fn depth(blocks: &[Block]) -> usize {
    // Iterative, so measuring a deep result cannot overflow either.
    let mut deepest = 0;
    let mut stack: Vec<(&[Block], usize)> = vec![(blocks, 0)];
    while let Some((blocks, d)) = stack.pop() {
        deepest = deepest.max(d);
        for b in blocks {
            match b {
                Block::Quote(inner) => stack.push((inner, d + 1)),
                Block::List { items, .. } => {
                    for item in items {
                        stack.push((&item.blocks, d + 1));
                    }
                }
                _ => {}
            }
        }
    }
    deepest
}

#[test]
fn ten_thousand_levels_of_nesting_are_flattened() {
    let n = 10_000;
    let quotes = format!("{}deep\n", "> ".repeat(n));
    let lists: String = (0..n)
        .map(|i| format!("{}- item\n", "  ".repeat(i)))
        .collect();
    let emphasis = format!("{}x{}", "*_".repeat(n), "_*".repeat(n));
    for (what, text) in [
        ("quotes", &quotes),
        ("lists", &lists),
        ("emphasis", &emphasis),
    ] {
        let blocks = parse(text);
        assert!(
            depth(&blocks) <= nv_chat::markdown::MAX_DEPTH,
            "{what}: {} levels",
            depth(&blocks)
        );
    }
    // The innermost text survives the flattening.
    let blocks = parse(&quotes);
    let mut at = &blocks[..];
    while let [Block::Quote(inner)] = at {
        at = inner;
    }
    assert!(
        matches!(at, [Block::Paragraph(s)] if plain(s) == "deep"),
        "{at:?}"
    );
}

#[test]
fn a_flattened_task_item_keeps_its_own_checkbox() {
    let n = nv_chat::markdown::MAX_DEPTH + 4;
    let mut text: String = (0..n)
        .map(|i| format!("{}- item {i}\n", "  ".repeat(i)))
        .collect();
    text.push_str(&format!("{}- [x] done\n", "  ".repeat(n)));
    let blocks = parse(&text);
    let mut checked = Vec::new();
    let mut texts = Vec::new();
    let mut stack: Vec<&[Block]> = vec![&blocks];
    while let Some(blocks) = stack.pop() {
        for b in blocks {
            match b {
                Block::List { items, .. } => {
                    for item in items {
                        checked.extend(item.checked);
                        stack.push(&item.blocks);
                    }
                }
                Block::Quote(inner) => stack.push(inner),
                Block::Paragraph(spans) => texts.push(plain(spans)),
                _ => {}
            }
        }
    }
    assert!(checked.is_empty(), "no kept item was a task: {checked:?}");
    assert!(
        texts.iter().any(|t| t.contains("[x] done")),
        "the box stays with its text: {texts:?}"
    );
}
