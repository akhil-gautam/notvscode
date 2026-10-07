//! The View menu's setting toggles: render whitespace and control characters write the user
//! settings, and open editors follow.
mod support;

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
    dispatch(&h, cx, "editor.action.toggleRenderControlCharacter");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains(r#""editor.renderControlCharacters": true"#),
        "{text}"
    );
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
