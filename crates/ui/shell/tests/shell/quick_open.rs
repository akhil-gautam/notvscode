//! Quick Open (Cmd+P): files from the folder index and editor history, `file:line:col`,
//! Go to Line (Ctrl+G) and Go to Symbol (Shift+Cmd+O) with preview and cancel.
use crate::support;

use gpui::{Hsla, Rgba, TestAppContext};
use support::{Harness, setup};

fn luminance(c: Rgba) -> f32 {
    let ch = |v: f32| {
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * ch(c.r) + 0.7152 * ch(c.g) + 0.0722 * ch(c.b)
}

fn alpha_over(fg: Rgba, bg: Rgba) -> Rgba {
    Rgba {
        r: fg.r * fg.a + bg.r * (1. - fg.a),
        g: fg.g * fg.a + bg.g * (1. - fg.a),
        b: fg.b * fg.a + bg.b * (1. - fg.a),
        a: 1.,
    }
}

/// WCAG contrast of `fg` on `bg`, both composited over `base` for any alpha.
fn contrast(fg: Hsla, bg: Hsla, base: Hsla) -> f32 {
    let (fg, bg, base) = (Rgba::from(fg), Rgba::from(bg), Rgba::from(base));
    let bg = if bg.a < 1. { alpha_over(bg, base) } else { bg };
    let fg = if fg.a < 1. { alpha_over(fg, bg) } else { fg };
    let (l1, l2) = (luminance(fg), luminance(bg));
    (l1.max(l2) + 0.05) / (l1.min(l2) + 0.05)
}

#[test]
fn quick_pick_focus_colours_stay_readable_in_bundled_themes() {
    let mut checked_focus = 0;
    for b in nv_theme::BUILTIN_THEMES {
        let t = nv_theme::Theme::builtin(b.id).unwrap();
        let st = nv_shell::quick_input::quick_pick_style_of(&t);
        assert_eq!(
            st.description_color(true),
            st.focus_foreground,
            "{}: description on focus takes focusForeground, not {}",
            b.id,
            "quickInput.foreground"
        );
        assert_eq!(st.description_opacity(true), 1.0, "{}", b.id);
        // Where VS Code has a focus background and foreground (all but the two HC themes,
        // whose registry defaults are null), text and icon stay at >= 3.5:1 on the focus fill.
        if t.color("quickInputList.focusBackground").is_some()
            && t.color("quickInputList.focusForeground").is_some()
        {
            checked_focus += 1;
            let rf = contrast(
                st.description_color(true),
                st.focus_background,
                st.background,
            );
            let ri = contrast(st.focus_icon_foreground, st.focus_background, st.background);
            assert!(rf >= 3.5, "{}: focused text contrast {rf}", b.id);
            assert!(ri >= 3.5, "{}: focused icon contrast {ri}", b.id);
        }
    }
    assert_eq!(checked_focus, 17, "17 non-HC themes checked");

    let lm = nv_theme::Theme::light_modern();
    let st = nv_shell::quick_input::quick_pick_style_of(&lm);
    let to_hex = |c: Hsla| {
        let c = Rgba::from(c);
        nv_theme::Rgba {
            r: c.r,
            g: c.g,
            b: c.b,
            a: c.a,
        }
        .to_hex()
    };
    assert_eq!(to_hex(st.focus_background), "#005fb8");
    assert_eq!(to_hex(st.focus_foreground), "#ffffff");
    assert_eq!(to_hex(st.focus_highlight), "#ffffff");
    assert_eq!(to_hex(st.focus_icon_foreground), "#ffffff");
    assert!(contrast(st.focus_highlight, st.focus_background, st.background) >= 4.5);

    // A theme without quickInputList.focusIconForeground falls back to focusForeground.
    let abyss = nv_theme::Theme::builtin("Abyss").unwrap();
    assert!(abyss.color("quickInputList.focusIconForeground").is_none());
    let sa = nv_shell::quick_input::quick_pick_style_of(&abyss);
    assert_eq!(sa.focus_icon_foreground, sa.focus_foreground);
}

#[test]
fn no_quick_pick_colour_is_the_missing_colour_fallback() {
    let magenta: Hsla = gpui::rgb(0xff00ff).into();
    for b in nv_theme::BUILTIN_THEMES {
        let t = nv_theme::Theme::builtin(b.id).unwrap();
        let st = nv_shell::quick_input::quick_pick_style_of(&t);
        for (name, c) in [
            ("background", st.background),
            ("border", st.border),
            ("foreground", st.foreground),
            ("focus background", st.focus_background),
            ("focus foreground", st.focus_foreground),
            ("focus highlight", st.focus_highlight),
            ("focus icon", st.focus_icon_foreground),
            ("hover background", st.hover_background),
            ("hover foreground", st.hover_foreground),
            ("highlight", st.highlight),
            ("separator", st.separator_foreground),
        ] {
            assert_ne!(c, magenta, "{}: {name}", b.id);
        }
        // `listFocusOutline: activeContrastBorder`: only high contrast has one.
        assert_eq!(
            st.focus_outline.is_some(),
            t.color("contrastActiveBorder").is_some(),
            "{}",
            b.id
        );
    }
}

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

fn indexed(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    let mut files = h
        .window
        .update(cx, |wb, _, _| wb.indexed_files())
        .unwrap()
        .unwrap_or_default();
    files.sort();
    files
}

fn changed(h: &Harness, cx: &mut TestAppContext, paths: Vec<std::path::PathBuf>) {
    h.window
        .update(cx, |wb, window, cx| {
            wb.on_disk_changes(&paths, false, window, cx)
        })
        .unwrap();
}

/// A watcher batch costs the UI thread no disk access: the paths are planned on the
/// background executor and the index is updated from the diff. `npm install` reports tens
/// of thousands of paths at once. Measured as a count of stats, not wall time.
#[gpui::test]
fn a_big_watcher_batch_costs_the_ui_thread_no_stats(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    std::fs::write(ws.join("src/fresh.rs"), "").unwrap();
    let mut batch: Vec<std::path::PathBuf> = (0..20_000)
        .map(|i| ws.join(format!("src/gen{}/f{i}.rs", i % 200)))
        .collect();
    batch.push(ws.join("src/fresh.rs"));
    let before = nv_workspace::sync_stat_count();
    changed(&h, cx, batch);
    assert_eq!(nv_workspace::sync_stat_count(), before, "UI thread stats");
    cx.run_until_parked();
    assert!(indexed(&h, cx).contains(&"src/fresh.rs".to_string()));
}

/// Paths reported while the index is being built are kept and applied after it, not lost.
#[gpui::test]
fn changes_reported_while_the_index_builds_are_applied_after(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    // The build in flight: its index has not arrived.
    let built = h
        .window
        .update(cx, |wb, _, _| wb.take_built_file_index())
        .unwrap()
        .expect("built");
    std::fs::write(ws.join("src/late.rs"), "").unwrap();
    std::fs::remove_file(ws.join("src/lib.rs")).unwrap();
    changed(&h, cx, vec![ws.join("src/late.rs"), ws.join("src/lib.rs")]);
    cx.run_until_parked();
    assert!(indexed(&h, cx).is_empty(), "still building");
    h.window
        .update(cx, |wb, window, cx| {
            wb.install_file_index(built, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let files = indexed(&h, cx);
    assert!(files.contains(&"src/late.rs".to_string()), "{files:?}");
    assert!(!files.contains(&"src/lib.rs".to_string()), "{files:?}");
}

/// A changed `.gitignore` re-filters the index: files it ignores leave, files it stopped
/// ignoring join.
#[gpui::test]
fn a_gitignore_change_refilters_the_index(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    assert!(indexed(&h, cx).contains(&"README.md".to_string()));
    std::fs::write(ws.join(".gitignore"), "README.md\n").unwrap();
    changed(&h, cx, vec![ws.join(".gitignore")]);
    cx.run_until_parked();
    let files = indexed(&h, cx);
    assert!(!files.contains(&"README.md".to_string()), "{files:?}");
    assert!(files.contains(&"target/out.rs".to_string()), "{files:?}");
}

/// `files.watcherExclude` drops matching paths from a batch before anything looks at them.
#[gpui::test]
fn watcher_excluded_paths_are_ignored(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    std::fs::create_dir_all(ws.join(".vscode")).unwrap();
    std::fs::write(
        ws.join(".vscode/settings.json"),
        r#"{ "files.watcherExclude": { "**/skipped/**": true } }"#,
    )
    .unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.reload_workspace_settings(window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    std::fs::create_dir_all(ws.join("src/skipped")).unwrap();
    std::fs::write(ws.join("src/skipped/x.rs"), "").unwrap();
    std::fs::write(ws.join("src/kept.rs"), "").unwrap();
    changed(
        &h,
        cx,
        vec![ws.join("src/skipped/x.rs"), ws.join("src/kept.rs")],
    );
    cx.run_until_parked();
    let files = indexed(&h, cx);
    assert!(files.contains(&"src/kept.rs".to_string()), "{files:?}");
    assert!(
        !files.contains(&"src/skipped/x.rs".to_string()),
        "{files:?}"
    );
}

/// The cursor's offset and the first row of the active editor.
fn place(h: &Harness, cx: &mut TestAppContext) -> ((u32, u32), f64) {
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap().read(cx);
            let cursor = view.editor().cursor_position();
            (cursor, view.scroll_position().0 as f64)
        })
        .unwrap()
}

/// A click on a file opens it when the row lies over an editor's text: the press must not
/// reach that editor, whose focus would close the widget before the click lands.
#[gpui::test]
fn a_click_on_a_file_opens_it_over_an_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    let main = ws.join("src/main.rs");
    std::fs::write(&main, "fn main() {}\n".repeat(200)).unwrap();
    let mut made = Vec::new();
    for i in 0..12 {
        made.push(ws.join(format!("src/page{i:02}.txt")));
        std::fs::write(&made[i], format!("page {i}")).unwrap();
    }
    changed(&h, cx, made);
    h.open(cx, &main);
    let before = place(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-p");
    cx.simulate_input(h.any, "page");
    cx.run_until_parked();
    let over = h.bounds(cx, "palette-row-8").expect("a ninth row").center();
    let text = h.bounds(cx, "editor-text").expect("the editor");
    assert!(text.contains(&over), "{over:?} is over the text {text:?}");
    h.click(cx, "palette-row-8");
    assert!(h.window.update(cx, |wb, _, _| wb.quick.is_none()).unwrap());
    assert!(h.text(cx).starts_with("page "), "the file opened");
    assert!(h.context_true(cx, "editorTextFocus"));
    h.open(cx, &main);
    assert_eq!(place(&h, cx), before, "the file behind was not touched");
    cx.simulate_keystrokes(h.any, "cmd-p");
    cx.simulate_input(h.any, "page");
    cx.run_until_parked();
    // The wheel over the widget scrolls nothing behind it.
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_event(gpui::ScrollWheelEvent {
        position: over,
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-200.))),
        ..Default::default()
    });
    vcx.run_until_parked();
    assert_eq!(place(&h, cx), before, "the wheel");
}
