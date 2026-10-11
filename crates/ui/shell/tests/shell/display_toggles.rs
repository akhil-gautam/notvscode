//! The View menu's setting toggles: render whitespace and control characters write the user
//! settings, and open editors follow.
use crate::support;

use gpui::TestAppContext;
use support::{Harness, setup};

fn user_settings(cx: &mut TestAppContext, h: &Harness, json: &str) -> std::path::PathBuf {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, json).unwrap();
    let p = path.clone();
    cx.update(|cx| nv_shell::load_user_settings(cx, p));
    cx.run_until_parked();
    path
}

fn dispatch(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |_, window, cx| {
            nv_shell::dispatch_command(id, &nv_command::Args::none(), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn the_seven_commands_are_registered_and_write_the_user_settings(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = user_settings(cx, &h, "{}\n");
    dispatch(&h, cx, "editor.action.renderWhitespace.boundary");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains(r#""editor.renderWhitespace": "boundary""#),
        "{text}"
    );
    // The toggle: anything but none goes to none, none goes to all.
    dispatch(&h, cx, "editor.action.toggleRenderWhitespace");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains(r#""editor.renderWhitespace": "none""#),
        "{text}"
    );
    dispatch(&h, cx, "editor.action.toggleRenderWhitespace");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains(r#""editor.renderWhitespace": "all""#),
        "{text}"
    );
    // On by default: the first toggle writes false, the second true.
    dispatch(&h, cx, "editor.action.toggleRenderControlCharacter");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains(r#""editor.renderControlCharacters": false"#),
        "{text}"
    );
    // Back to the default: the key leaves the user's file (`updateValue` with the default
    // value, the user file the only target).
    dispatch(&h, cx, "editor.action.toggleRenderControlCharacter");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("renderControlCharacters"), "{text}");
    for id in nv_settings::display_toggles::IDS {
        assert!(!nv_shell::editor_commands::is_editor_command(id), "{id}");
        assert!(
            cx.update(|cx| cx.global::<nv_shell::Commands>().0.contains(id)),
            "{id}"
        );
    }
}

#[gpui::test]
fn a_changed_setting_reaches_open_editors(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, "{}\n");
    let p = h.file("a.txt", "a b\u{1}c\n");
    h.open(cx, &p);
    let state = |h: &Harness, cx: &mut TestAppContext| {
        cx.update(|cx| cx.refresh_windows());
        cx.run_until_parked();
        h.window
            .update(cx, |wb, _, cx| {
                let v = wb.active_view().unwrap();
                let v = v.read(cx);
                (
                    v.last_plan().map_or(0, |p| p.whitespace.len()),
                    v.editor().display_map().render_control_characters(),
                )
            })
            .unwrap()
    };
    // Selection is the default: no selection, no marks.
    assert_eq!(state(&h, cx), (0, true));
    dispatch(&h, cx, "editor.action.renderWhitespace.all");
    assert_eq!(state(&h, cx), (1, true));
    dispatch(&h, cx, "editor.action.toggleRenderControlCharacter");
    assert_eq!(state(&h, cx), (1, false));
}

/// A folder whose `.vscode/settings.json` is `workspace`, opened in the window.
fn folder_with(h: &Harness, cx: &mut TestAppContext, workspace: &str) -> std::path::PathBuf {
    let ws = h.dir.join("ws");
    std::fs::create_dir_all(ws.join(".vscode")).unwrap();
    let file = ws.join(".vscode").join("settings.json");
    std::fs::write(&file, workspace).unwrap();
    let ws2 = ws.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(ws2, window, cx))
        .unwrap();
    cx.run_until_parked();
    file
}

#[gpui::test]
fn a_display_toggle_writes_into_the_layer_that_defines_the_setting(cx: &mut TestAppContext) {
    // `updateValue(key, value)` with no target: `deriveConfigurationTargets` picks the most
    // specific layer that has a value, so a workspace override is not shadowed by a user write.
    let h = setup(cx);
    let user = user_settings(cx, &h, "{}\n");
    let ws = folder_with(&h, cx, "{ \"editor.minimap.enabled\": false }\n");
    let minimap = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.settings.settings().editor.minimap.enabled)
            .unwrap()
    };
    assert!(!minimap(&h, cx), "the workspace turns it off");
    dispatch(&h, cx, "editor.action.toggleMinimap");
    assert_eq!(std::fs::read_to_string(&user).unwrap(), "{}\n");
    let text = std::fs::read_to_string(&ws).unwrap();
    assert!(text.contains(r#""editor.minimap.enabled": true"#), "{text}");
    assert!(minimap(&h, cx), "and the toggle took effect");
    // A setting the workspace does not define still goes to the user's file.
    dispatch(&h, cx, "nv.minimap.toggleRenderCharacters");
    let text = std::fs::read_to_string(&user).unwrap();
    assert!(
        text.contains(r#""editor.minimap.renderCharacters": false"#),
        "{text}"
    );
}

#[gpui::test]
fn toggle_sticky_scroll_writes_where_it_is_defined(cx: &mut TestAppContext) {
    let h = setup(cx);
    let user = user_settings(cx, &h, "{}\n");
    let ws = folder_with(&h, cx, "{ \"editor.stickyScroll.enabled\": false }\n");
    dispatch(&h, cx, "editor.action.toggleStickyScroll");
    assert_eq!(std::fs::read_to_string(&user).unwrap(), "{}\n");
    let text = std::fs::read_to_string(&ws).unwrap();
    assert!(
        text.contains(r#""editor.stickyScroll.enabled": true"#),
        "{text}"
    );
}

#[gpui::test]
fn toggling_the_minimap_off_and_on_leaves_no_explicit_key(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = user_settings(cx, &h, "{ // mine\n  \"files.autoSave\": \"off\"\n}\n");
    dispatch(&h, cx, "editor.action.toggleMinimap");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains(r#""editor.minimap.enabled": false"#),
        "{text}"
    );
    dispatch(&h, cx, "editor.action.toggleMinimap");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("editor.minimap.enabled"), "{text}");
    assert!(
        text.contains("// mine") && text.contains("files.autoSave"),
        "{text}"
    );
    // Render Whitespace > Selection is the default too.
    dispatch(&h, cx, "editor.action.renderWhitespace.all");
    dispatch(&h, cx, "editor.action.renderWhitespace.selection");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("renderWhitespace"), "{text}");
}
