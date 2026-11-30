//! What a language server registers at run time, the disk changes it is sent, and its
//! Output channel.
use crate::support;

use gpui::TestAppContext;
use nv_keymap::WhenExpr;
use nv_output::{ChannelId, LogLevel};
use nv_shell::palette_commands;
use serde_json::json;
use std::time::Duration;
use support::fake::{ready, server_log, server_runs, setup, until};

fn row_enabled(h: &support::Harness, cx: &mut TestAppContext, command: &str) -> bool {
    let when = palette_commands::when_of(command).expect("the row has a clause");
    WhenExpr::parse(when).unwrap().eval(&h.context(cx))
}

#[gpui::test]
fn declaration_and_type_definition_rows_enable_with_the_provider_keys(cx: &mut TestAppContext) {
    // A server with no static capabilities: only what it registers counts.
    let h = setup(cx, &["--bare"]);
    let p = h.file("a.rs", "fn a() {}\n");
    h.open(cx, &p);
    ready(&h, cx);
    assert!(!h.context_true(cx, "editorHasDeclarationProvider"));
    assert!(!row_enabled(&h, cx, "editor.action.revealDeclaration"));
    assert!(!row_enabled(&h, cx, "editor.action.goToTypeDefinition"));
    server_runs(
        &h,
        cx,
        "fake.register",
        json!(["d", "textDocument/declaration", {"documentSelector": [{"language": "rust"}]}]),
    );
    until(cx, "the declaration key", |cx| {
        h.context_true(cx, "editorHasDeclarationProvider")
    });
    assert!(row_enabled(&h, cx, "editor.action.revealDeclaration"));
    assert!(!h.context_true(cx, "editorHasTypeDefinitionProvider"));
    assert!(!row_enabled(&h, cx, "editor.action.goToTypeDefinition"));
    // A registration for another language does not enable it.
    server_runs(
        &h,
        cx,
        "fake.register",
        json!(["t", "textDocument/typeDefinition", {"documentSelector": [{"language": "go"}]}]),
    );
    cx.run_until_parked();
    std::thread::sleep(Duration::from_millis(50));
    cx.run_until_parked();
    assert!(!h.context_true(cx, "editorHasTypeDefinitionProvider"));
    server_runs(
        &h,
        cx,
        "fake.register",
        json!(["t2", "textDocument/typeDefinition", {"documentSelector": [{"pattern": "**/*.rs"}]}]),
    );
    until(cx, "the type definition key", |cx| {
        h.context_true(cx, "editorHasTypeDefinitionProvider")
    });
    assert!(row_enabled(&h, cx, "editor.action.goToTypeDefinition"));
    server_runs(
        &h,
        cx,
        "fake.unregister",
        json!(["d", "textDocument/declaration"]),
    );
    until(cx, "the declaration key to go", |cx| {
        !h.context_true(cx, "editorHasDeclarationProvider")
    });
}

fn channel_text(
    h: &support::Harness,
    cx: &mut TestAppContext,
    id: &str,
) -> Vec<(Option<LogLevel>, String)> {
    h.window
        .update(cx, |wb, _, _| {
            let hub = wb.output_hub();
            let hub = hub.lock().unwrap();
            hub.get(&ChannelId(id.into()))
                .map(|c| c.lines().map(|l| (l.level, l.text.clone())).collect())
                .unwrap_or_default()
        })
        .unwrap()
}

/// Let the log poll run (its timer is the test clock's).
fn poll(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_millis(600));
    cx.run_until_parked();
}

fn log_polls(h: &support::Harness, cx: &mut TestAppContext) -> usize {
    h.window
        .update(cx, |wb, _, _| wb.lsp_log_polls_for_test())
        .unwrap()
}

/// FW-17: no timer wakes the window to read logs while no server runs; once one runs its
/// log is polled.
#[gpui::test]
fn the_log_poll_sleeps_while_no_server_runs(cx: &mut TestAppContext) {
    let h = setup(cx, &["--stderr", "booting up"]);
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(10));
    cx.run_until_parked();
    assert_eq!(log_polls(&h, cx), 0, "no server, no poll");
    let p = h.file("a.rs", "fn a() {}\n");
    h.open(cx, &p);
    ready(&h, cx);
    let before = log_polls(&h, cx);
    poll(cx);
    poll(cx);
    assert!(
        log_polls(&h, cx) >= before + 2,
        "a running server's log is polled"
    );
    until(cx, "the boot line", |cx| {
        poll(cx);
        channel_text(&h, cx, "lsp:Fake")
            .iter()
            .any(|(_, t)| t.ends_with("[error] booting up"))
    });
}

/// G2F1 I-2: a server that is still in `initialize` is polled too; its boot output reaches
/// its channel as it comes, before `initialized` (VS Code shows stderr on its `data` event).
#[gpui::test]
fn a_starting_servers_stderr_reaches_its_channel_before_it_initializes(cx: &mut TestAppContext) {
    // The line is written while `initialize` waits for its 15 s reply.
    let h = setup(
        cx,
        &["--init-stderr", "booting up", "--init-delay", "15000"],
    );
    let p = h.file("a.rs", "fn a() {}\n");
    h.open(cx, &p);
    // At most 20 polls (12 s of the test clock): the hub's 30 s idle check, which drains
    // the logs too, never fires here.
    let mut seen = false;
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(50));
        poll(cx);
        seen = channel_text(&h, cx, "lsp:Fake")
            .iter()
            .any(|(_, t)| t.ends_with("[error] booting up"));
        if seen {
            break;
        }
    }
    assert!(seen, "the boot line while the server starts");
    let initialized = h
        .window
        .update(cx, |wb, _, _| {
            wb.active_document()
                .is_some_and(|d| wb.server_for(d.id).is_some())
        })
        .unwrap();
    assert!(!initialized, "the line came before `initialized`");
    assert!(log_polls(&h, cx) > 0, "the starting server is polled");
}

#[gpui::test]
fn each_server_has_an_output_channel_with_its_stderr_and_log_messages(cx: &mut TestAppContext) {
    let h = setup(cx, &["--stderr", "booting up"]);
    let p = h.file("a.rs", "fn a() {}\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the channel's lines", |cx| {
        poll(cx);
        let lines = channel_text(&h, cx, "lsp:Fake");
        // A stderr line is logged at Error level; a `Log` message is an Info line.
        lines
            .iter()
            .any(|(l, t)| *l == Some(LogLevel::Error) && t.ends_with("[error] booting up"))
            && lines
                .iter()
                .any(|(l, t)| *l == Some(LogLevel::Info) && t.contains("configuration"))
    });
    let (label, kind) = h
        .window
        .update(cx, |wb, _, _| {
            let hub = wb.output_hub();
            let hub = hub.lock().unwrap();
            let info = hub.info(&ChannelId("lsp:Fake".into())).unwrap().clone();
            (info.label, info.kind)
        })
        .unwrap();
    assert_eq!(label, "Fake");
    assert_eq!(kind, nv_output::ChannelKind::Log);
    // The server's thread can still be writing: wait until the channel has stopped growing
    // (the same count over 200 ms of real time, polled each time), within a deadline.
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let (mut count, mut since) = (
        channel_text(&h, cx, "lsp:Fake").len(),
        std::time::Instant::now(),
    );
    while since.elapsed() < Duration::from_millis(200) {
        assert!(
            std::time::Instant::now() < deadline,
            "the channel kept growing: {count} lines"
        );
        std::thread::sleep(Duration::from_millis(20));
        poll(cx);
        let now = channel_text(&h, cx, "lsp:Fake").len();
        if now != count {
            (count, since) = (now, std::time::Instant::now());
        }
    }
    // A line is copied once, however often the log is polled.
    poll(cx);
    poll(cx);
    assert_eq!(channel_text(&h, cx, "lsp:Fake").len(), count);
}

#[gpui::test]
fn restarting_a_server_keeps_its_channel(cx: &mut TestAppContext) {
    let h = setup(cx, &["--stderr", "booting up"]);
    let p = h.file("a.rs", "fn a() {}\n");
    h.open(cx, &p);
    ready(&h, cx);
    let booted = |cx: &mut TestAppContext| {
        channel_text(&h, cx, "lsp:Fake")
            .iter()
            .filter(|(_, t)| t.ends_with("[error] booting up"))
            .count()
    };
    until(cx, "the first boot line", |cx| {
        poll(cx);
        booted(cx) == 1
    });
    let first = h
        .window
        .update(cx, |wb, _, _| {
            let id = wb.active_document().unwrap().id;
            wb.server_for(id).unwrap().server.id()
        })
        .unwrap();
    h.window
        .update(cx, |wb, _, cx| wb.restart_language_servers(cx))
        .unwrap();
    until(cx, "the new server", |cx| {
        h.window
            .update(cx, |wb, _, _| {
                let id = wb.active_document().unwrap().id;
                wb.server_for(id).is_some_and(|s| s.server.id() != first)
            })
            .unwrap()
    });
    // One channel, with the old server's line and the new one's.
    until(cx, "both boot lines", |cx| {
        poll(cx);
        booted(cx) == 2
    });
    let channels = h
        .window
        .update(cx, |wb, _, _| {
            wb.output_hub()
                .lock()
                .unwrap()
                .registered()
                .iter()
                .filter(|i| i.id.0.starts_with("lsp:"))
                .count()
        })
        .unwrap();
    assert_eq!(channels, 1);
    let _ = server_log(&h, cx);
}

fn watched(h: &support::Harness, cx: &mut TestAppContext) -> Vec<String> {
    server_log(h, cx)
        .into_iter()
        .filter(|l| l.starts_with("watched "))
        .collect()
}

fn disk_changed(h: &support::Harness, cx: &mut TestAppContext, paths: &[std::path::PathBuf]) {
    let paths = paths.to_vec();
    h.window
        .update(cx, |wb, window, cx| {
            wb.on_disk_changes(&paths, false, window, cx)
        })
        .unwrap();
}

fn queued(h: &support::Harness, cx: &mut TestAppContext) -> usize {
    h.window
        .update(cx, |wb, _, _| wb.lsp_watch_queued())
        .unwrap()
}

#[gpui::test]
fn disk_changes_reach_a_watching_server_in_one_debounced_batch(cx: &mut TestAppContext) {
    let h = setup(cx, &["--register-watch", "**/*.toml"]);
    let p = h.file("a.rs", "fn a() {}\n");
    let cargo = h.file("Cargo.toml", "[package]\n");
    let other = h.file("notes.txt", "x\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the watchers", |cx| {
        h.window
            .update(cx, |wb, _, _| {
                let id = wb.active_document().unwrap().id;
                wb.server_for(id)
                    .is_some_and(|s| s.server.registrations().watcher_count() > 0)
            })
            .unwrap()
    });
    // A burst: queued, and nothing is sent before the debounce passes.
    disk_changed(&h, cx, &[cargo.clone(), other.clone()]);
    disk_changed(&h, cx, std::slice::from_ref(&cargo));
    assert_eq!(queued(&h, cx), 2);
    assert!(watched(&h, cx).is_empty());
    cx.executor().advance_clock(Duration::from_millis(150));
    until(cx, "the notification", |cx| !watched(&h, cx).is_empty());
    std::thread::sleep(Duration::from_millis(100));
    let lines = watched(&h, cx);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].ends_with("Cargo.toml"), "{lines:?}");
    assert_eq!(queued(&h, cx), 0);
}

#[gpui::test]
fn git_internals_and_watcher_excluded_folders_are_not_queued_for_the_servers(
    cx: &mut TestAppContext,
) {
    let h = setup(cx, &["--register-watch", "**"]);
    let p = h.file("a.rs", "fn a() {}\n");
    // `files.watcherExclude` applies under the window's folder.
    support::git::open_folder(&h, cx, &h.dir);
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the watchers", |cx| {
        h.window
            .update(cx, |wb, _, _| {
                let id = wb.active_document().unwrap().id;
                wb.server_for(id)
                    .is_some_and(|s| s.server.registrations().watcher_count() > 0)
            })
            .unwrap()
    });
    let git = h.dir.join(".git").join("objects").join("ab");
    let head = h.dir.join(".git").join("HEAD");
    // `files.watcherExclude`'s default (the bundle's, which has no `node_modules`).
    let module = h.dir.join(".hg").join("store").join("data");
    disk_changed(&h, cx, &[git, head, module]);
    assert_eq!(queued(&h, cx), 0, "neither .git nor .hg/store is queued");
    disk_changed(&h, cx, &[h.dir.join("src.rs")]);
    assert_eq!(queued(&h, cx), 1);
}

#[gpui::test]
fn nothing_is_queued_when_no_server_watches_files(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn a() {}\n");
    h.open(cx, &p);
    ready(&h, cx);
    let many: Vec<_> = (0..500).map(|i| h.dir.join(format!("f{i}.toml"))).collect();
    disk_changed(&h, cx, &many);
    assert_eq!(queued(&h, cx), 0);
}

#[gpui::test]
fn the_queue_never_holds_more_than_its_bound(cx: &mut TestAppContext) {
    let h = setup(cx, &["--register-watch", "**/*.toml"]);
    let p = h.file("a.rs", "fn a() {}\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the watchers", |cx| {
        h.window
            .update(cx, |wb, _, _| {
                let id = wb.active_document().unwrap().id;
                wb.server_for(id)
                    .is_some_and(|s| s.server.registrations().watcher_count() > 0)
            })
            .unwrap()
    });
    let many: Vec<_> = (0..nv_lsp::watch::MAX_QUEUED + 500)
        .map(|i| h.dir.join(format!("f{i}.toml")))
        .collect();
    disk_changed(&h, cx, &many);
    assert_eq!(queued(&h, cx), nv_lsp::watch::MAX_QUEUED);
}

#[gpui::test]
fn a_watch_batch_that_finds_the_app_busy_is_still_sent(cx: &mut TestAppContext) {
    let h = setup(cx, &["--register-watch", "**/*.toml"]);
    let p = h.file("a.rs", "fn a() {}\n");
    let cargo = h.file("Cargo.toml", "[package]\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the watchers", |cx| {
        h.window
            .update(cx, |wb, _, _| {
                let id = wb.active_document().unwrap().id;
                wb.server_for(id)
                    .is_some_and(|s| s.server.registrations().watcher_count() > 0)
            })
            .unwrap()
    });
    disk_changed(&h, cx, std::slice::from_ref(&cargo));
    assert_eq!(queued(&h, cx), 1);
    // The debounce ends inside an update of the window.
    crate::busy_app::elapse_while_busy(&h, cx, Duration::from_millis(150));
    crate::busy_app::next_frame(cx);
    until(cx, "the notification", |cx| !watched(&h, cx).is_empty());
    assert_eq!(queued(&h, cx), 0);
}
