//! The empty-editor watermark (`EditorGroupWatermark`).
use crate::support;

use gpui::TestAppContext;
use nv_shell::watermark::{self, watermark_entries};

const TSV: &str = include_str!("../../data/watermark.tsv");
const CSS: &str = include_str!("../fixtures/watermark-css.txt");

fn ids(entries: &[watermark::WatermarkEntry]) -> Vec<&str> {
    entries.iter().map(|e| e.id).collect()
}

fn all(_: &str) -> bool {
    true
}

/// The declarations of the first rule whose selector ends with `tail`.
fn rule(tail: &str) -> Vec<(String, String)> {
    let line = CSS
        .lines()
        .find(|l| l.split('{').next().is_some_and(|s| s.ends_with(tail)))
        .unwrap_or_else(|| panic!("no rule ends with {tail}"));
    let body = line.split_once('{').unwrap().1.trim_end_matches('}');
    body.split(';')
        .filter_map(|d| d.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect()
}

fn decl(tail: &str, prop: &str) -> String {
    rule(tail)
        .into_iter()
        .find(|(k, _)| k == prop)
        .unwrap_or_else(|| panic!("{tail} has no {prop}"))
        .1
}

fn px(v: &str) -> f32 {
    v.trim_end_matches("px").parse().unwrap()
}

#[test]
fn the_entry_tables_match_the_extracted_bundle_tables() {
    // The bundle's lists, by hand: the generator's file says the same.
    let rows: Vec<Vec<&str>> = TSV
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| l.split('\t').collect())
        .collect();
    let of = |list: &str| -> Vec<(&str, &str, &str)> {
        rows.iter()
            .filter(|r| r[0] == list)
            .map(|r| (r[1], r[2], r[3]))
            .collect()
    };
    assert_eq!(
        of("window"),
        [
            ("workbench.action.chat.open", "Open Chat", "all"),
            ("workbench.action.showCommands", "Show All Commands", "all"),
            ("workbench.action.openRecent", "Open Recent", "all"),
            (
                "workbench.action.files.openFileFolder",
                "Open File or Folder",
                "mac"
            ),
            ("workbench.action.files.openFile", "Open File", "other"),
            ("workbench.action.files.openFolder", "Open Folder", "other"),
            (
                "workbench.action.files.newUntitledFile",
                "New Untitled Text File",
                "mac"
            ),
        ]
    );
    assert_eq!(
        of("folder"),
        [
            ("workbench.action.chat.open", "Open Chat", "all"),
            ("workbench.action.showCommands", "Show All Commands", "all"),
        ]
    );
    assert_eq!(of("filler").len(), 5);
}

#[test]
fn the_chat_entry_keeps_its_native_when_clause() {
    let chat: Vec<&str> = TSV
        .lines()
        .filter(|l| l.contains("workbench.action.chat.open"))
        .map(|l| l.split('\t').nth(4).unwrap())
        .collect();
    assert_eq!(
        chat,
        ["chatSetupHidden == false && chatSetupDisabledInWorkspace == false"; 2]
    );
    // The entries of the web-only clauses (terminal, debug) have none here.
    assert!(
        TSV.lines()
            .filter(|l| l.contains("debug.start") || l.contains("toggleTerminal"))
            .all(|l| l.split('\t').nth(4) == Some(""))
    );
    assert!(
        watermark::when_holds("workbench.action.chat.open"),
        "unset keys are false"
    );
    assert!(watermark::when_holds("workbench.action.showCommands"));
}

#[test]
fn no_folder_on_mac_lists_commands_recent_open_file_or_folder_new_untitled() {
    let e = watermark_entries(false, true, &all, None);
    assert_eq!(
        ids(&e),
        [
            "workbench.action.chat.open",
            "workbench.action.showCommands",
            "workbench.action.openRecent",
            "workbench.action.files.openFileFolder",
            "workbench.action.files.newUntitledFile",
        ]
    );
}

#[test]
fn no_folder_off_mac_lists_open_file_and_open_folder_but_not_new_untitled() {
    let e = watermark_entries(false, false, &all, None);
    assert_eq!(
        ids(&e),
        [
            "workbench.action.chat.open",
            "workbench.action.showCommands",
            "workbench.action.openRecent",
            "workbench.action.files.openFile",
            "workbench.action.files.openFolder",
        ]
    );
}

#[test]
fn an_entry_without_a_keybinding_or_command_is_dropped() {
    let e = watermark_entries(
        false,
        true,
        &|id| id != "workbench.action.openRecent" && id != "workbench.action.chat.open",
        None,
    );
    assert_eq!(
        ids(&e),
        [
            "workbench.action.showCommands",
            "workbench.action.files.openFileFolder",
            "workbench.action.files.newUntitledFile",
        ]
    );
}

#[test]
fn a_folder_window_with_few_entries_gets_fillers_up_to_three() {
    // Chat is not set up: one entry survives, two fillers join. The shuffle is the bundle's
    // `sin(seed++) * 179426549` Fisher-Yates: seed 1 over the five fillers gives, in order,
    // Start Debugging, Toggle Terminal, Go to File, Find in Files, Open Settings.
    let e = watermark_entries(
        true,
        true,
        &|id| id != "workbench.action.chat.open",
        Some(1),
    );
    assert_eq!(
        ids(&e),
        [
            "workbench.action.showCommands",
            "workbench.action.debug.start",
            "workbench.action.terminal.toggleTerminal",
        ]
    );
    // Without a debugger (no command), the shuffle runs over four.
    let e = watermark_entries(
        true,
        true,
        &|id| id != "workbench.action.chat.open" && id != "workbench.action.debug.start",
        Some(1),
    );
    assert_eq!(
        ids(&e),
        [
            "workbench.action.showCommands",
            "workbench.action.findInFiles",
            "workbench.action.terminal.toggleTerminal",
        ]
    );
    // With chat there are two entries and one filler.
    assert_eq!(watermark_entries(true, true, &all, Some(1)).len(), 3);
}

#[test]
fn an_unseeded_shuffle_is_a_permutation() {
    let mut v: Vec<u32> = (0..20).collect();
    watermark::shuffle(&mut v, None);
    v.sort();
    assert_eq!(v, (0..20).collect::<Vec<_>>());
}

#[test]
fn the_watermark_metrics_equal_the_extracted_css() {
    let wm = ".editor-group-watermark-wrapper>.editor-group-watermark";
    assert_eq!(px(&decl(wm, "max-width")), watermark::MAX_WIDTH);
    assert_eq!(
        px(&decl(
            ".editor-group-container.empty>.editor-group-watermark-wrapper>.editor-group-watermark",
            "max-width"
        )),
        watermark::MAX_WIDTH_WITH_EDITORS
    );
    assert_eq!(
        decl(
            ".editor-group-container.empty>.editor-group-watermark-wrapper>.editor-group-watermark",
            "height"
        ),
        format!(
            "calc(100% - {}px)",
            watermark::HEIGHT_REDUCTION_WITH_EDITORS
        )
    );
    assert_eq!(
        px(&decl(".editor-group-watermark>.watermark-container", "gap")),
        watermark::CONTAINER_GAP
    );
    assert_eq!(
        px(&decl(".editor-group-watermark .letterpress", "max-width")),
        watermark::LETTERPRESS_MAX_WIDTH
    );
    assert_eq!(
        decl(".editor-group-watermark .letterpress", "aspect-ratio"),
        "1/1"
    );
    assert_eq!(
        decl(".shortcuts dl", "margin"),
        format!("{0}px 0", watermark::ROW_MARGIN)
    );
    assert_eq!(decl(".shortcuts dl:first-of-type", "margin-top"), "0");
    assert_eq!(decl(".shortcuts dl:last-of-type", "margin-bottom"), "0");
    assert_eq!(
        px(&decl(".shortcuts dd", "margin-inline-start")),
        watermark::KEYBINDING_MARGIN_START
    );
    assert_eq!(
        px(&decl(".editor-group-watermark-toolbar-container", "height")),
        watermark::TOOLBAR_HEIGHT
    );
    assert_eq!(
        decl(".editor-group-watermark-toolbar-container", "padding"),
        format!("0 {}px", watermark::TOOLBAR_PADDING_X)
    );
    assert_eq!(decl(".shortcuts dt", "letter-spacing"), ".04em");
    assert_eq!(
        decl(
            ".editor-group-container:not(.empty)>.editor-group-watermark-wrapper",
            "display"
        ),
        "none"
    );
}

#[gpui::test]
fn it_shows_in_every_empty_group_and_vanishes_when_a_tab_opens(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    assert!(h.bounds(cx, "editor-group-watermark").is_some());
    let p = h.file("a.rs", "x\n");
    h.open(cx, &p);
    assert!(h.bounds(cx, "editor-group-watermark").is_none());
    // With a second group the editor area is not `.empty`: the shortcuts are hidden in both.
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.newGroupRight", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(h.bounds(cx, "editor-group-watermark").is_none());
}

fn resize(h: &support::Harness, cx: &mut TestAppContext, height: f32) {
    let vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(height)));
    vcx.run_until_parked();
}

#[gpui::test]
fn a_group_478px_tall_or_less_shows_no_shortcuts(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    resize(&h, cx, 1000.);
    let tall = h
        .bounds(cx, "editor-group-watermark")
        .expect("a tall group shows them");
    assert!(f32::from(tall.size.height) > watermark::MAX_HEIGHT_WITHOUT_SHORTCUTS);
    resize(&h, cx, 400.);
    assert!(
        h.bounds(cx, "editor-group-watermark").is_none(),
        "a short window hides them"
    );
}

#[gpui::test]
fn the_rows_are_computed_once_until_the_keymap_changes(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    // A folder window has few entries, so fillers are shuffled: they must not reshuffle.
    let dir = h.dir.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
    let first = h
        .window
        .update(cx, |wb, _, cx| wb.watermark_rows(cx))
        .unwrap();
    for _ in 0..20 {
        let again = h
            .window
            .update(cx, |wb, _, cx| wb.watermark_rows(cx))
            .unwrap();
        assert!(
            std::rc::Rc::ptr_eq(&first, &again),
            "recomputed without a change"
        );
    }
    cx.update(watermark::bump_keymap_revision);
    let after = h
        .window
        .update(cx, |wb, _, cx| wb.watermark_rows(cx))
        .unwrap();
    assert!(
        !std::rc::Rc::ptr_eq(&first, &after),
        "a keymap change looks the labels up again"
    );
    assert_eq!(first.len(), after.len());
}

#[gpui::test]
fn workbench_tips_enabled_false_hides_it(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    assert!(h.bounds(cx, "editor-group-watermark").is_some());
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, r#"{"workbench.tips.enabled": false}"#).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
    assert!(h.bounds(cx, "editor-group-watermark").is_none());
}

#[gpui::test]
fn the_keybinding_is_drawn_as_keycaps(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let rows = h
        .window
        .update(cx, |wb, _, cx| {
            assert!(wb.watermark(cx).is_some(), "tips are on");
            nv_shell::watermark::keybinding_of("workbench.action.showCommands", cx)
        })
        .unwrap();
    assert_eq!(rows.as_deref(), Some("\u{21e7}\u{2318}P"));
}
