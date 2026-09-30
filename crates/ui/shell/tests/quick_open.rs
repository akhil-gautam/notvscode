//! Quick Open (Cmd+P): files from the folder index and editor history, `file:line:col`,
//! Go to Line (Ctrl+G) and Go to Symbol (Shift+Cmd+O) with preview and cancel.
mod support;

use gpui::TestAppContext;
use support::{Harness, setup};

type Row = (String, Option<String>, Option<String>);

fn rows(h: &Harness, cx: &mut TestAppContext) -> Vec<Row> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.quick
                .as_ref()
                .map(|q| {
                    q.picker
                        .read(cx)
                        .items()
                        .iter()
                        .map(|i| (i.label.clone(), i.description.clone(), i.separator.clone()))
                        .collect()
                })
                .unwrap_or_default()
        })
        .unwrap()
}

fn labels(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    rows(h, cx).into_iter().map(|r| r.0).collect()
}

fn active_row(h: &Harness, cx: &mut TestAppContext) -> Option<usize> {
    h.window
        .update(cx, |wb, _, cx| wb.quick.as_ref()?.picker.read(cx).active())
        .unwrap()
}

/// (cursor offset, top scroll row) of the active editor.
fn cursor(h: &Harness, cx: &mut TestAppContext) -> (usize, f32) {
    h.window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap();
            let e = v.read(cx).editor();
            (e.selections().primary().head, e.scroll_row())
        })
        .unwrap()
}

fn active_file(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    h.window
        .update(cx, |wb, _, _| wb.active_document().map(|d| d.file_name()))
        .unwrap()
}

fn workspace(h: &Harness, cx: &mut TestAppContext) -> std::path::PathBuf {
    let ws = h.dir.join("ws");
    std::fs::create_dir_all(ws.join("src")).unwrap();
    std::fs::create_dir_all(ws.join("node_modules/dep")).unwrap();
    std::fs::write(ws.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(ws.join("src/lib.rs"), "pub fn lib() {}\n").unwrap();
    std::fs::write(ws.join("README.md"), "# ws\n").unwrap();
    std::fs::write(ws.join("node_modules/dep/index.js"), "").unwrap();
    std::fs::write(ws.join(".gitignore"), "target/\n").unwrap();
    std::fs::create_dir_all(ws.join("target")).unwrap();
    std::fs::write(ws.join("target/out.rs"), "").unwrap();
    let dir = ws.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
    ws
}

const SYMBOLS: &str = "struct Point { x: i32 }\nimpl Point {\n    fn norm(&self) -> i32 { 0 }\n}\nfn main() {}\nconst MAX: u32 = 1;\n";

#[gpui::test]
fn cmd_p_finds_indexed_files_and_skips_excluded_ones(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    let mut files = h
        .window
        .update(cx, |wb, _, _| wb.indexed_files())
        .unwrap()
        .expect("indexed");
    files.sort();
    // `.gitignore`d target/ and `search.exclude`d node_modules/ are left out.
    assert_eq!(
        files,
        [".gitignore", "README.md", "src/lib.rs", "src/main.rs"]
    );

    cx.simulate_keystrokes(h.any, "cmd-p");
    assert!(h.context_true(cx, "inQuickOpen"));
    cx.simulate_input(h.any, "mainrs");
    assert_eq!(
        rows(&h, cx),
        [(
            "main.rs".to_string(),
            Some("src".to_string()),
            Some("file results".to_string())
        )]
    );
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(active_file(&h, cx).as_deref(), Some("main.rs"));
    assert!(!h.context_true(cx, "inQuickOpen"));

    // The opened file is now recently opened, above the file results.
    cx.simulate_keystrokes(h.any, "cmd-p");
    assert_eq!(
        rows(&h, cx),
        [(
            "main.rs".to_string(),
            Some("src".to_string()),
            Some("recently opened".to_string())
        )]
    );
    cx.simulate_input(h.any, "rs");
    assert_eq!(
        rows(&h, cx),
        [
            (
                "main.rs".to_string(),
                Some("src".to_string()),
                Some("recently opened".to_string())
            ),
            (
                "lib.rs".to_string(),
                Some("src".to_string()),
                Some("file results".to_string())
            ),
        ]
    );
    cx.simulate_input(h.any, "zzqq");
    assert_eq!(labels(&h, cx), ["No matching results"]);
    let _ = ws;
}

#[gpui::test]
fn a_line_and_column_suffix_opens_the_file_there(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    std::fs::write(ws.join("src/lib.rs"), "one\ntwo\nthree\n").unwrap();
    cx.simulate_keystrokes(h.any, "cmd-p");
    cx.simulate_input(h.any, "lib.rs:3:2");
    assert_eq!(labels(&h, cx), ["lib.rs"]);
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(active_file(&h, cx).as_deref(), Some("lib.rs"));
    assert_eq!(cursor(&h, cx).0, "one\ntwo\nt".len());
}

/// `file:l:c-l2:c2` selects the range, as VS Code's `extractRangeFromFilter` does.
#[gpui::test]
fn a_line_range_suffix_selects_the_range(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    std::fs::write(ws.join("src/lib.rs"), "one\ntwo\nthree\n").unwrap();
    cx.simulate_keystrokes(h.any, "cmd-p");
    cx.simulate_input(h.any, "lib.rs:1:2-3:3");
    assert_eq!(labels(&h, cx), ["lib.rs"]);
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    let selection = h
        .window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap();
            let s = v.read(cx).editor().selections().primary();
            (s.start(), s.end())
        })
        .unwrap();
    assert_eq!(selection, (1, "one\ntwo\nth".len()));
}

#[gpui::test]
fn ctrl_g_previews_the_line_and_escape_restores(cx: &mut TestAppContext) {
    let h = setup(cx);
    let text: String = (1..=200).map(|i| format!("line {i}\n")).collect();
    let p = h.file("long.txt", &text);
    h.open(cx, &p);
    cx.simulate_keystrokes(h.any, "ctrl-g");
    assert_eq!(
        labels(&h, cx),
        ["Type a line number to go to (from 1 to 201)."]
    );
    cx.simulate_input(h.any, "150");
    assert_eq!(
        labels(&h, cx),
        ["Press 'Enter' to go to line 150 or enter colon : to add a column number."]
    );
    let (offset, scroll) = cursor(&h, cx);
    assert_eq!(offset, 0, "previewing does not move the cursor");
    assert!(scroll > 100.0, "the line is revealed: {scroll}");
    cx.simulate_keystrokes(h.any, "escape");
    assert_eq!(cursor(&h, cx), (0, 0.0), "cancel restores the view");

    cx.simulate_keystrokes(h.any, "ctrl-g");
    cx.simulate_input(h.any, "3:4");
    assert_eq!(
        labels(&h, cx),
        ["Press 'Enter' to go to line 3 at column 4."]
    );
    cx.simulate_keystrokes(h.any, "enter");
    assert_eq!(cursor(&h, cx).0, "line 1\nline 2\nlin".len());
    assert!(h.context_true(cx, "editorTextFocus"));
}

#[gpui::test]
fn go_to_symbol_lists_filters_and_groups_symbols(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("s.rs", SYMBOLS);
    h.open(cx, &p);
    cx.simulate_keystrokes(h.any, "shift-cmd-o");
    let all = rows(&h, cx);
    assert_eq!(all.len(), 6);
    assert_eq!(all[0].2.as_deref(), Some("symbols (6)"));
    assert_eq!(
        all[3],
        ("norm".to_string(), Some("impl Point".to_string()), None)
    );
    // With nothing typed the symbol around the cursor is focused.
    assert_eq!(active_row(&h, cx), Some(0));

    cx.simulate_input(h.any, "nrm");
    assert_eq!(labels(&h, cx), ["norm"]);
    cx.simulate_keystrokes(h.any, "enter");
    assert_eq!(cursor(&h, cx).0, SYMBOLS.find("norm").unwrap());

    cx.simulate_keystrokes(h.any, "shift-cmd-o");
    cx.simulate_input(h.any, ":");
    let separators: Vec<String> = rows(&h, cx).into_iter().filter_map(|r| r.2).collect();
    assert_eq!(
        separators,
        [
            "constants (1)",
            "fields (1)",
            "functions (1)",
            "methods (1)",
            "objects (1)",
            "structs (1)"
        ]
    );
    cx.simulate_input(h.any, "zzz");
    assert_eq!(labels(&h, cx), ["No matching editor symbols"]);
}

#[gpui::test]
fn symbol_preview_is_undone_on_escape(cx: &mut TestAppContext) {
    let h = setup(cx);
    let mut text: String = (0..150).map(|i| format!("// {i}\n")).collect();
    text.push_str("fn far() {}\n");
    let p = h.file("far.rs", &text);
    h.open(cx, &p);
    cx.simulate_keystrokes(h.any, "shift-cmd-o");
    cx.simulate_input(h.any, "far");
    assert!(cursor(&h, cx).1 > 100.0, "revealed");
    cx.simulate_keystrokes(h.any, "escape");
    assert_eq!(cursor(&h, cx), (0, 0.0));
}

#[gpui::test]
fn line_and_symbol_modes_need_an_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "ctrl-g");
    assert_eq!(
        labels(&h, cx),
        ["Open a text editor first to go to a line or an offset."]
    );
    cx.simulate_keystrokes(h.any, "enter");
    assert!(
        h.context_true(cx, "inQuickOpen"),
        "a message row does nothing"
    );
    cx.simulate_keystrokes(h.any, "escape shift-cmd-o");
    assert_eq!(
        labels(&h, cx),
        ["To go to a symbol, first open a text editor with symbol information."]
    );
    let p = h.file("plain.txt", "text");
    cx.simulate_keystrokes(h.any, "escape");
    h.open(cx, &p);
    cx.simulate_keystrokes(h.any, "shift-cmd-o");
    assert_eq!(labels(&h, cx), ["No editor symbols"]);
}
