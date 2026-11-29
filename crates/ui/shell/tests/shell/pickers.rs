//! The status bar's pickers (language mode, end of line, indentation, tab size) and the
//! editor status entries.
use crate::support;

use gpui::TestAppContext;
use nv_shell::{
    pickers::{
        EditorModes, PickAction, indentation_picker_items, language_picker_items, tab_size_items,
    },
    statusbar::{Align, Kind},
};
use nv_text::{LineEnding, SelRange, Selections};
use support::{Harness, setup};

type Row = (String, Option<String>, Option<String>);

fn user_settings(h: &Harness, cx: &mut TestAppContext, text: &str) -> std::path::PathBuf {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    let p = path.clone();
    cx.update(|cx| nv_shell::load_user_settings(cx, p));
    cx.run_until_parked();
    path
}

fn workspace_settings(h: &Harness, cx: &mut TestAppContext, text: &str) -> std::path::PathBuf {
    let dir = h.dir.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
    let path = nv_settings::workspace_settings_path(&h.dir);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.reload_workspace_settings(window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    path
}

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn rows(h: &Harness, cx: &mut TestAppContext) -> Vec<Row> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.quick
                .as_ref()
                .unwrap()
                .picker
                .read(cx)
                .items()
                .iter()
                .map(|i| (i.label.clone(), i.separator.clone(), i.description.clone()))
                .collect()
        })
        .unwrap()
}

fn labels(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    rows(h, cx).into_iter().map(|r| r.0).collect()
}

fn active_row(h: &Harness, cx: &mut TestAppContext) -> Option<usize> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.quick.as_ref().unwrap().picker.read(cx).active()
        })
        .unwrap()
}

fn placeholder(h: &Harness, cx: &mut TestAppContext) -> String {
    h.window
        .update(cx, |wb, _, cx| {
            wb.quick
                .as_ref()
                .unwrap()
                .picker
                .read(cx)
                .placeholder(cx)
                .to_string()
        })
        .unwrap()
}

fn pick(h: &Harness, cx: &mut TestAppContext, query: &str) {
    cx.simulate_input(h.any, query);
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
}

fn with_editor<R: 'static>(
    h: &Harness,
    cx: &mut TestAppContext,
    f: impl FnOnce(&mut nv_editor::Editor) -> R,
) -> R {
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view()
                .unwrap()
                .update(cx, |v, cx| v.update_editor(cx, f))
        })
        .unwrap()
}

fn language(h: &Harness, cx: &mut TestAppContext) -> &'static str {
    with_editor(h, cx, |ed| ed.language().id)
}

fn picker_items(h: &Harness, cx: &mut TestAppContext) -> Vec<nv_shell::pickers::PickItem> {
    h.window
        .update(cx, |wb, _, cx| {
            let doc = wb.active_document().unwrap().id;
            language_picker_items(wb, doc, cx)
        })
        .unwrap()
}

#[gpui::test]
fn language_picker_has_auto_detect_only_for_a_non_empty_buffer(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-n");
    let empty: Vec<String> = picker_items(&h, cx).into_iter().map(|i| i.label).collect();
    assert!(!empty.contains(&"Auto Detect".to_string()));
    cx.simulate_input(h.any, "x");
    let typed: Vec<String> = picker_items(&h, cx).into_iter().map(|i| i.label).collect();
    assert_eq!(typed[0], "Auto Detect");
}

#[gpui::test]
fn language_picker_lists_configure_entries_only_with_a_file_path(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-n");
    cx.simulate_input(h.any, "x");
    let untitled: Vec<String> = picker_items(&h, cx).into_iter().map(|i| i.label).collect();
    assert!(untitled.iter().all(|l| !l.starts_with("Configure")));
    let rs = h.file("main.rs", "fn main() {}\n");
    h.open(cx, &rs);
    let items: Vec<String> = picker_items(&h, cx).into_iter().map(|i| i.label).collect();
    assert_eq!(
        items[..3],
        [
            "Auto Detect",
            "Configure File Association for '.rs'...",
            "Configure 'Rust' language based settings..."
        ]
    );
    // Without an extension the file's name stands in.
    let make = h.file("Makefile", "all:\n");
    h.open(cx, &make);
    let items: Vec<String> = picker_items(&h, cx).into_iter().map(|i| i.label).collect();
    assert_eq!(items[1], "Configure File Association for 'Makefile'...");
    assert_eq!(
        items[2],
        "Configure 'Plain Text' language based settings..."
    );
}

#[gpui::test]
fn the_current_language_is_marked_configured(cx: &mut TestAppContext) {
    let h = setup(cx);
    let rs = h.file("main.rs", "fn main() {}\n");
    h.open(cx, &rs);
    run(&h, cx, "workbench.action.editor.changeLanguageMode");
    assert_eq!(placeholder(&h, cx), "Select Language Mode");
    let all = rows(&h, cx);
    let find = |label: &str| all.iter().find(|r| r.0 == label).unwrap().clone();
    assert_eq!(
        find("Rust").2.as_deref(),
        Some("(rust) - Configured Language")
    );
    assert_eq!(find("Python").2.as_deref(), Some("(python)"));
    // The languages follow the top entries, sorted by name, under their separator.
    let first_language = all.iter().position(|r| r.1.is_some()).unwrap();
    assert_eq!(
        all[first_language].1.as_deref(),
        Some("languages (identifier)")
    );
    let names: Vec<&str> = all[first_language..].iter().map(|r| r.0.as_str()).collect();
    let mut sorted = names.clone();
    sorted.sort_by_key(|n| n.to_lowercase());
    assert_eq!(names, sorted);
    assert!(names.contains(&"Plain Text"));
}

#[gpui::test]
fn choosing_a_language_changes_highlighting_and_the_status_entry(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("notes.txt", "def f():\n    pass\n");
    h.open(cx, &p);
    assert_eq!(language(&h, cx), "plaintext");
    assert_eq!(h.status(cx)[4], "Plain Text");
    run(&h, cx, "workbench.action.editor.changeLanguageMode");
    pick(&h, cx, "python");
    assert_eq!(language(&h, cx), "python");
    assert_eq!(h.status(cx)[4], "Python");
    // The editor has the focus again.
    assert!(!h.context_true(cx, "inQuickOpen"));
    // A chosen language is kept by a Save As to another name.
    cx.simulate_keystrokes(h.any, "cmd-shift-s");
    let renamed = h.dir.join("notes.md");
    let chosen = renamed.clone();
    cx.simulate_new_path_selection(move |_| Some(chosen));
    cx.run_until_parked();
    assert_eq!(language(&h, cx), "python");
}

#[gpui::test]
fn configure_file_association_writes_files_associations_to_the_user_file_or_the_workspace_file_that_has_it(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let user = user_settings(&h, cx, r#"{ "files.associations": { "*.bar": "python" } }"#);
    let p = h.file("thing.foo", "fn main() {}\n");
    h.open(cx, &p);
    assert_eq!(language(&h, cx), "plaintext");
    run(&h, cx, "workbench.action.editor.changeLanguageMode");
    pick(&h, cx, "configure file association");
    assert_eq!(
        placeholder(&h, cx),
        "Select Language Mode to Associate with '.foo'"
    );
    // The language the file has now is marked.
    let current = rows(&h, cx)
        .into_iter()
        .find(|r| r.2.as_deref() == Some("Current Association"))
        .unwrap();
    assert_eq!(current.0, "Plain Text");
    pick(&h, cx, "rust");
    let text = std::fs::read_to_string(&user).unwrap();
    let value: serde_json::Value = serde_json::from_str(&nv_jsonc_strip(&text)).unwrap();
    assert_eq!(
        value["files.associations"],
        serde_json::json!({ "*.bar": "python", "*.foo": "rust" }),
        "merged with what was there: {text}"
    );
    assert_eq!(language(&h, cx), "rust", "the open file follows");
    // A workspace that associates the same pattern gets the change instead.
    let ws = workspace_settings(&h, cx, r#"{ "files.associations": { "*.foo": "python" } }"#);
    run(&h, cx, "workbench.action.editor.changeLanguageMode");
    pick(&h, cx, "configure file association");
    pick(&h, cx, "typescript");
    let text = std::fs::read_to_string(&ws).unwrap();
    let value: serde_json::Value = serde_json::from_str(&nv_jsonc_strip(&text)).unwrap();
    assert_eq!(
        value["files.associations"],
        serde_json::json!({ "*.foo": "typescript" }),
        "{text}"
    );
    let user_text = std::fs::read_to_string(&user).unwrap();
    let user_value: serde_json::Value = serde_json::from_str(&nv_jsonc_strip(&user_text)).unwrap();
    assert_eq!(
        user_value["files.associations"]["*.foo"], "rust",
        "{user_text}"
    );
}

fn nv_jsonc_strip(text: &str) -> String {
    nv_jsonc::strip_comments(text)
}

#[gpui::test]
fn configure_language_settings_opens_the_user_file_at_the_language_block(cx: &mut TestAppContext) {
    let h = setup(cx);
    let user = user_settings(&h, cx, "{\n}");
    let p = h.file("main.rs", "fn main() {}\n");
    h.open(cx, &p);
    run(&h, cx, "workbench.action.editor.changeLanguageMode");
    pick(&h, cx, "configure 'rust'");
    assert!(
        std::fs::read_to_string(&user)
            .unwrap()
            .contains("\"[rust]\"")
    );
}

#[gpui::test]
fn auto_detect_uses_the_file_name_then_the_first_line(cx: &mut TestAppContext) {
    let h = setup(cx);
    // By name.
    let rs = h.file("main.rs", "fn main() {}\n");
    h.open(cx, &rs);
    run(&h, cx, "workbench.action.editor.changeLanguageMode");
    pick(&h, cx, "python");
    assert_eq!(language(&h, cx), "python");
    run(&h, cx, "workbench.action.editor.changeLanguageMode");
    pick(&h, cx, "auto detect");
    assert_eq!(language(&h, cx), "rust");
    // By first line, in a file with no extension: found when it opens, and again on request.
    let script = h.file("run", "#!/usr/bin/env python3\nprint(1)\n");
    h.open(cx, &script);
    assert_eq!(language(&h, cx), "python");
    run(&h, cx, "workbench.action.editor.changeLanguageMode");
    pick(&h, cx, "plain text");
    assert_eq!(language(&h, cx), "plaintext");
    run(&h, cx, "workbench.action.editor.changeLanguageMode");
    pick(&h, cx, "auto detect");
    assert_eq!(language(&h, cx), "python");
}

/// `.txt` is plain text's extension (`registerLanguage({id:"plaintext",extensions:[".txt"]})`,
/// 1.143.0 WB 627031), and a path match ends detection before the first line is read: `ugn`
/// (WB 5547358) tries the user associations, then the registered ones, and only then `ULr`.
#[gpui::test]
fn a_txt_file_stays_plain_text_whatever_its_first_line(cx: &mut TestAppContext) {
    let h = setup(cx);
    for (name, first) in [
        ("a.txt", "<?xml version=\"1.0\"?>"),
        ("b.txt", "%YAML 1.2"),
        ("c.txt", "#cloud-config"),
        ("d.txt", "#!/bin/sh"),
        ("e.txt", "#!/usr/bin/env python3"),
        ("f.TXT", "<svg xmlns=\"http://www.w3.org/2000/svg\">"),
    ] {
        let path = h.file(name, &format!("{first}\nx\n"));
        h.open(cx, &path);
        assert_eq!(language(&h, cx), "plaintext", "{name}: {first}");
    }
    // With no extension the first line still names the language.
    let path = h.file("notes", "<?xml version=\"1.0\"?>\n<a/>\n");
    h.open(cx, &path);
    assert_eq!(language(&h, cx), "xml");
    // An association with plain text is a path match too.
    user_settings(
        &h,
        cx,
        r#"{ "files.associations": { "*.conf": "plaintext" } }"#,
    );
    let path = h.file("x.conf", "#!/bin/sh\necho\n");
    h.open(cx, &path);
    assert_eq!(language(&h, cx), "plaintext");
}

#[gpui::test]
fn no_editor_reports_nls_7822(cx: &mut TestAppContext) {
    let h = setup(cx);
    for id in [
        "workbench.action.editor.changeLanguageMode",
        "workbench.action.editor.changeEOL",
        "changeEditorIndentation",
    ] {
        run(&h, cx, id);
        assert_eq!(
            labels(&h, cx),
            ["No text editor active at this time"],
            "{id}"
        );
        cx.simulate_keystrokes(h.any, "escape");
    }
}

#[gpui::test]
fn eol_picker_marks_the_current_and_applies_with_undo_stops(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("crlf.txt", "a\r\nb\r\nc");
    h.open(cx, &p);
    assert_eq!(h.status(cx)[3], "CRLF");
    run(&h, cx, "workbench.action.editor.changeEOL");
    assert_eq!(labels(&h, cx), ["LF", "CRLF"]);
    assert_eq!(placeholder(&h, cx), "Select End of Line Sequence");
    assert_eq!(active_row(&h, cx), Some(1), "CRLF is current");
    cx.simulate_keystrokes(h.any, "up enter");
    cx.run_until_parked();
    assert_eq!(h.text(cx), "a\nb\nc");
    assert_eq!(h.status(cx)[3], "LF");
    assert!(h.edited(cx), "the change is an edit");
    let meta_eol = h
        .window
        .update(cx, |wb, _, _| {
            wb.active_document().unwrap().meta.line_ending
        })
        .unwrap();
    assert_eq!(meta_eol, LineEnding::Lf);
    cx.simulate_keystrokes(h.any, "cmd-z");
    assert_eq!(h.text(cx), "a\r\nb\r\nc", "one undo restores");
    assert_eq!(h.status(cx)[3], "CRLF");
    assert!(!h.edited(cx));
}

#[gpui::test]
fn a_read_only_editor_reports_nls_7824_for_end_of_line_and_indentation(cx: &mut TestAppContext) {
    let h = setup(cx);
    // Not UTF-8: opened read-only, because saving would lose data.
    let p = h.dir.join("latin.txt");
    std::fs::write(&p, b"caf\xe9\n").unwrap();
    h.open(cx, &p);
    for id in [
        "workbench.action.editor.changeEOL",
        "changeEditorIndentation",
    ] {
        run(&h, cx, id);
        assert_eq!(
            labels(&h, cx),
            ["The active code editor is read-only."],
            "{id}"
        );
        cx.simulate_keystrokes(h.any, "escape");
    }
}

#[test]
fn indentation_picker_items_by_state() {
    let items = indentation_picker_items(false);
    let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Indent Using Spaces",
            "Indent Using Tabs",
            "Change Tab Display Size",
            "Detect Indentation from Content",
            "Convert Indentation to Spaces",
            "Convert Indentation to Tabs",
            "Trim Trailing Whitespace",
        ]
    );
    assert_eq!(items[0].separator.as_deref(), Some("change view"));
    assert_eq!(items[3].separator.as_deref(), Some("convert file"));
    assert_eq!(items.iter().filter(|i| i.separator.is_some()).count(), 2);
    assert_eq!(
        items[4].action,
        PickAction::Command("editor.action.indentationToSpaces")
    );
    let read_only = indentation_picker_items(true);
    assert_eq!(read_only.len(), 1);
    assert_eq!(read_only[0].label, "The active code editor is read-only.");
}

#[test]
fn tab_size_picker_marks_configured_default_and_current() {
    let items = tab_size_items(4, 2, Some(true));
    let described: Vec<(&str, Option<&str>)> = items
        .iter()
        .map(|i| (i.label.as_str(), i.description.as_deref()))
        .collect();
    assert_eq!(described.len(), 8);
    assert_eq!(described[0], ("1", None));
    assert_eq!(described[1], ("2", Some("Current Tab Size")));
    assert_eq!(described[3], ("4", Some("Default Tab Size")));
    // The configured size is also the current one.
    let same = tab_size_items(4, 4, None);
    assert_eq!(same[3].description.as_deref(), Some("Configured Tab Size"));
}

#[gpui::test]
fn the_indentation_entry_opens_the_picker_and_its_rows_run_the_actions(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("t.txt", "\ta\n\t\tb\n");
    h.open(cx, &p);
    // The status bar's entry runs the command.
    run(&h, cx, "changeEditorIndentation");
    assert_eq!(placeholder(&h, cx), "Select Action");
    assert_eq!(labels(&h, cx).len(), 7);
    pick(&h, cx, "convert indentation to spaces");
    assert_eq!(h.text(cx), "    a\n        b\n");
    run(&h, cx, "changeEditorIndentation");
    pick(&h, cx, "convert indentation to tabs");
    assert_eq!(h.text(cx), "\ta\n\t\tb\n");
    assert_eq!(h.status(cx)[1], "Tab Size: 4");
    // Indent Using Spaces asks for the size, then sets both for this document.
    run(&h, cx, "changeEditorIndentation");
    pick(&h, cx, "indent using spaces");
    assert_eq!(placeholder(&h, cx), "Select Tab Size for Current File");
    assert_eq!(
        active_row(&h, cx),
        Some(3),
        "the current size starts active"
    );
    pick(&h, cx, "2");
    assert_eq!(h.status(cx)[1], "Spaces: 2");
    assert_eq!(h.text(cx), "\ta\n\t\tb\n", "indent using converts nothing");
    // Change Tab Display Size keeps what one indent moves by.
    run(&h, cx, "editor.action.changeTabDisplaySize");
    pick(&h, cx, "8");
    assert_eq!(h.status(cx)[1], "Spaces: 2 (Tab Size: 8)");
}

#[gpui::test]
fn status_entries_have_the_bundles_ids_priorities_labels_and_tooltips(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("main.rs", "fn main() {}\n");
    h.open(cx, &p);
    let entries = h
        .window
        .update(cx, |wb, _, cx| wb.editor_status_entries(cx))
        .unwrap();
    let table: Vec<_> = entries
        .iter()
        .map(|e| {
            (
                e.id,
                e.priority,
                e.text.as_str(),
                e.tooltip.as_deref().unwrap(),
                e.command.unwrap(),
                e.align,
                e.kind,
            )
        })
        .collect();
    assert_eq!(
        table,
        [
            (
                "status.editor.selection",
                100.5,
                "Ln 1, Col 1",
                "Go to Line/Column",
                "workbench.action.gotoLine",
                Align::Right,
                Kind::Standard
            ),
            (
                "status.editor.indentation",
                100.4,
                "Spaces: 4",
                "Select Indentation",
                "changeEditorIndentation",
                Align::Right,
                Kind::Standard
            ),
            (
                "status.editor.encoding",
                100.3,
                "UTF-8",
                "Select Encoding",
                "workbench.action.editor.changeEncoding",
                Align::Right,
                Kind::Standard
            ),
            (
                "status.editor.eol",
                100.2,
                "LF",
                "Select End of Line Sequence",
                "workbench.action.editor.changeEOL",
                Align::Right,
                Kind::Standard
            ),
            (
                "status.editor.mode",
                100.1,
                "Rust",
                "Select Language Mode",
                "workbench.action.editor.changeLanguageMode",
                Align::Right,
                Kind::Standard
            ),
        ]
    );
    // The mode entries are prominent and only there while their mode is on.
    cx.update(|cx| {
        cx.set_global(EditorModes {
            column_selection: true,
            tab_focus: true,
            overtype: true,
        })
    });
    let entries = h
        .window
        .update(cx, |wb, _, cx| wb.editor_status_entries(cx))
        .unwrap();
    let modes: Vec<_> = entries[5..]
        .iter()
        .map(|e| {
            (
                e.id,
                e.priority,
                e.text.as_str(),
                e.tooltip.as_deref().unwrap(),
                e.command.unwrap(),
                e.kind,
            )
        })
        .collect();
    assert_eq!(
        modes,
        [
            (
                "status.editor.columnSelectionMode",
                100.8,
                "Column Selection",
                "Disable Column Selection Mode",
                "editor.action.toggleColumnSelection",
                Kind::Prominent
            ),
            (
                "status.editor.tabFocusMode",
                100.7,
                "Tab Moves Focus",
                "Disable Accessibility Mode",
                "editor.action.toggleTabFocusMode",
                Kind::Prominent
            ),
            (
                "status.editor.inputMode",
                100.6,
                "OVR",
                "Enable Insert Mode",
                "editor.action.toggleOvertypeInsertMode",
                Kind::Prominent
            ),
        ]
    );
}

#[gpui::test]
fn the_label_forms_for_selections_and_indentation(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("t.txt", "abcdef\nghijkl\nmnopqr\nstuvwx\n");
    h.open(cx, &p);
    let select = |h: &Harness, cx: &mut TestAppContext, ranges: Vec<SelRange>| {
        with_editor(h, cx, |ed| {
            ed.set_selections(Selections::from_ranges(ranges, 0))
        });
    };
    // Row 3 (offset 14), column 5.
    select(&h, cx, vec![SelRange::cursor(14 + 4)]);
    assert_eq!(h.status(cx)[0], "Ln 3, Col 5");
    select(&h, cx, vec![SelRange::new(14, 14 + 4)]);
    assert_eq!(h.status(cx)[0], "Ln 3, Col 5 (4 selected)");
    select(&h, cx, vec![SelRange::cursor(0), SelRange::cursor(8)]);
    assert_eq!(h.status(cx)[0], "2 selections");
    select(&h, cx, vec![SelRange::new(0, 5), SelRange::new(7, 13)]);
    assert_eq!(h.status(cx)[0], "2 selections (11 characters selected)");
    assert_eq!(h.status(cx)[1], "Spaces: 4");
    with_editor(&h, cx, |ed| {
        ed.options.insert_spaces = false;
    });
    assert_eq!(h.status(cx)[1], "Tab Size: 4");
    with_editor(&h, cx, |ed| {
        ed.options.insert_spaces = true;
        ed.options.indent_size = Some(4);
        ed.set_tab_size(8);
    });
    assert_eq!(h.status(cx)[1], "Spaces: 4 (Tab Size: 8)");
}

#[gpui::test]
fn save_as_redetects_the_language_of_an_untitled_document_unless_chosen(cx: &mut TestAppContext) {
    let h = setup(cx);
    let save_as = |h: &Harness, cx: &mut TestAppContext, name: &str| {
        cx.simulate_keystrokes(h.any, "cmd-shift-s");
        let target = h.dir.join(name);
        cx.simulate_new_path_selection(move |_| Some(target));
        cx.run_until_parked();
    };
    cx.simulate_keystrokes(h.any, "cmd-n");
    cx.simulate_input(h.any, "fn main() {}");
    assert_eq!(language(&h, cx), "plaintext");
    save_as(&h, cx, "one.rs");
    assert_eq!(language(&h, cx), "rust");
    // A second untitled document where the user chose the language first.
    cx.simulate_keystrokes(h.any, "cmd-n");
    cx.simulate_input(h.any, "x = 1");
    run(&h, cx, "workbench.action.editor.changeLanguageMode");
    pick(&h, cx, "python");
    save_as(&h, cx, "two.rs");
    assert_eq!(language(&h, cx), "python", "the chosen language is kept");
}

fn rewrite_user_settings(user: &std::path::Path, cx: &mut TestAppContext, text: &str) {
    std::fs::write(user, text).unwrap();
    cx.update(nv_shell::reload_user_settings);
    cx.run_until_parked();
}

/// VS Code's language selection re-evaluates on `languageService.onDidChange`: a document
/// without an explicit language follows `files.associations` as it is edited.
#[gpui::test]
fn editing_files_associations_re_detects_open_documents_without_a_chosen_language(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let user = user_settings(&h, cx, "{\n}");
    let f = h.file("a.foo", "x = 1\n");
    h.open(cx, &f);
    assert_eq!(language(&h, cx), "plaintext");
    rewrite_user_settings(
        &user,
        cx,
        r#"{ "files.associations": { "*.foo": "python" } }"#,
    );
    assert_eq!(language(&h, cx), "python");
    // A chosen language stays when the association changes again.
    run(&h, cx, "workbench.action.editor.changeLanguageMode");
    cx.simulate_input(h.any, "rust");
    cx.simulate_keystrokes(h.any, "down enter");
    cx.run_until_parked();
    assert_eq!(language(&h, cx), "rust", "chosen");
    rewrite_user_settings(
        &user,
        cx,
        r#"{ "files.associations": { "*.foo": "javascript" } }"#,
    );
    assert_eq!(language(&h, cx), "rust");
}

/// Bundle `updateMime`/`bin()`: a user association is a file pattern only, the longest
/// matching pattern wins (a longer glob beats a shorter literal name), the later key in the
/// file wins a tie (the settings map keeps the file's order), and matching ignores case.
#[gpui::test]
fn association_patterns_are_matched_by_length_case_insensitively(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(
        &h,
        cx,
        r#"{ "files.associations": { "bb.txt": "rust", "bb.txt*": "python", "*.d.foo": "rust", "*.foo": "python", "*.AB": "rust", "x.??": "python" } }"#,
    );
    let name = h.file("bb.txt", "x\n");
    h.open(cx, &name);
    assert_eq!(
        language(&h, cx),
        "python",
        "the longer pattern beats the file name"
    );
    let ext = h.file("x.d.foo", "x\n");
    h.open(cx, &ext);
    assert_eq!(language(&h, cx), "rust", "the longest extension wins");
    let upper = h.file("Y.ab", "x\n");
    h.open(cx, &upper);
    assert_eq!(language(&h, cx), "rust", "matching ignores case");
    let tie = h.file("x.ab", "x\n");
    h.open(cx, &tie);
    assert_eq!(
        language(&h, cx),
        "python",
        "the later key wins an equal length"
    );
}

/// C4 R2-3/R2-4: a tie goes to the later key in the file, also when sorted order would put it
/// first (`*.ab` sorts before `x.??`).
#[gpui::test]
fn an_association_tie_goes_to_the_later_key_in_the_file(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(
        &h,
        cx,
        r#"{ "files.associations": { "x.??": "python", "*.ab": "rust" } }"#,
    );
    let tie = h.file("x.ab", "x\n");
    h.open(cx, &tie);
    assert_eq!(language(&h, cx), "rust", "the later key in the file wins");
}

/// Auto Detect with nothing detected leaves the language alone (it does not set Plain Text).
#[gpui::test]
fn auto_detect_with_nothing_detected_keeps_the_language(cx: &mut TestAppContext) {
    let h = setup(cx);
    let f = h.file("notes.zzz", "just words\n");
    h.open(cx, &f);
    run(&h, cx, "workbench.action.editor.changeLanguageMode");
    pick(&h, cx, "python");
    run(&h, cx, "workbench.action.editor.changeLanguageMode");
    pick(&h, cx, "auto detect");
    assert_eq!(language(&h, cx), "python");
}

/// An untitled document guesses from its first line too.
#[gpui::test]
fn auto_detect_reads_the_first_line_of_an_untitled_document(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-n");
    cx.simulate_input(h.any, "#!/usr/bin/env python3");
    assert_eq!(language(&h, cx), "plaintext");
    run(&h, cx, "workbench.action.editor.changeLanguageMode");
    pick(&h, cx, "auto detect");
    assert_eq!(language(&h, cx), "python");
}

/// Languages are re-detected when `files.associations` changes, not on every settings change:
/// a first line that turned into a shebang is not looked at again for an unrelated edit.
#[gpui::test]
fn an_unrelated_settings_change_does_not_re_detect_languages(cx: &mut TestAppContext) {
    let h = setup(cx);
    let user = user_settings(&h, cx, "{\n}");
    let f = h.file("script", "x\n");
    h.open(cx, &f);
    assert_eq!(language(&h, cx), "plaintext");
    cx.simulate_input(h.any, "#!/usr/bin/env python3");
    rewrite_user_settings(&user, cx, r#"{ "editor.fontSize": 15 }"#);
    assert_eq!(
        language(&h, cx),
        "plaintext",
        "an unrelated change re-detects nothing"
    );
    rewrite_user_settings(
        &user,
        cx,
        r#"{ "files.associations": { "script": "python" } }"#,
    );
    assert_eq!(language(&h, cx), "python");
}
