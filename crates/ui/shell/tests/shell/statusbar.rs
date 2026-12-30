//! Status bar entries: ids, priorities, clicks, tooltips and the hide menu (P7B-T11).
use crate::support;

use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext};
use nv_shell::statusbar::{
    Align, Kind, MenuRow, StatusBarModel, StatusEntry, TextPart, parse_icon_text, problems_tooltip,
};
use nv_widgets::context_menu::Entry;
use support::{Harness, setup};

fn entry(id: &'static str, align: Align, priority: f64) -> StatusEntry {
    StatusEntry {
        id,
        name: id,
        align,
        priority,
        text: id.to_string(),
        tooltip: None,
        command: None,
        kind: Kind::Standard,
    }
}

fn ids(model: &StatusBarModel, align: Align) -> Vec<&'static str> {
    model.visible(align).iter().map(|e| e.id).collect()
}

#[test]
fn status_bar_inline_inset_matches_vs_code_1_151_1_css_truth_table() {
    use nv_shell::layout::status_bar_inline_inset as inset;
    // (activityBar.compact, window.density.layout == "compact", activity_bar_shown)
    assert_eq!(inset(false, false, true), 12.0);
    assert_eq!(inset(true, false, true), 8.0);
    assert_eq!(inset(false, true, true), 8.0);
    assert_eq!(inset(true, true, true), 4.0);
    assert_eq!(inset(false, false, false), 4.0);
    assert_eq!(inset(true, false, false), 4.0);
    assert_eq!(inset(false, true, false), 4.0);
    assert_eq!(inset(true, true, false), 4.0);
}

#[gpui::test]
fn first_status_item_x_follows_1_151_1_inline_inset(cx: &mut TestAppContext) {
    let h = setup(cx);
    let set = |cx: &mut TestAppContext, json: &str| {
        h.window
            .update(cx, |wb, window, cx| {
                wb.settings.set_user(Some(json)).unwrap();
                wb.apply_settings(window, cx);
            })
            .unwrap();
        cx.run_until_parked();
    };
    let assert_pos = |cx: &mut TestAppContext, want: f32| {
        let first = h
            .bounds(cx, "status-left-0")
            .expect("first left item drawn");
        let bar = h.bounds(cx, "status-bar").expect("status bar drawn");
        assert_eq!(
            first.left().as_f32(),
            want,
            "first item x for inset {want} (json above)"
        );
        assert_eq!(
            bar.size.height.as_f32(),
            nv_shell::layout::STATUS_BAR_HEIGHT,
            "bar height unchanged"
        );
    };
    set(cx, "{}");
    assert_pos(cx, 12.0);
    set(cx, r#"{"workbench.activityBar.compact": true}"#);
    assert_pos(cx, 8.0);
    set(cx, r#"{"window.density.layout": "compact"}"#);
    assert_pos(cx, 8.0);
    set(
        cx,
        r#"{"workbench.activityBar.compact": true, "window.density.layout": "compact"}"#,
    );
    assert_pos(cx, 4.0);
    set(cx, r#"{"workbench.activityBar.location": "hidden"}"#);
    assert_pos(cx, 4.0);
    set(
        cx,
        r#"{"workbench.activityBar.location": "hidden", "window.density.layout": "compact"}"#,
    );
    assert_pos(cx, 4.0);
    set(cx, "{}");
    assert_pos(cx, 12.0);

    // `.modern-ui-compact`: the edge labels' side padding goes from 6 to 4.
    let width = |cx: &mut TestAppContext| {
        let b = h.bounds(cx, "status-left-0").expect("first item");
        b.size.width.as_f32()
    };
    let normal = width(cx);
    set(cx, r#"{"window.density.layout": "compact"}"#);
    assert_eq!(width(cx), normal - 4.0);
}

#[test]
fn higher_priority_entries_come_first_on_each_side() {
    let mut m = StatusBarModel::default();
    m.set(entry("mode", Align::Right, 100.1));
    m.set(entry("selection", Align::Right, 100.5));
    m.set(entry("encoding", Align::Right, 100.3));
    m.set(entry("bell", Align::Right, f64::NEG_INFINITY));
    m.set(entry("branch", Align::Left, 10000.));
    m.set(entry("host", Align::Left, f64::INFINITY));
    m.set(entry("problems", Align::Left, 50.));
    assert_eq!(
        ids(&m, Align::Right),
        ["selection", "encoding", "mode", "bell"]
    );
    assert_eq!(ids(&m, Align::Left), ["host", "branch", "problems"]);
}

#[test]
fn entries_with_equal_priority_keep_insertion_order() {
    let mut m = StatusBarModel::default();
    for id in ["c", "a", "b"] {
        m.set(entry(id, Align::Left, 1.));
    }
    assert_eq!(ids(&m, Align::Left), ["c", "a", "b"]);
}

#[test]
fn left_and_right_entries_are_separate_lists() {
    let mut m = StatusBarModel::default();
    m.set(entry("l", Align::Left, 5.));
    m.set(entry("r", Align::Right, 500.));
    assert_eq!(ids(&m, Align::Left), ["l"]);
    assert_eq!(ids(&m, Align::Right), ["r"]);
}

#[test]
fn setting_an_entry_twice_replaces_it_in_place() {
    let mut m = StatusBarModel::default();
    m.set(entry("a", Align::Left, 1.));
    m.set(entry("b", Align::Left, 1.));
    let mut again = entry("a", Align::Left, 1.);
    again.text = "changed".into();
    m.set(again);
    let left = m.visible(Align::Left);
    assert_eq!(left.len(), 2);
    assert_eq!((left[0].id, left[0].text.as_str()), ("a", "changed"));
    m.remove("a");
    assert_eq!(ids(&m, Align::Left), ["b"]);
}

#[test]
fn a_hidden_entry_is_not_visible_but_is_still_in_the_context_menu() {
    let mut m = StatusBarModel::default();
    m.set(entry("a", Align::Left, 2.));
    m.set(entry("b", Align::Left, 1.));
    m.set_hidden("a", true);
    assert!(m.is_hidden("a"));
    assert_eq!(ids(&m, Align::Left), ["b"]);
    let rows = m.context_menu(None);
    assert!(rows.contains(&MenuRow::Toggle {
        label: "a".into(),
        id: "a".into(),
        checked: false
    }));
    m.set_hidden("a", false);
    assert_eq!(ids(&m, Align::Left), ["a", "b"]);
}

#[test]
fn hidden_entries_round_trip_through_json_and_bad_json_means_none() {
    let mut m = StatusBarModel::default();
    m.set_hidden("status.editor.eol", true);
    m.set_hidden("status.problems", true);
    let json = m.hidden_json();
    assert_eq!(json, r#"["status.editor.eol","status.problems"]"#);
    let mut n = StatusBarModel::default();
    n.load_hidden(&json);
    assert!(n.is_hidden("status.editor.eol") && n.is_hidden("status.problems"));
    for bad in ["", "not json", "{\"a\":1}", "42", "null"] {
        n.load_hidden(bad);
        assert!(!n.is_hidden("status.problems"), "{bad:?}");
    }
    let mut none = StatusBarModel::default();
    assert_eq!(none.hidden_json(), "[]");
    none.load_hidden(r#"["a", 3, "b"]"#);
    assert!(none.is_hidden("a") && none.is_hidden("b"));
}

#[test]
fn icon_codes_split_text_into_parts() {
    use TextPart::{Icon, Text};
    assert_eq!(
        parse_icon_text("$(error) 3 $(warning) 1"),
        [
            Icon("error".into()),
            Text(" 3 ".into()),
            Icon("warning".into()),
            Text(" 1".into())
        ]
    );
    assert_eq!(
        parse_icon_text("$(error) 3"),
        [Icon("error".into()), Text(" 3".into())]
    );
    assert_eq!(parse_icon_text("plain"), [Text("plain".into())]);
    assert_eq!(parse_icon_text("$("), [Text("$(".into())]);
    assert_eq!(
        parse_icon_text("a $(unterminated"),
        [Text("a $(unterminated".into())]
    );
    assert_eq!(parse_icon_text("$()"), [Text("$()".into())]);
    assert_eq!(
        parse_icon_text("$(sync~spin) x"),
        [Icon("sync~spin".into()), Text(" x".into())]
    );
    assert_eq!(parse_icon_text(""), Vec::<TextPart>::new());
}

#[test]
fn the_problems_tooltip_drops_zero_counts() {
    assert_eq!(problems_tooltip(0, 0, 0), "No Problems");
    assert_eq!(problems_tooltip(2, 0, 0), "Errors: 2");
    assert_eq!(problems_tooltip(2, 1, 0), "Errors: 2, Warnings: 1");
    assert_eq!(problems_tooltip(0, 0, 5), "Infos: 5");
    assert_eq!(
        problems_tooltip(1, 2, 3),
        "Errors: 1, Warnings: 2, Infos: 3"
    );
}

#[test]
fn the_context_menu_lists_hide_status_bar_then_every_entry_then_hide_this_one() {
    let mut m = StatusBarModel::default();
    let mut lang = entry("status.editor.mode", Align::Right, 100.1);
    lang.name = "Editor Language";
    let mut sel = entry("status.editor.selection", Align::Right, 100.5);
    sel.name = "Editor Selection";
    let mut host = entry("status.host", Align::Left, f64::INFINITY);
    host.name = "Remote Host";
    m.set(lang);
    m.set(sel);
    m.set(host);
    m.set_hidden("status.editor.selection", true);
    // The bundle lists every entry, left side first, each side by priority.
    assert_eq!(
        m.context_menu(Some("status.editor.mode")),
        [
            MenuRow::Command {
                label: "Hide Status Bar".into(),
                id: "workbench.action.toggleStatusbarVisibility".into()
            },
            MenuRow::Separator,
            MenuRow::Toggle {
                label: "Remote Host".into(),
                id: "status.host".into(),
                checked: true
            },
            MenuRow::Toggle {
                label: "Editor Selection".into(),
                id: "status.editor.selection".into(),
                checked: false
            },
            MenuRow::Toggle {
                label: "Editor Language".into(),
                id: "status.editor.mode".into(),
                checked: true
            },
            MenuRow::Separator,
            MenuRow::Hide {
                label: "Hide 'Editor Language'".into(),
                id: "status.editor.mode".into()
            },
        ]
    );
    let none = m.context_menu(None);
    assert_eq!(none.len(), 5, "no Hide row off an entry: {none:?}");
    assert_eq!(m.context_menu(Some("no.such.entry")).len(), 5);
}

// The workbench.

fn left(h: &Harness, cx: &mut TestAppContext) -> Vec<&'static str> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.status_entries(cx)
                .visible(Align::Left)
                .iter()
                .map(|e| e.id)
                .collect()
        })
        .unwrap()
}

fn right(h: &Harness, cx: &mut TestAppContext) -> Vec<&'static str> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.status_entries(cx)
                .visible(Align::Right)
                .iter()
                .map(|e| e.id)
                .collect()
        })
        .unwrap()
}

fn entry_of(h: &Harness, cx: &mut TestAppContext, id: &str) -> Option<StatusEntry> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.status_entries(cx)
                .visible(Align::Left)
                .into_iter()
                .chain(wb.status_entries(cx).visible(Align::Right))
                .find(|e| e.id == id)
                .cloned()
        })
        .unwrap()
}

#[gpui::test]
fn the_default_window_shows_the_remote_branch_problems_entries_on_the_left_in_priority_order(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    support::git::init_repo(&h.dir);
    support::git::open_folder(&h, cx, &h.dir.clone());
    cx.run_until_parked();
    let left = left(&h, cx);
    let pos = |id| left.iter().position(|e| *e == id);
    assert_eq!(left[0], "status.host");
    assert!(pos("status.scm.0") < pos("status.problems"), "{left:?}");
    assert!(pos("status.problems") < pos("status.message") || pos("status.message").is_none());
}

#[gpui::test]
fn a_rust_file_shows_selection_indentation_encoding_eol_language_on_the_right_in_that_order(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let path = h.file("main.rs", "fn main() {}\n");
    h.open(cx, &path);
    assert_eq!(
        right(&h, cx),
        [
            "status.editor.selection",
            "status.editor.indentation",
            "status.editor.encoding",
            "status.editor.eol",
            "status.editor.mode",
            "status.notifications"
        ]
    );
}

#[gpui::test]
fn the_bell_is_the_last_entry_on_the_right(cx: &mut TestAppContext) {
    let h = setup(cx);
    assert_eq!(right(&h, cx).last().copied(), Some("status.notifications"));
    let path = h.file("a.txt", "x");
    h.open(cx, &path);
    assert_eq!(right(&h, cx).last().copied(), Some("status.notifications"));
}

#[gpui::test]
fn clicking_the_selection_entry_opens_go_to_line(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file("a.txt", "one\ntwo\n");
    h.open(cx, &path);
    h.click(cx, "status.editor.selection");
    let open = h
        .window
        .update(cx, |wb, _, _| {
            wb.quick
                .as_ref()
                .is_some_and(|q| matches!(q.kind, nv_shell::quick_input::QuickKind::Access(_)))
        })
        .unwrap();
    assert!(open, "the Go to Line quick access is open");
    // It is the ":" provider: a number moves the cursor to that line.
    cx.simulate_input(h.any, "2");
    cx.simulate_keystrokes(h.any, "enter");
    assert_eq!(h.status(cx)[0], "Ln 2, Col 1");
}

#[gpui::test]
fn clicking_problems_toggles_the_problems_panel(cx: &mut TestAppContext) {
    let h = setup(cx);
    let panel = |h: &Harness, cx: &mut TestAppContext| {
        h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap()
    };
    assert!(!panel(&h, cx));
    h.click(cx, "status-problems");
    assert!(panel(&h, cx));
    h.click(cx, "status-problems");
    assert!(!panel(&h, cx));
}

#[gpui::test]
fn clicking_the_branch_runs_checkout(cx: &mut TestAppContext) {
    let h = setup(cx);
    support::git::init_repo(&h.dir);
    support::git::open_folder(&h, cx, &h.dir.clone());
    cx.run_until_parked();
    h.click(cx, "status-branch");
    let open = h.window.update(cx, |wb, _, _| wb.quick.is_some()).unwrap();
    assert!(open, "the checkout picker is open");
}

#[gpui::test]
fn an_entry_without_a_registered_command_is_not_clickable(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file("a.txt", "x");
    h.open(cx, &path);
    let clickable = |h: &Harness, cx: &mut TestAppContext, id: &'static str| {
        h.window
            .update(cx, |wb, _, cx| wb.status_entry_is_clickable(id, cx))
            .unwrap()
    };
    // Every entry's command is registered since `workbench.action.editor.changeEncoding`
    // exists (P7C-T18), so the encoding entry is a control now.
    let command = entry_of(&h, cx, "status.editor.encoding").unwrap().command;
    assert_eq!(command, Some("workbench.action.editor.changeEncoding"));
    assert!(clickable(&h, cx, "status.editor.encoding"));
    assert!(clickable(&h, cx, "status.editor.selection"));
    assert!(clickable(&h, cx, "status.problems"));
    assert!(!clickable(&h, cx, "status.message"), "no command at all");
    // Clicking the encoding entry opens its picker.
    h.click(cx, "status.editor.encoding");
    assert!(h.window.update(cx, |wb, _, _| wb.quick.is_some()).unwrap());
}

#[gpui::test]
fn status_entries_have_tooltips(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file("a.txt", "x");
    h.open(cx, &path);
    let tip = |h: &Harness, cx: &mut TestAppContext, id| entry_of(h, cx, id).unwrap().tooltip;
    assert_eq!(
        tip(&h, cx, "status.editor.selection").as_deref(),
        Some("Go to Line/Column")
    );
    assert_eq!(
        tip(&h, cx, "status.editor.eol").as_deref(),
        Some("Select End of Line Sequence")
    );
    assert_eq!(
        tip(&h, cx, "status.editor.mode").as_deref(),
        Some("Select Language Mode")
    );
    assert_eq!(
        tip(&h, cx, "status.editor.indentation").as_deref(),
        Some("Select Indentation")
    );
    assert_eq!(
        tip(&h, cx, "status.editor.encoding").as_deref(),
        Some("Select Encoding")
    );
    assert_eq!(
        tip(&h, cx, "status.problems").as_deref(),
        Some("No Problems")
    );
    assert_eq!(
        tip(&h, cx, "status.host").as_deref(),
        Some("Open a Remote Window")
    );
}

fn menu_labels(h: &Harness, cx: &mut TestAppContext) -> Option<Vec<String>> {
    h.window
        .update(cx, |wb, _, cx| wb.context_menu_entries(cx))
        .unwrap()
        .map(|entries| {
            entries
                .iter()
                .map(|e| match e {
                    Entry::Separator => "|".to_string(),
                    Entry::Item(i) => format!("{}{}", if i.checked { "✓ " } else { "" }, i.label),
                    Entry::Submenu(s) => format!("{} >", s.label),
                })
                .collect()
        })
}

fn right_click(h: &Harness, cx: &mut TestAppContext, at: gpui::Point<gpui::Pixels>) {
    let vcx = &mut VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    vcx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    vcx.run_until_parked();
}

#[gpui::test]
fn right_click_opens_the_status_bar_menu_and_unchecking_an_entry_hides_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file("a.txt", "x");
    h.open(cx, &path);
    let at = h.bounds(cx, "status.editor.eol").unwrap().center();
    right_click(&h, cx, at);
    let rows = menu_labels(&h, cx).expect("a menu opened");
    assert_eq!(rows[0], "Hide Status Bar");
    assert_eq!(rows[1], "|");
    assert!(
        rows.contains(&"✓ Editor End of Line".to_string()),
        "{rows:?}"
    );
    assert_eq!(rows.last().unwrap(), "Hide 'Editor End of Line'");
    // Choose the entry's own row: it leaves the bar.
    let ix = rows
        .iter()
        .position(|r| r == "✓ Editor End of Line")
        .unwrap();
    let selector: &'static str = Box::leak(format!("context-menu-item-0-{ix}").into_boxed_str());
    // The release that opened the menu runs nothing; rows take clicks after.
    cx.executor()
        .advance_clock(nv_widgets::context_menu::MOUSE_UP_ARM_DELAY * 2);
    cx.run_until_parked();
    h.click(cx, selector);
    assert!(!right(&h, cx).contains(&"status.editor.eol"));
    assert!(h.bounds(cx, "status.editor.eol").is_none());
    // Right click elsewhere on the bar: no entry row, the menu lists it unchecked.
    let bar = h.bounds(cx, "status-bar").unwrap();
    right_click(&h, cx, gpui::point(bar.center().x, bar.center().y));
    let rows = menu_labels(&h, cx).expect("a menu opened");
    assert!(rows.contains(&"Editor End of Line".to_string()), "{rows:?}");
}

#[gpui::test]
fn the_hide_row_of_the_clicked_entry_hides_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file("a.txt", "x");
    h.open(cx, &path);
    let at = h.bounds(cx, "status.editor.mode").unwrap().center();
    right_click(&h, cx, at);
    let rows = menu_labels(&h, cx).unwrap();
    let ix = rows.len() - 1;
    let selector: &'static str = Box::leak(format!("context-menu-item-0-{ix}").into_boxed_str());
    // The release that opened the menu runs nothing; rows take clicks after.
    cx.executor()
        .advance_clock(nv_widgets::context_menu::MOUSE_UP_ARM_DELAY * 2);
    cx.run_until_parked();
    h.click(cx, selector);
    assert!(!right(&h, cx).contains(&"status.editor.mode"));
}

#[gpui::test]
fn hiding_an_entry_persists_in_the_hidden_list_and_survives_a_new_window(cx: &mut TestAppContext) {
    let h = setup(cx);
    h.window
        .update(cx, |wb, _, cx| {
            wb.set_status_entry_hidden("status.problems", true, cx)
        })
        .unwrap();
    let stored = cx.update(|cx| {
        nv_shell::folder::storage(cx)
            .map(|s| s.status_hidden.clone())
            .unwrap_or_default()
    });
    assert_eq!(stored, ["status.problems"]);
    let second = cx.add_window(nv_shell::Workbench::new);
    cx.run_until_parked();
    let hidden = second
        .update(cx, |wb, _, cx| {
            wb.status_entries(cx).is_hidden("status.problems")
        })
        .unwrap();
    assert!(hidden, "a new window reads the same list");
    h.window
        .update(cx, |wb, _, cx| {
            wb.set_status_entry_hidden("status.problems", false, cx)
        })
        .unwrap();
    let stored = cx.update(|cx| {
        nv_shell::folder::storage(cx)
            .map(|s| s.status_hidden.clone())
            .unwrap_or_default()
    });
    assert!(stored.is_empty());
}

#[gpui::test]
fn toggle_status_bar_visibility_hides_the_whole_bar_and_the_editor_grows(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file("a.txt", "x");
    h.open(cx, &path);
    assert!(h.context_true(cx, "statusBarVisible"));
    let before = h.bounds(cx, "editor-text").unwrap();
    assert!(h.bounds(cx, "status-bar").is_some());
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.toggleStatusbarVisibility", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!h.context_true(cx, "statusBarVisible"));
    assert!(h.bounds(cx, "status-bar").is_none(), "the bar is gone");
    let after = h.bounds(cx, "editor-text").unwrap();
    assert_eq!(
        (after.bottom() - before.bottom()).as_f32(),
        nv_shell::layout::STATUS_BAR_HEIGHT,
        "the editor takes the bar's 28 points"
    );
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.toggleStatusbarVisibility", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(h.bounds(cx, "status-bar").is_some());
    assert_eq!(
        h.bounds(cx, "editor-text").unwrap().bottom(),
        before.bottom()
    );
}

#[gpui::test]
fn a_failed_settings_write_leaves_the_toggled_bar_hidden_when_settings_change_later(
    cx: &mut TestAppContext,
) {
    // No user settings file is loaded, so the write behind the toggle fails.
    let h = setup(cx);
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.toggleStatusbarVisibility", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!h.context_true(cx, "statusBarVisible"));
    // Some other setting changes: the bar must not come back.
    h.window
        .update(cx, |wb, _, _| {
            wb.settings
                .set_user(Some(r#"{"editor.fontSize": 15}"#))
                .unwrap()
        })
        .unwrap();
    h.bounds(cx, "editor-text");
    cx.run_until_parked();
    assert!(!h.context_true(cx, "statusBarVisible"));
    assert!(h.bounds(cx, "status-bar").is_none());
}

#[gpui::test]
fn with_no_editor_only_the_global_entries_remain(cx: &mut TestAppContext) {
    let h = setup(cx);
    assert_eq!(left(&h, cx)[0], "status.host");
    assert_eq!(right(&h, cx), ["status.notifications"]);
}
