//! Go to Symbol in Workspace (Cmd+T, `#`): the ranking of what the servers find, and the
//! fake server answering while typing pauses, accepting a symbol in another file, and the
//! empty answer.
use crate::support;

use gpui::TestAppContext;
use nv_lsp::lsp;
use nv_shell::workspace_symbols::{Found, NO_WORKSPACE_SYMBOLS, rank, server_query};
use nv_syntax::SymbolKind;
use std::{path::PathBuf, time::Duration};
use support::Harness;
use support::fake::{ready, setup, until};

fn found(name: &str, kind: SymbolKind, container: Option<&str>, file: &str) -> Found {
    Found {
        name: name.into(),
        kind,
        container: container.map(str::to_string),
        path: PathBuf::from("/ws").join(file),
        range: Some(lsp::Range::default()),
        deprecated: false,
        resolve: None,
    }
}

fn label(p: &std::path::Path) -> String {
    p.strip_prefix("/ws").unwrap().display().to_string()
}

#[test]
fn an_empty_query_keeps_everything_by_name_then_kind() {
    let picks = rank(
        vec![
            found("beta", SymbolKind::Function, None, "b.rs"),
            found("Alpha", SymbolKind::Struct, Some("mod"), "a.rs"),
            found("alpha", SymbolKind::Class, None, "a.rs"),
        ],
        "",
        label,
    );
    let rows: Vec<(&str, &str)> = picks
        .iter()
        .map(|p| (p.found.name.as_str(), p.description.as_str()))
        .collect();
    // "symbol-class" sorts before "symbol-struct".
    assert_eq!(
        rows,
        [
            ("alpha", "a.rs"),
            ("Alpha", "mod \u{2022} a.rs"),
            ("beta", "b.rs")
        ]
    );
    assert!(picks.iter().all(|p| p.score.is_none()));
}

#[test]
fn the_first_word_filters_names_and_the_rest_the_container() {
    let all = || {
        vec![
            found("main", SymbolKind::Function, None, "src/app.rs"),
            found("make", SymbolKind::Function, None, "lib/tool.rs"),
            found("other", SymbolKind::Function, None, "src/app.rs"),
        ]
    };
    let names = |q: &str| -> Vec<String> {
        rank(all(), q, label)
            .into_iter()
            .map(|p| p.found.name)
            .collect()
    };
    assert_eq!(names("ma"), ["main", "make"]);
    assert_eq!(names("mai"), ["main"]);
    assert_eq!(names("ma tool"), ["make"]);
    let picks = rank(all(), "ma tool", label);
    // The name's "ma", and "tool" in "lib/tool.rs".
    let spans = |r: &[std::ops::Range<usize>]| -> Vec<(usize, usize)> {
        r.iter().map(|r| (r.start, r.end)).collect()
    };
    assert_eq!(spans(&picks[0].label_highlights), [(0, 2)]);
    assert_eq!(spans(&picks[0].description_highlights), [(4, 8)]);
    assert_eq!(server_query("  ma tool "), "ma");
    assert_eq!(server_query("main"), "main");
}

#[test]
fn a_deprecated_symbol_has_no_highlights() {
    let mut old = found("main", SymbolKind::Function, None, "a.rs");
    old.deprecated = true;
    let picks = rank(vec![old], "ma", label);
    assert!(picks[0].label_highlights.is_empty());
    assert!(picks[0].score.is_some());
}

fn rows(h: &Harness, cx: &mut TestAppContext) -> Vec<(String, Option<String>)> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.quick
                .as_ref()
                .map(|q| {
                    q.picker
                        .read(cx)
                        .items()
                        .iter()
                        .map(|i| (i.label.clone(), i.description.clone()))
                        .collect()
                })
                .unwrap_or_default()
        })
        .unwrap()
}

fn open_folder(h: &Harness, cx: &mut TestAppContext) {
    let dir = h.dir.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn cmd_t_finds_a_symbol_in_another_file_and_opens_it(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    open_folder(&h, cx);
    let b = h.file("b.rs", "let x = 1;\nfn helper() {}\n");
    let a = h.file("a.rs", "fn main() {}\n");
    h.open(cx, &b);
    h.open(cx, &a);
    ready(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-t");
    cx.run_until_parked();
    cx.simulate_input(h.any, "help");
    cx.run_until_parked();
    // Nothing yet: the servers are asked once typing pauses.
    assert!(rows(&h, cx).is_empty());
    cx.executor().advance_clock(Duration::from_millis(200));
    until(cx, "the symbols", |cx| !rows(&h, cx).is_empty());
    assert_eq!(
        rows(&h, cx),
        [("helper".to_string(), Some("b.rs \u{2022} b.rs".to_string()))]
    );
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    let (file, head) = h
        .window
        .update(cx, |wb, _, cx| {
            let d = wb.active_document().unwrap();
            (
                d.file_name(),
                d.primary_view()
                    .read(cx)
                    .editor()
                    .selections()
                    .primary()
                    .head,
            )
        })
        .unwrap();
    assert_eq!((file.as_str(), head), ("b.rs", 14));
    assert!(h.window.update(cx, |wb, _, _| wb.quick.is_none()).unwrap());
}

#[gpui::test]
fn nothing_found_says_so(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "fn main() {}\n");
    h.open(cx, &a);
    ready(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-p");
    cx.simulate_input(h.any, "#zzz");
    cx.executor().advance_clock(Duration::from_millis(200));
    until(cx, "the answer", |cx| !rows(&h, cx).is_empty());
    assert_eq!(rows(&h, cx), [(NO_WORKSPACE_SYMBOLS.to_string(), None)]);
}

/// A symbol the server gives without a range is resolved before it opens.
#[gpui::test]
fn a_symbol_without_a_range_is_resolved_before_it_opens(cx: &mut TestAppContext) {
    let h = setup(cx, &["--lazy-symbols"]);
    open_folder(&h, cx);
    let b = h.file("b.rs", "let x = 1;\nfn helper() {}\n");
    let a = h.file("a.rs", "fn main() {}\n");
    h.open(cx, &b);
    h.open(cx, &a);
    ready(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-t");
    cx.run_until_parked();
    cx.simulate_input(h.any, "help");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    until(cx, "the symbols", |cx| !rows(&h, cx).is_empty());
    cx.simulate_keystrokes(h.any, "enter");
    until(cx, "the symbol's place", |cx| {
        h.window
            .update(cx, |wb, _, cx| {
                let d = wb.active_document().unwrap();
                d.file_name() == "b.rs"
                    && d.primary_view()
                        .read(cx)
                        .editor()
                        .selections()
                        .primary()
                        .head
                        == 14
            })
            .unwrap()
    });
    assert!(
        support::fake::server_log(&h, cx)
            .iter()
            .any(|l| l == "workspaceSymbol/resolve helper")
    );
}

/// Closing the picker cancels the search still out.
#[gpui::test]
fn closing_the_picker_cancels_the_search(cx: &mut TestAppContext) {
    let h = setup(cx, &["--delay", "workspace/symbol", "300"]);
    let a = h.file("a.rs", "fn main() {}\n");
    h.open(cx, &a);
    ready(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-p");
    cx.simulate_input(h.any, "#ma");
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    until(cx, "the request", |cx| {
        support::fake::server_log(&h, cx)
            .iter()
            .any(|l| l.starts_with("delayed workspace/symbol"))
    });
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    until(cx, "the cancel", |cx| {
        support::fake::server_log(&h, cx)
            .iter()
            .any(|l| l.starts_with("cancelled "))
    });
}

#[gpui::test]
fn a_typing_pause_that_finds_the_app_busy_still_asks_the_servers(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "fn main() {}\n");
    h.open(cx, &a);
    ready(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-p");
    cx.simulate_input(h.any, "#zzz");
    crate::busy_app::elapse_while_busy(&h, cx, Duration::from_millis(200));
    crate::busy_app::next_frame(cx);
    until(cx, "the answer", |cx| !rows(&h, cx).is_empty());
    assert_eq!(rows(&h, cx), [(NO_WORKSPACE_SYMBOLS.to_string(), None)]);
}
