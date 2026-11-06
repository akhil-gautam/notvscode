//! The Keyboard Shortcuts editor: the table, the search, the define widget, the row menu, the
//! inline `when` edit and the `list.*` keys of the focused table.
use crate::support;

use gpui::{Entity, TestAppContext};
use nv_keymap::editor_model::Sort;
use nv_shell::documents::PaneKind;
use nv_shell::keybindings_editor::{KeybindingsEditor, metrics, strings};
use std::path::PathBuf;
use std::time::Duration;
use support::{Harness, setup};

const CSS: &str = include_str!("../fixtures/css/keybindings-editor.txt");

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

/// The user's keybindings file in the harness directory, loaded.
fn keybindings(h: &Harness, cx: &mut TestAppContext, text: &str) -> PathBuf {
    let path = h.dir.join("user").join("keybindings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    let p = path.clone();
    cx.update(|cx| nv_shell::load_user_keybindings(cx, &p));
    cx.run_until_parked();
    path
}

fn open(h: &Harness, cx: &mut TestAppContext) -> Entity<KeybindingsEditor> {
    run(h, cx, "workbench.action.openGlobalKeybindings");
    view(h, cx)
}

fn view(h: &Harness, cx: &mut TestAppContext) -> Entity<KeybindingsEditor> {
    h.window
        .update(cx, |wb, _, _| {
            wb.keybindings_editor_view().expect("the editor is open")
        })
        .unwrap()
}

/// Show `query` at once (what the debounce ends in) and draw.
fn query(h: &Harness, cx: &mut TestAppContext, text: &str) {
    let ed = view(h, cx);
    h.window
        .update(cx, |_, _, cx| {
            ed.update(cx, |ed, cx| ed.set_query_now(text, cx))
        })
        .unwrap();
    cx.run_until_parked();
}

fn read<T>(h: &Harness, cx: &mut TestAppContext, f: impl FnOnce(&KeybindingsEditor) -> T) -> T {
    let ed = view(h, cx);
    h.window.update(cx, |_, _, cx| f(ed.read(cx))).unwrap()
}

fn key_of(selector: &str, key: &str) -> &'static str {
    Box::leak(format!("{selector}-{key}").into_boxed_str())
}

fn click_for(h: &Harness, cx: &mut TestAppContext, selector: &str, key: &str) {
    h.click(cx, key_of(selector, key));
    cx.run_until_parked();
}

fn drawn(h: &Harness, cx: &mut TestAppContext, selector: &str, key: &str) -> bool {
    h.bounds(cx, key_of(selector, key)).is_some()
}

fn advance(cx: &mut TestAppContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
}

/// Select the row at `pos` the way a click does, and give the table the focus.
fn select(h: &Harness, cx: &mut TestAppContext, pos: usize) {
    let ed = view(h, cx);
    h.window
        .update(cx, |_, window, cx| {
            ed.update(cx, |ed, cx| ed.select(pos, window, cx))
        })
        .unwrap();
    cx.run_until_parked();
}

/// The position of the first row for `command`, optionally with this key.
fn position(h: &Harness, cx: &mut TestAppContext, command: &str, key: Option<&str>) -> usize {
    read(h, cx, |ed| {
        (0..ed.shown_count())
            .find(|&i| {
                ed.row_command(i).as_deref() == Some(command)
                    && key.is_none_or(|k| ed.row_key(i).as_deref() == Some(k))
            })
            .unwrap_or_else(|| panic!("no row for {command} {key:?}"))
    })
}

fn selected_command(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    read(h, cx, |ed| ed.selected().and_then(|i| ed.row_command(i)))
}

#[gpui::test]
fn the_table_lists_headers_rows_and_the_status_line(cx: &mut TestAppContext) {
    let h = setup(cx);
    keybindings(&h, cx, "[\n]");
    let ed = open(&h, cx);
    let (shown, status) = h
        .window
        .update(cx, |_, _, cx| {
            let e = ed.read(cx);
            (e.shown_count(), e.status_text())
        })
        .unwrap();
    assert!(shown > 1500, "{shown} rows");
    assert_eq!(
        status,
        format!("Showing {shown} Keybindings in alphabetical order")
    );
    assert_eq!(
        strings::COLUMNS,
        ["Command", "Keybinding", "When", "Source"]
    );
    for column in strings::COLUMNS {
        assert!(drawn(&h, cx, "kb-header", column), "{column}");
    }
    assert!(h.bounds(cx, "kb-row-0").is_some());
    // The table is virtual: only the rows in view are built.
    let built = read(&h, cx, |ed| ed.drawn_rows());
    assert!(
        !built.is_empty() && built.len() < 100,
        "{} rows built of {shown}",
        built.len()
    );
    assert_eq!(h.tabs(cx), 1);
}

#[gpui::test]
fn typing_in_the_search_filters_the_rows_and_clearing_restores_them(cx: &mut TestAppContext) {
    let h = setup(cx);
    keybindings(&h, cx, "[\n]");
    let ed = open(&h, cx);
    let all = read(&h, cx, |e| e.shown_count());
    h.window
        .update(cx, |_, _, cx| {
            let input = ed.read(cx).search_input().clone();
            input.update(cx, |i, cx| i.set_text("togglePanel", cx));
        })
        .unwrap();
    cx.run_until_parked();
    // Nothing happens before the debounce passes (nls: 300 ms).
    assert_eq!(read(&h, cx, |e| e.shown_count()), all);
    advance(cx, 301);
    let some = read(&h, cx, |e| e.shown_count());
    assert!(some > 0 && some < 10, "{some}");
    assert!(read(&h, cx, |e| (0..e.shown_count()).all(|i| e
        .row_command(i)
        .unwrap()
        .to_lowercase()
        .contains("togglepanel"))));
    run(&h, cx, "keybindings.editor.clearSearchResults");
    assert_eq!(read(&h, cx, |e| e.shown_count()), all);
    assert_eq!(read(&h, cx, |e| e.query().to_string()), "");
}

#[gpui::test]
fn enter_on_a_row_opens_the_define_widget_and_enter_writes_the_binding(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = keybindings(&h, cx, "[\n]");
    open(&h, cx);
    query(&h, cx, "workbench.action.togglePanel");
    let pos = position(&h, cx, "workbench.action.togglePanel", Some("cmd+j"));
    select(&h, cx, pos);
    assert!(h.context_true(cx, "inKeybindings"));
    assert!(h.context_true(cx, "keybindingFocus"));
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    let widget = read(&h, cx, |e| e.widget()).expect("the define widget is open");
    assert_eq!(
        widget.message,
        "Press desired key combination and then press ENTER."
    );
    assert!(h.bounds(cx, "kb-widget").is_some());
    cx.simulate_keystrokes(h.any, "cmd-shift-9");
    cx.run_until_parked();
    let widget = read(&h, cx, |e| e.widget()).unwrap();
    assert_eq!(widget.text, "shift+cmd+9");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert!(read(&h, cx, |e| e.widget()).is_none());
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(written.contains("\"key\": \"shift+cmd+9\""), "{written}");
    assert!(
        written.contains("\"command\": \"workbench.action.togglePanel\""),
        "{written}"
    );
    assert!(
        written.contains("\"command\": \"-workbench.action.togglePanel\""),
        "{written}"
    );
    // The table shows the new key, and the old one is gone from the command.
    query(&h, cx, "workbench.action.togglePanel");
    read(&h, cx, |e| {
        let keys: Vec<_> = (0..e.shown_count()).filter_map(|i| e.row_key(i)).collect();
        assert!(keys.contains(&"shift+cmd+9".to_string()), "{keys:?}");
        assert!(!keys.contains(&"cmd+j".to_string()), "{keys:?}");
    });
}

#[gpui::test]
fn a_second_chord_is_appended_after_chord_to(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = keybindings(&h, cx, "[\n]");
    open(&h, cx);
    query(&h, cx, "workbench.action.togglePanel");
    let pos = position(&h, cx, "workbench.action.togglePanel", Some("cmd+j"));
    select(&h, cx, pos);
    cx.simulate_keystrokes(h.any, "enter");
    cx.simulate_keystrokes(h.any, "cmd-shift-9 cmd-shift-8");
    cx.run_until_parked();
    let widget = read(&h, cx, |e| e.widget()).unwrap();
    assert_eq!(widget.text, "shift+cmd+9 shift+cmd+8");
    assert_eq!(widget.chords, 2);
    assert_eq!(strings::CHORD_TO, "chord to");
    assert!(h.bounds(cx, "kb-widget-chord-to").is_some());
    // A third chord starts over with just that one.
    cx.simulate_keystrokes(h.any, "cmd-shift-7");
    cx.run_until_parked();
    assert_eq!(read(&h, cx, |e| e.widget()).unwrap().text, "shift+cmd+7");
    cx.simulate_keystrokes(h.any, "cmd-shift-6 enter");
    cx.run_until_parked();
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(
        written.contains("\"key\": \"shift+cmd+7 shift+cmd+6\""),
        "{written}"
    );
}

/// A default chord, written as a gpui keystroke, bound to exactly `n` rules.
fn chord_bound_n_times(n: usize) -> (String, String) {
    let mut km = nv_keymap::Keymap::new();
    km.load_layer(
        nv_keymap::Layer::Default,
        nv_keymap::Keymap::default_macos_json(),
        &|_| true,
    );
    let mut counts: std::collections::BTreeMap<String, usize> = Default::default();
    for b in km.bindings() {
        if b.keys.len() == 1 {
            *counts.entry(b.keys[0].to_string()).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .find(|(key, c)| {
            *c == n
                && key
                    .split('+')
                    .all(|p| p.len() == 1 || ["cmd", "shift", "alt", "ctrl"].contains(&p))
                && key.contains("cmd")
        })
        .map(|(key, _)| (key.clone(), key.replace('+', "-")))
        .unwrap_or_else(|| panic!("no chord bound {n} times"))
}

#[gpui::test]
fn the_widget_reports_existing_commands_with_the_same_chord(cx: &mut TestAppContext) {
    let h = setup(cx);
    keybindings(&h, cx, "[\n]");
    open(&h, cx);
    query(&h, cx, "workbench.action.togglePanel");
    let pos = position(&h, cx, "workbench.action.togglePanel", Some("cmd+j"));
    select(&h, cx, pos);
    cx.simulate_keystrokes(h.any, "enter");
    let (one, one_keys) = chord_bound_n_times(1);
    cx.simulate_keystrokes(h.any, &one_keys);
    cx.run_until_parked();
    let w = read(&h, cx, |e| e.widget()).unwrap();
    assert_eq!(w.text, one);
    assert_eq!(w.existing, 1);
    assert_eq!(
        w.existing_text.as_deref(),
        Some("1 existing command has this keybinding")
    );
    assert!(h.bounds(cx, "kb-widget-existing").is_some());
    let (two, two_keys) = chord_bound_n_times(2);
    cx.simulate_keystrokes(h.any, &format!("escape {two_keys}"));
    cx.run_until_parked();
    let w = read(&h, cx, |e| e.widget()).unwrap();
    assert_eq!(w.text, two);
    assert_eq!(
        w.existing_text.as_deref(),
        Some("2 existing commands have this keybinding")
    );
    // Clicking the text searches for the chord.
    h.click(cx, "kb-widget-existing");
    cx.run_until_parked();
    assert_eq!(
        read(&h, cx, |e| e.query().to_string()),
        format!("\"{two}\"")
    );
}

#[gpui::test]
fn escape_cancels_the_widget_and_writes_nothing(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = keybindings(&h, cx, "[\n]");
    open(&h, cx);
    query(&h, cx, "workbench.action.togglePanel");
    let pos = position(&h, cx, "workbench.action.togglePanel", Some("cmd+j"));
    select(&h, cx, pos);
    cx.simulate_keystrokes(h.any, "enter cmd-shift-9");
    // The first Escape clears the typed chord, the second closes the widget.
    cx.simulate_keystrokes(h.any, "escape");
    let w = read(&h, cx, |e| e.widget()).expect("still open");
    assert_eq!(w.text, "");
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert!(read(&h, cx, |e| e.widget()).is_none());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "[\n]");
    // Enter with nothing typed closes it too.
    cx.simulate_keystrokes(h.any, "enter enter");
    cx.run_until_parked();
    assert!(read(&h, cx, |e| e.widget()).is_none());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "[\n]");
}

#[gpui::test]
fn remove_adds_the_minus_entry_and_reset_clears_user_entries(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = keybindings(&h, cx, "[\n]");
    open(&h, cx);
    query(&h, cx, "workbench.action.togglePanel");
    let pos = position(&h, cx, "workbench.action.togglePanel", Some("cmd+j"));
    // The row menu, in the bundle's order.
    let ed = view(&h, cx);
    h.window
        .update(cx, |_, window, cx| {
            ed.update(cx, |e, cx| {
                e.open_menu(pos, gpui::point(gpui::px(300.), gpui::px(200.)), window, cx)
            })
        })
        .unwrap();
    cx.run_until_parked();
    let items = read(&h, cx, |e| e.menu_items());
    let labels: Vec<_> = items.iter().map(|(l, _)| l.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Copy",
            "Copy Command ID",
            "Copy Command Title",
            "|",
            "Change Keybinding...",
            "Add Keybinding...",
            "|",
            "Remove Keybinding",
            "Reset Keybinding",
            "|",
            "Change When Expression",
            "|",
            "Show Same Keybindings",
        ]
    );
    // Reset is for user rules only.
    assert!(
        !items
            .iter()
            .find(|(l, _)| l == "Reset Keybinding")
            .unwrap()
            .1
    );
    assert!(
        items
            .iter()
            .find(|(l, _)| l == "Remove Keybinding")
            .unwrap()
            .1
    );
    click_for(&h, cx, "kb-menu", "remove");
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(
        written.contains("\"command\": \"-workbench.action.togglePanel\""),
        "{written}"
    );
    // The command shows as unassigned now.
    query(&h, cx, "workbench.action.togglePanel");
    assert!(read(&h, cx, |e| (0..e.shown_count())
        .all(|i| e.row_key(i).is_none())));
    // A user rule: reset deletes it and the minus entries.
    std::fs::write(
        &path,
        "[\n    { \"key\": \"cmd+9\", \"command\": \"workbench.action.togglePanel\" },\n    { \"key\": \"cmd+j\", \"command\": \"-workbench.action.togglePanel\" }\n]",
    )
    .unwrap();
    cx.update(|cx| nv_shell::load_user_keybindings(cx, &path));
    h.window
        .update(cx, |wb, _, cx| wb.sync_keybindings_editor(None, cx))
        .unwrap();
    cx.run_until_parked();
    let pos = position(&h, cx, "workbench.action.togglePanel", Some("cmd+9"));
    h.window
        .update(cx, |_, window, cx| {
            ed.update(cx, |e, cx| {
                e.open_menu(pos, gpui::point(gpui::px(300.), gpui::px(200.)), window, cx)
            })
        })
        .unwrap();
    cx.run_until_parked();
    let items = read(&h, cx, |e| e.menu_items());
    assert!(
        items
            .iter()
            .find(|(l, _)| l == "Reset Keybinding")
            .unwrap()
            .1
    );
    click_for(&h, cx, "kb-menu", "reset");
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(!after.contains("togglePanel"), "{after}");
}

#[gpui::test]
fn show_same_keybindings_searches_the_quoted_chord(cx: &mut TestAppContext) {
    let h = setup(cx);
    keybindings(&h, cx, "[\n]");
    open(&h, cx);
    query(&h, cx, "workbench.action.togglePanel");
    let pos = position(&h, cx, "workbench.action.togglePanel", Some("cmd+j"));
    select(&h, cx, pos);
    run(&h, cx, "keybindings.editor.showConflicts");
    assert_eq!(read(&h, cx, |e| e.query().to_string()), "\"cmd+j\"");
    assert!(read(&h, cx, |e| (0..e.shown_count())
        .all(|i| e.row_key(i).as_deref() == Some("cmd+j"))));
    assert!(read(&h, cx, |e| e.shown_count()) >= 1);
}

#[gpui::test]
fn sort_by_precedence_toggles_the_order_and_the_status_text(cx: &mut TestAppContext) {
    let h = setup(cx);
    keybindings(
        &h,
        cx,
        "[\n    { \"key\": \"cmd+9\", \"command\": \"workbench.action.togglePanel\" }\n]",
    );
    open(&h, cx);
    assert_eq!(read(&h, cx, |e| e.sort()), Sort::Alphabetical);
    assert_eq!(
        h.resolves(cx, "alt-cmd-p").as_deref(),
        Some("keybindings.editor.toggleSortByPrecedence")
    );
    run(&h, cx, "keybindings.editor.toggleSortByPrecedence");
    assert_eq!(read(&h, cx, |e| e.sort()), Sort::Precedence);
    let n = read(&h, cx, |e| e.shown_count());
    assert_eq!(
        read(&h, cx, |e| e.status_text()),
        format!("Showing {n} Keybindings in precedence order")
    );
    // The user's rule comes first.
    assert_eq!(read(&h, cx, |e| e.row_key(0)).as_deref(), Some("cmd+9"));
    run(&h, cx, "keybindings.editor.toggleSortByPrecedence");
    assert_eq!(read(&h, cx, |e| e.sort()), Sort::Alphabetical);
}

#[gpui::test]
fn record_keys_mode_uses_the_pressed_chord_as_the_query(cx: &mut TestAppContext) {
    let h = setup(cx);
    keybindings(&h, cx, "[\n]");
    let ed = open(&h, cx);
    assert_eq!(
        h.window
            .update(cx, |_, _, cx| ed
                .read(cx)
                .search_input()
                .read(cx)
                .placeholder()
                .to_string())
            .unwrap(),
        "Type to search in keybindings"
    );
    run(&h, cx, "keybindings.editor.recordSearchKeys");
    assert!(read(&h, cx, |e| e.is_recording()));
    assert!(h.bounds(cx, "kb-recording-badge").is_some());
    assert_eq!(strings::RECORDING_BADGE, "Recording Keys");
    assert_eq!(
        h.window
            .update(cx, |_, _, cx| ed
                .read(cx)
                .search_input()
                .read(cx)
                .placeholder()
                .to_string())
            .unwrap(),
        "Recording Keys. Press Escape to exit"
    );
    assert!(h.context_true(cx, "inKeybindingsSearch"));
    cx.simulate_keystrokes(h.any, "cmd-b");
    cx.run_until_parked();
    assert_eq!(read(&h, cx, |e| e.query().to_string()), "\"cmd+b\"");
    assert!(read(&h, cx, |e| e.shown_count()) >= 1);
    // The key was not run: the side bar is as it was.
    // Two chords at most: the third key starts over.
    cx.simulate_keystrokes(h.any, "cmd-k");
    cx.run_until_parked();
    assert_eq!(read(&h, cx, |e| e.query().to_string()), "\"cmd+b cmd+k\"");
    cx.simulate_keystrokes(h.any, "cmd-k cmd-s");
    cx.run_until_parked();
    assert_eq!(read(&h, cx, |e| e.query().to_string()), "\"cmd+k cmd+s\"");
    assert_eq!(
        read(&h, cx, |e| (0..e.shown_count())
            .filter_map(|i| e.row_command(i))
            .collect::<Vec<_>>()),
        ["workbench.action.openGlobalKeybindings"]
    );
    // Escape leaves the mode.
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert!(!read(&h, cx, |e| e.is_recording()));
    assert!(h.bounds(cx, "kb-recording-badge").is_none());
}

#[gpui::test]
fn the_when_cell_edits_inline_and_escape_rejects(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = keybindings(
        &h,
        cx,
        "[\n    { \"key\": \"cmd+9\", \"command\": \"workbench.action.togglePanel\" }\n]",
    );
    open(&h, cx);
    query(&h, cx, "workbench.action.togglePanel");
    let pos = position(&h, cx, "workbench.action.togglePanel", Some("cmd+9"));
    select(&h, cx, pos);
    run(&h, cx, "keybindings.editor.defineWhenExpression");
    let input = read(&h, cx, |e| e.when_editing()).expect("the when cell is an input");
    assert!(h.context_true(cx, "whenFocus"));
    h.window
        .update(cx, |_, _, cx| {
            input.update(cx, |i, cx| i.set_text("editorFocus && !inputFocus", cx))
        })
        .unwrap();
    // Escape rejects: the file is as it was.
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert!(read(&h, cx, |e| e.when_editing()).is_none());
    assert!(!std::fs::read_to_string(&path).unwrap().contains("when"));
    // Enter accepts.
    run(&h, cx, "keybindings.editor.defineWhenExpression");
    let input = read(&h, cx, |e| e.when_editing()).unwrap();
    h.window
        .update(cx, |_, _, cx| {
            input.update(cx, |i, cx| i.set_text("editorFocus", cx))
        })
        .unwrap();
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert!(read(&h, cx, |e| e.when_editing()).is_none());
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(written.contains("\"when\": \"editorFocus\""), "{written}");
    // The context key names are offered while typing.
    let offered = read(&h, cx, |e| e.when_completions("editorFo"));
    assert!(offered.iter().any(|c| c == "editorFocus"), "{offered:?}");
}

#[gpui::test]
fn the_cmd_k_cmd_s_chord_opens_the_editor_and_the_tab_is_named_keyboard_shortcuts(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    keybindings(&h, cx, "[\n]");
    cx.simulate_keystrokes(h.any, "cmd-k cmd-s");
    cx.run_until_parked();
    let kind = h
        .window
        .update(cx, |wb, _, _| {
            wb.active_document()
                .and_then(|d| d.pane.as_ref().map(|p| p.kind.clone()))
        })
        .unwrap();
    assert_eq!(kind, Some(PaneKind::Keybindings));
    assert_eq!(PaneKind::Keybindings.title(), "Keyboard Shortcuts");
    assert_eq!(strings::EDITOR_TITLE, "Keyboard Shortcuts");
    assert!(
        h.title(cx).contains("Keyboard Shortcuts"),
        "{}",
        h.title(cx)
    );
    // One tab per window.
    cx.simulate_keystrokes(h.any, "cmd-k cmd-s");
    assert_eq!(h.tabs(cx), 1);
    // The editor-only keys hold in the editor alone.
    assert!(h.context_true(cx, "inKeybindings"));
}

fn rule(selector: &str) -> &'static str {
    CSS.lines()
        .find(|l| l.starts_with(&format!("{selector}{{")))
        .unwrap_or_else(|| panic!("no rule {selector}"))
}

fn num(rule: &str, prop: &str) -> f32 {
    let at = rule
        .find(&format!("{prop}:"))
        .unwrap_or_else(|| panic!("{prop} in {rule}"))
        + prop.len()
        + 1;
    rule[at..]
        .trim_start()
        .split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

fn nums(rule: &str, prop: &str) -> Vec<f32> {
    let at = rule
        .find(&format!("{prop}:"))
        .unwrap_or_else(|| panic!("{prop} in {rule}"))
        + prop.len()
        + 1;
    rule[at..]
        .split([';', '}'])
        .next()
        .unwrap()
        .split_whitespace()
        .map(|v| v.trim_end_matches("px").parse().unwrap())
        .collect()
}

#[test]
fn the_metrics_equal_the_extracted_rules() {
    let editor = rule(".keybindings-editor");
    assert_eq!(
        nums(editor, "padding"),
        [
            metrics::EDITOR_PADDING.0,
            metrics::EDITOR_PADDING.1,
            metrics::EDITOR_PADDING.2,
            metrics::EDITOR_PADDING.3
        ]
    );
    let header = rule(".keybindings-editor>.keybindings-header");
    assert_eq!(
        nums(header, "padding"),
        [
            metrics::HEADER_PADDING.0,
            metrics::HEADER_PADDING.1,
            metrics::HEADER_PADDING.2,
            metrics::HEADER_PADDING.3
        ]
    );
    let actions = rule(
        ".keybindings-editor>.keybindings-header>.search-container>.keybindings-search-actions-container",
    );
    assert_eq!(num(actions, "top"), 0.0);
    assert_eq!(num(actions, "right"), metrics::ACTIONS_RIGHT);
    assert_eq!(num(actions, "margin-top"), metrics::ACTIONS_MARGIN_TOP);
    let badge = rule(
        ".keybindings-editor>.keybindings-header>.search-container>.keybindings-search-actions-container>.recording-badge",
    );
    assert_eq!(num(badge, "margin-right"), metrics::BADGE_MARGIN_RIGHT);
    assert_eq!(num(badge, "padding"), metrics::BADGE_PADDING);
    let icon = rule(
        ".keybindings-editor>.keybindings-header>.search-container>.keybindings-search-actions-container .monaco-action-bar .action-item>.icon",
    );
    assert_eq!(
        (num(icon, "width"), num(icon, "height")),
        metrics::ACTION_ICON
    );
    let item = rule(
        ".keybindings-editor>.keybindings-header>.search-container>.keybindings-search-actions-container .monaco-action-bar .action-item",
    );
    assert_eq!(num(item, "margin-right"), metrics::ACTION_MARGIN_RIGHT);
    let row_icon = rule(
        ".keybindings-editor>.keybindings-body>.keybindings-table-container .monaco-table-tr .monaco-table-td .monaco-action-bar .action-item>.icon",
    );
    assert_eq!(num(row_icon, "width"), metrics::ROW_ICON_SIZE);
    assert_eq!(num(row_icon, "margin-top"), metrics::ROW_ICON_MARGIN_TOP);
    let default_label = rule(
        ".keybindings-editor>.keybindings-body>.keybindings-table-container .monaco-table-tr .monaco-table-td .command .command-default-label",
    );
    assert_eq!(
        num(default_label, "opacity"),
        metrics::DEFAULT_LABEL_OPACITY
    );
    assert_eq!(
        num(default_label, "margin-top"),
        metrics::DEFAULT_LABEL_MARGIN_TOP
    );
    let code = rule(
        ".keybindings-editor>.keybindings-body>.keybindings-table-container .monaco-table-tr .monaco-table-td .code",
    );
    assert_eq!(num(code, "font-size"), metrics::CODE_FONT_PERCENT);
    let strong = rule(
        ".keybindings-editor>.keybindings-body>.keybindings-table-container .monaco-table-tr .monaco-table-td .code.strong",
    );
    assert_eq!(
        nums(strong, "padding"),
        [metrics::CHIP_PADDING.0, metrics::CHIP_PADDING.1]
    );
    assert_eq!(num(strong, "border-radius"), metrics::CHIP_RADIUS);
    assert!(strong.contains("background-color:#8080802b"));
    let key_label = rule(
        ".keybindings-editor>.keybindings-body>.keybindings-table-container .monaco-table-tr .monaco-table-td .keybinding .monaco-highlighted-label",
    );
    assert_eq!(
        num(key_label, "padding-left"),
        metrics::KEY_LABEL_PADDING_LEFT
    );
    let when_empty = rule(
        ".keybindings-editor>.keybindings-body>.keybindings-table-container .monaco-table-tr .monaco-table-td .when .empty",
    );
    assert_eq!(
        num(when_empty, "padding-left"),
        metrics::WHEN_EMPTY_PADDING_LEFT
    );
    let cells = rule(".keybindings-editor .monaco-table-th,.keybindings-editor .monaco-table-td");
    assert_eq!(num(cells, "padding-left"), metrics::CELL_PADDING_LEFT);
    let first = rule(
        ".keybindings-editor .monaco-table-th[data-col-index=\"0\"],.keybindings-editor .monaco-table-td[data-col-index=\"0\"]",
    );
    assert_eq!(num(first, "padding-left"), metrics::FIRST_CELL_PADDING_LEFT);
    // The weights and the row heights are the bundle's (`createTable`, `aso.getHeight`).
    assert_eq!(metrics::COLUMN_WEIGHTS, [0.3, 0.2, 0.35, 0.15]);
    assert_eq!(
        (metrics::ACTIONS_COLUMN_WIDTH, metrics::HEADER_ROW_HEIGHT),
        (40.0, 30.0)
    );
    assert_eq!(
        (metrics::ROW_HEIGHT, metrics::ROW_HEIGHT_WITH_ID),
        (24.0, 40.0)
    );
    assert_eq!(
        (metrics::WIDGET_WIDTH, metrics::WIDGET_HEIGHT),
        (400.0, 110.0)
    );
}

#[gpui::test]
fn the_pane_restores_by_kind(cx: &mut TestAppContext) {
    use nv_shell::session::capture_window;
    use nv_workspace::session::{TabSession, WindowSession};
    let h = setup(cx);
    keybindings(&h, cx, "[\n]");
    open(&h, cx);
    run(&h, cx, "workbench.action.openGlobalKeybindings");
    assert_eq!(h.tabs(cx), 1);
    let session: WindowSession = h
        .window
        .update(cx, |wb, window, cx| capture_window(wb, window, cx))
        .unwrap();
    let panes: Vec<&str> = session
        .groups
        .iter()
        .flat_map(|g| g.tabs.iter())
        .filter_map(|t| match t {
            TabSession::Pane { pane } => Some(pane.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(panes, vec!["keybindings"]);
    let window = cx.add_window(nv_shell::Workbench::new);
    window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |wb, window, cx| {
            wb.restore_session(session, true, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let kind = window
        .update(cx, |wb, _, _| {
            wb.active_document()
                .and_then(|d| d.pane.as_ref().map(|p| p.kind.clone()))
        })
        .unwrap();
    assert_eq!(kind, Some(PaneKind::Keybindings));
}

#[gpui::test]
fn list_commands_act_on_the_table_only_while_it_has_focus(cx: &mut TestAppContext) {
    let h = setup(cx);
    keybindings(&h, cx, "[\n]");
    open(&h, cx);
    // The search box has the focus: the table is not a focused list.
    assert!(!h.context_true(cx, "listFocus"));
    run(&h, cx, "list.focusDown");
    assert_eq!(read(&h, cx, |e| e.selected()), None);
    select(&h, cx, 0);
    assert!(h.context_true(cx, "listFocus"));
    assert!(h.context_true(cx, "listHasSelectionOrFocus"));
    run(&h, cx, "list.focusDown");
    assert_eq!(read(&h, cx, |e| e.selected()), Some(1));
    run(&h, cx, "list.focusLast");
    let last = read(&h, cx, |e| e.shown_count()) - 1;
    assert_eq!(read(&h, cx, |e| e.selected()), Some(last));
    run(&h, cx, "list.focusFirst");
    assert_eq!(read(&h, cx, |e| e.selected()), Some(0));
    run(&h, cx, "list.focusUp");
    assert_eq!(read(&h, cx, |e| e.selected()), Some(0));
    run(&h, cx, "list.focusPageDown");
    assert!(read(&h, cx, |e| e.selected()).unwrap() > 1);
    // Back in the search box (cmd+f), list keys do nothing again.
    run(&h, cx, "keybindings.editor.searchKeybindings");
    assert!(!h.context_true(cx, "listFocus"));
    let before = read(&h, cx, |e| e.selected());
    run(&h, cx, "list.focusDown");
    assert_eq!(read(&h, cx, |e| e.selected()), before);
    // The Explorer is no longer the list (focusing the table moved it).
    assert_eq!(selected_command(&h, cx).is_some(), before.is_some());
}

#[gpui::test]
fn show_system_and_show_user_filter_by_source(cx: &mut TestAppContext) {
    let h = setup(cx);
    keybindings(
        &h,
        cx,
        "[\n    { \"key\": \"cmd+9\", \"command\": \"workbench.action.togglePanel\" }\n]",
    );
    open(&h, cx);
    run(&h, cx, "keybindings.editor.showUserKeybindings");
    assert_eq!(read(&h, cx, |e| e.query().to_string()), "@source:user");
    assert_eq!(read(&h, cx, |e| e.shown_count()), 1);
    run(&h, cx, "keybindings.editor.showDefaultKeybindings");
    assert_eq!(read(&h, cx, |e| e.query().to_string()), "@source:system");
    assert!(read(&h, cx, |e| e.shown_count()) > 1000);
}

const EA: &str = "    { \"key\": \"cmd+1\", \"command\": \"my.a\" }";
const EB: &str = "    { \"key\": \"cmd+2\", \"command\": \"my.b\" }";
const EC: &str = "    { \"key\": \"cmd+3\", \"command\": \"my.c\" }";
/// `[EC]` after the entry before it was deleted: the line is laid out again.
const EC_LAID_OUT: &str =
    "[\n    {\n        \"key\": \"cmd+3\",\n        \"command\": \"my.c\"\n    }\n]";

fn entries_file(entries: &[&str]) -> String {
    format!("[\n{}\n]", entries.join(",\n"))
}

fn menu_action(h: &Harness, cx: &mut TestAppContext, pos: usize, action: &str) {
    let ed = view(h, cx);
    h.window
        .update(cx, |_, window, cx| {
            ed.update(cx, |e, cx| {
                e.open_menu(pos, gpui::point(gpui::px(300.), gpui::px(200.)), window, cx)
            })
        })
        .unwrap();
    cx.run_until_parked();
    click_for(h, cx, "kb-menu", action);
}

/// The file changes under an open editor (another window, a tab, another program): Remove,
/// Reset and Change act on the entry that is in the file now, not on the one at the position
/// the table remembers.
#[gpui::test]
fn remove_after_an_external_edit_deletes_the_right_entry(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = keybindings(&h, cx, &entries_file(&[EA, EB, EC]));
    open(&h, cx);
    query(&h, cx, "my.b");
    let pos = position(&h, cx, "my.b", Some("cmd+2"));
    std::fs::write(&path, entries_file(&[EB, EC])).unwrap();
    menu_action(&h, cx, pos, "remove");
    // The bundle's `withFormatting` lays out the line the deletion left (C4 M-9).
    assert_eq!(std::fs::read_to_string(&path).unwrap(), EC_LAID_OUT);
}

#[gpui::test]
fn reset_after_an_external_edit_deletes_the_right_entries(cx: &mut TestAppContext) {
    let h = setup(cx);
    let minus = "    { \"key\": \"cmd+2\", \"command\": \"-my.b\" }";
    let path = keybindings(&h, cx, &entries_file(&[EA, EB, EC]));
    open(&h, cx);
    query(&h, cx, "my.b");
    let pos = position(&h, cx, "my.b", Some("cmd+2"));
    std::fs::write(&path, entries_file(&[EB, minus, EC])).unwrap();
    menu_action(&h, cx, pos, "reset");
    // The bundle's `withFormatting` lays out the line the deletion left (C4 M-9).
    assert_eq!(std::fs::read_to_string(&path).unwrap(), EC_LAID_OUT);
}

#[gpui::test]
fn a_changed_binding_after_an_external_edit_is_written_to_the_right_entry(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = keybindings(&h, cx, &entries_file(&[EA, EB, EC]));
    open(&h, cx);
    query(&h, cx, "my.b");
    let pos = position(&h, cx, "my.b", Some("cmd+2"));
    std::fs::write(&path, entries_file(&[EC, EA, EB])).unwrap();
    select(&h, cx, pos);
    cx.simulate_keystrokes(h.any, "enter");
    cx.simulate_keystrokes(h.any, "cmd-9");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    let eb9 = "    { \"key\": \"cmd+9\", \"command\": \"my.b\" }";
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        entries_file(&[EC, EA, eb9])
    );
}

#[gpui::test]
fn an_external_change_refreshes_the_open_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = keybindings(&h, cx, &entries_file(&[EA, EB]));
    open(&h, cx);
    query(&h, cx, "my.b");
    assert_eq!(read(&h, cx, |e| e.row_key(0)).as_deref(), Some("cmd+2"));
    let eb5 = "    { \"key\": \"cmd+5\", \"command\": \"my.b\" }";
    std::fs::write(&path, entries_file(&[EA, eb5])).unwrap();
    cx.update(nv_shell::simulate_keybindings_file_change);
    cx.run_until_parked();
    assert_eq!(read(&h, cx, |e| e.row_key(0)).as_deref(), Some("cmd+5"));
}

/// The define widget cancels when it loses the focus (the bundle's
/// `this._keybindingInputWidget.onBlur(() => this.onCancel())`): keys typed elsewhere afterwards
/// write nothing.
#[gpui::test]
fn the_define_widget_cancels_on_blur_and_enter_elsewhere_writes_nothing(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = keybindings(&h, cx, "[\n]");
    open(&h, cx);
    query(&h, cx, "workbench.action.togglePanel");
    let pos = position(&h, cx, "workbench.action.togglePanel", Some("cmd+j"));
    select(&h, cx, pos);
    cx.simulate_keystrokes(h.any, "enter");
    cx.simulate_keystrokes(h.any, "cmd-shift-9");
    assert!(read(&h, cx, |e| e.widget()).is_some());
    // The focus moves elsewhere: the search box.
    let ed = view(&h, cx);
    h.window
        .update(cx, |_, window, cx| {
            ed.update(cx, |e, cx| e.focus_search(window, cx))
        })
        .unwrap();
    cx.run_until_parked();
    assert!(read(&h, cx, |e| e.widget()).is_none(), "the widget is gone");
    assert!(
        !h.window
            .update(cx, |wb, window, cx| wb.keybindings_capturing(window, cx))
            .unwrap()
    );
    cx.simulate_keystrokes(h.any, "l s enter");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "[\n]");
}

/// Bundle `onContextMenu`: a row without a key has the single "Add Keybinding..." (which
/// defines it); Reset is enabled by `!isDefault` (a command whose default keys were removed
/// is not a default row), Remove and the when / same entries need a key.
#[gpui::test]
fn the_menu_of_an_unbound_row_has_one_add_item_and_resets_by_is_default(cx: &mut TestAppContext) {
    let h = setup(cx);
    keybindings(
        &h,
        cx,
        "[\n    { \"key\": \"cmd+j\", \"command\": \"-workbench.action.togglePanel\" }\n]",
    );
    open(&h, cx);
    query(&h, cx, "workbench.action.togglePanel");
    let pos = position(&h, cx, "workbench.action.togglePanel", None);
    let ed = view(&h, cx);
    h.window
        .update(cx, |_, window, cx| {
            ed.update(cx, |e, cx| {
                e.open_menu(pos, gpui::point(gpui::px(300.), gpui::px(200.)), window, cx)
            })
        })
        .unwrap();
    cx.run_until_parked();
    let items = read(&h, cx, |e| e.menu_items());
    let state: Vec<_> = items.iter().map(|(l, on)| (l.as_str(), *on)).collect();
    assert_eq!(
        state,
        [
            ("Copy", true),
            ("Copy Command ID", true),
            ("Copy Command Title", true),
            ("|", true),
            ("Add Keybinding...", true),
            ("|", true),
            ("Remove Keybinding", false),
            ("Reset Keybinding", true),
            ("|", true),
            ("Change When Expression", false),
            ("|", true),
            ("Show Same Keybindings", false),
        ]
    );
}

/// The when cell's suggestions take the keys like the bundle's suggest widget: up and down
/// move the selection, Tab and Enter insert the selected key (Enter accepts the expression
/// only while no suggestion shows), Escape hides them before it rejects the edit.
#[gpui::test]
fn the_when_suggestions_are_navigated_and_accepted_with_the_keyboard(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = keybindings(
        &h,
        cx,
        "[\n    { \"key\": \"cmd+9\", \"command\": \"workbench.action.togglePanel\" }\n]",
    );
    open(&h, cx);
    query(&h, cx, "workbench.action.togglePanel");
    let pos = position(&h, cx, "workbench.action.togglePanel", Some("cmd+9"));
    select(&h, cx, pos);
    run(&h, cx, "keybindings.editor.defineWhenExpression");
    let input = read(&h, cx, |e| e.when_editing()).unwrap();
    h.window
        .update(cx, |_, _, cx| {
            input.update(cx, |i, cx| i.set_text("editorHas", cx))
        })
        .unwrap();
    cx.run_until_parked();
    let offered = read(&h, cx, |e| e.when_completions("editorHas"));
    assert!(offered.len() >= 2, "{offered:?}");
    assert!(h.context_true(cx, "suggestWidgetVisible"));
    assert_eq!(selected_suggestion(&h, cx), Some(0));
    cx.simulate_keystrokes(h.any, "down");
    cx.run_until_parked();
    assert_eq!(selected_suggestion(&h, cx), Some(1));
    cx.simulate_keystrokes(h.any, "up");
    cx.simulate_keystrokes(h.any, "tab");
    cx.run_until_parked();
    let text = |h: &Harness, cx: &mut TestAppContext| {
        let input = read(h, cx, |e| e.when_editing()).unwrap();
        h.window
            .update(cx, |_, _, cx| input.read(cx).text().to_string())
            .unwrap()
    };
    assert_eq!(text(&h, cx), offered[0], "Tab inserts the selected key");
    // Enter with a suggestion showing inserts it instead of accepting the expression.
    h.window
        .update(cx, |_, _, cx| {
            input.update(cx, |i, cx| i.set_text("editorHas", cx))
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert!(read(&h, cx, |e| e.when_editing()).is_some());
    assert_eq!(text(&h, cx), offered[0]);
    assert!(!std::fs::read_to_string(&path).unwrap().contains("when"));
    // Escape hides the suggestions first, then rejects.
    h.window
        .update(cx, |_, _, cx| {
            input.update(cx, |i, cx| i.set_text("editorHas", cx))
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert!(read(&h, cx, |e| e.when_editing()).is_some());
    assert!(!h.context_true(cx, "suggestWidgetVisible"));
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert!(read(&h, cx, |e| e.when_editing()).is_none());
}

fn selected_suggestion(h: &Harness, cx: &mut TestAppContext) -> Option<usize> {
    let ed = view(h, cx);
    h.window
        .update(cx, |_, _, cx| ed.read(cx).when_selected_suggestion(cx))
        .unwrap()
}

/// Bundle `DefineKeybindingWidget.layout`: centred in the editor,
/// `top = round((height - 110) / 2)`, `left = round((width - 400) / 2)`.
#[gpui::test]
fn the_define_widget_is_centred_in_the_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    keybindings(&h, cx, "[\n]");
    open(&h, cx);
    query(&h, cx, "workbench.action.togglePanel");
    let pos = position(&h, cx, "workbench.action.togglePanel", Some("cmd+j"));
    select(&h, cx, pos);
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    let editor = h.bounds(cx, "kb-editor").expect("the editor");
    let widget = h.bounds(cx, "kb-widget").expect("the widget");
    let top = f32::from(widget.origin.y - editor.origin.y);
    let left = f32::from(widget.origin.x - editor.origin.x);
    let (eh, ew) = (f32::from(editor.size.height), f32::from(editor.size.width));
    assert!(
        (top - ((eh - 110.) / 2.).round()).abs() <= 1.,
        "top {top} of {eh}"
    );
    assert!(
        (left - ((ew - 400.) / 2.).round()).abs() <= 1.,
        "left {left} of {ew}"
    );
}

/// `.monaco-list-row[data-parity=odd]` gets `keybindingTable.rowsBackground`; a selected row
/// keeps the selection colour.
#[gpui::test]
fn odd_rows_have_the_rows_background(cx: &mut TestAppContext) {
    let h = setup(cx);
    keybindings(&h, cx, "[\n]");
    open(&h, cx);
    let ed = view(&h, cx);
    let (even, odd, selected_odd) = h
        .window
        .update(cx, |_, _, cx| {
            let e = ed.read(cx);
            (
                e.row_background(0, cx),
                e.row_background(1, cx),
                e.row_background(3, cx),
            )
        })
        .unwrap();
    assert!(even.is_none());
    assert!(odd.is_some());
    assert_eq!(odd, selected_odd);
    select(&h, cx, 1);
    let after = h
        .window
        .update(cx, |_, _, cx| ed.read(cx).row_background(1, cx))
        .unwrap();
    assert!(
        after.is_none(),
        "a selected row is drawn with the selection colours"
    );
}

/// The search actions are Record Keys, Sort by Precedence and Clear Search Results (the last
/// enabled while the search has text).
#[gpui::test]
fn the_search_actions_include_clear_search_results(cx: &mut TestAppContext) {
    let h = setup(cx);
    keybindings(&h, cx, "[\n]");
    open(&h, cx);
    assert!(h.bounds(cx, "kb-clear-toggle").is_some());
    let all = read(&h, cx, |e| e.shown_count());
    query(&h, cx, "workbench.action.togglePanel");
    assert!(read(&h, cx, |e| e.shown_count()) < all);
    h.click(cx, "kb-clear-toggle");
    cx.run_until_parked();
    assert_eq!(read(&h, cx, |e| e.query().to_string()), "");
    assert_eq!(read(&h, cx, |e| e.shown_count()), all);
}

/// A row's text, its highlight spans and chord labels are built once per model and query, not
/// on every frame.
#[gpui::test]
fn row_texts_are_built_once_and_again_only_for_a_new_query(cx: &mut TestAppContext) {
    let h = setup(cx);
    keybindings(&h, cx, "[\n]");
    open(&h, cx);
    let builds = |h: &Harness, cx: &mut TestAppContext| read(h, cx, |e| e.row_text_builds());
    h.bounds(cx, "kb-editor");
    let first = builds(&h, cx);
    assert!(first > 0);
    for _ in 0..3 {
        h.bounds(cx, "kb-editor");
    }
    assert_eq!(builds(&h, cx), first, "drawing again builds no row text");
    query(&h, cx, "workbench.action.togglePanel");
    h.bounds(cx, "kb-editor");
    assert!(builds(&h, cx) > first, "a new query rebuilds the spans");
}

/// Double-clicking a row opens the define widget and leaves it focused (the table's own
/// focus-on-click must not take the focus back): moving the focus away closes it, and keys
/// typed afterwards write nothing.
#[gpui::test]
fn a_double_clicked_row_leaves_the_define_widget_focused_and_blur_cancels_it(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let path = keybindings(&h, cx, "[\n]");
    open(&h, cx);
    query(&h, cx, "workbench.action.togglePanel");
    let pos = position(&h, cx, "workbench.action.togglePanel", Some("cmd+j"));
    let selector: &'static str = Box::leak(format!("kb-row-{pos}").into_boxed_str());
    let bounds = h.bounds(cx, selector).expect("the row is drawn");
    let at = bounds.center();
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    for click_count in [1, 2] {
        vcx.simulate_event(gpui::MouseDownEvent {
            position: at,
            modifiers: gpui::Modifiers::none(),
            button: gpui::MouseButton::Left,
            click_count,
            first_mouse: false,
        });
        vcx.simulate_event(gpui::MouseUpEvent {
            position: at,
            modifiers: gpui::Modifiers::none(),
            button: gpui::MouseButton::Left,
            click_count,
        });
    }
    vcx.run_until_parked();
    assert!(read(&h, cx, |e| e.widget()).is_some(), "the widget is open");
    assert!(
        h.window
            .update(cx, |wb, window, cx| wb.keybindings_capturing(window, cx))
            .unwrap(),
        "the widget has the focus"
    );
    // The focus moves elsewhere: the widget goes, and typing writes nothing.
    let ed = view(&h, cx);
    h.window
        .update(cx, |_, window, cx| {
            ed.update(cx, |e, cx| e.focus_search(window, cx))
        })
        .unwrap();
    cx.run_until_parked();
    assert!(read(&h, cx, |e| e.widget()).is_none(), "the widget is gone");
    cx.simulate_keystrokes(h.any, "l s enter");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "[\n]");
}

/// A write rebuilds the model once per window: the watcher's echo of the app's own write
/// finds the text already loaded and does nothing.
#[gpui::test]
fn our_own_write_rebuilds_the_model_once(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = keybindings(&h, cx, "[\n]");
    open(&h, cx);
    query(&h, cx, "workbench.action.togglePanel");
    let pos = position(&h, cx, "workbench.action.togglePanel", Some("cmd+j"));
    select(&h, cx, pos);
    let before = read(&h, cx, |e| e.model_sets());
    run(&h, cx, "keybindings.editor.removeKeybinding");
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("-workbench.action.togglePanel")
    );
    let written = read(&h, cx, |e| e.model_sets());
    assert_eq!(written, before + 1, "the write rebuilds the model once");
    cx.update(nv_shell::simulate_keybindings_file_change);
    cx.run_until_parked();
    assert_eq!(
        read(&h, cx, |e| e.model_sets()),
        written,
        "the watcher echo rebuilds nothing"
    );
    // A real external change still does.
    std::fs::write(&path, "[\n]").unwrap();
    cx.update(nv_shell::simulate_keybindings_file_change);
    cx.run_until_parked();
    assert_eq!(read(&h, cx, |e| e.model_sets()), written + 1);
}

#[gpui::test]
fn a_search_debounce_that_finds_the_app_busy_still_filters(cx: &mut TestAppContext) {
    let h = setup(cx);
    keybindings(&h, cx, "[\n]");
    let ed = open(&h, cx);
    let all = read(&h, cx, |e| e.shown_count());
    h.window
        .update(cx, |_, _, cx| {
            let input = ed.read(cx).search_input().clone();
            input.update(cx, |i, cx| i.set_text("togglePanel", cx));
        })
        .unwrap();
    cx.run_until_parked();
    crate::busy_app::elapse_while_busy(&h, cx, Duration::from_millis(301));
    crate::busy_app::next_frame(cx);
    let some = read(&h, cx, |e| e.shown_count());
    assert!(some > 0 && some < all, "{some} of {all}");
    assert_eq!(read(&h, cx, |e| e.query().to_string()), "togglePanel");
}
