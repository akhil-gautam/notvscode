//! A window's language servers, with the fake server running in process.
// WorkspaceEdit's `changes` is a HashMap keyed by lsp-types' Uri, which clippy counts as
// mutable (it caches its parse); nothing mutates a key.
#![allow(clippy::mutable_key_type)]
mod support;

use gpui::TestAppContext;
use nv_lsp::lsp::request::Request;
use nv_lsp::{
    Counts, HubConfig, ProcessLauncher, Registry, SearchPath, ServerCommand, ServerSpec, Transport,
};
use nv_shell::lsp::LspConfig;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use support::Harness;

fn fake_launcher(command: &ServerCommand, _root: &Path) -> std::io::Result<Transport> {
    let fake = nv_fake_lsp::in_process(nv_fake_lsp::Options::from_args(&command.args))?;
    Ok(Transport::Streams {
        reader: Box::new(fake.stdout),
        writer: Box::new(fake.stdin),
        stderr: Some(Box::new(fake.stderr)),
    })
}

fn fake_config(args: &[&str]) -> LspConfig {
    LspConfig(HubConfig {
        registry: Registry {
            specs: vec![ServerSpec::new("Fake", &["rust"], &[("nv-fake-lsp", args)])],
        },
        search: SearchPath::Verbatim,
        launcher: Arc::new(fake_launcher),
    })
}

fn setup(cx: &mut TestAppContext, args: &[&str]) -> Harness {
    let config = fake_config(args);
    let h = support::setup_with(cx, move |cx| cx.set_global(config));
    // The fake server answers from its own thread.
    cx.executor().allow_parking();
    h
}

/// Run the app until `done` holds (the server works on other threads meanwhile).
fn until(cx: &mut TestAppContext, what: &str, mut done: impl FnMut(&mut TestAppContext) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn counts(h: &Harness, cx: &mut TestAppContext) -> Counts {
    h.window.update(cx, |wb, _, _| wb.problem_counts()).unwrap()
}

fn active_id(h: &Harness, cx: &mut TestAppContext) -> u64 {
    h.window
        .update(cx, |wb, _, _| wb.active_document().unwrap().id)
        .unwrap()
}

fn ready(h: &Harness, cx: &mut TestAppContext) {
    until(cx, "the server to initialize", |cx| {
        h.window
            .update(cx, |wb, _, _| {
                wb.active_document()
                    .is_some_and(|d| wb.server_for(d.id).is_some())
            })
            .unwrap()
    });
}

/// Replace the active editor's text through its view (as typing would).
fn set_text(h: &Harness, cx: &mut TestAppContext, text: &str) {
    let text = text.to_string();
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    let len = ed.rope().len_bytes();
                    ed.apply_edits(&[nv_text::TextEdit {
                        range: 0..len,
                        new_text: text,
                    }])
                    .unwrap()
                })
            });
        })
        .unwrap();
}

fn server_log(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    let id = active_id(h, cx);
    h.window
        .update(cx, |wb, _, _| {
            wb.server_for(id)
                .map(|s| s.server.log())
                .unwrap_or_default()
        })
        .unwrap()
}

enum DocumentText {}
impl Request for DocumentText {
    type Params = serde_json::Value;
    type Result = Option<String>;
    const METHOD: &'static str = "fake/documentText";
}

fn server_text(h: &Harness, cx: &mut TestAppContext, path: &Path) -> Option<String> {
    let id = active_id(h, cx);
    let uri = nv_lsp::path_to_uri(path).as_str().to_string();
    let request = h
        .window
        .update(cx, |wb, _, _| {
            wb.server_for(id).map(|s| {
                s.server
                    .request::<DocumentText>(serde_json::json!({ "uri": uri }))
            })
        })
        .unwrap()?;
    futures::executor::block_on(request).ok().flatten()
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
fn workspace_edits_change_open_editors_and_files_on_disk(cx: &mut TestAppContext) {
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
    let result = h
        .window
        .update(cx, |wb, _, cx| wb.apply_workspace_edit(&edit, cx))
        .unwrap();
    assert_eq!(result, Ok(()));
    cx.run_until_parked();
    assert_eq!(h.text(cx), "one 2\n");
    assert_eq!(
        std::fs::read_to_string(&closed).unwrap(),
        "// alpha\nBETA\n"
    );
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
