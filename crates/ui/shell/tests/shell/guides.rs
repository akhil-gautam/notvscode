//! Indent guides and `editor.guides.*` in a workbench editor: drawn by default, off and
//! without the active highlight with the settings, live.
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

/// The guide rects of the active editor's last plan, as the snapshot writes them.
fn guides(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap();
            let snap = v.read(cx).last_plan().expect("painted").snapshot();
            snap.lines()
                .filter(|l| l.starts_with("IndentGuide"))
                .map(str::to_string)
                .collect()
        })
        .unwrap()
}

fn open_code(cx: &mut TestAppContext) -> Harness {
    let h = setup(cx);
    let p = h.file("main.rs", "fn a() {\n    if x {\n        y();\n    }\n}\n");
    h.open(cx, &p);
    h.bounds(cx, "editor-card").expect("drawn");
    h
}

#[gpui::test]
fn guides_are_drawn_until_the_setting_turns_them_off(cx: &mut TestAppContext) {
    let h = open_code(cx);
    // Rows 1 (level 1), 2 (levels 2) and 3 (level 1): 1 + 2 + 1 guides.
    let g = guides(&h, cx);
    assert_eq!(g.len(), 4, "{g:?}");

    set(cx, &h, r#"{ "editor.guides.indentation": false }"#);
    assert!(guides(&h, cx).is_empty());

    set(cx, &h, r#"{ "editor.guides.indentation": true }"#);
    assert_eq!(guides(&h, cx).len(), 4);
}

#[gpui::test]
fn the_active_guide_setting_decides_whether_one_is_highlighted(cx: &mut TestAppContext) {
    let h = open_code(cx);
    // The cursor starts at the top of the file, on `fn a() {`.
    let g = guides(&h, cx);
    assert!(g.iter().any(|l| l.contains("active: true")), "{g:?}");

    set(
        cx,
        &h,
        r#"{ "editor.guides.highlightActiveIndentation": false }"#,
    );
    let g = guides(&h, cx);
    assert_eq!(g.len(), 4);
    assert!(!g.iter().any(|l| l.contains("active: true")), "{g:?}");

    set(
        cx,
        &h,
        r#"{ "editor.guides.highlightActiveIndentation": "always" }"#,
    );
    let g = guides(&h, cx);
    assert!(g.iter().any(|l| l.contains("active: true")), "{g:?}");
}
