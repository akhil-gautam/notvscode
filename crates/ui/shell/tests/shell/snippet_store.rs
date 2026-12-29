//! Snippet store, user/workspace snippet folders (R1, R2), SV-04/SV-05 variables, and
//! `editor.action.insertSnippet` + its picker.
use crate::support;

use gpui::TestAppContext;
use nv_command::Args;
use nv_editor::snippet_files::SnippetSource;
use nv_shell::snippets::{
    SnippetStore, load_user_snippets, simulate_snippets_change, snippets_for_language,
    snippets_for_language_and_path, user_snippets_dir_in,
};
use serde_json::json;
use std::path::Path;
use support::{Harness, git::open_folder, setup};

fn non_builtin_prefixes(cx: &mut TestAppContext, lang: &str) -> Vec<String> {
    cx.read(|cx| {
        snippets_for_language(cx, lang, None, false)
            .into_iter()
            .filter(|s| s.source != SnippetSource::Extension)
            .map(|s| s.prefix.clone())
            .collect()
    })
}

fn picker(h: &Harness, cx: &mut TestAppContext) -> (String, Vec<(String, String, Option<String>)>) {
    h.window
        .update(cx, |wb, _, cx| {
            let p = wb.quick.as_ref().expect("a picker is open").picker.read(cx);
            let rows = p
                .items()
                .iter()
                .map(|i| {
                    (
                        i.label.clone(),
                        i.description.clone().unwrap_or_default(),
                        i.separator.clone(),
                    )
                })
                .collect();
            (p.placeholder(cx).to_string(), rows)
        })
        .unwrap()
}

fn message(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    h.window
        .update(cx, |wb, _, cx| {
            let q = wb.quick.as_ref()?;
            q.picker.read(cx).message().map(str::to_string)
        })
        .unwrap()
}

fn run_with(h: &Harness, cx: &mut TestAppContext, id: &str, args: serde_json::Value) {
    let id = id.to_string();
    let args = Args(args);
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command_with(&id, &args, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
}

#[test]
fn user_snippets_dir_is_under_application_support() {
    assert_eq!(
        user_snippets_dir_in(Path::new("/h")),
        Path::new("/h/Library/Application Support/notvscode/snippets")
    );
}

#[gpui::test]
fn user_files_load_by_name_and_kind(cx: &mut TestAppContext) {
    let h = setup(cx);
    let snips_dir = h.dir.join("snippets");
    std::fs::create_dir_all(snips_dir.join("sub")).unwrap();
    std::fs::write(
        snips_dir.join("rust.json"),
        r#"{"Fn": {"prefix": "fnx", "body": "fn $1() {}"}}"#,
    )
    .unwrap();
    std::fs::write(
        snips_dir.join("python.json"),
        r#"{"Py": {"prefix": "pyx", "body": "def $1(): pass"}}"#,
    )
    .unwrap();
    std::fs::write(
        snips_dir.join("mine.code-snippets"),
        r#"{"G": {"prefix": "gg", "body": "g", "scope": "rust,python"}}"#,
    )
    .unwrap();
    std::fs::write(snips_dir.join("notes.txt"), "ignored").unwrap();
    std::fs::write(snips_dir.join("bad.json"), "{ nope").unwrap();
    std::fs::write(
        snips_dir.join("sub/other.json"),
        r#"{"Sub": {"prefix": "sub", "body": "s"}}"#,
    )
    .unwrap();

    cx.update(|cx| load_user_snippets(cx, Some(snips_dir)));
    // R1: nothing parsed yet after load_user_snippets.
    assert_eq!(cx.read(|cx| cx.global::<SnippetStore>().parse_count()), 0);

    // R1: requesting "rust" parses only rust.json and mine.code-snippets (NOT python.json or bad.json).
    assert_eq!(non_builtin_prefixes(cx, "rust"), vec!["gg", "fnx"]);
    assert_eq!(cx.read(|cx| cx.global::<SnippetStore>().parse_count()), 2);

    assert_eq!(non_builtin_prefixes(cx, "python"), vec!["gg", "pyx"]);
    assert_eq!(non_builtin_prefixes(cx, "javascript"), Vec::<String>::new());
    assert_eq!(
        cx.read(|cx| snippets_for_language(cx, "javascript", None, false).len()),
        28
    );
}

#[gpui::test]
fn a_changed_user_file_reloads_the_set(cx: &mut TestAppContext) {
    let h = setup(cx);
    let snips_dir = h.dir.join("snippets");
    std::fs::create_dir_all(&snips_dir).unwrap();
    std::fs::write(
        snips_dir.join("rust.json"),
        r#"{"Fn": {"prefix": "fnx", "body": "fn $1() {}"}}"#,
    )
    .unwrap();
    std::fs::write(
        snips_dir.join("mine.code-snippets"),
        r#"{"G": {"prefix": "gg", "body": "g", "scope": "rust"}}"#,
    )
    .unwrap();
    cx.update(|cx| load_user_snippets(cx, Some(snips_dir.clone())));
    assert_eq!(non_builtin_prefixes(cx, "rust"), vec!["gg", "fnx"]);

    std::fs::write(
        snips_dir.join("rust.json"),
        r#"{"Fn": {"prefix": "fny", "body": "fn $1() {}"}}"#,
    )
    .unwrap();
    std::fs::remove_file(snips_dir.join("mine.code-snippets")).unwrap();
    std::fs::write(
        snips_dir.join("late.code-snippets"),
        r#"{"L": {"prefix": "late", "body": "l"}}"#,
    )
    .unwrap();

    let before = cx.read(|cx| cx.global::<SnippetStore>().parse_count());
    cx.update(simulate_snippets_change);
    cx.run_until_parked();
    // R1: watch event invalidates without re-reading until next request.
    assert_eq!(
        cx.read(|cx| cx.global::<SnippetStore>().parse_count()),
        before
    );
    assert_eq!(non_builtin_prefixes(cx, "rust"), vec!["late", "fny"]);

    std::fs::remove_file(snips_dir.join("rust.json")).unwrap();
    cx.update(simulate_snippets_change);
    cx.run_until_parked();
    assert_eq!(non_builtin_prefixes(cx, "rust"), vec!["late"]);
}

#[gpui::test]
fn a_missing_folder_is_an_empty_user_set(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.update(|cx| load_user_snippets(cx, Some(h.dir.join("nope"))));
    assert_eq!(non_builtin_prefixes(cx, "rust"), Vec::<String>::new());
    assert_eq!(
        cx.read(|cx| snippets_for_language(cx, "javascript", None, false).len()),
        28
    );

    cx.update(|cx| load_user_snippets(cx, None));
    assert_eq!(non_builtin_prefixes(cx, "rust"), Vec::<String>::new());
    assert_eq!(
        cx.read(|cx| snippets_for_language(cx, "javascript", None, false).len()),
        28
    );
}

#[gpui::test]
fn workspace_snippets_follow_the_folder(cx: &mut TestAppContext) {
    let h = setup(cx);
    let user_dir = h.dir.join("user_snips");
    std::fs::create_dir_all(&user_dir).unwrap();
    std::fs::write(
        user_dir.join("u.code-snippets"),
        r#"{"U": {"prefix": "uu", "body": "u"}}"#,
    )
    .unwrap();
    cx.update(|cx| load_user_snippets(cx, Some(user_dir)));

    let ws = h.dir.join("ws");
    std::fs::create_dir_all(ws.join(".vscode")).unwrap();
    std::fs::write(
        ws.join(".vscode/p.code-snippets"),
        r#"{"W": {"prefix": "ww", "body": "w"}}"#,
    )
    .unwrap();

    open_folder(&h, cx, &ws);
    let rust = cx.read(|cx| snippets_for_language_and_path(cx, "rust", Some(&ws), None, false));
    assert_eq!(
        rust.iter().map(|s| s.prefix.as_str()).collect::<Vec<_>>(),
        vec!["uu", "ww"]
    );
    assert_eq!(rust[1].source_label, "Workspace Snippet");

    // R2: opening and closing a folder 5 times keeps at most 2 watch slots.
    for _ in 0..5 {
        h.window
            .update(cx, |wb, window, cx| {
                wb.run_command("workbench.action.closeFolder", window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(non_builtin_prefixes(cx, "rust"), vec!["uu"]);
        assert!(cx.read(|cx| cx.global::<SnippetStore>().watcher_slots()) <= 2);

        open_folder(&h, cx, &ws);
        assert!(cx.read(|cx| cx.global::<SnippetStore>().watcher_slots()) <= 2);
    }

    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.closeFolder", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(non_builtin_prefixes(cx, "rust"), vec!["uu"]);

    // Folder without `.vscode` adds nothing.
    let plain = h.dir.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    open_folder(&h, cx, &plain);
    assert_eq!(non_builtin_prefixes(cx, "rust"), vec!["uu"]);
}

#[gpui::test]
fn insert_snippet_with_arguments(cx: &mut TestAppContext) {
    let h = setup(cx);
    std::fs::create_dir_all(h.dir.join("sub")).unwrap();
    let p = h.file("sub/a.js", "");
    h.open(cx, &p);

    run_with(
        &h,
        cx,
        "editor.action.insertSnippet",
        json!({"snippet": "foo($1)$0"}),
    );
    assert_eq!(h.text(cx), "foo()");
    assert!(
        h.window
            .update(cx, |wb, _, cx| wb
                .active_view()
                .unwrap()
                .read(cx)
                .editor()
                .in_snippet_mode())
            .unwrap()
    );

    // Clear and insert by name + langId.
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_selections(nv_text::Selections::single(nv_text::SelRange::new(
                        0,
                        e.rope().len_bytes(),
                    )));
                    let _ = e.run("deleteLeft", &Args::none());
                })
            });
        })
        .unwrap();
    cx.run_until_parked();

    run_with(
        &h,
        cx,
        "editor.action.insertSnippet",
        json!({"name": "Log to the console", "langId": "javascript"}),
    );
    assert_eq!(h.text(cx), "console.log();\n");

    // Unknown name / unknown langId do nothing and open no picker.
    let before = h.text(cx);
    run_with(
        &h,
        cx,
        "editor.action.insertSnippet",
        json!({"name": "Nope", "langId": "javascript"}),
    );
    assert_eq!(h.text(cx), before);
    assert!(h.window.update(cx, |wb, _, _| wb.quick.is_none()).unwrap());

    run_with(
        &h,
        cx,
        "editor.action.insertSnippet",
        json!({"name": "Log to the console", "langId": "nope"}),
    );
    assert_eq!(h.text(cx), before);
    assert!(h.window.update(cx, |wb, _, _| wb.quick.is_none()).unwrap());

    // Non-string `snippet` counts as absent and opens the picker.
    run_with(&h, cx, "editor.action.insertSnippet", json!({"snippet": 5}));
    assert!(h.window.update(cx, |wb, _, _| wb.quick.is_some()).unwrap());
    h.window
        .update(cx, |wb, window, cx| wb.close_quick(window, cx))
        .unwrap();
    cx.run_until_parked();

    // Replaces selection; SV-04/SV-05 variables resolve; T15-15 unknown variable becomes placeholder.
    let p2 = h.file("sub/b.js", "ab");
    h.open(cx, &p2);
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_selections(nv_text::Selections::single(nv_text::SelRange::new(0, 2)));
                })
            });
        })
        .unwrap();
    run_with(
        &h,
        cx,
        "editor.action.insertSnippet",
        json!({"snippet": "x"}),
    );
    assert_eq!(h.text(cx), "x");

    run_with(
        &h,
        cx,
        "editor.action.insertSnippet",
        json!({"snippet": " $TM_DIRECTORY_BASE $CURRENT_YEAR $RANDOM $RANDOM_HEX $UUID $UNKNOWN_VAR"}),
    );
    let txt = h.text(cx);
    let parts: Vec<&str> = txt.split_whitespace().collect();
    assert_eq!(parts[0], "x");
    assert_eq!(parts[1], "sub");
    assert_eq!(parts[2].len(), 4);
    assert_eq!(parts[3].len(), 6);
    assert_eq!(parts[4].len(), 6);
    assert_eq!(parts[5].len(), 36);
    assert_eq!(parts[6], "UNKNOWN_VAR");

    // Read-only editor inserts nothing.
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| e.options.read_only = true)
            });
        })
        .unwrap();
    let ro_before = h.text(cx);
    run_with(
        &h,
        cx,
        "editor.action.insertSnippet",
        json!({"snippet": "nope"}),
    );
    assert_eq!(h.text(cx), ro_before);
}

#[gpui::test]
fn picker_lists_snippets_by_source(cx: &mut TestAppContext) {
    let h = setup(cx);
    let user_dir = h.dir.join("user_snips");
    std::fs::create_dir_all(&user_dir).unwrap();
    std::fs::write(
        user_dir.join("u.code-snippets"),
        r#"{"GG": {"prefix": "gg", "body": "g"}}"#,
    )
    .unwrap();
    cx.update(|cx| load_user_snippets(cx, Some(user_dir)));

    let p = h.file("a.js", "");
    h.open(cx, &p);

    run_with(&h, cx, "editor.action.insertSnippet", json!({}));
    let (ph, rows) = picker(&h, cx);
    assert_eq!(ph, "Select a snippet");
    assert_eq!(rows.len(), 29);
    assert_eq!(
        rows[0],
        ("gg".into(), "g".into(), Some("User Snippets".into()))
    );
    assert_eq!(
        rows[1],
        (
            "async arrow function".into(),
            "Async Function Expression".into(),
            Some("JavaScript Language Basics".into())
        )
    );
    assert_eq!(
        rows.last().unwrap(),
        &("newpromise".into(), "Create a new Promise".into(), None)
    );

    // Filter to `warn` and confirm.
    h.window
        .update(cx, |wb, _, cx| {
            wb.refresh_snippet_pick("warn", cx);
        })
        .unwrap();
    cx.run_until_parked();
    let (_, filtered) = picker(&h, cx);
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].0, "warn");

    h.window
        .update(cx, |wb, window, cx| wb.accept_snippet_row(0, window, cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(h.text(cx), "console.warn();\n");
    assert!(
        h.window
            .update(cx, |wb, _, cx| wb
                .active_view()
                .unwrap()
                .read(cx)
                .editor()
                .in_snippet_mode())
            .unwrap()
    );

    // Empty language (clear user snippets first).
    cx.update(|cx| load_user_snippets(cx, None));
    let rs = h.file("a.rs", "");
    h.open(cx, &rs);
    run_with(&h, cx, "editor.action.insertSnippet", json!({}));
    let (_, rows) = picker(&h, cx);
    assert!(rows.is_empty());
    assert_eq!(message(&h, cx).as_deref(), Some("No snippet available"));
}

fn picker_labels_in(
    w: gpui::WindowHandle<nv_shell::Workbench>,
    cx: &mut TestAppContext,
) -> Vec<String> {
    w.update(cx, |wb, window, cx| {
        wb.run_command_with("editor.action.insertSnippet", &Args(json!({})), window, cx);
    })
    .unwrap();
    cx.run_until_parked();
    w.update(cx, |wb, _, cx| {
        let q = wb.quick.as_ref().expect("the snippet picker is open");
        q.picker
            .read(cx)
            .items()
            .iter()
            .map(|i| i.label.clone())
            .collect()
    })
    .unwrap()
}

fn open_in_window(
    w: gpui::WindowHandle<nv_shell::Workbench>,
    path: &Path,
    cx: &mut TestAppContext,
) {
    let p = path.to_path_buf();
    w.update(cx, |wb, window, cx| wb.open_path(p, window, cx))
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn two_windows_keep_their_own_folders_workspace_snippets(cx: &mut TestAppContext) {
    let h = setup(cx);
    let user_dir = h.dir.join("user_snips2");
    std::fs::create_dir_all(&user_dir).unwrap();
    std::fs::write(
        user_dir.join("u.code-snippets"),
        r#"{"U": {"prefix": "uu", "body": "u"}}"#,
    )
    .unwrap();
    cx.update(|cx| load_user_snippets(cx, Some(user_dir)));

    let ws_a = h.dir.join("ws-a-snip");
    let ws_b = h.dir.join("ws-b-snip");
    for (dir, prefix) in [(&ws_a, "fromA"), (&ws_b, "fromB")] {
        std::fs::create_dir_all(dir.join(".vscode")).unwrap();
        std::fs::write(
            dir.join(".vscode/p.code-snippets"),
            format!(r#"{{"{prefix}": {{"prefix": "{prefix}", "body": "{prefix}"}}}}"#),
        )
        .unwrap();
        let canonical = dir.canonicalize().unwrap();
        cx.update(|cx| {
            nv_shell::folder::update_storage(cx, move |s| {
                s.workspace_trust.set_paths_trust(&[canonical], true)
            })
        });
    }
    open_folder(&h, cx, &ws_a);
    let ws_a_real = ws_a.canonicalize().unwrap();
    let ws_b_real = ws_b.canonicalize().unwrap();
    let b_win = cx.add_window(nv_shell::Workbench::new);
    b_win
        .update(cx, |wb, window, cx| {
            wb.open_folder(ws_b_real.clone(), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let b_folder = b_win.update(cx, |wb, _, _| wb.folder.clone()).unwrap();
    assert_eq!(b_folder.as_deref(), Some(ws_b_real.as_path()));

    let pa = ws_a_real.join("a.rs");
    std::fs::write(&pa, "").unwrap();
    open_in_window(h.window, &pa, cx);
    let pb = ws_b_real.join("b.rs");
    std::fs::write(&pb, "").unwrap();
    open_in_window(b_win, &pb, cx);

    assert_eq!(
        cx.read(|cx| cx.global::<SnippetStore>().watcher_slots()),
        3,
        "the user watch and one workspace watch per folder"
    );
    let labels_a = picker_labels_in(h.window, cx);
    assert!(labels_a.iter().any(|l| l == "fromA"), "{labels_a:?}");
    assert!(!labels_a.iter().any(|l| l == "fromB"), "{labels_a:?}");
    assert!(
        labels_a.iter().any(|l| l == "uu"),
        "user snippet: {labels_a:?}"
    );

    let labels_b = picker_labels_in(b_win, cx);
    assert!(labels_b.iter().any(|l| l == "fromB"), "{labels_b:?}");
    assert!(!labels_b.iter().any(|l| l == "fromA"), "{labels_b:?}");
    assert!(
        labels_b.iter().any(|l| l == "uu"),
        "user snippet: {labels_b:?}"
    );

    // Window B closes its folder: window A's snippets and its watcher survive.
    b_win
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.closeFolder", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| cx.global::<SnippetStore>().watcher_slots()),
        2,
        "only B's workspace watch is released"
    );
    let labels_a = picker_labels_in(h.window, cx);
    assert!(labels_a.iter().any(|l| l == "fromA"), "{labels_a:?}");
    assert!(!labels_a.iter().any(|l| l == "fromB"), "{labels_a:?}");
}

#[gpui::test]
fn two_windows_on_one_folder_share_the_watch_until_both_close(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = h.dir.join("shared-ws-snip");
    std::fs::create_dir_all(ws.join(".vscode")).unwrap();
    std::fs::write(
        ws.join(".vscode/s.code-snippets"),
        r#"{"S": {"prefix": "sharedSnip", "body": "shared"}}"#,
    )
    .unwrap();
    open_folder(&h, cx, &ws);
    let ws_real = ws.canonicalize().unwrap();
    assert_eq!(cx.read(|cx| cx.global::<SnippetStore>().watcher_slots()), 1);

    // Session restore puts a second window on the same folder (bypassing the focus-first guard).
    let b_win = cx.add_window(nv_shell::Workbench::new);
    b_win
        .update(cx, |wb, window, cx| {
            wb.restore_session(
                nv_workspace::session::WindowSession {
                    folder: Some(ws_real.clone()),
                    ..Default::default()
                },
                false,
                window,
                cx,
            )
        })
        .unwrap();
    cx.run_until_parked();
    let b_folder = b_win.update(cx, |wb, _, _| wb.folder.clone()).unwrap();
    assert_eq!(b_folder.as_deref(), Some(ws_real.as_path()));
    assert_eq!(
        cx.read(|cx| cx.global::<SnippetStore>().watcher_slots()),
        1,
        "one shared watch for two windows on one folder"
    );

    let pa = ws_real.join("a.rs");
    std::fs::write(&pa, "").unwrap();
    open_in_window(h.window, &pa, cx);
    assert!(
        picker_labels_in(h.window, cx)
            .iter()
            .any(|l| l == "sharedSnip")
    );

    b_win
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| cx.global::<SnippetStore>().watcher_slots()),
        1,
        "closing one window keeps the folder's watch for the other"
    );
    assert!(
        picker_labels_in(h.window, cx)
            .iter()
            .any(|l| l == "sharedSnip")
    );

    h.window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| cx.global::<SnippetStore>().watcher_slots()),
        0,
        "closing the last window on the folder releases its watch"
    );
}
