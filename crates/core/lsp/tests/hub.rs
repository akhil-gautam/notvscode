mod common;

use nv_lsp::lsp::{self, request::Request};
use nv_lsp::{
    HubConfig, HubEvent, LspHub, ProcessLauncher, Registry, SearchPath, ServerRequest, ServerSpec,
};
use nv_text::{ChangeSet, Rope};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn hub(args: &[&str]) -> LspHub {
    let mut hub = LspHub::new(HubConfig {
        registry: Registry {
            specs: vec![ServerSpec::new("Fake", &["fake"], &[("nv-fake-lsp", args)])],
        },
        search: SearchPath::Verbatim,
        launcher: Arc::new(common::fake_launcher),
    });
    hub.set_workspace(Some(PathBuf::from("/ws")));
    hub
}

fn path(name: &str) -> PathBuf {
    PathBuf::from("/ws").join(name)
}

/// Feed server events to the hub until `done` holds; the events it produced are returned.
/// `clock` gives the arrival time of the n-th event.
fn pump_with(
    hub: &mut LspHub,
    what: &str,
    mut clock: impl FnMut(&nv_lsp::ServerEvent) -> Instant,
    mut done: impl FnMut(&LspHub, &[HubEvent]) -> bool,
) -> Vec<HubEvent> {
    let rx = hub.server_events();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut out = Vec::new();
    loop {
        out.extend(hub.take_events());
        if done(hub, &out) {
            return out;
        }
        match rx.try_recv() {
            Ok((id, ev)) => {
                let now = clock(&ev);
                hub.handle(id, ev, now);
            }
            Err(_) => {
                assert!(Instant::now() < deadline, "timed out waiting for {what}");
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
}

fn pump(
    hub: &mut LspHub,
    what: &str,
    done: impl FnMut(&LspHub, &[HubEvent]) -> bool,
) -> Vec<HubEvent> {
    pump_with(hub, what, |_| Instant::now(), done)
}

fn ready(hub: &mut LspHub, p: &Path) {
    pump(hub, "the server to initialize", |h, _| {
        h.server_for(p).is_some()
    });
}

/// The server's copy of the document.
fn server_text(hub: &LspHub, p: &Path) -> Option<String> {
    let server = hub.server_for(p).expect("server runs").server;
    let uri = nv_lsp::path_to_uri(p);
    futures::executor::block_on(
        server.request::<common::DocumentText>(serde_json::json!({ "uri": uri.as_str() })),
    )
    .expect("fake answers")
}

enum OpenDocuments {}
impl Request for OpenDocuments {
    type Params = serde_json::Value;
    type Result = Vec<String>;
    const METHOD: &'static str = "fake/openDocuments";
}

fn edit(text: &Rope, range: std::ops::Range<usize>, insert: &str) -> (ChangeSet, Rope) {
    let cs = ChangeSet::from_edits(text.len_bytes(), &[(range, insert)]);
    let mut after = text.clone();
    cs.apply(&mut after).unwrap();
    (cs, after)
}

#[test]
fn a_document_opened_before_the_server_is_ready_reaches_it_with_later_edits() {
    let mut hub = hub(&["--init-delay", "100"]);
    let p = path("a.fake");
    let text = Rope::from_str("héllo 😀 world\nsecond");
    hub.open(&p, "fake", &text);
    assert!(hub.server_for(&p).is_none(), "still initializing");
    let (cs1, t1) = edit(&text, 11..11, "big ");
    let (cs2, t2) = edit(&t1, 0..1, "H");
    hub.change(&p, &[cs1, cs2], &t2);
    ready(&mut hub, &p);
    assert_eq!(
        server_text(&hub, &p).as_deref(),
        Some(t2.to_string().as_str())
    );
    assert_eq!(hub.document(&p).unwrap().version, 2);
}

/// A document opened again (after a reload) goes on from its version, not from 1: an answer the
/// server computed for the text before is for a version the document no longer has.
#[test]
fn a_document_opened_again_keeps_its_version_going_up() {
    let mut hub = hub(&[]);
    let p = path("a.fake");
    let text = Rope::from_str("one");
    hub.open(&p, "fake", &text);
    ready(&mut hub, &p);
    let (cs, after) = edit(&text, 0..0, "x");
    hub.change(&p, &[cs], &after);
    let before = hub.document(&p).unwrap().version;
    assert_eq!(before, 2);
    hub.open(&p, "fake", &Rope::from_str("reloaded"));
    assert!(hub.document(&p).unwrap().version > before);
    // A document that was closed in between starts afresh, as a new file.
    hub.close(&p);
    hub.open(&p, "fake", &Rope::from_str("again"));
    assert_eq!(hub.document(&p).unwrap().version, 1);
}

#[test]
fn incremental_edits_after_astral_characters_keep_the_server_in_step() {
    let mut hub = hub(&[]);
    let p = path("a.fake");
    let mut text = Rope::from_str("😀a\r\nb😀c\nend");
    hub.open(&p, "fake", &text);
    ready(&mut hub, &p);
    // Two batches of several edits each, on lines after CRLF and emoji.
    let (cs1, t1) = edit(&text, 5..5, "x");
    let (cs2, t2) = edit(&t1, 9..13, "🎉");
    hub.change(&p, &[cs1, cs2], &t2);
    text = t2;
    let (cs3, t3) = edit(&text, text.len_bytes() - 3..text.len_bytes(), "");
    hub.change(&p, &[cs3], &t3);
    assert_eq!(
        server_text(&hub, &p).as_deref(),
        Some(t3.to_string().as_str())
    );
    assert_eq!(hub.document(&p).unwrap().version, 3);
}

#[test]
fn a_full_sync_server_gets_the_whole_text() {
    let mut hub = hub(&["--full-sync"]);
    let p = path("a.fake");
    let text = Rope::from_str("one two");
    hub.open(&p, "fake", &text);
    ready(&mut hub, &p);
    let (cs, after) = edit(&text, 3..3, " and");
    hub.change(&p, &[cs], &after);
    assert_eq!(server_text(&hub, &p).as_deref(), Some("one and two"));
}

#[test]
fn edits_that_do_not_fit_the_hubs_copy_send_the_whole_text() {
    let mut hub = hub(&[]);
    let p = path("a.fake");
    hub.open(&p, "fake", &Rope::from_str("abc"));
    ready(&mut hub, &p);
    // A change set for a different text (the owner missed an edit).
    let stale = ChangeSet::from_edits(10, &[(0..1, "z")]);
    hub.change(&p, &[stale], &Rope::from_str("fresh text"));
    assert_eq!(server_text(&hub, &p).as_deref(), Some("fresh text"));
}

#[test]
fn diagnostics_and_configuration_requests_reach_the_owner() {
    let mut hub = hub(&[]);
    let p = path("a.fake");
    hub.open(&p, "fake", &Rope::from_str("an error here"));
    let events = pump(&mut hub, "diagnostics and configuration", |_, evs| {
        let diags = evs.iter().any(
            |e| matches!(e, HubEvent::Diagnostics { diagnostics, .. } if !diagnostics.is_empty()),
        );
        let config = evs.iter().any(|e| {
            matches!(
                e,
                HubEvent::Request {
                    request: ServerRequest::Configuration(..),
                    ..
                }
            )
        });
        diags && config
    });
    let (path_seen, server, diagnostics) = events
        .iter()
        .find_map(|e| match e {
            HubEvent::Diagnostics {
                path,
                server,
                diagnostics,
                ..
            } if !diagnostics.is_empty() => {
                Some((path.clone(), server.clone(), diagnostics.clone()))
            }
            _ => None,
        })
        .unwrap();
    assert_eq!(path_seen, p);
    assert_eq!(server, "Fake");
    assert_eq!(diagnostics[0].message, "found error");
    assert_eq!(diagnostics[0].range.start, lsp::Position::new(0, 3));
}

#[test]
fn close_and_save_reach_the_server() {
    let mut hub = hub(&[]);
    let a = path("a.fake");
    let b = path("b.fake");
    hub.open(&a, "fake", &Rope::from_str("a"));
    hub.open(&b, "fake", &Rope::from_str("b"));
    ready(&mut hub, &a);
    hub.save(&a);
    hub.close(&b);
    let server = hub.server_for(&a).unwrap().server;
    let open =
        futures::executor::block_on(server.request::<OpenDocuments>(serde_json::Value::Null))
            .unwrap();
    assert_eq!(open, vec![nv_lsp::path_to_uri(&a).as_str().to_string()]);
    let saved = format!("saved {}", nv_lsp::path_to_uri(&a).as_str());
    let deadline = Instant::now() + Duration::from_secs(10);
    while !server.log().contains(&saved) {
        assert!(Instant::now() < deadline, "no didSave: {:?}", server.log());
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(hub.running(), vec!["Fake"], "one server for both files");
}

#[test]
fn files_outside_the_workspace_get_a_server_rooted_at_their_folder() {
    let mut hub = hub(&[]);
    hub.open(&path("a.fake"), "fake", &Rope::from_str("a"));
    hub.open(Path::new("/elsewhere/b.fake"), "fake", &Rope::from_str("b"));
    hub.open(Path::new("/ws/c.txt"), "plaintext", &Rope::from_str("c"));
    assert_eq!(hub.running().len(), 2);
    assert!(
        hub.take_events().is_empty(),
        "plain text has no server, and says nothing"
    );
}

/// A server that exits before `initialize` completes is reported with its last stderr
/// line (the spec's "{name} failed to start: {last stderr line}").
#[test]
fn a_server_that_dies_during_initialize_reports_its_last_stderr_line() {
    let mut hub = hub(&[
        "--stderr",
        "error: Unknown binary 'fake' in toolchain",
        "--die-on-init",
    ]);
    let p = path("a.fake");
    hub.open(&p, "fake", &Rope::from_str("x"));
    let events = pump(&mut hub, "the failure", |_, events| {
        events.iter().any(|e| matches!(e, HubEvent::Failed { .. }))
    });
    let message = events
        .iter()
        .find_map(|e| match e {
            HubEvent::Failed { message, .. } => Some(message.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        message,
        "Fake failed to start: error: Unknown binary 'fake' in toolchain"
    );
}

#[test]
fn a_missing_server_is_reported_once() {
    let mut hub = LspHub::new(HubConfig {
        registry: Registry {
            specs: vec![ServerSpec::new(
                "Fake",
                &["fake"],
                &[("nv-no-such-server-program", &[])],
            )],
        },
        search: SearchPath::Dirs(vec![]),
        launcher: Arc::new(ProcessLauncher),
    });
    hub.open(&path("a.fake"), "fake", &Rope::from_str("a"));
    hub.open(&path("b.fake"), "fake", &Rope::from_str("b"));
    let events = hub.take_events();
    assert_eq!(events.len(), 1, "{events:?}");
    assert!(
        matches!(&events[0], HubEvent::Missing { language, server } if language == "fake" && server == "Fake")
    );
    assert!(hub.running().is_empty());
    assert!(hub.server_for(&path("a.fake")).is_none());
}

#[test]
fn a_program_that_vanished_after_the_search_counts_as_missing() {
    let mut hub = LspHub::new(HubConfig {
        registry: Registry {
            specs: vec![ServerSpec::new(
                "Fake",
                &["fake"],
                &[("/nonexistent/nv-no-such-server-program", &[])],
            )],
        },
        search: SearchPath::Verbatim,
        launcher: Arc::new(ProcessLauncher),
    });
    hub.open(&path("a.fake"), "fake", &Rope::from_str("a"));
    let events = hub.take_events();
    assert!(
        matches!(events.as_slice(), [HubEvent::Missing { .. }]),
        "{events:?}"
    );
}

#[test]
fn a_restart_whose_program_vanished_is_reported_missing() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    // The first launch works; the program is gone by the time of the restart.
    let launches = Arc::new(AtomicUsize::new(0));
    let seen = launches.clone();
    let mut hub = LspHub::new(HubConfig {
        registry: Registry {
            specs: vec![ServerSpec::new(
                "Fake",
                &["fake"],
                &[("nv-fake-lsp", &["--crash-on", "boom"])],
            )],
        },
        search: SearchPath::Verbatim,
        launcher: Arc::new(
            move |command: &nv_lsp::ServerCommand,
                  root: &Path|
                  -> std::io::Result<nv_lsp::Transport> {
                if seen.fetch_add(1, Ordering::SeqCst) == 0 {
                    common::fake_launcher(command, root)
                } else {
                    Err(std::io::ErrorKind::NotFound.into())
                }
            },
        ),
    });
    hub.set_workspace(Some(PathBuf::from("/ws")));
    let p = path("a.fake");
    let text = Rope::from_str("fine");
    hub.open(&p, "fake", &text);
    ready(&mut hub, &p);
    let (cs, after) = edit(&text, 4..4, " boom");
    hub.change(&p, &[cs], &after);
    let events = pump(&mut hub, "the report", |_, evs| {
        evs.iter().any(|e| matches!(e, HubEvent::Missing { .. }))
    });
    assert!(
        events.iter().any(|e| matches!(e,
            HubEvent::Missing { language, server } if language == "fake" && server == "Fake")),
        "{events:?}"
    );
    assert!(hub.running().is_empty());
    assert_eq!(launches.load(Ordering::SeqCst), 2);
}

fn count_exits(ev: &nv_lsp::ServerEvent, exits: &Cell<u32>) {
    if matches!(ev, nv_lsp::ServerEvent::Exited(_)) {
        exits.set(exits.get() + 1);
    }
}

#[test]
fn a_server_that_keeps_crashing_is_restarted_four_times_then_left_down() {
    let mut hub = hub(&["--crash-on", "boom"]);
    let p = path("a.fake");
    let text = Rope::from_str("fine");
    hub.open(&p, "fake", &text);
    ready(&mut hub, &p);
    // Every restarted server gets the document again, sees "boom" and crashes.
    let (cs, after) = edit(&text, 4..4, " boom");
    hub.change(&p, &[cs], &after);
    let exits = Cell::new(0);
    let events = pump_with(
        &mut hub,
        "the server to be given up",
        |ev| {
            count_exits(ev, &exits);
            Instant::now()
        },
        |_, evs| evs.iter().any(|e| matches!(e, HubEvent::Failed { .. })),
    );
    assert_eq!(exits.get(), 5);
    let message = events
        .iter()
        .find_map(|e| match e {
            HubEvent::Failed { message, .. } => Some(message.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        message,
        "The Fake server crashed 5 times in the last 3 minutes. The server will not be restarted. See the output for more information."
    );
    assert!(hub.running().is_empty());
    // Opening another file does not start it again.
    hub.open(&path("b.fake"), "fake", &Rope::from_str("b"));
    assert!(hub.running().is_empty());

    // The restart command tries again, with the document as it is now.
    let (cs, fixed) = edit(&after, 4..9, "");
    hub.change(&p, &[cs], &fixed);
    hub.restart(Some(&p));
    ready(&mut hub, &p);
    assert_eq!(server_text(&hub, &p).as_deref(), Some("fine"));
    assert_eq!(server_text(&hub, &path("b.fake")).as_deref(), Some("b"));
}

#[test]
fn crashes_spread_over_more_than_three_minutes_keep_restarting() {
    let mut hub = hub(&["--crash-on", "boom"]);
    let p = path("a.fake");
    hub.open(&p, "fake", &Rope::from_str("boom"));
    let start = Instant::now();
    let exits = Cell::new(0);
    pump_with(
        &mut hub,
        "seven crashes",
        |ev| {
            count_exits(ev, &exits);
            start + Duration::from_secs(61) * exits.get()
        },
        |_, evs| {
            assert!(!evs.iter().any(|e| matches!(e, HubEvent::Failed { .. })));
            exits.get() >= 7
        },
    );
    assert_eq!(hub.running(), vec!["Fake"]);
    hub.shutdown();
}

#[test]
fn another_workspace_folder_moves_documents_to_servers_rooted_there() {
    let mut hub = hub(&[]);
    let p = PathBuf::from("/other/src/a.fake");
    hub.open(&p, "fake", &Rope::from_str("x"));
    ready(&mut hub, &p);
    let before = hub.server_for(&p).unwrap().server.id();
    hub.set_workspace(Some(PathBuf::from("/other")));
    ready(&mut hub, &p);
    assert_ne!(hub.server_for(&p).unwrap().server.id(), before);
    assert_eq!(server_text(&hub, &p).as_deref(), Some("x"));
    assert_eq!(hub.running(), vec!["Fake"], "the old server stopped");
    let running = hub.running().len();
    hub.set_workspace(Some(PathBuf::from("/other")));
    assert_eq!(
        hub.running().len(),
        running,
        "the same folder changes nothing"
    );
}

#[test]
fn restart_all_replaces_every_server() {
    let mut hub = hub(&[]);
    let p = path("a.fake");
    hub.open(&p, "fake", &Rope::from_str("x"));
    ready(&mut hub, &p);
    let before = hub.server_for(&p).unwrap().server.id();
    hub.restart(None);
    let events = hub.take_events();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, HubEvent::Stopped { server_id } if *server_id == before)),
        "the old server's diagnostics go: {events:?}"
    );
    ready(&mut hub, &p);
    assert_ne!(hub.server_for(&p).unwrap().server.id(), before);
    assert_eq!(server_text(&hub, &p).as_deref(), Some("x"));
    assert_eq!(hub.running().len(), 1);
}

#[test]
fn a_document_over_the_sync_limit_is_never_opened_in_a_server() {
    let mut hub = hub(&[]);
    let small = path("small.fake");
    let big = path("big.fake");
    // VS Code's `isTooLargeForSyncing`: past 50 MiB the extension host never hears of it.
    let text = Rope::from_str(&"a".repeat(nv_lsp::MAX_SYNC_BYTES + 1));
    assert!(!hub.open(&big, "fake", &text));
    assert!(hub.open(&small, "fake", &Rope::from_str("small")));
    ready(&mut hub, &small);
    assert!(hub.server_for(&big).is_none());
    assert_eq!(server_text(&hub, &small).as_deref(), Some("small"));
    let server = hub.server_for(&small).expect("server runs").server;
    let uri = nv_lsp::path_to_uri(&big);
    let heard = futures::executor::block_on(
        server.request::<common::DocumentText>(serde_json::json!({ "uri": uri.as_str() })),
    )
    .expect("fake answers");
    assert_eq!(heard, None);
    // A document at the limit is still synced.
    let edge = path("edge.fake");
    assert!(hub.open(&edge, "fake", &Rope::from_str("x")));
}

/// An executable named `name` in a fresh directory: a program the search can find.
fn install(dir: &Path, name: &str) {
    use std::os::unix::fs::PermissionsExt;
    let program = dir.join(name);
    std::fs::write(&program, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn missing_server_hub(bin: &Path) -> LspHub {
    let mut hub = LspHub::new(HubConfig {
        registry: Registry {
            specs: vec![ServerSpec::new(
                "Fake",
                &["fake", "fake2"],
                &[("nv-fake-lsp", &[])],
            )],
        },
        search: SearchPath::Dirs(vec![bin.to_path_buf()]),
        launcher: Arc::new(common::fake_launcher),
    });
    hub.set_workspace(Some(PathBuf::from("/ws")));
    hub
}

#[test]
fn a_restart_starts_a_server_that_was_missing_and_says_so() {
    let bin = tempfile::tempdir().unwrap();
    let mut hub = missing_server_hub(bin.path());
    let (a, b) = (path("a.fake"), path("b.fake2"));
    hub.open(&a, "fake", &Rope::from_str("a"));
    hub.open(&b, "fake2", &Rope::from_str("b"));
    let events = hub.take_events();
    assert!(
        matches!(events.as_slice(), [HubEvent::Missing { server, .. }] if server == "Fake"),
        "{events:?}"
    );
    assert_eq!(hub.server_name("fake2"), Some("Fake"));
    // Still not installed: a restart reports it again and starts nothing.
    hub.restart(None);
    let events = hub.take_events();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, HubEvent::Missing { server, .. } if server == "Fake")),
        "{events:?}"
    );
    assert!(hub.running().is_empty());
    // Installed: the restart starts it for every document that waited for it.
    install(bin.path(), "nv-fake-lsp");
    hub.restart(None);
    let events = pump(&mut hub, "the server to start", |h, _| {
        h.server_for(&a).is_some() && h.server_for(&b).is_some()
    });
    assert_eq!(hub.running(), ["Fake"]);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, HubEvent::Started { server } if server == "Fake")),
        "{events:?}"
    );
    assert_eq!(server_text(&hub, &a).as_deref(), Some("a"));
}

#[test]
fn opening_a_document_after_the_install_starts_the_server_too() {
    let bin = tempfile::tempdir().unwrap();
    let mut hub = missing_server_hub(bin.path());
    hub.open(&path("a.fake"), "fake", &Rope::from_str("a"));
    hub.take_events();
    install(bin.path(), "nv-fake-lsp");
    let b = path("b.fake");
    hub.open(&b, "fake", &Rope::from_str("b"));
    let events = pump(&mut hub, "the server to start", |h, _| {
        h.server_for(&b).is_some()
    });
    assert!(
        events
            .iter()
            .any(|e| matches!(e, HubEvent::Started { server } if server == "Fake")),
        "{events:?}"
    );
}

#[test]
fn files_outside_the_workspace_share_one_running_server_per_spec() {
    let mut hub = hub(&[]);
    let (a, b, c, d) = (
        path("a.fake"),
        PathBuf::from("/elsewhere/b.fake"),
        PathBuf::from("/other/place/c.fake"),
        PathBuf::from("/third/d.fake"),
    );
    for (p, text) in [(&a, "a"), (&b, "b"), (&c, "c"), (&d, "d")] {
        hub.open(p, "fake", &Rope::from_str(text));
    }
    // The workspace server, and one for everything outside it.
    assert_eq!(hub.running().len(), 2, "{:?}", hub.running());
    for p in [&a, &b, &c, &d] {
        ready(&mut hub, p);
    }
    let id = |p: &Path| hub.server_for(p).unwrap().server.id();
    assert_eq!(id(&b), id(&c));
    assert_eq!(id(&c), id(&d));
    assert_ne!(id(&a), id(&b));
    assert_eq!(server_text(&hub, &d).as_deref(), Some("d"));
    assert_eq!(server_text(&hub, &b).as_deref(), Some("b"));
}

#[test]
fn a_server_outside_the_workspace_with_no_open_documents_stops_after_five_minutes() {
    use nv_lsp::IDLE_TIMEOUT;
    let mut hub = hub(&[]);
    let outside = |name: &str| PathBuf::from("/elsewhere").join(name);
    let (a, b) = (outside("a.fake"), outside("b.fake"));
    hub.open(&a, "fake", &Rope::from_str("a"));
    hub.open(&b, "fake", &Rope::from_str("b"));
    ready(&mut hub, &a);
    let t0 = Instant::now();
    // Busy: nothing stops.
    hub.stop_idle(t0);
    hub.stop_idle(t0 + IDLE_TIMEOUT * 2);
    assert_eq!(hub.running().len(), 1);
    hub.close(&a);
    hub.stop_idle(t0 + IDLE_TIMEOUT * 2);
    assert_eq!(hub.running().len(), 1, "one document is still open");
    hub.close(&b);
    let t1 = t0 + IDLE_TIMEOUT * 3;
    hub.stop_idle(t1);
    hub.stop_idle(t1 + IDLE_TIMEOUT - Duration::from_secs(1));
    assert_eq!(hub.running().len(), 1, "not yet");
    // A document opening in the meantime keeps it.
    hub.open(&a, "fake", &Rope::from_str("a"));
    hub.stop_idle(t1 + IDLE_TIMEOUT * 2);
    assert_eq!(hub.running().len(), 1);
    hub.close(&a);
    let t2 = t1 + IDLE_TIMEOUT * 3;
    hub.stop_idle(t2);
    let events = hub.take_events();
    hub.stop_idle(t2 + IDLE_TIMEOUT);
    assert!(hub.running().is_empty());
    assert!(
        hub.take_events()
            .iter()
            .any(|e| matches!(e, HubEvent::Stopped { .. })),
        "{events:?}"
    );
    // The next document starts it again.
    hub.open(&a, "fake", &Rope::from_str("again"));
    ready(&mut hub, &a);
    assert_eq!(server_text(&hub, &a).as_deref(), Some("again"));
}

/// The workspace's own server stays: workspace symbol search asks it with no document of
/// the language open.
#[test]
fn the_workspace_server_is_not_stopped_when_idle() {
    use nv_lsp::IDLE_TIMEOUT;
    let mut hub = hub(&[]);
    let a = path("a.fake");
    hub.open(&a, "fake", &Rope::from_str("a"));
    ready(&mut hub, &a);
    hub.close(&a);
    let t0 = Instant::now();
    hub.stop_idle(t0);
    hub.stop_idle(t0 + IDLE_TIMEOUT * 3);
    assert_eq!(hub.running().len(), 1);
    assert!(
        !hub.servers().is_empty(),
        "still answers workspace requests"
    );
}

#[test]
fn diagnostics_for_an_older_version_of_the_document_are_dropped() {
    let mut hub = hub(&[]);
    let p = path("a.fake");
    let text = Rope::from_str("one");
    hub.open(&p, "fake", &text);
    ready(&mut hub, &p);
    let (cs, after) = edit(&text, 3..3, " two");
    hub.change(&p, &[cs], &after);
    hub.take_events();
    let version = hub.document(&p).unwrap().version;
    assert_eq!(version, 2);
    let id = hub.server_for(&p).unwrap().server.id();
    let publish = |hub: &mut LspHub, version: Option<i32>| {
        hub.handle(
            id,
            nv_lsp::ServerEvent::Diagnostics(lsp::PublishDiagnosticsParams {
                uri: nv_lsp::path_to_uri(&p),
                diagnostics: Vec::new(),
                version,
            }),
            Instant::now(),
        );
        hub.take_events()
            .iter()
            .filter(|e| matches!(e, HubEvent::Diagnostics { .. }))
            .count()
    };
    // Computed for the text before the last edit: stale.
    assert_eq!(publish(&mut hub, Some(1)), 0);
    assert_eq!(publish(&mut hub, Some(version)), 1);
    // No version, or a file the hub has not open, is not judged.
    assert_eq!(publish(&mut hub, None), 1);
}

/// Servers that are asked for while the login shell is still being read wait for it on a
/// background thread instead of being reported missing, then start with its `PATH`.
#[test]
fn a_server_asked_for_before_the_login_environment_is_ready_starts_when_it_is() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    install(&bin, "nv-fake-lsp");
    let shell = dir.path().join("shell");
    std::fs::write(
        &shell,
        format!(
            "#!/bin/sh\nsleep 1\nprintf '%s' {m}; printf 'PATH={b}\\0'; printf '%s' {m}\n",
            m = nv_lsp::shell_env::MARKER,
            b = bin.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
    let login = nv_lsp::shell_env::LoginEnv::new(shell, Duration::from_secs(10));
    login.start();
    let mut hub = LspHub::new(HubConfig {
        registry: Registry {
            specs: vec![ServerSpec::new("Fake", &["fake"], &[("nv-fake-lsp", &[])])],
        },
        search: SearchPath::login(login),
        launcher: Arc::new(common::fake_launcher),
    });
    hub.set_workspace(Some(PathBuf::from("/ws")));
    let a = path("a.fake");
    let started = Instant::now();
    hub.open(&a, "fake", &Rope::from_str("a"));
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "open waited"
    );
    assert!(hub.running().is_empty());
    let events = pump(&mut hub, "the server after the shell", |h, _| {
        h.server_for(&a).is_some()
    });
    assert!(
        !events.iter().any(|e| matches!(e, HubEvent::Missing { .. })),
        "{events:?}"
    );
}

/// A login shell whose profile backgrounds a job holding its stdout never prints the
/// environment. The servers parked for it still start, on the process's own environment,
/// once the capture gives up at its deadline, and nothing of the shell's group is left.
#[test]
fn servers_parked_for_a_login_shell_that_never_answers_start_on_the_fallback() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    install(&bin, "nv-fake-lsp");
    let program = bin.join("nv-fake-lsp");
    let pid = dir.path().join("pid");
    let shell = dir.path().join("shell");
    std::fs::write(
        &shell,
        format!(
            "#!/bin/sh\necho $$ > {}\nsleep 100 &\nexit 0\n",
            pid.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
    let login = nv_lsp::shell_env::LoginEnv::new(shell, Duration::from_secs(5));
    login.start();
    let program = program.to_str().unwrap().to_string();
    let mut hub = LspHub::new(HubConfig {
        registry: Registry {
            specs: vec![ServerSpec::new("Fake", &["fake"], &[(&program, &[])])],
        },
        search: SearchPath::login(login.clone()),
        launcher: Arc::new(common::fake_launcher),
    });
    hub.set_workspace(Some(PathBuf::from("/ws")));
    let a = path("a.fake");
    let started = Instant::now();
    hub.open(&a, "fake", &Rope::from_str("a"));
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "open waited"
    );
    assert!(hub.running().is_empty(), "parked while the shell is read");
    let events = pump(&mut hub, "the server after the capture gave up", |h, _| {
        h.server_for(&a).is_some()
    });
    assert!(login.finished());
    assert_eq!(
        login.captured(),
        None,
        "no environment: the process's is used"
    );
    assert!(
        !events.iter().any(|e| matches!(e, HubEvent::Missing { .. })),
        "{events:?}"
    );
    let leader: u32 = std::fs::read_to_string(&pid)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    while std::process::Command::new("kill")
        .args(["-0", "--", &format!("-{leader}")])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
    {
        assert!(Instant::now() < until, "the shell's group is alive");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A server that closes its output but stays alive is killed by the reaper; the hub hears
/// of it as a server that failed to start (it never initialized), and the restart command
/// starts a working one.
#[test]
fn a_server_that_closes_stdout_but_stays_alive_is_reported_and_can_be_restarted() {
    use std::process::{Command, Stdio};
    let launches = std::sync::atomic::AtomicUsize::new(0);
    let launcher = move |command: &nv_lsp::ServerCommand, root: &Path| {
        if launches.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
            let mut cmd = Command::new("sh");
            cmd.args(["-c", "exec 1>&-; sleep 60"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            nv_process::spawn(&mut cmd).map(nv_lsp::Transport::Process)
        } else {
            common::fake_launcher(command, root)
        }
    };
    let mut hub = LspHub::new(HubConfig {
        registry: Registry {
            specs: vec![ServerSpec::new("Fake", &["fake"], &[("nv-fake-lsp", &[])])],
        },
        search: SearchPath::Verbatim,
        launcher: Arc::new(launcher),
    });
    hub.set_workspace(Some(PathBuf::from("/ws")));
    let p = path("a.fake");
    hub.open(&p, "fake", &Rope::from_str("a"));
    let exits = Cell::new(0);
    let events = pump_with(
        &mut hub,
        "the reaped server to be reported",
        |ev| {
            count_exits(ev, &exits);
            Instant::now()
        },
        |_, evs| evs.iter().any(|e| matches!(e, HubEvent::Failed { .. })),
    );
    assert_eq!(exits.get(), 1, "the reaper's Exited reached the hub");
    assert!(events.iter().any(
        |e| matches!(e, HubEvent::Failed { message, .. } if message.contains("failed to start"))
    ));
    assert!(hub.running().is_empty());
    hub.restart(Some(&p));
    ready(&mut hub, &p);
    assert_eq!(server_text(&hub, &p).as_deref(), Some("a"));
}

#[test]
fn documents_are_keyed_by_the_cleaned_path_so_set_workspace_compares_like_with_like() {
    // P7C-F2R-N4: `/ws/../other/x.fake` is a file of `/other`, however it was spelled.
    let mut hub = hub(&[]);
    let spelled = PathBuf::from("/ws/../other/x.fake");
    hub.open(&spelled, "fake", &Rope::from_str("x"));
    hub.set_workspace(Some(PathBuf::from("/other")));
    assert!(
        hub.take_dropped_documents().is_empty(),
        "a document inside the new folder was dropped"
    );
    assert!(hub.document(Path::new("/other/x.fake")).is_some());
    assert!(hub.document(&spelled).is_some(), "lookups clean too");
    hub.shutdown();
}

fn watched_lines(hub: &LspHub, p: &Path) -> Vec<String> {
    hub.server_for(p)
        .expect("server runs")
        .server
        .log()
        .into_iter()
        .filter(|l| l.starts_with("watched "))
        .collect()
}

/// Wait until the server has registered its watchers.
fn watching(hub: &mut LspHub, p: &Path) {
    ready(hub, p);
    pump(hub, "the watchers to register", |h, _| {
        h.server_for(p)
            .is_some_and(|s| !s.server.registrations().watchers().is_empty())
    });
}

fn settle(hub: &mut LspHub, lines: usize, p: &Path) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    while watched_lines(hub, p).len() < lines {
        assert!(Instant::now() < deadline, "no watched line: {:?}", hub);
        std::thread::sleep(Duration::from_millis(2));
    }
    // Anything extra would have arrived by now.
    std::thread::sleep(Duration::from_millis(150));
    watched_lines(hub, p)
}

#[test]
fn an_external_change_to_a_watched_file_reaches_the_server_once() {
    use nv_lsp::FileChangeKind;
    // Two globs match the file; the server still gets one event for it.
    let mut hub = hub(&[
        "--register-watch",
        "**/Cargo.toml",
        "--register-watch",
        "**/*.toml",
    ]);
    let a = path("a.fake");
    hub.open(&a, "fake", &Rope::from_str("a"));
    watching(&mut hub, &a);
    hub.files_changed(&[
        (path("Cargo.toml"), FileChangeKind::Changed),
        (path("notes.txt"), FileChangeKind::Changed),
    ]);
    let lines = settle(&mut hub, 1, &a);
    assert_eq!(lines, vec!["watched 2 file:///ws/Cargo.toml".to_string()]);
}

#[test]
fn files_in_dot_git_objects_are_not_sent() {
    use nv_lsp::FileChangeKind;
    let mut hub = hub(&["--register-watch", "**"]);
    let a = path("a.fake");
    hub.open(&a, "fake", &Rope::from_str("a"));
    watching(&mut hub, &a);
    hub.files_changed(&[
        (path(".git/objects/ab/cdef"), FileChangeKind::Created),
        (path(".git/HEAD"), FileChangeKind::Changed),
        (path("src/lib.rs"), FileChangeKind::Created),
    ]);
    let lines = settle(&mut hub, 1, &a);
    assert_eq!(lines, vec!["watched 1 file:///ws/src/lib.rs".to_string()]);
}

#[test]
fn a_server_that_registered_no_watcher_hears_nothing() {
    use nv_lsp::FileChangeKind;
    let mut hub = hub(&[]);
    let a = path("a.fake");
    hub.open(&a, "fake", &Rope::from_str("a"));
    ready(&mut hub, &a);
    hub.files_changed(&[(path("Cargo.toml"), FileChangeKind::Changed)]);
    std::thread::sleep(Duration::from_millis(100));
    assert!(watched_lines(&hub, &a).is_empty());
}

#[test]
fn a_restarted_server_registers_again() {
    use nv_lsp::FileChangeKind;
    let mut hub = hub(&["--register-watch", "**/*.toml"]);
    let a = path("a.fake");
    hub.open(&a, "fake", &Rope::from_str("a"));
    watching(&mut hub, &a);
    let old = hub.server_for(&a).unwrap().server.id();
    hub.restart(None);
    pump(&mut hub, "the new server", |h, _| {
        h.server_for(&a).is_some_and(|s| {
            s.server.id() != old && !s.server.registrations().watchers().is_empty()
        })
    });
    hub.files_changed(&[(path("x.toml"), FileChangeKind::Changed)]);
    assert_eq!(settle(&mut hub, 1, &a).len(), 1);
}

#[test]
fn server_logs_are_taken_once_with_their_level() {
    let mut hub = hub(&["--stderr", "starting up"]);
    let a = path("a.fake");
    hub.open(&a, "fake", &Rope::from_str("a"));
    ready(&mut hub, &a);
    hub.save(&a);
    let saved = format!("saved {}", nv_lsp::path_to_uri(&a).as_str());
    let mut seen = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !seen.iter().any(|l: &nv_lsp::ServerLog| l.text == saved) {
        assert!(Instant::now() < deadline, "no log: {seen:?}");
        seen.extend(hub.take_logs());
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(seen.iter().all(|l| l.server == "Fake"));
    assert!(
        seen.iter()
            .any(|l| l.text == "starting up" && l.level.is_none())
    );
    assert!(
        seen.iter()
            .any(|l| l.text == saved && l.level == Some(lsp::MessageType::LOG))
    );
    // Nothing is handed out twice.
    assert!(hub.take_logs().iter().all(|l| l.text != saved));
    // A server that goes away leaves its last lines for the owner.
    hub.shutdown();
    let _ = hub.take_logs();
    assert!(hub.take_logs().is_empty());
}
