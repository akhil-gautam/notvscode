//! A message's attachments as ACP content blocks (`nv_agent_host::attach::prepare`). The files
//! are real (roots are canonicalized); [`Counting`] wraps the disk to count reads and to
//! pretend a size.
mod support;
use base64::Engine as _;
use nv_acp::schema::v1::{ContentBlock, EmbeddedResourceResource};
use nv_agent_host::attach::{
    Caps, Disk, Files, MAX_FILE_BYTES, Prepared, TextPos, approximate_size, file_uri, prepare,
};
use nv_chat::attachment::Attachment;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
};

/// The disk, with every call counted and sizes overridable.
#[derive(Default)]
struct Counting {
    lens: Cell<usize>,
    reads: RefCell<Vec<PathBuf>>,
    sizes: HashMap<PathBuf, u64>,
}

impl Files for Counting {
    fn len(&self, path: &Path) -> io::Result<u64> {
        self.lens.set(self.lens.get() + 1);
        match self.sizes.get(path) {
            Some(n) => Ok(*n),
            None => Disk.len(path),
        }
    }
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        self.reads.borrow_mut().push(path.to_path_buf());
        Disk.read(path)
    }
}

struct Root {
    _dir: tempfile::TempDir,
    /// The workspace (canonical).
    w: PathBuf,
    /// A sibling of the workspace, outside it.
    outside: PathBuf,
}

fn root() -> Root {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let w = base.join("w");
    let outside = base.join("outside");
    fs::create_dir_all(&w).unwrap();
    fs::create_dir_all(&outside).unwrap();
    Root {
        _dir: dir,
        w,
        outside,
    }
}

const EMBED: Caps = Caps {
    image: false,
    embedded_context: true,
};
const ALL: Caps = Caps {
    image: true,
    embedded_context: true,
};

fn run(attachments: &[Attachment], caps: Caps, r: &Root, files: &Counting) -> Prepared {
    prepare(
        attachments,
        caps,
        "Claude Code",
        std::slice::from_ref(&r.w),
        files,
    )
}

fn file(p: &Path) -> Attachment {
    Attachment::File {
        path: p.to_path_buf(),
    }
}

fn resource_text(b: &ContentBlock) -> (String, String, Option<String>) {
    match b {
        ContentBlock::Resource(r) => match &r.resource {
            EmbeddedResourceResource::TextResourceContents(t) => {
                (t.text.clone(), t.uri.clone(), t.mime_type.clone())
            }
            other => panic!("not a text resource: {other:?}"),
        },
        other => panic!("not a resource: {other:?}"),
    }
}

fn link(b: &ContentBlock) -> (String, String, Option<i64>) {
    match b {
        ContentBlock::ResourceLink(l) => (l.name.clone(), l.uri.clone(), l.size),
        other => panic!("not a link: {other:?}"),
    }
}

fn text(b: &ContentBlock) -> String {
    match b {
        ContentBlock::Text(t) => t.text.clone(),
        other => panic!("not text: {other:?}"),
    }
}

#[test]
fn attachment_outside_roots_is_refused() {
    let r = root();
    fs::write(r.outside.join("passwd"), "secret").unwrap();
    fs::write(r.outside.join("hosts"), "secret").unwrap();
    let files = Counting::default();
    let p = run(
        &[
            file(&r.w.join("../outside/passwd")),
            file(&r.outside.join("hosts")),
        ],
        EMBED,
        &r,
        &files,
    );
    assert!(p.blocks.is_empty());
    assert_eq!(
        p.notices,
        [
            "passwd is outside the workspace and was not attached.",
            "hosts is outside the workspace and was not attached.",
        ]
    );
    assert_eq!(files.lens.get(), 0, "an outside file is not even measured");
    assert!(
        files.reads.borrow().is_empty(),
        "an outside file is never read"
    );
}

#[cfg(unix)]
#[test]
fn a_symlink_out_of_the_workspace_is_outside() {
    let r = root();
    fs::write(r.outside.join("file"), "secret").unwrap();
    std::os::unix::fs::symlink(r.outside.join("file"), r.w.join("link")).unwrap();
    std::os::unix::fs::symlink(&r.outside, r.w.join("dir")).unwrap();
    let files = Counting::default();
    let p = run(
        &[
            file(&r.w.join("link")),
            Attachment::Folder {
                path: r.w.join("dir"),
            },
            Attachment::lines(r.w.join("link"), 1, 1),
        ],
        EMBED,
        &r,
        &files,
    );
    assert!(p.blocks.is_empty(), "{:?}", p.blocks);
    assert_eq!(p.notices.len(), 3);
    assert!(files.reads.borrow().is_empty());
}

#[test]
fn a_text_file_is_embedded_when_supported() {
    let r = root();
    fs::write(r.w.join("a.rs"), "fn main() {}\n").unwrap();
    let p = run(&[file(&r.w.join("a.rs"))], EMBED, &r, &Counting::default());
    assert_eq!(p.blocks.len(), 1);
    let (text, uri, mime) = resource_text(&p.blocks[0]);
    assert_eq!(text, "fn main() {}\n");
    assert!(uri.starts_with("file:///"), "{uri}");
    assert!(uri.ends_with("/w/a.rs"), "{uri}");
    assert_eq!(mime.as_deref(), Some("text/x-rust"));
    assert!(p.notices.is_empty());
}

#[test]
fn a_text_file_is_linked_when_embedding_is_unsupported() {
    let r = root();
    fs::write(r.w.join("a.rs"), "fn main() {}\n").unwrap();
    let files = Counting::default();
    let p = run(&[file(&r.w.join("a.rs"))], Caps::default(), &r, &files);
    assert_eq!(p.blocks.len(), 1);
    let (name, uri, size) = link(&p.blocks[0]);
    assert_eq!(name, "a.rs");
    assert!(uri.ends_with("/w/a.rs"));
    assert_eq!(size, Some(13));
    assert!(files.reads.borrow().is_empty(), "a link needs no read");
}

#[test]
fn attachment_over_limit_becomes_link() {
    let r = root();
    fs::write(r.w.join("big.txt"), vec![b'x'; 300 * 1024]).unwrap();
    let files = Counting::default();
    let p = run(&[file(&r.w.join("big.txt"))], EMBED, &r, &files);
    assert_eq!(link(&p.blocks[0]).0, "big.txt");
    assert_eq!(
        p.notices,
        ["big.txt is large (300 KB); the agent gets a link instead."]
    );
    assert!(files.reads.borrow().is_empty());
}

#[test]
fn a_huge_file_is_measured_and_never_read() {
    // Pre-audit T14-04: the size is checked before any read.
    let r = root();
    let path = r.w.join("huge.bin");
    fs::write(&path, "small on disk").unwrap();
    let files = Counting {
        sizes: HashMap::from([(path.clone(), 1 << 30)]),
        ..Counting::default()
    };
    let p = run(&[file(&path)], EMBED, &r, &files);
    let (_, _, size) = link(&p.blocks[0]);
    assert_eq!(size, Some(1 << 30));
    assert_eq!(files.lens.get(), 1);
    assert!(files.reads.borrow().is_empty(), "a 1 GB file is never read");
    assert_eq!(
        p.notices,
        ["huge.bin is large (1048576 KB); the agent gets a link instead."]
    );
}

#[test]
fn the_disk_never_reads_past_the_limit() {
    let r = root();
    let path = r.w.join("grew.txt");
    fs::write(&path, vec![b'x'; 2 * MAX_FILE_BYTES as usize]).unwrap();
    assert_eq!(Disk.read(&path).unwrap().len() as u64, MAX_FILE_BYTES + 1);
}

#[test]
fn a_file_that_grew_after_it_was_measured_is_a_link() {
    let r = root();
    let path = r.w.join("grew.txt");
    fs::write(&path, vec![b'x'; 2 * MAX_FILE_BYTES as usize]).unwrap();
    let files = Counting {
        sizes: HashMap::from([(path.clone(), 10)]),
        ..Counting::default()
    };
    let p = run(&[file(&path)], EMBED, &r, &files);
    assert_eq!(link(&p.blocks[0]).0, "grew.txt");
}

#[test]
fn total_budget_is_shared() {
    let r = root();
    let paths: Vec<PathBuf> = (0..5)
        .map(|i| {
            let p = r.w.join(format!("f{i}.txt"));
            fs::write(&p, vec![b'a'; 250 * 1024]).unwrap();
            p
        })
        .collect();
    let all: Vec<Attachment> = paths.iter().map(|p| file(p)).collect();
    let p = run(&all, EMBED, &r, &Counting::default());
    assert_eq!(p.blocks.len(), 5);
    for b in &p.blocks[..4] {
        resource_text(b);
    }
    assert_eq!(link(&p.blocks[4]).0, "f4.txt");
    assert_eq!(
        p.notices,
        ["f4.txt is large (250 KB); the agent gets a link instead."]
    );
}

#[test]
fn binary_files_are_links() {
    let r = root();
    fs::write(r.w.join("x.bin"), b"ab\0cd").unwrap();
    fs::write(r.w.join("y.txt"), b"\xff\xfe not utf-8").unwrap();
    let p = run(
        &[file(&r.w.join("x.bin")), file(&r.w.join("y.txt"))],
        EMBED,
        &r,
        &Counting::default(),
    );
    assert_eq!(link(&p.blocks[0]).0, "x.bin");
    assert_eq!(link(&p.blocks[1]).0, "y.txt");
}

#[test]
fn a_file_that_cannot_be_read_gets_a_notice() {
    let r = root();
    let files = Counting::default();
    // Inside the root but gone: it cannot be resolved, so it is not read (pre-audit T14-07).
    let p = run(&[file(&r.w.join("gone.rs"))], EMBED, &r, &files);
    assert!(p.blocks.is_empty());
    assert_eq!(p.notices.len(), 1);
    assert!(
        p.notices[0].starts_with("Could not read gone.rs: "),
        "{:?}",
        p.notices
    );
    assert_eq!(files.lens.get(), 0);
}

#[test]
fn folder_is_a_link_with_trailing_slash() {
    let r = root();
    fs::create_dir(r.w.join("src dir")).unwrap();
    let p = run(
        &[Attachment::Folder {
            path: r.w.join("src dir"),
        }],
        EMBED,
        &r,
        &Counting::default(),
    );
    let (name, uri, _) = link(&p.blocks[0]);
    assert_eq!(name, "src dir");
    assert!(uri.ends_with("/w/src%20dir/"), "{uri}");
}

#[test]
fn selection_embeds_or_fences() {
    let r = root();
    let a = r.w.join("a.rs");
    let mut lines: Vec<&str> = vec!["x"; 30];
    lines[11] = "let x = 1;";
    fs::write(&a, format!("{}\n", lines.join("\n"))).unwrap();
    let sel = Attachment::lines(a.clone(), 12, 12);
    let p = run(std::slice::from_ref(&sel), EMBED, &r, &Counting::default());
    let (text_, uri, _) = resource_text(&p.blocks[0]);
    assert_eq!(text_, "let x = 1;");
    assert!(uri.ends_with("#L12-12"), "{uri}");

    let p = run(&[sel], Caps::default(), &r, &Counting::default());
    let t = text(&p.blocks[0]);
    assert!(t.starts_with(&format!("`{}:12-12`", a.display())), "{t}");
    assert!(t.contains("```\nlet x = 1;\n```"), "{t}");
}

#[test]
fn a_selection_sends_exactly_its_range_not_whole_lines() {
    let r = root();
    let a = r.w.join("a.rs");
    fs::write(&a, "let x = 1;\nlet y = 2;\r\nlet z = 3;\n").unwrap();
    let part = |start: TextPos, end: TextPos| Attachment::Selection {
        path: a.clone(),
        start_line: start.line + 1,
        end_line: end.line + 1,
        start,
        end,
    };
    let sent = |sel: Attachment| {
        let p = run(&[sel], EMBED, &r, &Counting::default());
        resource_text(&p.blocks[0]).0
    };
    // Part of a line stays part of it.
    assert_eq!(sent(part(TextPos::new(0, 4), TextPos::new(0, 5))), "x");
    // From the middle of one line to the middle of another.
    assert_eq!(
        sent(part(TextPos::new(0, 4), TextPos::new(1, 5))),
        "x = 1;\nlet y"
    );
    // Through the start of the next line: the line break is in (CRLF kept).
    assert_eq!(
        sent(part(TextPos::new(1, 0), TextPos::new(2, 0))),
        "let y = 2;\r\n"
    );
    // A column past the line's end is the line's end.
    assert_eq!(
        sent(part(TextPos::new(2, 4), TextPos::new(2, 99))),
        "z = 3;"
    );
    let p = run(
        &[part(TextPos::new(0, 4), TextPos::new(0, 5))],
        Caps::default(),
        &r,
        &Counting::default(),
    );
    assert!(
        text(&p.blocks[0]).ends_with("\n```\nx\n```"),
        "{:?}",
        p.blocks
    );
}

#[test]
fn a_partial_selection_at_the_end_of_a_long_line_is_read_bounded() {
    let r = root();
    let a = r.w.join("one-line.min.js");
    // One 600 KB line: over the per-file limit as a whole, but the selection is small.
    let mut line = "x".repeat(600 * 1024);
    line.push_str("TAIL");
    fs::write(&a, &line).unwrap();
    let column = (line.len() - 4) as u32;
    let p = prepare(
        &[Attachment::Selection {
            path: a,
            start_line: 1,
            end_line: 1,
            start: TextPos::new(0, column),
            end: TextPos::new(0, column + 4),
        }],
        EMBED,
        "Claude Code",
        std::slice::from_ref(&r.w),
        &Disk,
    );
    assert_eq!(resource_text(&p.blocks[0]).0, "TAIL");
    assert!(p.notices.is_empty(), "{:?}", p.notices);
}

#[test]
fn a_selection_with_a_fence_gets_a_longer_fence() {
    let r = root();
    let a = r.w.join("a.md");
    fs::write(&a, "```\ncode\n```\n").unwrap();
    let p = run(
        &[Attachment::lines(a, 1, 3)],
        Caps::default(),
        &r,
        &Counting::default(),
    );
    assert!(text(&p.blocks[0]).contains("````\n```\ncode\n```\n````"));
}

#[test]
fn problems_become_text() {
    let r = root();
    let p = run(
        &[
            Attachment::Problems {
                path: Some(PathBuf::from("/w/a.rs")),
                lines: vec!["1:1 error: bad".into(), "2:3 warning: meh".into()],
            },
            Attachment::Problems {
                path: None,
                lines: vec!["a.rs 1:1 error: bad".into()],
            },
        ],
        EMBED,
        &r,
        &Counting::default(),
    );
    assert_eq!(
        text(&p.blocks[0]),
        "Problems in /w/a.rs:\n1:1 error: bad\n2:3 warning: meh"
    );
    assert_eq!(text(&p.blocks[1]), "Problems:\na.rs 1:1 error: bad");
}

fn image(name: &str, len: usize) -> Attachment {
    Attachment::Image {
        name: name.into(),
        mime: "image/png".into(),
        data: (0..len).map(|i| i as u8).collect(),
    }
}

#[test]
fn image_is_sent_only_when_supported() {
    let r = root();
    let img = image("Pasted Image", 300);
    let p = run(std::slice::from_ref(&img), ALL, &r, &Counting::default());
    match &p.blocks[0] {
        ContentBlock::Image(i) => {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(&i.data)
                .unwrap();
            let Attachment::Image { data, .. } = &img else {
                unreachable!()
            };
            assert_eq!(&bytes, data);
            assert_eq!(i.mime_type, "image/png");
        }
        other => panic!("not an image: {other:?}"),
    }

    let p = run(&[img], EMBED, &r, &Counting::default());
    assert!(p.blocks.is_empty());
    assert_eq!(
        p.notices,
        ["Image not sent because Claude Code does not support images: Pasted Image"]
    );

    let p = run(&[image("shot.png", 6 << 20)], ALL, &r, &Counting::default());
    assert!(p.blocks.is_empty());
    assert_eq!(p.notices, ["Image not sent due to limit: shot.png"]);
}

#[test]
fn images_share_a_total_budget() {
    // Pre-audit T14-03: 20 MiB of images per message, whatever the attachment set let in.
    let r = root();
    let all: Vec<Attachment> = (0..5)
        .map(|i| image(&format!("i{i}.png"), 5 << 20))
        .collect();
    let p = run(&all, ALL, &r, &Counting::default());
    assert_eq!(p.blocks.len(), 4);
    assert_eq!(p.notices, ["Image not sent due to limit: i4.png"]);
}

#[test]
fn labels_list_everything_in_order() {
    let r = root();
    fs::write(r.w.join("a.rs"), "a").unwrap();
    fs::write(r.outside.join("b.rs"), "b").unwrap();
    let p = run(
        &[
            file(&r.w.join("a.rs")),
            file(&r.outside.join("b.rs")),
            image("Pasted Image", 3),
            Attachment::Problems {
                path: None,
                lines: vec![],
            },
        ],
        EMBED,
        &r,
        &Counting::default(),
    );
    assert_eq!(p.labels, ["a.rs", "b.rs", "Pasted Image", "All Problems"]);
}

#[test]
fn file_uris_are_percent_encoded() {
    assert_eq!(
        file_uri(Path::new("/w/my dir/café #1.rs")),
        "file:///w/my%20dir/caf%C3%A9%20%231.rs"
    );
    assert_eq!(file_uri(Path::new("/w/a-b_c.~d")), "file:///w/a-b_c.~d");
}

#[test]
fn approximate_size_counts_the_payload() {
    let r = root();
    let p = run(&[image("a.png", 3 << 20)], ALL, &r, &Counting::default());
    // Base64 is 4/3 of the bytes.
    assert_eq!(approximate_size(&p.blocks), 4 << 20);
}

#[test]
fn large_selection_is_linked_and_not_fenced_in_full() {
    let r = root();
    let a = r.w.join("huge.log");
    let line = "0123456789abcdef\n";
    let content = line.repeat(30_000); // ~510 KB > MAX_FILE_BYTES
    fs::write(&a, &content).unwrap();
    let sel = Attachment::lines(a.clone(), 1, 30_000);
    let p = prepare(
        &[sel],
        EMBED,
        "Claude Code",
        std::slice::from_ref(&r.w),
        &Disk,
    );
    assert_eq!(p.blocks.len(), 1);
    let (_, uri, _) = link(&p.blocks[0]);
    assert!(uri.ends_with("#L1-30000"), "{uri}");
    assert!(
        !p.notices.is_empty(),
        "expected a notice for oversized selection"
    );
}

#[test]
fn problems_are_capped_in_prepare() {
    let r = root();
    let lines: Vec<String> = (0..500)
        .map(|i| format!("src/f{i}.rs {i}:1 error: something went wrong"))
        .collect();
    let p = run(
        &[Attachment::Problems { path: None, lines }],
        EMBED,
        &r,
        &Counting::default(),
    );
    let body = text(&p.blocks[0]);
    let count = body.lines().count();
    assert!(
        count <= 202,
        "problems were not capped in prepare: {count} lines"
    );
}

#[test]
fn selections_share_the_total_embed_budget() {
    let r = root();
    let line = "a".repeat(99) + "\n"; // 100 bytes per line
    let chunk = line.repeat(2_500); // 250 KB per file
    let sels: Vec<Attachment> = (0..5)
        .map(|i| {
            let p = r.w.join(format!("s{i}.txt"));
            fs::write(&p, &chunk).unwrap();
            Attachment::lines(p, 1, 2_500)
        })
        .collect();
    let p = prepare(
        &sels,
        EMBED,
        "Claude Code",
        std::slice::from_ref(&r.w),
        &Disk,
    );
    assert_eq!(p.blocks.len(), 5);
    for b in &p.blocks[..4] {
        resource_text(b);
    }
    let (_, uri, _) = link(&p.blocks[4]);
    assert!(uri.ends_with("s4.txt#L1-2500"), "{uri}");
    assert_eq!(p.notices.len(), 1);
}
