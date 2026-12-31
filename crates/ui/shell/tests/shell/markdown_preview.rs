//! The Markdown preview: `shift+cmd+v` and back, live text, places, links and the side.
use crate::support;

use gpui::{Entity, TestAppContext};
use nv_shell::markdown_preview::{
    MarkdownPreview,
    parse::{Block, plain},
};
use std::path::{Path, PathBuf};
use support::{Harness, setup};

const KEY: &str = "shift-cmd-v";

fn preview(h: &Harness, cx: &mut TestAppContext) -> Option<Entity<MarkdownPreview>> {
    h.window
        .update(cx, |wb, _, _| wb.active_markdown_preview())
        .unwrap()
}

fn headings(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    let p = preview(h, cx).expect("a preview");
    p.read_with(cx, |p, _| {
        let blocks = p.parsed().blocks.iter();
        blocks
            .filter_map(|b| match b {
                Block::Heading { pieces, .. } => Some(plain(pieces)),
                _ => None,
            })
            .collect()
    })
}

fn press(h: &Harness, cx: &mut TestAppContext, keys: &str) {
    cx.simulate_keystrokes(h.any, keys);
    cx.run_until_parked();
}

fn follow(h: &Harness, cx: &mut TestAppContext, target: &str) {
    let p = preview(h, cx).expect("a preview");
    h.window
        .update(cx, |_, window, cx| {
            p.update(cx, |p, cx| p.follow(target, window, cx))
        })
        .unwrap();
    cx.run_until_parked();
}

fn long(sections: usize) -> String {
    (0..sections)
        .map(|i| format!("## Part {i}\n\nSome words.\n\nMore words.\n\n"))
        .collect()
}

fn open_folder(h: &Harness, cx: &mut TestAppContext) {
    let dir = h.dir.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn the_key_shows_the_preview_and_the_source_again(cx: &mut TestAppContext) {
    let h = setup(cx);
    let file = h.file("README.md", "# Hello\n\nworld\n");
    h.open(cx, &file);
    assert!(h.bounds(cx, "markdown-preview-open").is_some());
    press(&h, cx, KEY);
    assert_eq!(headings(&h, cx), ["Hello"]);
    assert!(h.bounds(cx, "markdown-preview").is_some());
    assert!(h.bounds(cx, "markdown-source").is_some());
    assert_eq!(h.tabs(cx), 1, "the same tab");
    assert!(!h.context_true(cx, "editorFocus"));
    // Typing and commands change nothing while the source is not shown.
    cx.simulate_input(h.any, "x");
    for id in [
        "editor.action.deleteLines",
        "editor.action.clipboardCutAction",
    ] {
        h.window
            .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
            .unwrap();
        cx.run_until_parked();
    }
    press(&h, cx, KEY);
    assert!(preview(&h, cx).is_none());
    assert!(h.context_true(cx, "editorTextFocus"), "ready to type");
    assert_eq!(h.text(cx), "# Hello\n\nworld\n");
    // The buttons do the same.
    h.click(cx, "markdown-preview-open");
    cx.run_until_parked();
    assert!(preview(&h, cx).is_some());
    h.click(cx, "markdown-source");
    cx.run_until_parked();
    assert!(preview(&h, cx).is_none());
}

#[gpui::test]
fn other_files_have_no_preview(cx: &mut TestAppContext) {
    let h = setup(cx);
    let file = h.file("main.rs", "// # no\n");
    h.open(cx, &file);
    assert!(h.bounds(cx, "markdown-preview-open").is_none());
    press(&h, cx, KEY);
    assert!(preview(&h, cx).is_none());
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("markdown.togglePreview", window, cx)
        })
        .unwrap();
    assert!(preview(&h, cx).is_none());
}

#[gpui::test]
fn unsaved_text_is_previewed_and_the_tab_keeps_its_preview(cx: &mut TestAppContext) {
    let h = setup(cx);
    let file = h.file("a.md", "text\n");
    let other = h.file("b.txt", "b\n");
    h.open(cx, &file);
    cx.simulate_input(h.any, "# New\n\n");
    press(&h, cx, KEY);
    assert_eq!(headings(&h, cx), ["New"]);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "text\n");
    h.open(cx, &other);
    assert!(preview(&h, cx).is_none());
    h.open(cx, &file);
    assert_eq!(headings(&h, cx), ["New"], "still the preview");
}

#[gpui::test]
fn the_preview_beside_the_source_follows_the_typing(cx: &mut TestAppContext) {
    let h = setup(cx);
    let file = h.file("a.md", "text\n");
    h.open(cx, &file);
    press(&h, cx, "cmd-k v");
    assert!(h.context_true(cx, "editorTextFocus"), "still in the source");
    assert!(preview(&h, cx).is_none());
    let beside = h.bounds(cx, "markdown-preview").expect("beside it");
    assert!(beside.left() > h.bounds(cx, "editor-text").unwrap().left());
    cx.simulate_input(h.any, "# Live\n\n");
    cx.run_until_parked();
    press(&h, cx, "cmd-2");
    assert_eq!(headings(&h, cx), ["Live"]);
}

#[gpui::test]
fn the_place_in_the_file_is_kept_both_ways(cx: &mut TestAppContext) {
    let h = setup(cx);
    let file = h.file("long.md", &long(200));
    h.open(cx, &file);
    let view = h
        .window
        .update(cx, |wb, _, _| wb.active_view().unwrap())
        .unwrap();
    h.window
        .update(cx, |_, _, cx| {
            view.update(cx, |v, cx| v.set_scroll_position((600., 0.), cx))
        })
        .unwrap();
    cx.run_until_parked();
    press(&h, cx, KEY);
    let p = preview(&h, cx).unwrap();
    let top = p.read_with(cx, |p, _| p.top_line());
    assert!((598..=602).contains(&top), "{top}");
    press(&h, cx, "end");
    let end = p.read_with(cx, |p, _| p.top_line());
    assert!(end > 1100, "{end}");
    press(&h, cx, KEY);
    let row = view.read_with(cx, |v, _| v.scroll_position().0);
    assert!(row > 1000., "the source follows: {row}");
}

#[gpui::test]
fn links_go_to_headings_files_and_the_web(cx: &mut TestAppContext) {
    let h = setup(cx);
    std::fs::create_dir_all(h.dir.join("docs")).unwrap();
    let file = h.file("README.md", &format!("# Top\n\n{}", long(80)));
    h.file("docs/guide.md", &format!("# Guide\n\n{}", long(60)));
    h.file("main.rs", "fn main() {}\n");
    open_folder(&h, cx);
    h.open(cx, &file);
    press(&h, cx, KEY);
    follow(&h, cx, "#part-40");
    let top = preview(&h, cx).unwrap().read_with(cx, |p, _| p.top_line());
    assert_eq!(top, 2 + 40 * 6);
    follow(&h, cx, "https://example.com/a");
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/a"));
    // A Markdown file shows as a preview, at its heading; `.md` may be left out.
    follow(&h, cx, "docs/guide#part-30");
    assert_eq!(h.title(cx).split(' ').next(), Some("guide.md"));
    assert_eq!(headings(&h, cx)[0], "Guide");
    let top = preview(&h, cx).unwrap().read_with(cx, |p, _| p.top_line());
    assert_eq!(top, 2 + 30 * 6);
    // Any other file as itself.
    follow(&h, cx, "../main.rs");
    assert!(preview(&h, cx).is_none());
    assert_eq!(h.text(cx), "fn main() {}\n");
    // Nothing runs, and a missing file says so.
    h.open(cx, &file);
    let tabs = h.tabs(cx);
    for target in [
        "nope.md",
        "javascript:alert(1)",
        "command:workbench.action.quit",
    ] {
        follow(&h, cx, target);
    }
    assert_eq!(h.tabs(cx), tabs);
    let said = h
        .window
        .update(cx, |wb, _, _| {
            let all = wb.notifications().items().iter();
            all.map(|n| n.text().to_string()).collect::<Vec<_>>()
        })
        .unwrap();
    assert_eq!(said, ["“nope.md” does not exist."]);
}

/// Find, and a place opened in the file, are about the source: it comes back.
#[gpui::test]
fn find_and_opened_places_bring_the_source_back(cx: &mut TestAppContext) {
    let h = setup(cx);
    let file: PathBuf = h.file("a.md", &long(50));
    open_folder(&h, cx);
    h.open(cx, &file);
    press(&h, cx, KEY);
    press(&h, cx, "cmd-f");
    assert!(preview(&h, cx).is_none());
    assert!(h.context_true(cx, "findWidgetVisible"));
    press(&h, cx, "escape");
    press(&h, cx, KEY);
    assert!(preview(&h, cx).is_some());
    press(&h, cx, "cmd-p");
    cx.simulate_input(h.any, "a.md:20");
    cx.run_until_parked();
    press(&h, cx, "enter");
    assert!(preview(&h, cx).is_none());
    let line = h
        .window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.read(cx).editor().cursor_position().0
        })
        .unwrap();
    assert_eq!(line, 20);
}

/// Every kind of block is drawn, tables wider than the window and pictures that are missing
/// or outside the project among them.
#[gpui::test]
fn everything_in_a_readme_is_drawn(cx: &mut TestAppContext) {
    let h = setup(cx);
    let cell = "wide ".repeat(60);
    let text = format!(
        "---\ntitle: T\n---\n# A\n\n![x](missing.png) ![y](/etc/hosts) [![z](https://z.dev/z.svg)](https://z.dev)\n\n\
         1. one\n   - [x] two\n\n     three\n\n> quote\n> - `a`\n\n---\n\n```rust\nfn a() {{}}\n```\n\n\
         ```\n```\n\n| a | b |\n|---|:-:|\n| {cell} | {cell} |\n| 1 |\n\n<p align=\"center\">hi<br>there</p>\n"
    );
    let file = h.file("all.md", &text);
    h.open(cx, &file);
    press(&h, cx, KEY);
    let count = preview(&h, cx)
        .unwrap()
        .read_with(cx, |p, _| p.parsed().blocks.len());
    assert_eq!(count, 10);
    let empty = h.file("empty.md", "");
    h.open(cx, &empty);
    press(&h, cx, KEY);
    assert!(preview(&h, cx).is_some());
    assert!(Path::new(&empty).exists());
}

/// The palette offers the preview for a Markdown file, and the source while it shows.
#[gpui::test]
fn the_palette_offers_what_fits(cx: &mut TestAppContext) {
    let h = setup(cx);
    let offered = |cx: &mut TestAppContext| {
        let ctx = h
            .window
            .update(cx, |wb, _, cx| wb.menu_context(cx))
            .unwrap();
        [
            "showPreview",
            "showPreviewToSide",
            "reopenAsSource",
            "togglePreview",
        ]
        .map(|c| nv_shell::palette_commands::when_holds(&format!("markdown.{c}"), &ctx))
    };
    let other = h.file("main.rs", "\n");
    h.open(cx, &other);
    assert_eq!(offered(cx), [false; 4]);
    let file = h.file("a.md", "# A\n");
    h.open(cx, &file);
    assert_eq!(offered(cx), [true, true, false, true]);
    press(&h, cx, KEY);
    assert!(offered(cx)[2] && offered(cx)[3]);
}
