//! Bracket pair colours and `editor.bracketPairColorization.*` in a workbench editor: on by
//! default, off and independent per bracket type with the settings, live.
use crate::support;

use gpui::TestAppContext;
use support::{Harness, setup};

fn set(cx: &mut TestAppContext, h: &Harness, json: &str) {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, json).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
    // The change repaints the window.
    h.bounds(cx, "editor-card").expect("drawn");
}

/// The first row's plan runs, as the snapshot writes them.
fn first_row(h: &Harness, cx: &mut TestAppContext) -> String {
    h.window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap();
            let snap = v.read(cx).last_plan().expect("painted").snapshot();
            snap.lines()
                .find(|l| l.starts_with("row 0 "))
                .expect("a first row")
                .to_string()
        })
        .unwrap()
}

#[gpui::test]
fn brackets_are_coloured_by_depth_until_the_setting_turns_it_off(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("main.rs", "f([x])\n");
    h.open(cx, &p);
    h.bounds(cx, "editor-card").expect("drawn");
    let row = first_row(&h, cx);
    assert!(row.contains("punctuation.bracket#0"), "{row}");
    assert!(row.contains("punctuation.bracket#1"), "{row}");

    set(
        cx,
        &h,
        r#"{ "editor.bracketPairColorization.enabled": false }"#,
    );
    let row = first_row(&h, cx);
    assert!(!row.contains('#'), "{row}");

    set(
        cx,
        &h,
        r#"{ "editor.bracketPairColorization.enabled": true }"#,
    );
    assert!(first_row(&h, cx).contains('#'));
}

#[gpui::test]
fn the_independent_pool_setting_restarts_the_depth_per_bracket_type(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("main.rs", "f([x])\n");
    h.open(cx, &p);
    h.bounds(cx, "editor-card").expect("drawn");
    set(
        cx,
        &h,
        r#"{ "editor.bracketPairColorization.independentColorPoolPerBracketType": true }"#,
    );
    let row = first_row(&h, cx);
    assert!(!row.contains("#1"), "{row}");
}
