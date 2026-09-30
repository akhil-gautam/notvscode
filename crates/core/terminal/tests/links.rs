use nv_terminal::{
    Terminal, TerminalOptions, TerminalSize,
    interact::CellPoint,
    links::{LinkTarget, LinkText, detect_links, resolve},
};
use std::{
    path::Path,
    time::{Duration, Instant},
};

fn texts(line: &str) -> Vec<(String, LinkText)> {
    let chars: Vec<char> = line.chars().collect();
    detect_links(line)
        .into_iter()
        .map(|l| (chars[l.range].iter().collect(), l.text))
        .collect()
}

fn path(p: &str, line: Option<u32>, col: Option<u32>) -> LinkText {
    LinkText::Path {
        path: p.to_string(),
        line,
        col,
    }
}

#[test]
fn urls() {
    assert_eq!(
        texts("see https://example.com/a?b=1, then (http://x.org/p_(q)) done."),
        vec![
            (
                "https://example.com/a?b=1".into(),
                LinkText::Url("https://example.com/a?b=1".into())
            ),
            (
                "http://x.org/p_(q)".into(),
                LinkText::Url("http://x.org/p_(q)".into())
            ),
        ]
    );
    assert_eq!(texts("<https://a.b/c>")[0].0, "https://a.b/c");
    assert!(texts("https://").is_empty());
    // A scheme inside a URL does not start a second, overlapping one.
    assert_eq!(
        texts("ssh://h/https://x"),
        vec![(
            "ssh://h/https://x".into(),
            LinkText::Url("ssh://h/https://x".into())
        )]
    );
}

#[test]
fn a_closing_bracket_without_its_opener_is_not_part_of_a_path() {
    assert_eq!(
        texts("see [src/a.rs] or {src/b.rs}"),
        vec![
            ("src/a.rs".into(), path("src/a.rs", None, None)),
            ("src/b.rs".into(), path("src/b.rs", None, None)),
        ]
    );
    assert_eq!(texts("src/a.rs[3]")[0].1, path("src/a.rs", Some(3), None));
}

#[test]
fn file_uris_are_percent_decoded_and_lose_their_host() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::write(root.join("a b#é.rs"), "").unwrap();
    let file = LinkTarget::File {
        path: root.join("a b#é.rs"),
        line: None,
        col: None,
    };
    let encoded = format!("{}/a%20b%23%C3%A9.rs", root.display());
    for uri in [
        format!("file://{encoded}"),
        format!("file://localhost{encoded}"),
    ] {
        assert_eq!(
            resolve(&LinkText::Url(uri.clone()), None, None),
            Some(file.clone()),
            "{uri}"
        );
    }
    assert_eq!(
        resolve(&LinkText::Url("file://%zz".into()), None, None),
        None
    );
}

#[test]
fn paths_with_line_and_column() {
    let cases = [
        ("src/main.rs:12:5", path("src/main.rs", Some(12), Some(5))),
        ("src/main.rs:12", path("src/main.rs", Some(12), None)),
        ("src/main.rs:12.5", path("src/main.rs", Some(12), Some(5))),
        ("foo.ts(12,5)", path("foo.ts", Some(12), Some(5))),
        ("foo.ts(12, 5)", path("foo.ts", Some(12), Some(5))),
        ("foo.ts[12]", path("foo.ts", Some(12), None)),
        ("foo.ts:line 7", path("foo.ts", Some(7), None)),
        ("/abs/dir/file.c", path("/abs/dir/file.c", None, None)),
        ("~/notes.md", path("~/notes.md", None, None)),
        ("./run", path("./run", None, None)),
        ("src/lib.rs:3:9:", path("src/lib.rs", Some(3), Some(9))),
    ];
    for (line, want) in cases {
        let found = texts(line);
        assert_eq!(found.len(), 1, "{line}: {found:?}");
        assert_eq!(found[0].1, want, "{line}");
    }
}

#[test]
fn paths_in_compiler_output() {
    let found = texts("  --> crates/core/a.rs:10:4");
    assert_eq!(
        found[0],
        (
            "crates/core/a.rs:10:4".into(),
            path("crates/core/a.rs", Some(10), Some(4))
        )
    );
    let found = texts(r#"  File "/tmp/x.py", line 3, in <module>"#);
    assert_eq!(found[0].1, path("/tmp/x.py", Some(3), None));
    assert_eq!(found[0].0, r#"/tmp/x.py", line 3"#);
    let found = texts("error in (lib/a.js:4)");
    assert_eq!(found[0].1, path("lib/a.js", Some(4), None));
}

#[test]
fn words_that_are_not_paths() {
    assert!(texts("hello world 12:30 1.2.3 ...").is_empty());
}

#[test]
fn resolving_checks_the_file_system() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(root.join("src/a.rs"), "").unwrap();
    let file = resolve(&path("src/a.rs", Some(2), Some(3)), Some(root), None);
    assert_eq!(
        file,
        Some(LinkTarget::File {
            path: root.join("src/a.rs"),
            line: Some(2),
            col: Some(3)
        })
    );
    assert_eq!(
        resolve(&path("src", None, None), Some(root), None),
        Some(LinkTarget::Folder(root.join("src")))
    );
    assert_eq!(
        resolve(&path("missing.rs", None, None), Some(root), None),
        None
    );
    assert_eq!(
        resolve(&path("src/a.rs", None, None), None, None),
        None,
        "no cwd"
    );
    // git diff prefixes.
    assert!(matches!(
        resolve(&path("b/src/a.rs", None, None), Some(root), None),
        Some(LinkTarget::File { .. })
    ));
    assert!(matches!(
        resolve(&path("~/src/a.rs", None, None), None, Some(root)),
        Some(LinkTarget::File { .. })
    ));
    let url = LinkText::Url("https://example.com".into());
    assert_eq!(
        resolve(&url, None, None),
        Some(LinkTarget::Url("https://example.com".into()))
    );
}

#[test]
fn labels() {
    let ws = Path::new("/w");
    assert_eq!(
        LinkTarget::Url("x".into()).label(None),
        "Follow link (cmd + click)"
    );
    let file = LinkTarget::File {
        path: "/w/a".into(),
        line: None,
        col: None,
    };
    assert_eq!(file.label(Some(ws)), "Open file in editor (cmd + click)");
    assert_eq!(
        LinkTarget::Folder("/w/src".into()).label(Some(ws)),
        "Focus folder in explorer (cmd + click)"
    );
    assert_eq!(
        LinkTarget::Folder("/other".into()).label(Some(ws)),
        "Open folder in new window (cmd + click)"
    );
}

fn term(cols: u16, rows: u16) -> Terminal {
    let size = TerminalSize {
        cols,
        rows,
        cell_width: 7.0,
        cell_height: 14.0,
    };
    Terminal::new_test(size, TerminalOptions::default())
}

fn at(row: usize, col: usize) -> CellPoint {
    CellPoint {
        row,
        col,
        right_half: false,
    }
}

#[test]
fn link_under_the_pointer_including_wrapped_lines() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("abcdefgh.rs"), "").unwrap();
    let mut t = term(10, 3);
    // "see abcdefgh.rs:4" wraps after 10 columns.
    t.feed(b"see abcdefgh.rs:4");
    let link = t.link_at(at(1, 2), Some(root), None).unwrap();
    assert_eq!(link.spans, vec![(0, 4..10), (1, 0..7)]);
    assert_eq!(
        link.target,
        LinkTarget::File {
            path: root.join("abcdefgh.rs"),
            line: Some(4),
            col: None
        }
    );
    assert_eq!(t.link_at(at(0, 1), Some(root), None), None, "on 'see'");
    assert_eq!(
        t.link_at(at(9, 9), Some(root), None),
        None,
        "outside the grid"
    );
}

#[test]
fn link_detection_is_bounded_on_huge_wrapped_lines() {
    // 185k characters in one wrapped line (minified JSON printed a few times) took ~0.9 s
    // per hover in release; like VS Code only the text around the pointer is looked at.
    let mut t = term(200, 50);
    let chunk = r#"{"a":"https://example.com/x","b":[1,2,3],"c":"(see src/lib.rs:3)"},"#;
    t.feed(chunk.repeat(185_000 / chunk.len()).as_bytes());
    let start = Instant::now();
    for row in 0..10 {
        let _ = t.link_at(at(row * 5, 100), None, None);
    }
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_secs(2),
        "{elapsed:?} for 10 lookups"
    );
    // Links near the pointer are still found.
    assert!((0..200).any(|col| {
        t.link_at(at(49, col), None, None)
            .is_some_and(|l| l.target == LinkTarget::Url("https://example.com/x".into()))
    }));
}

#[test]
fn a_wrapped_link_below_the_view_is_not_painted_there() {
    let mut t = term(10, 3);
    t.feed(b"0\r\n1\r\n2\r\n3\r\nhttps://abcdefghijklmnop");
    t.scroll_lines(2);
    let link = t.link_at(at(2, 3), None, None).unwrap();
    assert_eq!(link.spans, vec![(2, 0..10)]);
}

#[test]
fn a_wide_character_that_wrapped_is_under_its_spacer() {
    // The spacer at the end of a row stands for the wide character on the next.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("中.rs"), "").unwrap();
    let mut t = term(10, 3);
    t.feed("12345678 中.rs".as_bytes());
    let link = t.link_at(at(0, 9), Some(dir.path()), None).unwrap();
    assert_eq!(link.spans, vec![(1, 0..5)]);
}

#[test]
fn osc_8_hyperlinks() {
    let mut t = term(20, 2);
    t.feed(b"a \x1b]8;;https://x.dev/\x07link\x1b]8;;\x07 b");
    let link = t.link_at(at(0, 3), None, None).unwrap();
    assert_eq!(link.spans, vec![(0, 2..6)]);
    assert_eq!(link.target, LinkTarget::Url("https://x.dev/".into()));
}

#[test]
fn wide_characters_map_to_their_cells() {
    let mut t = term(20, 2);
    t.feed("中文 https://a.io".as_bytes());
    let link = t.link_at(at(0, 8), None, None).unwrap();
    assert_eq!(link.spans, vec![(0, 5..17)]);
}
