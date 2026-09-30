//! Breadcrumbs: the path relative to the folder, the file, then the symbols around the
//! cursor, following the cursor.
mod support;

use gpui::TestAppContext;
use nv_shell::breadcrumbs::path_segments;
use std::path::Path;
use support::setup;

#[test]
fn the_path_is_relative_to_the_folder_or_whole_outside_it() {
    let root = Path::new("/w/proj");
    assert_eq!(
        path_segments(Path::new("/w/proj/src/main.rs"), Some(root)),
        ["src", "main.rs"]
    );
    assert_eq!(
        path_segments(Path::new("/tmp/x/notes.md"), Some(root)),
        ["tmp", "x", "notes.md"]
    );
    assert_eq!(path_segments(Path::new("/a.txt"), None), ["a.txt"]);
}

#[gpui::test]
fn symbols_follow_the_cursor(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = h.dir.join("ws");
    std::fs::create_dir_all(ws.join("src")).unwrap();
    let text = "mod a {\n    fn inner() {\n        let x = 1;\n    }\n}\nfn after() {}\n";
    std::fs::write(ws.join("src/main.rs"), text).unwrap();
    let dir = ws.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
    h.open(cx, &ws.join("src/main.rs"));
    let bar = h.bounds(cx, "breadcrumbs").expect("drawn");
    assert_eq!(bar.size.height, gpui::px(22.));
    h.bounds(cx, "breadcrumb-0-0").expect("src");
    h.bounds(cx, "breadcrumb-0-1").expect("main.rs");
    h.bounds(cx, "breadcrumb-0-2")
        .expect("the module at the cursor");
    assert!(h.bounds(cx, "breadcrumb-0-3").is_none());
    let move_to = |h: &support::Harness, cx: &mut TestAppContext, offset: usize| {
        h.window
            .update(cx, |wb, _, cx| {
                let v = wb.active_view().unwrap();
                v.update(cx, |v, cx| {
                    v.update_editor(cx, |e| e.select_and_reveal(offset..offset))
                });
            })
            .unwrap();
        cx.run_until_parked();
    };
    move_to(&h, cx, text.find("let x").unwrap());
    h.bounds(cx, "breadcrumb-0-3")
        .expect("the function inside the module");
    move_to(&h, cx, text.find("after").unwrap());
    h.bounds(cx, "breadcrumb-0-2").expect("the other function");
    assert!(h.bounds(cx, "breadcrumb-0-3").is_none());
}
