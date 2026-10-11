//! `notvscode ws/main.rs`: a relative command-line path resolves against the process's
//! working directory, as VS Code resolves its arguments against `cwd`. Its own test binary,
//! because it changes the working directory of the whole process.
#[path = "shell/support/mod.rs"]
mod support;

use gpui::TestAppContext;
use std::path::PathBuf;
use support::setup;

#[gpui::test]
fn a_relative_command_line_path_opens_against_the_working_directory(cx: &mut TestAppContext) {
    let h = setup(cx);
    std::fs::create_dir(h.dir.join("ws")).unwrap();
    let file = h.dir.join("ws").join("main.rs");
    std::fs::write(&file, "fn main() {}\n").unwrap();
    std::env::set_current_dir(&h.dir).unwrap();
    let open = |cx: &mut TestAppContext, path: &str| {
        let paths = vec![PathBuf::from(path)];
        h.window
            .update(cx, |wb, window, cx| wb.open_paths(paths, true, window, cx))
            .unwrap();
        cx.run_until_parked();
    };

    open(cx, "ws/main.rs");
    assert_eq!(h.text(cx), "fn main() {}\n");
    assert_eq!(h.title(cx), "main.rs");
    assert!(!h.edited(cx), "the file on disk, not a new one");
    let lang = h.context(cx).get("editorLangId").cloned();
    assert_eq!(lang, Some(nv_keymap::Value::Str("rust".into())));
    assert_eq!(h.status(cx).last().map(String::as_str), Some("Rust"));
    let path = h
        .window
        .update(cx, |wb, _, _| {
            wb.active_document().and_then(|d| d.path.clone())
        })
        .unwrap();
    assert_eq!(path, Some(file));

    // The same file by another relative spelling is the same tab.
    open(cx, "./ws/../ws/main.rs");
    assert_eq!(h.tabs(cx), 1);
}
