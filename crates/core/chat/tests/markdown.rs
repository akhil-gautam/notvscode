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
