//! Preferences: File Icon Theme: None then Seti, preview with a delay, Escape reverts, Enter
//! writes `workbench.iconTheme` (`null` for None).
use crate::support;

use gpui::TestAppContext;
use nv_shell::{
    file_icons::{self, IconThemeChoice},
    theme_picker::PREVIEW_DELAY,
};
use support::{Harness, setup};

fn user_settings(h: &Harness, cx: &mut TestAppContext, text: &str) -> std::path::PathBuf {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    let p = path.clone();
    cx.update(|cx| nv_shell::load_user_settings(cx, p));
    cx.run_until_parked();
    path
}

fn open_picker(h: &Harness, cx: &mut TestAppContext) {
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.selectIconTheme", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
}

fn rows(h: &Harness, cx: &mut TestAppContext) -> Vec<(String, Option<String>, Option<String>)> {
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

fn active(cx: &mut TestAppContext) -> IconThemeChoice {
    cx.update(|cx| file_icons::active_icon_theme(cx))
}

#[gpui::test]
fn the_picker_lists_none_then_seti_under_the_bundle_separator(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(&h, cx, "{\n}");
    open_picker(&h, cx);
    assert_eq!(
        rows(&h, cx),
        [
            (
                "None".to_string(),
                Some("file icon themes".to_string()),
                Some("Disable File Icons".to_string())
            ),
            ("Minimal (Visual Studio Code)".to_string(), None, None),
            ("Seti (Visual Studio Code)".to_string(), None, None),
        ]
    );
    let placeholder = h
        .window
        .update(cx, |wb, _, cx| {
            wb.quick
                .as_ref()
                .unwrap()
                .picker
                .read(cx)
                .placeholder(cx)
                .to_string()
        })
        .unwrap();
    assert_eq!(
        placeholder,
        "Select File Icon Theme (Up/Down Keys to Preview)"
    );
}

#[gpui::test]
fn moving_previews_after_a_delay_and_escape_reverts(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(&h, cx, "{\n}");
    assert_eq!(active(cx), IconThemeChoice::Seti);
    let rs = std::path::Path::new("main.rs");
    assert!(cx.update(|cx| file_icons::icon_for(rs, cx)).is_some());
    open_picker(&h, cx);
    cx.simulate_keystrokes(h.any, "up");
    cx.simulate_keystrokes(h.any, "down");
    cx.simulate_keystrokes(h.any, "up");
    cx.simulate_keystrokes(h.any, "up");
    cx.executor().advance_clock(PREVIEW_DELAY);
    cx.run_until_parked();
    assert_eq!(active(cx), IconThemeChoice::None, "None previews");
    assert!(cx.update(|cx| file_icons::icon_for(rs, cx)).is_none());
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert_eq!(active(cx), IconThemeChoice::Seti);
    assert!(cx.update(|cx| file_icons::icon_for(rs, cx)).is_some());
}

#[gpui::test]
fn choosing_none_writes_null_and_choosing_seti_writes_its_id(cx: &mut TestAppContext) {
    let h = setup(cx);
    let user = user_settings(&h, cx, "{\n}");
    open_picker(&h, cx);
    cx.simulate_input(h.any, "none");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(active(cx), IconThemeChoice::None);
    let text = std::fs::read_to_string(&user).unwrap();
    assert!(text.contains("\"workbench.iconTheme\": null"), "{text}");
    open_picker(&h, cx);
    cx.simulate_input(h.any, "seti");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(active(cx), IconThemeChoice::Seti);
    let text = std::fs::read_to_string(&user).unwrap();
    assert!(
        text.contains("\"workbench.iconTheme\": \"vs-seti\""),
        "{text}"
    );
}

/// Bundle rows: None, Minimal, Seti. Minimal (`vs-minimal`) is chosen by its id, written back
/// as that id, and gives every file the one plain document icon instead of Seti's.
#[gpui::test]
fn minimal_is_a_choice_that_round_trips_its_id_and_draws_one_plain_file_icon(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let user = user_settings(&h, cx, "{\n}");
    open_picker(&h, cx);
    cx.simulate_input(h.any, "minimal");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(active(cx), IconThemeChoice::Minimal);
    let text = std::fs::read_to_string(&user).unwrap();
    assert!(
        text.contains("\"workbench.iconTheme\": \"vs-minimal\""),
        "{text}"
    );
    let (rs, md) = (std::path::Path::new("a.rs"), std::path::Path::new("b.md"));
    let (a, b) = cx.update(|cx| {
        (
            nv_shell::file_icons::icon_for(rs, cx),
            nv_shell::file_icons::icon_for(md, cx),
        )
    });
    assert!(a.is_some() && a == b, "{a:?} {b:?}");
}
