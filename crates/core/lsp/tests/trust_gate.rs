//! The Workspace Trust gate: a hub that is not trusted starts no language server, and
//! distrusting stops the ones running.
mod common;

use nv_lsp::{HubConfig, HubEvent, LspHub, Registry, SearchPath, ServerSpec};
use nv_text::Rope;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};

fn counted_hub() -> (LspHub, Arc<AtomicUsize>) {
    let launches = Arc::new(AtomicUsize::new(0));
    let counter = launches.clone();
    let mut hub = LspHub::new(HubConfig {
        registry: Registry {
            specs: vec![ServerSpec::new("Fake", &["fake"], &[("nv-fake-lsp", &[])])],
        },
        search: SearchPath::Verbatim,
        launcher: Arc::new(move |command: &_, root: &Path| {
            counter.fetch_add(1, Ordering::SeqCst);
            common::fake_launcher(command, root)
        }),
    });
    hub.set_workspace(Some(PathBuf::from("/ws")));
    (hub, launches)
}

fn pump(
    hub: &mut LspHub,
    what: &str,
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
            Ok((id, ev)) => hub.handle(id, ev, Instant::now()),
            Err(_) => {
                assert!(Instant::now() < deadline, "timed out waiting for {what}");
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
}

#[test]
fn a_hub_that_is_not_trusted_starts_no_server() {
    let (mut hub, launches) = counted_hub();
    assert!(hub.is_trusted(), "a bare hub trusts (the shell decides)");
    hub.set_trusted(false);
    let p = PathBuf::from("/ws/a.fake");
    hub.open(&p, "fake", &Rope::from_str("x"));
    assert_eq!(launches.load(Ordering::SeqCst), 0);
    assert!(hub.server_for(&p).is_none());
    assert!(!hub.is_starting(&p));
    assert!(hub.running().is_empty());
    // A restart of everything starts nothing either, and reports no missing program.
    hub.restart(None);
    assert_eq!(launches.load(Ordering::SeqCst), 0);
    let events = hub.take_events();
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, HubEvent::Missing { .. } | HubEvent::Failed { .. })),
        "{events:?}"
    );
    // The document was recorded all the same.
    assert!(hub.document(&p).is_some());
}

#[test]
fn trusting_starts_the_servers_for_open_documents() {
    let (mut hub, launches) = counted_hub();
    hub.set_trusted(false);
    let p = PathBuf::from("/ws/a.fake");
    hub.open(&p, "fake", &Rope::from_str("hello"));
    assert_eq!(launches.load(Ordering::SeqCst), 0);
    hub.set_trusted(true);
    assert_eq!(launches.load(Ordering::SeqCst), 1);
    pump(&mut hub, "the server to initialize", |h, _| {
        h.server_for(&p).is_some()
    });
    // The document was synced to it.
    let server = hub.server_for(&p).unwrap().server;
    let uri = nv_lsp::path_to_uri(&p);
    let text = futures::executor::block_on(
        server.request::<common::DocumentText>(serde_json::json!({ "uri": uri.as_str() })),
    )
    .expect("fake answers");
    assert_eq!(text.as_deref(), Some("hello"));
}

#[test]
fn distrusting_shuts_the_servers_down() {
    let (mut hub, launches) = counted_hub();
    let p = PathBuf::from("/ws/a.fake");
    hub.open(&p, "fake", &Rope::from_str("x"));
    pump(&mut hub, "the server to initialize", |h, _| {
        h.server_for(&p).is_some()
    });
    assert_eq!(launches.load(Ordering::SeqCst), 1);
    hub.set_trusted(false);
    assert!(hub.server_for(&p).is_none());
    assert!(hub.running().is_empty());
    let events = pump(&mut hub, "the stop", |_, e| {
        e.iter().any(|e| matches!(e, HubEvent::Stopped { .. }))
    });
    assert!(events.iter().any(|e| matches!(e, HubEvent::Stopped { .. })));
    // Nothing starts again until trust returns; a file opened now starts nothing.
    hub.open(Path::new("/ws/b.fake"), "fake", &Rope::from_str("y"));
    assert_eq!(launches.load(Ordering::SeqCst), 1);
}

// Trust per root: a server is rooted at a directory, and that directory's trust decides.

fn rooted_hub(trusted_dirs: Arc<std::sync::Mutex<Vec<PathBuf>>>) -> (LspHub, Arc<AtomicUsize>) {
    let (mut hub, launches) = counted_hub();
    hub.set_root_trust(Arc::new(move |dir: &Path| {
        trusted_dirs
            .lock()
            .unwrap()
            .iter()
            .any(|t| dir.starts_with(t))
    }));
    (hub, launches)
}

#[test]
fn a_file_outside_the_workspace_gets_no_server_unless_its_folder_is_trusted() {
    let dirs = Arc::new(std::sync::Mutex::new(vec![PathBuf::from("/trusted")]));
    let (mut hub, launches) = rooted_hub(dirs);
    let untrusted = PathBuf::from("/untrusted/x.fake");
    hub.open(&untrusted, "fake", &Rope::from_str("x"));
    assert_eq!(launches.load(Ordering::SeqCst), 0, "no server for U");
    assert!(hub.document(&untrusted).is_some(), "the document is kept");
    let trusted = PathBuf::from("/trusted/y.fake");
    hub.open(&trusted, "fake", &Rope::from_str("y"));
    assert_eq!(launches.load(Ordering::SeqCst), 1, "a server for T");
    // The running outside server is not borrowed for a file of an untrusted folder.
    hub.open(Path::new("/untrusted/z.fake"), "fake", &Rope::from_str("z"));
    assert_eq!(launches.load(Ordering::SeqCst), 1);
    assert!(hub.server_for(Path::new("/untrusted/z.fake")).is_none());
}

#[test]
fn a_restricted_window_starts_no_server_not_even_for_a_trusted_folder() {
    // VS Code's Restricted Mode runs no extension at all, so none serves another folder.
    let dirs = Arc::new(std::sync::Mutex::new(vec![PathBuf::from("/trusted")]));
    let (mut hub, launches) = rooted_hub(dirs);
    hub.set_trusted(false);
    hub.open(Path::new("/ws/a.fake"), "fake", &Rope::from_str("a"));
    hub.open(Path::new("/trusted/b.fake"), "fake", &Rope::from_str("b"));
    assert_eq!(launches.load(Ordering::SeqCst), 0);
    // Trust arrives: the trusted folder's file is served too.
    hub.set_trusted(true);
    assert_eq!(launches.load(Ordering::SeqCst), 2);
}

#[test]
fn a_dotdot_path_is_judged_by_the_folder_it_names() {
    let dirs = Arc::new(std::sync::Mutex::new(vec![PathBuf::from("/trusted")]));
    let (mut hub, launches) = rooted_hub(dirs);
    // `/ws/../u/x` is a file of `/u`: not of the workspace's server, and `/u` is not trusted.
    let sneaky = PathBuf::from("/ws/../u/x.fake");
    hub.open(&sneaky, "fake", &Rope::from_str("x"));
    assert_eq!(launches.load(Ordering::SeqCst), 0);
    assert!(hub.server_for(&sneaky).is_none());
    // `.` and a `..` that stays inside are the same folder.
    hub.open(
        Path::new("/ws/./sub/../a.fake"),
        "fake",
        &Rope::from_str("a"),
    );
    assert_eq!(launches.load(Ordering::SeqCst), 1, "the workspace's server");
    // And out of a trusted folder into an untrusted one.
    hub.open(
        Path::new("/trusted/../untrusted/y.fake"),
        "fake",
        &Rope::from_str("y"),
    );
    assert_eq!(launches.load(Ordering::SeqCst), 1);
}

#[test]
fn trusting_the_workspace_does_not_start_a_server_at_an_untrusted_outside_root() {
    let dirs = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (mut hub, launches) = rooted_hub(dirs);
    hub.set_trusted(false);
    let outside = PathBuf::from("/untrusted/x.fake");
    hub.open(&outside, "fake", &Rope::from_str("x"));
    hub.open(Path::new("/ws/a.fake"), "fake", &Rope::from_str("a"));
    hub.set_trusted(true);
    assert_eq!(launches.load(Ordering::SeqCst), 1, "only the workspace's");
    assert!(hub.server_for(&outside).is_none());
}

#[test]
fn rechecking_follows_the_trusted_folders() {
    let dirs = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (mut hub, launches) = rooted_hub(dirs.clone());
    let outside = PathBuf::from("/other/x.fake");
    hub.open(&outside, "fake", &Rope::from_str("x"));
    assert_eq!(launches.load(Ordering::SeqCst), 0);
    // Trusting its folder attaches the server.
    dirs.lock().unwrap().push(PathBuf::from("/other"));
    hub.recheck_roots();
    assert_eq!(launches.load(Ordering::SeqCst), 1);
    pump(&mut hub, "the server to initialize", |h, _| {
        h.server_for(&outside).is_some()
    });
    // Distrusting it stops the server; the document stays, without one.
    dirs.lock().unwrap().clear();
    hub.recheck_roots();
    assert!(hub.server_for(&outside).is_none());
    assert!(hub.running().is_empty());
    assert!(hub.document(&outside).is_some());
}

#[test]
fn changing_the_workspace_drops_the_documents_outside_it() {
    let dirs = Arc::new(std::sync::Mutex::new(vec![PathBuf::from("/trusted")]));
    let (mut hub, launches) = rooted_hub(dirs);
    let old = PathBuf::from("/ws/a.fake");
    let outside = PathBuf::from("/trusted/b.fake");
    hub.open(&old, "fake", &Rope::from_str("a"));
    hub.open(&outside, "fake", &Rope::from_str("b"));
    assert_eq!(launches.load(Ordering::SeqCst), 2);
    hub.set_workspace(Some(PathBuf::from("/ws2")));
    assert!(hub.document(&old).is_none());
    assert!(hub.document(&outside).is_none());
    let mut dropped = hub.take_dropped_documents();
    dropped.sort();
    assert_eq!(dropped, [outside, old]);
    assert_eq!(launches.load(Ordering::SeqCst), 2, "nothing restarted");
}

#[test]
fn a_workspace_with_dots_keeps_the_documents_inside_the_folder_it_names() {
    let dirs = Arc::new(std::sync::Mutex::new(vec![PathBuf::from("/ws2")]));
    let (mut hub, _) = rooted_hub(dirs);
    let inside = PathBuf::from("/ws2/a.fake");
    hub.open(&inside, "fake", &Rope::from_str("a"));
    // The same folder, spelled with a `..`: judged like `root_for` judges documents.
    hub.set_workspace(Some(PathBuf::from("/ws1/../ws2")));
    assert!(
        hub.document(&inside).is_some(),
        "dropped from its own workspace"
    );
    assert!(hub.take_dropped_documents().is_empty());
}
