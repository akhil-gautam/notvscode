//! The Settings editor: search, the list's rows and their controls, the TOC, the menus and the
//! writes to `settings.json`.
use crate::support;

use gpui::{Entity, TestAppContext};
use nv_settings::editor_model::Scope;
use nv_shell::documents::PaneKind;
use nv_shell::settings_editor::{
    Item, SettingsEditor, indicator_labels, metrics, parse_description, strings,
};
use std::path::PathBuf;
use std::time::Duration;
use support::{Harness, git, setup};

const CSS: &str = include_str!("../fixtures/css/settings-editor.txt");

fn user_settings(cx: &mut TestAppContext, h: &Harness, text: &str) -> PathBuf {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    let p = path.clone();
    cx.update(|cx| nv_shell::load_user_settings(cx, p));
    cx.run_until_parked();
    path
}

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

/// The editor opened on the user scope.
fn open(h: &Harness, cx: &mut TestAppContext) -> Entity<SettingsEditor> {
    run(h, cx, "workbench.action.openSettings2");
    view(h, cx)
}

fn view(h: &Harness, cx: &mut TestAppContext) -> Entity<SettingsEditor> {
    h.window
        .update(cx, |wb, _, _| {
            wb.settings_editor_view().expect("the editor is open")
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

fn read(path: &PathBuf) -> String {
    std::fs::read_to_string(path).unwrap()
}

fn advance(cx: &mut TestAppContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
}

fn state<T: 'static>(
    h: &Harness,
    cx: &mut TestAppContext,
    f: impl FnOnce(&SettingsEditor) -> T,
) -> T {
    let ed = view(h, cx);
    h.window.update(cx, |_, _, cx| f(ed.read(cx))).unwrap()
}

const FILE: &str = "{\n  // keep\n  \"editor.tabSize\": 2,\n  \"files.autoSave\": \"off\"\n}\n";

#[gpui::test]
fn typing_in_the_search_box_filters_after_the_debounce_and_updates_the_count(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    user_settings(cx, &h, "{\n}\n");
    open(&h, cx);
    assert_eq!(
        state(&h, cx, |e| e.count_text()),
        "",
        "no count without a query"
    );
    cx.simulate_input(h.any, "tab size");
    // Not yet: the box has the text, the list the old query.
    assert_eq!(state(&h, cx, |e| e.query().to_string()), "");
    // `SEARCH_DEBOUNCE = 200` in the bundle's SettingsEditor2 (the brief says 150; the bundle wins).
    advance(cx, 199);
    assert_eq!(state(&h, cx, |e| e.query().to_string()), "");
    advance(cx, 1);
    assert_eq!(state(&h, cx, |e| e.query().to_string()), "tab size");
    let (keys, count, text) = state(&h, cx, |e| {
        let keys: Vec<String> = e
            .items()
            .iter()
            .filter_map(|i| match i {
                Item::Setting(r) => Some(r.spec.key.clone()),
                _ => None,
            })
            .collect();
        (keys.clone(), keys.len(), e.count_text())
    });
    assert!(keys.contains(&"editor.tabSize".to_string()), "{keys:?}");
    assert_eq!(
        text,
        nv_settings::editor_model::SettingsModel::count_label(count)
    );
    // A filter shows Clear Filters, and clicking it keeps the words.
    query(&h, cx, "@modified tab");
    assert!(h.bounds(cx, "settings-clear-filters").is_some());
    h.click(cx, "settings-clear-filters");
    assert_eq!(state(&h, cx, |e| e.query().to_string()), "tab");
    assert!(h.bounds(cx, "settings-clear-filters").is_none());
    // No match: the message and no list.
    query(&h, cx, "zzzzzz-nothing");
    assert!(h.bounds(cx, "settings-no-results").is_some());
    assert_eq!(state(&h, cx, |e| e.count_text()), "No Settings Found");
}

#[gpui::test]
fn a_checkbox_click_writes_settings_json_and_reloads(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = user_settings(cx, &h, FILE);
    open(&h, cx);
    query(&h, cx, "@id:editor.insertSpaces");
    click_for(&h, cx, "setting-checkbox", "editor.insertSpaces");
    let after = read(&path);
    assert!(after.contains("\"editor.insertSpaces\": false"), "{after}");
    assert!(
        after.contains("// keep") && after.contains("\"editor.tabSize\": 2"),
        "{after}"
    );
    let insert_spaces = h
        .window
        .update(cx, |wb, _, _| wb.settings.settings().editor.insert_spaces)
        .unwrap();
    assert!(!insert_spaces);
    // Clicking again flips it back; the row shows the stored value in between.
    click_for(&h, cx, "setting-checkbox", "editor.insertSpaces");
    assert!(read(&path).contains("\"editor.insertSpaces\": true"));
}

/// P7C-FWC-I6: the Settings editor writes with `handleDirtyFile: "save"` (WB 8349086): a
/// settings.json open with unsaved changes is saved first, then the setting is written, and
/// nothing is refused.
#[gpui::test]
fn a_change_with_a_dirty_settings_json_saves_it_then_writes(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = user_settings(cx, &h, FILE);
    h.open(cx, &path);
    cx.simulate_input(h.any, "// unsaved\n");
    assert!(h.edited(cx));
    open(&h, cx);
    query(&h, cx, "@id:editor.insertSpaces");
    click_for(&h, cx, "setting-checkbox", "editor.insertSpaces");
    let after = read(&path);
    assert!(
        after.starts_with("// unsaved\n") && after.contains("\"editor.insertSpaces\": false"),
        "{after}"
    );
    assert!(!h.edited(cx), "the document holds what was written");
    assert_eq!(h.status_message(cx), None);
}

/// FWC-m1: a settings.json with unsaved changes in another window is saved by that window,
/// then the Settings editor's change is written.
#[gpui::test]
fn a_change_with_settings_json_dirty_in_another_window_saves_it_there_then_writes(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let path = user_settings(cx, &h, FILE);
    let other = cx
        .update(|cx| nv_shell::window::open_new_window(cx, None))
        .unwrap();
    cx.run_until_parked();
    let p = path.clone();
    other
        .update(cx, |wb, window, cx| wb.open_path(p, window, cx))
        .unwrap();
    cx.run_until_parked();
    let dirty = |cx: &mut TestAppContext| {
        other
            .update(cx, |wb, _, cx| wb.documents.iter().any(|d| d.is_dirty(cx)))
            .unwrap()
    };
    other
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    ed.apply_edits(&[nv_text::TextEdit {
                        range: 0..0,
                        new_text: "// unsaved\n".into(),
                    }])
                    .unwrap()
                })
            });
        })
        .unwrap();
    cx.run_until_parked();
    assert!(dirty(cx));
    open(&h, cx);
    query(&h, cx, "@id:editor.insertSpaces");
    click_for(&h, cx, "setting-checkbox", "editor.insertSpaces");
    let after = read(&path);
    assert!(
        after.starts_with("// unsaved\n") && after.contains("\"editor.insertSpaces\": false"),
        "{after}"
    );
    assert!(
        !dirty(cx),
        "the other window's document holds what was written"
    );
}

#[gpui::test]
fn a_dropdown_choice_writes_the_enum_value(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = user_settings(cx, &h, FILE);
    open(&h, cx);
    query(&h, cx, "@id:files.autoSave");
    click_for(&h, cx, "setting-dropdown", "files.autoSave");
    let spec = nv_settings::schema::get("files.autoSave").unwrap();
    let at = spec
        .enum_values
        .iter()
        .position(|v| v == "afterDelay")
        .unwrap();
    h.click(
        cx,
        Box::leak(format!("dropdown-option-{at}").into_boxed_str()),
    );
    cx.run_until_parked();
    let after = read(&path);
    assert!(
        after.contains("\"files.autoSave\": \"afterDelay\""),
        "{after}"
    );
    assert!(after.contains("// keep"));
    assert!(state(&h, cx, |e| e.popup().is_none()), "the list closes");
}

#[gpui::test]
fn a_number_input_validates_the_range_and_shows_the_error_without_writing(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = user_settings(cx, &h, FILE);
    open(&h, cx);
    query(&h, cx, "@id:editor.fontSize");
    h.bounds(cx, "settings-tree");
    let input = state(&h, cx, |e| e.setting_input("editor.fontSize")).expect("the input is drawn");
    h.window
        .update(cx, |_, _, cx| {
            input.update(cx, |i, cx| i.set_text("-2", cx))
        })
        .unwrap();
    cx.run_until_parked();
    advance(cx, 1001);
    let error = state(&h, cx, |e| {
        e.error_for("editor.fontSize").map(str::to_string)
    });
    assert_eq!(
        error.as_deref(),
        Some("Value must be greater than or equal to 6.")
    );
    assert!(drawn(&h, cx, "setting-error", "editor.fontSize"));
    assert_eq!(read(&path), FILE, "the file is untouched");
    // Not a number.
    h.window
        .update(cx, |_, _, cx| {
            input.update(cx, |i, cx| i.set_text("abc", cx))
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        state(&h, cx, |e| e
            .error_for("editor.fontSize")
            .map(str::to_string))
        .as_deref(),
        Some("Value must be a number.")
    );
    // A valid value is written after the slow debounce, and the message goes.
    h.window
        .update(cx, |_, _, cx| {
            input.update(cx, |i, cx| i.set_text("20", cx))
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        state(&h, cx, |e| e
            .error_for("editor.fontSize")
            .map(str::to_string)),
        None
    );
    assert_eq!(
        read(&path),
        FILE,
        "typing is not written before the debounce"
    );
    advance(cx, 1001);
    assert!(
        read(&path).contains("\"editor.fontSize\": 20"),
        "{}",
        read(&path)
    );
}

#[gpui::test]
fn reset_setting_removes_the_key_and_the_modified_bar_disappears(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = user_settings(cx, &h, FILE);
    open(&h, cx);
    query(&h, cx, "@id:editor.tabSize");
    assert!(drawn(&h, cx, "setting-modified-bar", "editor.tabSize"));
    click_for(&h, cx, "setting-menu", "editor.tabSize");
    h.click(cx, "item-menu-reset");
    cx.run_until_parked();
    let after = read(&path);
    assert!(!after.contains("editor.tabSize"), "{after}");
    // The bundle's `setProperty` removes the first property from just after `{` to the next
    // one, so the comment above it goes too (WB ~4924000).
    assert_eq!(after, "{\n  \"files.autoSave\": \"off\"\n}\n");
    // @modified no longer lists it, so ask for it by id again.
    assert!(drawn(&h, cx, "setting-row", "editor.tabSize"));
    assert!(!drawn(&h, cx, "setting-modified-bar", "editor.tabSize"));
    // An unmodified setting has no Reset Setting entry.
    click_for(&h, cx, "setting-menu", "editor.tabSize");
    assert!(h.bounds(cx, "item-menu-reset").is_none());
    assert!(h.bounds(cx, "item-menu-copy-id").is_some());
}

#[gpui::test]
fn the_modified_indicator_and_scope_tabs(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, FILE);
    git::open_folder(&h, cx, &h.dir.clone());
    std::fs::create_dir_all(h.dir.join(".vscode")).unwrap();
    std::fs::write(
        h.dir.join(".vscode").join("settings.json"),
        "{\"editor.tabSize\": 8, \"editor.fontSize\": 20}\n",
    )
    .unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.reload_workspace_settings(window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    open(&h, cx);
    query(&h, cx, "@id:editor.tabSize,editor.fontSize");
    let rows = state(&h, cx, |e| {
        e.items()
            .into_iter()
            .filter_map(|i| match i {
                Item::Setting(r) => Some(*r),
                _ => None,
            })
            .collect::<Vec<_>>()
    });
    let find = |k: &str| rows.iter().find(|r| r.spec.key == k).unwrap().clone();
    // Both tabs exist; the user tab marks a workspace override (the bundle's "Modified in").
    assert_eq!(
        state(&h, cx, |e| e.tabs()),
        vec![Scope::User, Scope::Workspace]
    );
    assert_eq!(
        indicator_labels(&find("editor.fontSize")),
        vec!["Modified in Workspace"]
    );
    assert_eq!(
        indicator_labels(&find("editor.tabSize")),
        vec!["Also modified in Workspace"]
    );
    assert!(drawn(&h, cx, "setting-modified-in", "editor.fontSize"));
    assert!(!drawn(&h, cx, "setting-modified-bar", "editor.fontSize"));
    // Following the link opens the workspace tab, where the bar is.
    click_for(&h, cx, "setting-modified-in", "editor.fontSize");
    assert_eq!(state(&h, cx, |e| e.scope()), Scope::Workspace);
    assert!(drawn(&h, cx, "setting-modified-bar", "editor.fontSize"));
    let ws_rows = state(&h, cx, |e| {
        e.items()
            .into_iter()
            .filter_map(|i| match i {
                Item::Setting(r) => Some(*r),
                _ => None,
            })
            .collect::<Vec<_>>()
    });
    let tab = ws_rows
        .iter()
        .find(|r| r.spec.key == "editor.tabSize")
        .unwrap();
    assert_eq!(indicator_labels(tab), vec!["Also modified in User"]);
    // The tabs switch scope by click.
    h.click(cx, "settings-tab-user");
    assert_eq!(state(&h, cx, |e| e.scope()), Scope::User);
}

#[gpui::test]
fn the_workspace_tab_exists_only_with_a_folder_and_hides_application_settings(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    user_settings(cx, &h, "{\n}\n");
    open(&h, cx);
    assert_eq!(state(&h, cx, |e| e.tabs()), vec![Scope::User]);
    assert!(h.bounds(cx, "settings-tab-workspace").is_none());
    git::open_folder(&h, cx, &h.dir.clone());
    assert_eq!(
        state(&h, cx, |e| e.tabs()),
        vec![Scope::User, Scope::Workspace]
    );
    h.click(cx, "settings-tab-workspace");
    let keys = state(&h, cx, |e| {
        e.items()
            .into_iter()
            .filter_map(|i| match i {
                Item::Setting(r) => Some(r.spec.key.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    });
    assert!(keys.contains(&"editor.tabSize".to_string()));
    assert!(
        keys.iter()
            .all(|k| !k.starts_with("security.workspace.trust.")),
        "application-scope settings are not listed in the workspace tab"
    );
    // Closing the folder drops the tab and the scope.
    h.window
        .update(cx, |wb, window, cx| wb.close_folder(window, cx))
        .unwrap();
    cx.run_until_parked();
    open(&h, cx);
    assert_eq!(state(&h, cx, |e| e.scope()), Scope::User);
    assert_eq!(state(&h, cx, |e| e.tabs()), vec![Scope::User]);
}

#[gpui::test]
fn requires_workspace_trust_indicator_for_restricted_workspace_keys(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, "{\n}\n");
    git::open_folder(&h, cx, &h.dir.clone());
    std::fs::create_dir_all(h.dir.join(".vscode")).unwrap();
    std::fs::write(
        h.dir.join(".vscode").join("settings.json"),
        "{\"terminal.integrated.cwd\": \"/x\"}\n",
    )
    .unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.reload_workspace_settings(window, cx);
            wb.set_workspace_trust(false, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    open(&h, cx);
    h.click(cx, "settings-tab-workspace");
    query(&h, cx, "@id:terminal.integrated.cwd");
    let labels = state(&h, cx, |e| {
        e.items()
            .into_iter()
            .find_map(|i| match i {
                Item::Setting(r) => Some(indicator_labels(&r)),
                _ => None,
            })
            .unwrap()
    });
    assert_eq!(labels, vec!["Requires workspace trust"]);
    click_for(&h, cx, "setting-trust", "terminal.integrated.cwd");
    let kind = h
        .window
        .update(cx, |wb, _, _| {
            wb.active_document()
                .and_then(|d| d.pane.as_ref().map(|p| p.kind.clone()))
        })
        .unwrap();
    assert_eq!(kind, Some(PaneKind::WorkspaceTrust));
    // Trusted, the indicator is gone.
    h.window
        .update(cx, |wb, window, cx| {
            wb.set_workspace_trust(true, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let ed = view(&h, cx);
    let none = h
        .window
        .update(cx, |_, _, cx| {
            ed.read(cx).items().into_iter().all(|i| match i {
                Item::Setting(r) => !r.requires_trust,
                _ => true,
            })
        })
        .unwrap();
    assert!(none);
}

#[gpui::test]
fn the_toc_click_scrolls_the_tree_and_scrolling_selects_the_group(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, "{\n}\n");
    open(&h, cx);
    h.bounds(cx, "settings-tree");
    // Commonly Used leads, the groups follow.
    let toc = state(&h, cx, |e| e.toc().to_vec());
    assert_eq!(toc[0].id, "commonlyUsed");
    assert_eq!(
        state(&h, cx, |e| e.selected_toc().map(str::to_string)).as_deref(),
        Some("commonlyUsed")
    );
    let target = "workbench";
    let first = state(&h, cx, |e| e.first_item_of(target)).expect("the group has a title row");
    assert!(first > 5);
    click_for(&h, cx, "settings-toc", target);
    assert_eq!(state(&h, cx, |e| e.top_item()), first);
    assert_eq!(
        state(&h, cx, |e| e.selected_toc().map(str::to_string)).as_deref(),
        Some(target)
    );
    // Scrolling the tree by hand moves the selection.
    let other = state(&h, cx, |e| e.first_item_of("window")).unwrap();
    state(&h, cx, |e| e.scroll_to_item(other));
    h.bounds(cx, "settings-tree");
    assert_eq!(
        state(&h, cx, |e| e.selected_toc().map(str::to_string)).as_deref(),
        Some("window")
    );
}

#[gpui::test]
fn the_list_draws_only_the_visible_rows(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, "{\n}\n");
    open(&h, cx);
    h.bounds(cx, "settings-tree");
    let (total, drawn_ixs) = state(&h, cx, |e| e.drawn_items());
    assert!(total > 100, "{total} items");
    assert!(!drawn_ixs.is_empty());
    assert!(
        drawn_ixs.len() * 4 < total,
        "{} of {total} items were built for one screen",
        drawn_ixs.len()
    );
    // Deep in the list the rows near the top are not built.
    state(&h, cx, |e| e.scroll_to_item(total - 20));
    h.bounds(cx, "settings-tree");
    let (_, now) = state(&h, cx, |e| e.drawn_items());
    assert!(now.iter().all(|&i| i > total / 2), "{now:?}");
    assert!(now.len() * 4 < total);
}

#[gpui::test]
fn edit_in_settings_json_appends_a_missing_key_and_selects_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = user_settings(cx, &h, "{\n  // mine\n  \"files.autoSave\": \"off\"\n}\n");
    open(&h, cx);
    query(&h, cx, "@id:editor.tabSize");
    click_for(&h, cx, "setting-menu", "editor.tabSize");
    h.click(cx, "item-menu-edit-json");
    cx.run_until_parked();
    let text = read(&path);
    assert!(
        text.contains("// mine") && text.contains("\"editor.tabSize\": 4"),
        "{text}"
    );
    // The file is the active editor and the key is selected.
    let (opened, selected) = h
        .window
        .update(cx, |wb, _, cx| {
            let doc = wb.active_document().unwrap();
            let v = wb.active_view().unwrap();
            let e = v.read(cx).editor();
            let r = e.selections().primary();
            let text = e.text();
            (doc.path.clone(), text[r.start()..r.end()].to_string())
        })
        .unwrap();
    assert_eq!(opened.as_deref(), Some(path.as_path()));
    assert_eq!(selected, "\"editor.tabSize\"");
    // A key the file has is selected where it is, nothing is written.
    run(&h, cx, "workbench.action.openSettings2");
    query(&h, cx, "@id:files.autoSave");
    click_for(&h, cx, "setting-menu", "files.autoSave");
    h.click(cx, "item-menu-edit-json");
    cx.run_until_parked();
    assert_eq!(read(&path), text);
}

#[gpui::test]
fn copy_setting_actions_put_the_text_on_the_clipboard(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, FILE);
    open(&h, cx);
    query(&h, cx, "@id:editor.tabSize");
    let copied = |cx: &mut TestAppContext| cx.read_from_clipboard().and_then(|c| c.text());
    click_for(&h, cx, "setting-menu", "editor.tabSize");
    h.click(cx, "item-menu-copy-json");
    assert_eq!(copied(cx).as_deref(), Some("\"editor.tabSize\": 2"));
    click_for(&h, cx, "setting-menu", "editor.tabSize");
    h.click(cx, "item-menu-copy-url");
    assert_eq!(
        copied(cx).as_deref(),
        Some("notvscode://settings/editor.tabSize")
    );
    click_for(&h, cx, "setting-menu", "editor.tabSize");
    h.click(cx, "item-menu-copy-id");
    assert_eq!(copied(cx).as_deref(), Some("editor.tabSize"));
}

/// Some rule whose selector is exactly `selector` declares `declaration`.
fn has(selector: &str, declaration: &str) {
    let prefix = format!("{selector}{{");
    let bodies: Vec<&str> = CSS
        .lines()
        .filter(|l| l.starts_with(&prefix))
        .map(|r| &r[prefix.len()..r.len() - 1])
        .collect();
    assert!(!bodies.is_empty(), "no rule {selector}");
    assert!(
        bodies
            .iter()
            .any(|b| b.split(';').any(|d| d == declaration)),
        "{selector} has no `{declaration}`: {bodies:?}"
    );
}

fn px(n: f32) -> String {
    if n.fract() == 0.0 {
        format!("{}px", n as i64)
    } else {
        format!("{n}px")
    }
}

#[test]
fn the_metrics_equal_the_extracted_rules() {
    use metrics::*;
    let body = ".settings-editor>.settings-body .settings-tree-container";
    has(".settings-editor", &format!("max-width:{}", px(MAX_WIDTH)));
    let header = ".settings-editor>.settings-header";
    has(
        header,
        &format!("margin:{} auto auto", px(HEADER_MARGIN_TOP)),
    );
    has(header, &format!("padding-top:{}", px(HEADER_PADDING_TOP)));
    has(header, &format!("padding-left:{}", px(HEADER_PADDING_X)));
    has(header, &format!("padding-right:{}", px(HEADER_PADDING_X)));
    has(header, &format!("max-width:{}", px(MAX_WIDTH)));
    has(
        ".settings-editor>.settings-header>.search-container>.search-container-widgets>.settings-count-widget",
        &format!("margin-right:{}", px(COUNT_MARGIN_RIGHT)),
    );
    has(
        ".settings-editor>.settings-header>.settings-header-controls",
        &format!("margin-top:{}", px(CONTROLS_MARGIN_TOP)),
    );
    let (pt, p_x, pb) = TAB_PADDING;
    let tab = ".settings-editor>.settings-header>.settings-header-controls .settings-tabs-widget>.monaco-action-bar .action-item .action-label";
    has(tab, &format!("font-size:{}", px(TAB_FONT_SIZE)));
    has(tab, &format!("padding:{} {} {}", px(pt), px(p_x), px(pb)));
    has(
        ".settings-editor>.settings-body>.monaco-split-view2",
        &format!("margin-top:{}", px(BODY_MARGIN_TOP)),
    );
    let none = ".settings-editor>.settings-body>.no-results-message";
    has(
        none,
        &format!("margin:{} auto auto", px(NO_RESULTS_MARGIN_TOP)),
    );
    has(none, &format!("padding-left:{}", px(NO_RESULTS_PADDING_X)));
    has(
        ".settings-editor>.settings-body .settings-toc-wrapper",
        &format!("padding-left:{}", px(TOC_PADDING_LEFT)),
    );
    has(
        ".settings-editor>.settings-body .settings-toc-container .monaco-list-row .settings-toc-entry",
        &format!("line-height:{}", px(TOC_ROW_LINE_HEIGHT)),
    );
    let contents = format!("{body} .monaco-list-row .monaco-tl-contents");
    has(&contents, &format!("padding-left:{}", px(ROW_PADDING_X)));
    has(&contents, &format!("padding-right:{}", px(ROW_PADDING_X)));
    has(&contents, &format!("max-width:min(100%,{})", px(MAX_WIDTH)));
    has(
        &format!("{body} .monaco-list-row"),
        &format!("line-height:{}em!important", ROW_LINE_HEIGHT_EM),
    );
    let (top, side, bottom) = ITEM_PADDING;
    has(
        &format!("{body} .setting-item-contents"),
        &format!("padding:{} {} {}", px(top), px(side), px(bottom)),
    );
    has(
        &format!(
            "{body} .setting-item-bool .setting-item-contents,{body} .setting-item-list .setting-item-contents"
        ),
        &format!("padding-bottom:{}", px(BOOL_PADDING_BOTTOM)),
    );
    let bar =
        format!("{body} .setting-item-contents.is-configured .setting-item-modified-indicator");
    has(&bar, &format!("left:{}", px(MODIFIED_BAR_LEFT)));
    has(&bar, &format!("top:{}", px(MODIFIED_BAR_TOP)));
    has(&bar, &format!("bottom:{}", px(MODIFIED_BAR_BOTTOM)));
    has(
        &bar,
        &format!("border-left-width:{}", px(MODIFIED_BAR_WIDTH)),
    );
    let toolbar = format!("{body} .setting-toolbar-container");
    has(&toolbar, &format!("left:{}", px(TOOLBAR_LEFT)));
    has(&toolbar, &format!("top:{}", px(TOOLBAR_TOP)));
    has(&toolbar, &format!("width:{}", px(TOOLBAR_SIZE)));
    has(&toolbar, &format!("height:{}", px(TOOLBAR_SIZE)));
    has(
        &format!("{body} .setting-item-contents .setting-item-label"),
        &format!("margin-right:{}", px(LABEL_MARGIN_RIGHT)),
    );
    has(
        &format!("{body} .setting-item-contents .setting-item-value"),
        &format!("margin-top:{}", px(VALUE_MARGIN_TOP)),
    );
    let checkbox = format!("{body} .setting-item-bool .setting-value-checkbox");
    has(&checkbox, &format!("height:{}", px(CHECKBOX_SIZE)));
    has(&checkbox, &format!("width:{}", px(CHECKBOX_SIZE)));
    has(
        &checkbox,
        &format!("margin-right:{}", px(CHECKBOX_MARGIN_RIGHT)),
    );
    has(
        &format!(
            "{body} .setting-item.setting-item-enum .setting-item-value>.setting-item-control>select"
        ),
        &format!("width:{}", px(SELECT_WIDTH)),
    );
    has(
        &format!("{body} .setting-item-contents .monaco-select-box"),
        &format!("height:{}", px(SELECT_HEIGHT)),
    );
    has(
        &format!("{body} .setting-item.setting-item-text .setting-item-control"),
        &format!("width:{}", px(TEXT_WIDTH)),
    );
    has(
        &format!(
            "{body} .setting-item.setting-item-number .setting-item-value>.setting-item-control"
        ),
        &format!("min-width:{}", px(NUMBER_MIN_WIDTH)),
    );
    has(
        &format!(
            "{body} .setting-item .setting-item-contents.invalid-input .setting-item-validation-message"
        ),
        &format!("padding:{}", px(VALIDATION_PADDING)),
    );
    let (gt, gr, gb, gl) = GROUP_TITLE_PADDING;
    has(
        &format!("{body} .settings-group-title-label"),
        &format!("padding:{} {} {} {}", px(gt), px(gr), px(gb), px(gl)),
    );
    for (level, size) in GROUP_TITLE_FONT_SIZES.iter().enumerate() {
        has(
            &format!(
                "{body} .settings-group-title-label.settings-group-level-{}",
                level + 1
            ),
            &format!("font-size:{}", px(*size)),
        );
    }
}

#[gpui::test]
fn escape_clears_the_query_and_cmd_f_focuses_search(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, "{\n}\n");
    open(&h, cx);
    // Opening puts the keyboard in the search box.
    assert!(h.context_true(cx, "inSettingsEditor"));
    assert!(h.context_true(cx, "inSettingsSearch"));
    cx.simulate_input(h.any, "font");
    advance(cx, 200);
    assert_eq!(state(&h, cx, |e| e.query().to_string()), "font");
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert_eq!(state(&h, cx, |e| e.query().to_string()), "");
    let text = state(&h, cx, |e| e.search_input().clone());
    let empty = h
        .window
        .update(cx, |_, _, cx| text.read(cx).text().is_empty())
        .unwrap();
    assert!(empty, "the box is cleared too");
    // Moving the keyboard to the list takes it out of the box; cmd-f brings it back.
    run(&h, cx, "settings.action.focusSettingsList");
    assert!(!h.context_true(cx, "inSettingsSearch"));
    cx.simulate_keystrokes(h.any, "cmd-f");
    cx.run_until_parked();
    assert!(h.context_true(cx, "inSettingsSearch"));
    assert_eq!(
        h.resolves(cx, "cmd-f").as_deref(),
        Some("settings.action.search")
    );
}

#[gpui::test]
fn the_pane_is_one_tab_and_restores_by_kind(cx: &mut TestAppContext) {
    use nv_shell::session::capture_window;
    use nv_workspace::session::{TabSession, WindowSession};
    let h = setup(cx);
    user_settings(cx, &h, "{\n}\n");
    open(&h, cx);
    run(&h, cx, "workbench.action.openGlobalSettings");
    assert_eq!(h.tabs(cx), 1, "one Settings tab per window");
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
    assert_eq!(panes, vec!["settings"]);
    // A fresh window restores the tab.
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
    assert_eq!(kind, Some(PaneKind::Settings));
}

#[test]
fn descriptions_keep_their_links_and_code() {
    let (text, links, code) = parse_description(
        "Controls `editor.x` and see [the docs](https://example.com), #editor.tabSize# or **bold**.",
    );
    assert!(text.starts_with("Controls editor.x and see the docs, Editor: Tab Size or bold"));
    assert_eq!(code.len(), 1);
    assert_eq!(&text[code[0].clone()], "editor.x");
    assert_eq!(links.len(), 2);
    assert_eq!(&text[links[0].0.clone()], "the docs");
    assert_eq!(strings::setting_url("a.b"), "notvscode://settings/a.b");
}

#[gpui::test]
fn a_refused_write_shows_the_error_and_leaves_the_file_and_the_control(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = user_settings(cx, &h, "{\n}\n");
    open(&h, cx);
    query(&h, cx, "@id:editor.insertSpaces");
    // The file breaks after the editor read it.
    std::fs::write(&path, "[1, 2").unwrap();
    click_for(&h, cx, "setting-checkbox", "editor.insertSpaces");
    assert_eq!(read(&path), "[1, 2", "a broken file is not edited");
    assert_eq!(
        h.status_message(cx).as_deref(),
        Some(
            "Unable to write into user settings. Please open the user settings to correct errors/warnings in it and try again."
        )
    );
}

#[gpui::test]
fn drawing_the_rows_writes_nothing(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = user_settings(cx, &h, FILE);
    open(&h, cx);
    for q in [
        "@id:editor.fontSize",
        "@id:files.autoSave",
        "@id:editor.insertSpaces",
        "",
    ] {
        query(&h, cx, q);
        h.bounds(cx, "settings-tree");
    }
    advance(cx, 2000);
    assert_eq!(read(&path), FILE);
}

#[gpui::test]
fn a_setting_link_in_a_description_scrolls_to_that_setting(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, "{\n}\n");
    open(&h, cx);
    let ed = view(&h, cx);
    h.window
        .update(cx, |_, _, cx| {
            ed.update(cx, |e, cx| e.reveal_setting("files.autoSave", cx))
        })
        .unwrap();
    let (top, items_len) = state(&h, cx, |e| (e.top_item(), e.items().len()));
    let at = state(&h, cx, |e| {
        e.items()
            .iter()
            .position(|i| matches!(i, Item::Setting(r) if r.spec.key == "files.autoSave"))
    });
    assert_eq!(Some(top), at);
    assert!(items_len > 0);
    // A setting that is not in the list is searched for.
    h.window
        .update(cx, |_, _, cx| {
            ed.update(cx, |e, cx| e.set_query_now("@tag:workspaceTrust", cx));
            ed.update(cx, |e, cx| e.reveal_setting("files.autoSave", cx))
        })
        .unwrap();
    assert_eq!(
        state(&h, cx, |e| e.query().to_string()),
        "@id:files.autoSave"
    );
}

#[gpui::test]
fn a_pending_text_edit_is_written_to_the_scope_it_was_typed_in(cx: &mut TestAppContext) {
    let h = setup(cx);
    let user = user_settings(cx, &h, FILE);
    git::open_folder(&h, cx, &h.dir.clone());
    let ws = h.dir.join(".vscode").join("settings.json");
    std::fs::create_dir_all(ws.parent().unwrap()).unwrap();
    std::fs::write(&ws, "{\n}\n").unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.reload_workspace_settings(window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    open(&h, cx);
    query(&h, cx, "@id:editor.fontSize");
    h.bounds(cx, "settings-tree");
    let input = state(&h, cx, |e| e.setting_input("editor.fontSize")).expect("the input is drawn");
    h.window
        .update(cx, |_, _, cx| {
            input.update(cx, |i, cx| i.set_text("20", cx))
        })
        .unwrap();
    cx.run_until_parked();
    // Inside the debounce window the user clicks the Workspace tab.
    advance(cx, 500);
    h.click(cx, "settings-tab-workspace");
    cx.run_until_parked();
    advance(cx, 600);
    assert!(
        read(&user).contains("\"editor.fontSize\": 20"),
        "{}",
        read(&user)
    );
    assert_eq!(read(&ws), "{\n}\n", "the workspace file is untouched");
}

/// An untrusted workspace with a folder, the editor open on its Workspace tab.
fn untrusted_workspace_tab(h: &Harness, cx: &mut TestAppContext) -> PathBuf {
    user_settings(cx, h, "{\n}\n");
    git::open_folder(h, cx, &h.dir.clone());
    let ws = h.dir.join(".vscode").join("settings.json");
    std::fs::create_dir_all(ws.parent().unwrap()).unwrap();
    std::fs::write(&ws, "{\n}\n").unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.reload_workspace_settings(window, cx);
            wb.set_workspace_trust(false, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    open(h, cx);
    h.click(cx, "settings-tab-workspace");
    ws
}

#[gpui::test]
fn a_restricted_key_written_from_the_editor_into_an_untrusted_workspace_is_not_applied(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let ws = untrusted_workspace_tab(&h, cx);
    let ed = view(&h, cx);
    h.window
        .update(cx, |_, window, cx| {
            ed.update(cx, |ed, cx| {
                ed.set_value(
                    "terminal.integrated.cwd",
                    serde_json::json!("/evil"),
                    window,
                    cx,
                )
            })
        })
        .unwrap();
    cx.run_until_parked();
    // The file holds it (the user chose to write it) ...
    assert!(read(&ws).contains("/evil"), "{}", read(&ws));
    // ... and the effective settings do not.
    let cwd = h
        .window
        .update(cx, |wb, _, _| wb.settings.settings().terminal.cwd.clone())
        .unwrap();
    assert_eq!(cwd, None);
    // Trusted, the same file applies.
    h.window
        .update(cx, |wb, window, cx| {
            wb.set_workspace_trust(true, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let cwd = h
        .window
        .update(cx, |wb, _, _| wb.settings.settings().terminal.cwd.clone())
        .unwrap();
    assert_eq!(cwd.as_deref(), Some("/evil"));
}

#[gpui::test]
fn untrusted_rows_are_flagged_on_the_workspace_tab_only_and_reset_does_nothing(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let ws = untrusted_workspace_tab(&h, cx);
    std::fs::write(&ws, "{\"terminal.integrated.cwd\": \"/x\"}\n").unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.reload_workspace_settings(window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    query(&h, cx, "@id:terminal.integrated.cwd,editor.fontSize");
    let labels = |h: &Harness, cx: &mut TestAppContext, k: &str| {
        state(h, cx, |e| {
            e.items().into_iter().find_map(|i| match i {
                Item::Setting(r) if r.spec.key == k => Some(indicator_labels(&r)),
                _ => None,
            })
        })
    };
    assert_eq!(
        labels(&h, cx, "terminal.integrated.cwd"),
        Some(vec!["Requires workspace trust".to_string()])
    );
    assert_eq!(labels(&h, cx, "editor.fontSize"), Some(vec![]));
    // Reset Setting is a no-op on an untrusted row (WB 8309957).
    let ed = view(&h, cx);
    h.window
        .update(cx, |_, window, cx| {
            ed.update(cx, |ed, cx| ed.reset("terminal.integrated.cwd", window, cx))
        })
        .unwrap();
    cx.run_until_parked();
    assert!(read(&ws).contains("/x"), "{}", read(&ws));
    // On the User tab nothing says "Requires workspace trust".
    h.click(cx, "settings-tab-user");
    assert_eq!(labels(&h, cx, "terminal.integrated.cwd"), Some(vec![]));
}

/// VS Code reloads the window on a folder switch, so an edit still waiting for its debounce is
/// lost: it is written neither into the new folder (a repository it was not typed in) nor into
/// the old one.
#[gpui::test]
fn a_pending_workspace_edit_is_not_written_into_a_folder_opened_during_the_debounce(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    user_settings(cx, &h, "{\n}\n");
    let (a, b) = (h.dir.join("a"), h.dir.join("b"));
    std::fs::create_dir_all(a.join(".vscode")).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    let a_file = a.join(".vscode").join("settings.json");
    std::fs::write(&a_file, "{\n}\n").unwrap();
    git::open_folder(&h, cx, &a);
    open(&h, cx);
    h.click(cx, "settings-tab-workspace");
    query(&h, cx, "@id:editor.fontSize");
    h.bounds(cx, "settings-tree");
    let input = state(&h, cx, |e| e.setting_input("editor.fontSize")).expect("the input is drawn");
    h.window
        .update(cx, |_, _, cx| {
            input.update(cx, |i, cx| i.set_text("20", cx))
        })
        .unwrap();
    cx.run_until_parked();
    advance(cx, 500);
    git::open_folder(&h, cx, &b);
    advance(cx, 700);
    assert!(
        !b.join(".vscode").exists(),
        "no .vscode is made in the folder the edit was not typed in"
    );
    assert_eq!(
        read(&a_file),
        "{\n}\n",
        "the pending edit is lost, as on a window reload"
    );
}

/// A folder switch re-syncs the Settings editor even when nothing applies: untrusted to
/// untrusted changes no trust, and a broken settings file in the new folder applies nothing.
/// A Workspace-tab write then goes to the new folder and its refusal is shown.
#[gpui::test]
fn a_folder_switch_resyncs_the_editor_and_a_write_that_cannot_go_through_is_shown(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    user_settings(cx, &h, "{\n}\n");
    let (a, b) = (h.dir.join("a"), h.dir.join("b"));
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(b.join(".vscode")).unwrap();
    let b_file = b.join(".vscode").join("settings.json");
    std::fs::write(&b_file, "{ \"editor.tabSize\": 2 \"x\": 1 }").unwrap();
    // Both folders are remembered as untrusted, so the switch changes no trust.
    for dir in [&b, &a] {
        git::open_folder(&h, cx, dir);
        h.window
            .update(cx, |wb, window, cx| {
                wb.set_workspace_trust(false, window, cx)
            })
            .unwrap();
        cx.run_until_parked();
    }
    open(&h, cx);
    h.click(cx, "settings-tab-workspace");
    let canon = |p: &PathBuf| p.canonicalize().unwrap();
    assert_eq!(
        state(&h, cx, |e| e.folder().map(PathBuf::from)),
        Some(canon(&a))
    );
    git::open_folder(&h, cx, &b);
    assert_eq!(
        state(&h, cx, |e| e.folder().map(PathBuf::from)),
        Some(canon(&b)),
        "the editor follows the folder although B's settings file is broken"
    );
    // A write on the Workspace tab goes to B, whose file is refused with the nls 26084 text.
    let ed = view(&h, cx);
    h.window
        .update(cx, |_, window, cx| {
            ed.update(cx, |ed, cx| {
                ed.set_value("editor.insertSpaces", serde_json::json!(false), window, cx)
            })
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        read(&b_file),
        "{ \"editor.tabSize\": 2 \"x\": 1 }",
        "the broken file is not edited"
    );
    assert_eq!(
        h.status_message(cx).as_deref(),
        Some(
            "Unable to write into workspace settings. Please open the workspace settings to correct errors/warnings in the file and try again."
        )
    );
}

/// The write-time guard on its own: an edit for a folder the window no longer has open is
/// dropped, and nothing is created in the folder that is open. Silently, as in VS Code, where
/// the folder switch reloads the window and the pending edit goes with it (P7C-FWC-C3M3: the
/// bundle has no message for it).
#[gpui::test]
fn a_workspace_write_for_another_folder_is_dropped_silently(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, "{\n}\n");
    let (a, b) = (h.dir.join("a"), h.dir.join("b"));
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    git::open_folder(&h, cx, &b);
    open(&h, cx);
    h.click(cx, "settings-tab-workspace");
    let ed = view(&h, cx);
    h.window
        .update(cx, |_, window, cx| {
            ed.update(cx, |ed, cx| {
                ed.write_for_test(
                    Scope::Workspace,
                    Some(a.clone()),
                    "editor.tabSize",
                    3,
                    window,
                    cx,
                )
            })
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!b.join(".vscode").exists());
    assert_eq!(h.status_message(cx), None);
}

/// The box is one line: a value with a line break shows folded, and the fold is not an edit, so
/// the file changing under the box does not make the editor write the folded text back.
#[gpui::test]
fn a_value_with_a_line_break_is_never_written_back_folded(cx: &mut TestAppContext) {
    let h = setup(cx);
    let first = "{\n  \"editor.fontFamily\": \"a\\nb\"\n}\n";
    let path = user_settings(cx, &h, first);
    open(&h, cx);
    query(&h, cx, "@id:editor.fontFamily");
    h.bounds(cx, "settings-tree");
    let input =
        state(&h, cx, |e| e.setting_input("editor.fontFamily")).expect("the input is drawn");
    assert_eq!(
        h.window
            .update(cx, |_, _, cx| input.read(cx).text().to_string())
            .unwrap(),
        "a b"
    );
    advance(cx, 2001);
    assert_eq!(read(&path), first);
    // Another window (or a text editor) changes the value.
    let second = "{\n  \"editor.fontFamily\": \"a\\nbc\"\n}\n";
    std::fs::write(&path, second).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            nv_shell::reload_user_settings(cx);
            wb.apply_settings(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    h.bounds(cx, "settings-tree");
    cx.run_until_parked();
    advance(cx, 2001);
    assert_eq!(
        h.window
            .update(cx, |_, _, cx| input.read(cx).text().to_string())
            .unwrap(),
        "a bc",
        "the box shows the new value"
    );
    assert_eq!(read(&path), second, "nothing was written back");
}

#[gpui::test]
fn a_search_debounce_that_finds_the_app_busy_still_filters(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, "{\n}\n");
    open(&h, cx);
    cx.simulate_input(h.any, "tab size");
    crate::busy_app::elapse_while_busy(&h, cx, Duration::from_millis(200));
    crate::busy_app::next_frame(cx);
    assert_eq!(state(&h, cx, |e| e.query().to_string()), "tab size");
}

/// B-3: the debounced write of a typed value is not lost to a busy app.
#[gpui::test]
fn a_typed_value_whose_write_finds_the_app_busy_is_still_written(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = user_settings(cx, &h, FILE);
    open(&h, cx);
    query(&h, cx, "@id:editor.fontSize");
    h.bounds(cx, "settings-tree");
    let input = state(&h, cx, |e| e.setting_input("editor.fontSize")).expect("the input is drawn");
    h.window
        .update(cx, |_, _, cx| {
            input.update(cx, |i, cx| i.set_text("20", cx))
        })
        .unwrap();
    cx.run_until_parked();
    crate::busy_app::elapse_while_busy(&h, cx, Duration::from_millis(1001));
    crate::busy_app::next_frame(cx);
    assert!(
        read(&path).contains("\"editor.fontSize\": 20"),
        "{}",
        read(&path)
    );
}
