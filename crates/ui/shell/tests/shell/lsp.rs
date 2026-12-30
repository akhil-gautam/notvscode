//! A window's language servers, with the fake server running in process.
// WorkspaceEdit's `changes` is a HashMap keyed by lsp-types' Uri, which clippy counts as
// mutable (it caches its parse); nothing mutates a key.
#![allow(clippy::mutable_key_type)]
use crate::support;

use gpui::TestAppContext;
use nv_lsp::{Counts, HubConfig, ProcessLauncher, Registry, SearchPath, ServerSpec};
use nv_shell::lsp::LspConfig;
use std::sync::Arc;
use support::fake::{
    active_id, apply_edit, counts, ready, server_log, server_text, set_text, setup, until,
};

/// Closing the window stops its servers in the background; the quit waits for them, so a
/// slow shutdown is not cut off by the process ending.
#[gpui::test]
fn quitting_waits_for_the_servers_of_a_closed_window_to_stop(cx: &mut TestAppContext) {
    let h = setup(cx, &["--shutdown-delay", "800"]);
    let p = h.file("a.rs", "x\n");
    h.open(cx, &p);
    ready(&h, cx);
    h.window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    let started = std::time::Instant::now();
    let quit = std::cell::Cell::new(false);
    cx.update(|cx| nv_shell::documents::finish_quit_with(cx, |_| quit.set(true)));
    assert!(quit.get());
    assert!(
        started.elapsed() >= std::time::Duration::from_millis(600),
        "quit did not wait: {:?}",
        started.elapsed()
    );
}

#[gpui::test]
fn changed_settings_are_announced_to_the_servers(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "x\n");
    h.open(cx, &p);
    ready(&h, cx);
    let announced = |h: &support::Harness, cx: &mut TestAppContext| {
        server_log(h, cx)
            .iter()
            .filter(|l| l.as_str() == "didChangeConfiguration")
            .count()
    };
    assert_eq!(announced(&h, cx), 0);
    let settings = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(&settings, r#"{ "editor.fontSize": 14 }"#).unwrap();
    let path = settings.clone();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    until(cx, "the notification", |cx| announced(&h, cx) == 1);
    // The same text again changes nothing.
    cx.update(nv_shell::reload_user_settings);
    cx.run_until_parked();
    assert_eq!(announced(&h, cx), 1);
}

#[gpui::test]
fn diagnostics_squiggle_the_editor_and_count_in_the_status_bar(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let error = warning;\n");
    h.open(cx, &p);
    until(cx, "diagnostics", |cx| counts(&h, cx).total() == 2);
    assert_eq!(
        counts(&h, cx),
        Counts {
            errors: 1,
            warnings: 1,
            infos: 0
        }
    );
    let squiggles = h
        .window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.read(cx)
                .editor()
                .diagnostics()
                .iter()
                .map(|d| (d.range.clone(), d.squiggle))
                .collect::<Vec<_>>()
        })
        .unwrap();
    assert_eq!(
        squiggles,
        vec![
            (4..9, Some(nv_editor::Squiggle::Error)),
            (12..19, Some(nv_editor::Squiggle::Warning)),
        ]
    );
    // The edit reaches the server, which publishes again.
    set_text(&h, cx, "let fine = 1;\n");
    until(cx, "the problems to clear", |cx| {
        counts(&h, cx).total() == 0
    });
    assert_eq!(server_text(&h, cx, &p).as_deref(), Some("let fine = 1;\n"));
}

#[gpui::test]
fn closing_the_editor_closes_the_document_and_its_problems_stay(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "info\n");
    let b = h.file("b.rs", "b\n");
    h.open(cx, &a);
    until(cx, "diagnostics", |cx| counts(&h, cx).infos == 1);
    assert!(
        h.bounds(cx, "status-infos-icon").is_some(),
        "the status bar shows infos once there are some"
    );
    h.open(cx, &b);
    ready(&h, cx);
    h.window
        .update(cx, |wb, window, cx| {
            let id = wb
                .documents
                .iter()
                .find(|d| d.path.as_deref() == Some(a.as_path()))
                .unwrap()
                .id;
            wb.close(0, id, window, cx);
        })
        .unwrap();
    // The fake clears a closed document's diagnostics, as most servers do.
    until(cx, "the closed file's problems to clear", |cx| {
        counts(&h, cx).total() == 0
    });
    assert_eq!(server_text(&h, cx, &a), None, "the server forgot it");
    assert_eq!(server_text(&h, cx, &b).as_deref(), Some("b\n"));
}

#[gpui::test]
fn saving_tells_the_server(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "x\n");
    h.open(cx, &p);
    ready(&h, cx);
    set_text(&h, cx, "y\n");
    h.window
        .update(cx, |wb, window, cx| wb.save_active(window, cx))
        .unwrap();
    let saved = format!("saved {}", nv_lsp::path_to_uri(&p).as_str());
    until(cx, "didSave", |cx| server_log(&h, cx).contains(&saved));
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "y\n");
}

#[gpui::test]
fn configuration_requests_are_answered_from_the_settings(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    h.window
        .update(cx, |wb, _, _| {
            wb.settings
                .set_user(Some(
                    r#"{ "fake.answer": 42, "fake.nested": { "on": true } }"#,
                ))
                .unwrap()
        })
        .unwrap();
    let p = h.file("a.rs", "x\n");
    h.open(cx, &p);
    let expected = r#"configuration: [{"answer":42,"nested":{"on":true}}]"#.to_string();
    until(cx, "the configuration answer", |cx| {
        server_log(&h, cx).contains(&expected)
    });
}

#[gpui::test]
fn provider_context_keys_follow_the_servers_capabilities(cx: &mut TestAppContext) {
    let h = setup(cx, &["--init-delay", "300"]);
    let p = h.file("a.rs", "x\n");
    h.open(cx, &p);
    assert!(
        !h.context_true(cx, "editorHasDefinitionProvider"),
        "not before the server is ready"
    );
    ready(&h, cx);
    for key in nv_shell::lsp::PROVIDER_KEYS {
        assert!(h.context_true(cx, key), "{key}");
    }
}

#[gpui::test]
fn a_server_without_features_sets_no_provider_keys(cx: &mut TestAppContext) {
    let h = setup(cx, &["--bare"]);
    let p = h.file("a.rs", "x\n");
    h.open(cx, &p);
    ready(&h, cx);
    for key in nv_shell::lsp::PROVIDER_KEYS {
        assert!(!h.context_true(cx, key), "{key}");
        assert!(h.context(cx).get(key).is_some(), "{key} is set to false");
    }
}

#[gpui::test]
fn a_missing_server_leaves_one_notice_while_its_language_is_active(cx: &mut TestAppContext) {
    let config = LspConfig(HubConfig {
        registry: Registry {
            specs: vec![ServerSpec::new(
                "rust-analyzer",
                &["rust"],
                &[("nv-no-such-server", &[])],
            )],
        },
        search: SearchPath::Dirs(vec![]),
        launcher: Arc::new(ProcessLauncher),
    });
    let h = support::setup_with(cx, move |cx| cx.set_global(config));
    let rs = h.file("a.rs", "fn a() {}\n");
    let txt = h.file("b.txt", "text\n");
    h.open(cx, &rs);
    let notice =
        |cx: &mut TestAppContext| h.window.update(cx, |wb, _, cx| wb.lsp_notice(cx)).unwrap();
    assert_eq!(
        notice(cx).as_deref(),
        Some("rust-analyzer is not installed: Rust has syntax highlighting only")
    );
    h.open(cx, &txt);
    assert_eq!(notice(cx), None);
    assert_eq!(counts(&h, cx), Counts::default());
}

#[gpui::test]
fn workspace_edits_change_open_editors_and_keep_other_files_in_memory(cx: &mut TestAppContext) {
    use nv_lsp::lsp::{Position, Range, TextEdit, WorkspaceEdit};
    let h = setup(cx, &[]);
    let open = h.file("a.rs", "one two\n");
    let closed = h.file("b.rs", "alpha\nbeta\n");
    h.open(cx, &open);
    ready(&h, cx);
    let mut changes = std::collections::HashMap::new();
    let at = |l, c| Position::new(l, c);
    changes.insert(
        nv_lsp::path_to_uri(&open),
        vec![TextEdit::new(Range::new(at(0, 4), at(0, 7)), "2".into())],
    );
    changes.insert(
        nv_lsp::path_to_uri(&closed),
        vec![
            TextEdit::new(Range::new(at(1, 0), at(1, 4)), "BETA".into()),
            TextEdit::new(Range::new(at(0, 0), at(0, 0)), "// ".into()),
        ],
    );
    let edit = WorkspaceEdit {
        changes: Some(changes),
        ..Default::default()
    };
    assert_eq!(apply_edit(&h, cx, &edit), Ok(()));
    assert_eq!(h.text(cx), "one 2\n");
    // The file nobody had open is a tab with unsaved changes; disk is as it was, and the
    // editor the user was in stays in front.
    assert_eq!(std::fs::read_to_string(&closed).unwrap(), "alpha\nbeta\n");
    assert_eq!(h.tabs(cx), 2);
    let (shown, dirty) = h
        .window
        .update(cx, |wb, _, cx| {
            let doc = wb.doc_for_any_path(&closed).expect("a document");
            let doc = wb.doc(doc).unwrap();
            (
                wb.active_document().unwrap().path.clone(),
                (
                    doc.is_dirty(cx),
                    doc.primary_view().read(cx).editor().text(),
                ),
            )
        })
        .unwrap();
    assert_eq!(shown.as_deref(), Some(open.as_path()));
    assert_eq!(dirty, (true, "// alpha\nBETA\n".to_string()));
    until(cx, "the server to see the edit", |cx| {
        server_text(&h, cx, &open).as_deref() == Some("one 2\n")
    });
    // One undo step.
    cx.simulate_keystrokes(h.any, "cmd-z");
    assert_eq!(h.text(cx), "one two\n");
}

#[gpui::test]
fn restart_extension_host_restarts_the_servers(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "x\n");
    h.open(cx, &p);
    ready(&h, cx);
    let id = active_id(&h, cx);
    let server = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.server_for(id).map(|s| s.server.id()))
            .unwrap()
    };
    let before = server(cx).unwrap();
    h.window
        .update(cx, |_, window, cx| {
            nv_shell::dispatch_command(
                "workbench.action.restartExtensionHost",
                &nv_command::Args::none(),
                window,
                cx,
            )
        })
        .unwrap();
    until(cx, "a new server", |cx| {
        server(cx).is_some_and(|s| s != before)
    });
    assert_eq!(server_text(&h, cx, &p).as_deref(), Some("x\n"));
}

#[gpui::test]
fn without_a_config_no_server_starts(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let p = h.file("a.rs", "let error = 1;\n");
    h.open(cx, &p);
    let (counts, server) = h
        .window
        .update(cx, |wb, _, _| {
            let id = wb.active_document().unwrap().id;
            (wb.problem_counts(), wb.server_for(id).is_some())
        })
        .unwrap();
    assert_eq!(counts, Counts::default());
    assert!(!server);
    assert!(h.bounds(cx, "status-infos-icon").is_none());
    assert!(h.bounds(cx, "status-errors-icon").is_some());
}

fn versioned_edit(
    path: &std::path::Path,
    version: Option<i32>,
    text: &str,
) -> nv_lsp::lsp::WorkspaceEdit {
    use nv_lsp::lsp::{
        DocumentChanges, OneOf, OptionalVersionedTextDocumentIdentifier, Position, Range,
        TextDocumentEdit, TextEdit, WorkspaceEdit,
    };
    WorkspaceEdit {
        document_changes: Some(DocumentChanges::Edits(vec![TextDocumentEdit {
            text_document: OptionalVersionedTextDocumentIdentifier {
                uri: nv_lsp::path_to_uri(path),
                version,
            },
            edits: vec![OneOf::Left(TextEdit::new(
                Range::new(Position::new(0, 0), Position::new(0, 0)),
                text.into(),
            ))],
        }])),
        ..Default::default()
    }
}

#[gpui::test]
fn a_versioned_edit_for_a_changed_document_is_refused(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "one\n");
    h.open(cx, &p);
    ready(&h, cx);
    let id = active_id(&h, cx);
    let old = h
        .window
        .update(cx, |wb, _, _| wb.document_version(id))
        .unwrap()
        .expect("the hub has the document");
    set_text(&h, cx, "two\n");
    let apply =
        |edit: nv_lsp::lsp::WorkspaceEdit, cx: &mut TestAppContext| apply_edit(&h, cx, &edit);
    // The server computed the edit for the text before the typing: stale.
    let refused = apply(versioned_edit(&p, Some(old), "X"), cx);
    let reason = refused.expect_err("a stale edit is refused");
    assert!(reason.contains("has changed in the meantime"), "{reason}");
    assert_eq!(h.text(cx), "two\n");
    // The current version, or none, applies.
    let now = h
        .window
        .update(cx, |wb, _, _| wb.document_version(id))
        .unwrap()
        .unwrap();
    assert_ne!(now, old);
    assert_eq!(apply(versioned_edit(&p, Some(now), "Y"), cx), Ok(()));
    assert_eq!(h.text(cx), "Ytwo\n");
    assert_eq!(apply(versioned_edit(&p, None, "Z"), cx), Ok(()));
    assert_eq!(h.text(cx), "ZYtwo\n");
}

#[gpui::test]
fn an_edit_for_a_read_only_editor_is_refused(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "one\n");
    h.open(cx, &p);
    ready(&h, cx);
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |ed| ed.options.read_only = true)
            })
        })
        .unwrap();
    let result = apply_edit(&h, cx, &versioned_edit(&p, None, "X"));
    assert!(result.is_err(), "{result:?}");
    assert_eq!(h.text(cx), "one\n");
}

#[gpui::test]
fn same_position_inserts_keep_their_order_in_unopened_files_too(cx: &mut TestAppContext) {
    use nv_lsp::lsp::{Position, Range, TextEdit, WorkspaceEdit};
    let h = setup(cx, &[]);
    let open = h.file("a.rs", "x\n");
    let closed = h.file("b.rs", "x\n");
    h.open(cx, &open);
    ready(&h, cx);
    let at = Position::new(0, 0);
    let inserts = || {
        vec![
            TextEdit::new(Range::new(at, at), "A".into()),
            TextEdit::new(Range::new(at, at), "B".into()),
        ]
    };
    let mut changes = std::collections::HashMap::new();
    changes.insert(nv_lsp::path_to_uri(&open), inserts());
    changes.insert(nv_lsp::path_to_uri(&closed), inserts());
    let edit = WorkspaceEdit {
        changes: Some(changes),
        ..Default::default()
    };
    assert_eq!(apply_edit(&h, cx, &edit), Ok(()));
    assert_eq!(h.text(cx), "ABx\n");
    let text = h
        .window
        .update(cx, |wb, _, cx| {
            let id = wb.doc_for_any_path(&closed).unwrap();
            wb.doc(id).unwrap().primary_view().read(cx).editor().text()
        })
        .unwrap();
    assert_eq!(text, "ABx\n");
}

#[gpui::test]
fn a_file_over_the_sync_limit_is_never_sent_to_the_server(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let small = h.file("small.rs", "small\n");
    let line = "let value = 0;\n";
    let big = h.file(
        "big.rs",
        &line.repeat(nv_lsp::MAX_SYNC_BYTES / line.len() + 2),
    );
    h.open(cx, &small);
    ready(&h, cx);
    h.open(cx, &big);
    until(cx, "the big file to load", |cx| {
        // Files above STREAM_THRESHOLD (20 MiB) stream in timer-driven turns, so advance the
        // test clock while waiting for the whole file.
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(20));
        h.window
            .update(cx, |wb, _, _| {
                wb.active_document().is_some_and(|d| !d.loading)
            })
            .unwrap()
    });
    let id = active_id(&h, cx);
    // Typing in it is not sent anywhere, and its edits are not collected for a server.
    set_text(&h, cx, "x");
    let (server, tracked) = h
        .window
        .update(cx, |wb, _, cx| {
            let tracked = wb.doc(id).unwrap().primary_view().update(cx, |v, cx| {
                v.update_editor(cx, |ed| ed.take_changes().len())
            });
            (wb.server_for(id).is_some(), tracked)
        })
        .unwrap();
    assert!(!server, "no server for a file this large");
    assert_eq!(tracked, 0);
    assert_eq!(h.text(cx), "x");
}

#[gpui::test]
fn a_missing_server_starts_after_install_and_a_restart_and_its_notice_goes(
    cx: &mut TestAppContext,
) {
    use std::os::unix::fs::PermissionsExt;
    let bin = tempfile::tempdir().unwrap();
    let config = LspConfig(HubConfig {
        registry: Registry {
            specs: vec![ServerSpec::new(
                "Fake",
                &["rust", "toml"],
                &[("nv-fake-lsp", &[])],
            )],
        },
        search: SearchPath::Dirs(vec![bin.path().to_path_buf()]),
        launcher: Arc::new(support::fake::fake_launcher),
    });
    let h = support::setup_with(cx, move |cx| cx.set_global(config));
    cx.executor().allow_parking();
    let rs = h.file("a.rs", "fn a() {}\n");
    let toml = h.file("b.toml", "a = 1\n");
    let notice =
        |cx: &mut TestAppContext| h.window.update(cx, |wb, _, cx| wb.lsp_notice(cx)).unwrap();
    h.open(cx, &rs);
    assert!(notice(cx).is_some_and(|n| n.starts_with("Fake is not installed")));
    // One notice per server: the other language it covers shows it too.
    h.open(cx, &toml);
    assert!(
        notice(cx).is_some_and(|n| n.starts_with("Fake is not installed")),
        "the TOML file shows the server's notice"
    );
    // Installed meanwhile; the restart command looks again.
    let program = bin.path().join("nv-fake-lsp");
    std::fs::write(&program, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    h.window
        .update(cx, |_, window, cx| {
            nv_shell::dispatch_command(
                "workbench.action.restartExtensionHost",
                &nv_command::Args::none(),
                window,
                cx,
            )
        })
        .unwrap();
    until(cx, "the server to start", |cx| {
        let id = active_id(&h, cx);
        h.window
            .update(cx, |wb, _, _| wb.server_for(id).is_some())
            .unwrap()
    });
    assert_eq!(notice(cx), None);
    h.open(cx, &rs);
    assert_eq!(notice(cx), None);
}

#[gpui::test]
fn changing_the_folder_clears_the_old_servers_diagnostics_at_once(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let error = 1;\n");
    h.open(cx, &p);
    until(cx, "diagnostics", |cx| counts(&h, cx).errors == 1);
    let other = tempfile::tempdir().unwrap();
    let dir = other.path().to_path_buf();
    // Servers start only in a trusted folder.
    let trusted = dir.canonicalize().unwrap();
    cx.update(|cx| {
        nv_shell::folder::update_storage(cx, move |s| {
            s.workspace_trust.set_paths_trust(&[trusted], true)
        })
    });
    // Straight after the change: the old servers are gone, and their problems with them,
    // before the new servers have said anything.
    let after = h
        .window
        .update(cx, |wb, window, cx| {
            wb.open_folder(dir, window, cx);
            wb.problem_counts()
        })
        .unwrap();
    assert_eq!(after, Counts::default());
    // The old document is outside the new folder: its tab stays, but no server takes it
    // again (its folder's trust was decided for another window).
    std::thread::sleep(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    assert_eq!(counts(&h, cx), Counts::default());
    // A document of the new folder gets the new folder's server, which reports it.
    let q = other.path().join("b.rs");
    std::fs::write(&q, "let error = 1;\n").unwrap();
    h.open(cx, &q);
    until(cx, "diagnostics again", |cx| counts(&h, cx).errors == 1);
}

/// What the Explorer's watcher does for a batch: route the changed paths to the workbench.
fn disk_changed(h: &support::Harness, cx: &mut TestAppContext, path: &std::path::Path) {
    let paths = vec![path.to_path_buf()];
    h.window
        .update(cx, |wb, window, cx| {
            wb.on_disk_changes(&paths, false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
}

/// X1-C1: a document replaced from disk (a checkout, a formatter in the terminal, an agent
/// edit) is opened again at the server with the new text, so later edits sync and format on
/// save works on the reloaded text.
#[gpui::test]
fn a_reloaded_document_is_synced_to_the_server_again(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "x\n");
    h.open(cx, &p);
    ready(&h, cx);
    std::fs::write(&p, "reloaded  \nline two\n").unwrap();
    disk_changed(&h, cx, &p);
    assert_eq!(h.text(cx), "reloaded  \nline two\n");
    until(cx, "the server to hear of the new text", |cx| {
        server_text(&h, cx, &p).as_deref() == Some("reloaded  \nline two\n")
    });
    // Typing after the reload reaches the server too.
    set_text(&h, cx, "typed  \n");
    until(cx, "the edit", |cx| {
        server_text(&h, cx, &p).as_deref() == Some("typed  \n")
    });
    // Format on save formats the reloaded text.
    h.window
        .update(cx, |wb, _, _| {
            wb.settings
                .set_user(Some(r#"{ "[rust]": { "editor.formatOnSave": true } }"#))
                .unwrap()
        })
        .unwrap();
    cx.simulate_keystrokes(h.any, "cmd-s");
    until(cx, "the formatted save", |_| {
        std::fs::read_to_string(&p).unwrap() == "typed\n"
    });
}

/// X1 minor: a reload does not restart the versions, at the editor or at the server, so an
/// answer computed for the text before the reload (a rename, a code action, a format) cannot
/// pass the version check against the new text.
#[gpui::test]
fn a_reload_does_not_restart_the_versions(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "x\n");
    h.open(cx, &p);
    ready(&h, cx);
    let versions = |h: &support::Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                let doc = wb.active_document().unwrap();
                (
                    doc.primary_view().read(cx).editor().version(),
                    wb.document_version(doc.id),
                )
            })
            .unwrap()
    };
    set_text(&h, cx, "typed\n");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    let (editor, server) = versions(&h, cx);
    assert!(editor > 0 && server.unwrap() > 1, "{editor} {server:?}");
    std::fs::write(&p, "reloaded\n").unwrap();
    disk_changed(&h, cx, &p);
    assert_eq!(h.text(cx), "reloaded\n");
    let (after_editor, after_server) = versions(&h, cx);
    assert!(after_editor > editor, "{after_editor} > {editor}");
    assert!(after_server > server, "{after_server:?} > {server:?}");
}

/// X1-I2: an Explorer rename re-keys the document at the server: didClose of the old URI,
/// didOpen of the new, with the editor's text (unsaved typing included).
#[gpui::test]
fn an_explorer_rename_reopens_the_document_at_the_new_uri(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let ws = h.dir.join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    let old = ws.join("a.rs");
    std::fs::write(&old, "x\n").unwrap();
    let dir = ws.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
    h.open(cx, &old);
    ready(&h, cx);
    set_text(&h, cx, "typed\n");
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    cx.simulate_keystrokes(h.any, "enter cmd-a");
    cx.simulate_input(h.any, "b.rs");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    let new = ws.join("b.rs");
    assert!(new.is_file() && !old.exists());
    until(cx, "the server to know the new name", |cx| {
        server_text(&h, cx, &new).as_deref() == Some("typed\n")
    });
    assert_eq!(server_text(&h, cx, &old), None, "the old name is closed");
    // Edits after the rename sync under the new name.
    set_text(&h, cx, "more\n");
    until(cx, "the edit", |cx| {
        server_text(&h, cx, &new).as_deref() == Some("more\n")
    });
}

/// Each `editorHas*Provider` key pairs with its own provider (final review R-9): its row has
/// the registration methods of that provider, and a server that offers only that provider,
/// in its capabilities or by registration, turns the key on.
#[test]
fn each_provider_key_pairs_with_its_own_capability_and_methods() {
    use nv_lsp::lsp::ServerCapabilities;
    use nv_shell::lsp_providers::{PROVIDERS, provider_keys_with};
    let expected: [(&str, &[&str]); 13] = [
        ("editorHasCodeActionsProvider", &["textDocument/codeAction"]),
        (
            "editorHasCompletionItemProvider",
            &["textDocument/completion"],
        ),
        ("editorHasDefinitionProvider", &["textDocument/definition"]),
        (
            "editorHasDocumentFormattingProvider",
            &["textDocument/formatting", "textDocument/rangeFormatting"],
        ),
        (
            "editorHasDocumentSelectionFormattingProvider",
            &["textDocument/rangeFormatting"],
        ),
        (
            "editorHasImplementationProvider",
            &["textDocument/implementation"],
        ),
        ("editorHasReferenceProvider", &["textDocument/references"]),
        ("editorHasRenameProvider", &["textDocument/rename"]),
        (
            "editorHasSignatureHelpProvider",
            &["textDocument/signatureHelp"],
        ),
        (
            "editorHasDeclarationProvider",
            &["textDocument/declaration"],
        ),
        (
            "editorHasTypeDefinitionProvider",
            &["textDocument/typeDefinition"],
        ),
        ("editorHasInlayHintsProvider", &["textDocument/inlayHint"]),
        ("editorHasCodeLensProvider", &["textDocument/codeLens"]),
    ];
    // The server capability of each method (LSP 3.17).
    let capability = |method: &str| match method {
        "textDocument/codeAction" => ("codeActionProvider", serde_json::json!(true)),
        "textDocument/completion" => ("completionProvider", serde_json::json!({})),
        "textDocument/definition" => ("definitionProvider", serde_json::json!(true)),
        "textDocument/formatting" => ("documentFormattingProvider", serde_json::json!(true)),
        "textDocument/rangeFormatting" => {
            ("documentRangeFormattingProvider", serde_json::json!(true))
        }
        "textDocument/implementation" => ("implementationProvider", serde_json::json!(true)),
        "textDocument/references" => ("referencesProvider", serde_json::json!(true)),
        "textDocument/rename" => ("renameProvider", serde_json::json!(true)),
        "textDocument/signatureHelp" => ("signatureHelpProvider", serde_json::json!({})),
        "textDocument/declaration" => ("declarationProvider", serde_json::json!(true)),
        "textDocument/typeDefinition" => ("typeDefinitionProvider", serde_json::json!(true)),
        "textDocument/inlayHint" => ("inlayHintProvider", serde_json::json!(true)),
        "textDocument/codeLens" => ("codeLensProvider", serde_json::json!({})),
        other => panic!("no capability for {other}"),
    };
    assert_eq!(PROVIDERS.len(), expected.len());
    assert_eq!(nv_shell::lsp::PROVIDER_KEYS, expected.map(|(k, _)| k));
    for (p, (key, methods)) in PROVIDERS.iter().zip(expected) {
        assert_eq!((p.key, p.methods), (key, methods));
        for method in methods {
            let (name, value) = capability(method);
            let caps: ServerCapabilities =
                serde_json::from_value(serde_json::json!({ name: value })).unwrap();
            assert!((p.has)(&caps), "{key} from {name}");
            let on = |keys: [(&'static str, bool); 13]| keys.iter().any(|&(k, v)| k == key && v);
            assert!(
                on(provider_keys_with(Some(&caps), |_| false)),
                "{key} from {name}"
            );
            assert!(
                on(provider_keys_with(None, |m| m == *method)),
                "{key} from a registration of {method}"
            );
        }
    }
}

#[gpui::test]
fn a_folder_switch_stops_tracking_and_reopening_syncs_the_full_text(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let ws_a = h.dir.join("ws-a");
    let ws_b = h.dir.join("ws-b");
    std::fs::create_dir_all(&ws_a).unwrap();
    std::fs::create_dir_all(&ws_b).unwrap();
    let trusted = [ws_a.clone(), ws_b.clone()];
    cx.update(|cx| {
        nv_shell::folder::update_storage(cx, move |s| {
            s.workspace_trust.set_paths_trust(&trusted, true)
        })
    });
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_folder(ws_a.clone(), window, cx)
        })
        .unwrap();
    let p = ws_a.join("a.rs");
    std::fs::write(&p, "one\n").unwrap();
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the initial text on the server", |cx| {
        server_text(&h, cx, &p).as_deref() == Some("one\n")
    });
    let id = active_id(&h, cx);

    // Folder switch: `a.rs` is outside `ws-b`, so its server drops it while its tab stays.
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_folder(ws_b.clone(), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let (has_server, _) = h
        .window
        .update(cx, |wb, _, cx| {
            let doc = wb.doc(id).unwrap();
            (
                wb.server_for(id).is_some(),
                doc.primary_view().read(cx).editor().text(),
            )
        })
        .unwrap();
    assert!(!has_server, "the dropped document has no server");
    set_text(&h, cx, "typed while unfollowed\n");
    let pending = h
        .window
        .update(cx, |wb, _, cx| {
            wb.doc(id).unwrap().primary_view().update(cx, |v, cx| {
                v.catch_up(cx);
                v.update_editor(cx, |ed| ed.take_changes().len())
            })
        })
        .unwrap();
    assert_eq!(pending, 0, "typing in an unfollowed document is not logged");

    // Followed again (saving sees it is not in `lsp.open` and opens it again): a full sync
    // carries the current text, and tracking runs from that text on.
    h.window
        .update(cx, |wb, window, cx| wb.save_active(window, cx))
        .unwrap();
    until(cx, "the full sync after following again", |cx| {
        server_text(&h, cx, &p).as_deref() == Some("typed while unfollowed\n")
    });
    let leftover = h
        .window
        .update(cx, |wb, _, cx| {
            wb.doc(id).unwrap().primary_view().update(cx, |v, cx| {
                v.update_editor(cx, |ed| ed.take_changes().len())
            })
        })
        .unwrap();
    assert_eq!(
        leftover, 0,
        "no stale edits are replayed after the full sync"
    );
    set_text(&h, cx, "typed after reopen\n");
    until(cx, "later edits to sync again", |cx| {
        server_text(&h, cx, &p).as_deref() == Some("typed after reopen\n")
    });
}
