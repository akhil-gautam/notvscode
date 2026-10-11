//! The editor tab modes (`workbench.editor.showTabs`: multiple, single, none) and the six
//! commands that write them. VS Code 1.141.0: `workbench.action.showMultipleEditorTabs`,
//! `showEditorTab`, `hideEditorTabs` and their `zen*` forms.
use crate::support;

use gpui::TestAppContext;
use support::{Harness, setup};

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn set(h: &Harness, cx: &mut TestAppContext, json: &str) {
    h.window
        .update(cx, |wb, window, cx| {
            wb.settings.set_user(Some(json)).unwrap();
            wb.apply_settings(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn open_three(h: &Harness, cx: &mut TestAppContext) {
    for n in ["a.txt", "b.txt", "c.txt"] {
        let p = h.file(n, n);
        h.open(cx, &p);
    }
}

/// How many tab elements group 0 draws (`tab-{ix}`).
fn tab_selectors(h: &Harness, cx: &mut TestAppContext) -> Vec<usize> {
    const SELECTORS: [&str; 5] = ["tab-0", "tab-1", "tab-2", "tab-3", "tab-4"];
    (0..SELECTORS.len())
        .filter(|ix| h.bounds(cx, SELECTORS[*ix]).is_some())
        .collect()
}

#[gpui::test]
fn single_mode_shows_only_the_active_tab_of_each_group(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_three(&h, cx);
    assert_eq!(tab_selectors(&h, cx), vec![0, 1, 2]);
    set(&h, cx, r#"{"workbench.editor.showTabs": "single"}"#);
    assert_eq!(tab_selectors(&h, cx), vec![2], "the active one");
    cx.simulate_keystrokes(h.any, "cmd-alt-left");
    assert_eq!(tab_selectors(&h, cx), vec![1], "the new active one");
    assert_eq!(h.tabs(cx), 3, "all three documents stay open");
    // A second group draws its own single tab.
    run(&h, cx, "workbench.action.splitEditor");
    assert!(h.bounds(cx, "tab-1-0").is_some() || h.bounds(cx, "tab-1-1").is_some());
    let second: Vec<_> = ["tab-1-0", "tab-1-1", "tab-1-2"]
        .into_iter()
        .filter(|s| h.bounds(cx, s).is_some())
        .collect();
    assert_eq!(second.len(), 1);
}

#[gpui::test]
fn none_mode_shows_no_tab_row_and_the_editor_moves_up(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_three(&h, cx);
    let strip_top = h.bounds(cx, "tab-strip").unwrap().origin.y;
    let strip_height = h.bounds(cx, "tab-strip").unwrap().size.height;
    let crumbs_top = h.bounds(cx, "breadcrumbs").unwrap().origin.y;
    assert_eq!(crumbs_top, strip_top + strip_height);
    set(&h, cx, r#"{"workbench.editor.showTabs": "none"}"#);
    assert!(h.bounds(cx, "tab-strip").is_none());
    assert!(tab_selectors(&h, cx).is_empty());
    let crumbs = h
        .bounds(cx, "breadcrumbs")
        .expect("breadcrumbs still drawn");
    assert_eq!(
        crumbs.origin.y, strip_top,
        "the breadcrumbs take the tab row's place"
    );
    // Keyboard tab switching still works.
    let active = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.groups.active_group().active_index())
            .unwrap()
    };
    assert_eq!(active(&h, cx), Some(2));
    cx.simulate_keystrokes(h.any, "cmd-alt-left");
    assert_eq!(active(&h, cx), Some(1));
    cx.simulate_keystrokes(h.any, "ctrl-tab");
    cx.simulate_keystrokes(h.any, "enter");
    assert_eq!(h.tabs(cx), 3);
}

#[gpui::test]
fn the_old_boolean_setting_still_works(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_three(&h, cx);
    set(&h, cx, r#"{"workbench.editor.showTabs": false}"#);
    assert_eq!(tab_selectors(&h, cx), vec![2], "false behaves as single");
    set(&h, cx, r#"{"workbench.editor.showTabs": true}"#);
    assert_eq!(
        tab_selectors(&h, cx),
        vec![0, 1, 2],
        "true behaves as multiple"
    );
}

fn read(h: &Harness, cx: &mut TestAppContext, key: &str) -> Option<String> {
    h.window
        .update(cx, |wb, _, _| {
            wb.settings
                .user_value(key)
                .and_then(|v| v.as_str().map(str::to_string))
        })
        .unwrap()
}

#[gpui::test]
fn the_six_commands_write_their_settings(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.dir.join("user").join("settings.json");
    cx.update(|cx| nv_shell::load_user_settings(cx, path.clone()));
    cx.run_until_parked();
    open_three(&h, cx);
    let shows = "workbench.editor.showTabs";
    for (id, want) in [
        ("workbench.action.hideEditorTabs", "none"),
        ("workbench.action.showEditorTab", "single"),
        ("workbench.action.showMultipleEditorTabs", "multiple"),
    ] {
        run(&h, cx, id);
        assert_eq!(read(&h, cx, shows).as_deref(), Some(want), "{id}");
    }
    // Running the one that matches the current value changes nothing.
    let before = std::fs::read_to_string(&path).unwrap();
    run(&h, cx, "workbench.action.showMultipleEditorTabs");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    // The Zen forms write `zenMode.showTabs`.
    let zen = "zenMode.showTabs";
    run(&h, cx, "workbench.action.toggleZenMode");
    for (id, want) in [
        ("workbench.action.zenHideEditorTabs", "none"),
        ("workbench.action.zenShowEditorTab", "single"),
        ("workbench.action.zenShowMultipleEditorTabs", "multiple"),
    ] {
        run(&h, cx, id);
        assert_eq!(read(&h, cx, zen).as_deref(), Some(want), "{id}");
    }
    let before = std::fs::read_to_string(&path).unwrap();
    run(&h, cx, "workbench.action.zenShowMultipleEditorTabs");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    assert_eq!(
        read(&h, cx, shows).as_deref(),
        Some("multiple"),
        "untouched"
    );
}

#[gpui::test]
fn zen_show_tabs_overrides_the_workbench_setting_only_inside_zen(cx: &mut TestAppContext) {
    use nv_shell::tab_modes::ShowTabs;
    let h = setup(cx);
    open_three(&h, cx);
    set(
        &h,
        cx,
        r#"{"workbench.editor.showTabs": "multiple", "zenMode.showTabs": "none"}"#,
    );
    let mode = |h: &Harness, cx: &mut TestAppContext| {
        h.window.update(cx, |wb, _, _| wb.tabs_mode()).unwrap()
    };
    assert_eq!(mode(&h, cx), ShowTabs::Multiple);
    run(&h, cx, "workbench.action.toggleZenMode");
    assert_eq!(mode(&h, cx), ShowTabs::None);
    assert!(h.bounds(cx, "tab-strip").is_none());
    run(&h, cx, "workbench.action.toggleZenMode");
    assert_eq!(mode(&h, cx), ShowTabs::Multiple);
    assert!(h.bounds(cx, "tab-strip").is_some());
}

#[gpui::test]
fn a_group_with_no_editor_draws_no_tab_row_in_any_mode(cx: &mut TestAppContext) {
    let h = setup(cx);
    for mode in ["multiple", "single", "none"] {
        set(
            &h,
            cx,
            &format!(r#"{{"workbench.editor.showTabs": "{mode}"}}"#),
        );
        assert!(tab_selectors(&h, cx).is_empty(), "{mode}");
        assert!(h.bounds(cx, "tab-strip").is_none(), "{mode}");
    }
}
