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
