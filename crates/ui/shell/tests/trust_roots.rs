//! A language server is rooted at a directory, and that directory's trust decides: not the
//! window's. Files outside the workspace folder get no server unless their folder is trusted.
mod support;

use gpui::TestAppContext;
use nv_lsp::{HubConfig, Registry, SearchPath, ServerCommand, ServerSpec};
use nv_shell::lsp::LspConfig;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use support::{Harness, fake::fake_launcher, git};

struct Env {
    dir: tempfile::TempDir,
    roots: Arc<Mutex<Vec<PathBuf>>>,
}

impl Env {
    fn roots(&self) -> Vec<PathBuf> {
        self.roots.lock().unwrap().clone()
    }
    /// A folder the harness does not trust, with a Rust file in it.
    fn folder(&self, name: &str) -> (PathBuf, PathBuf) {
        let folder = self.dir.path().canonicalize().unwrap().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("main.rs");
        std::fs::write(&file, "fn main() {}\n").unwrap();
        (folder, file)
    }
}

/// A window whose fake language server records the root of each start. The harness's own
/// directory is trusted; nothing else is.
fn window(cx: &mut TestAppContext) -> (Harness, Env) {
    let env = Env {
        dir: tempfile::tempdir().unwrap(),
        roots: Arc::default(),
    };
    let roots = env.roots.clone();
    let config = LspConfig(HubConfig {
        registry: Registry {
            specs: vec![ServerSpec::new("Fake", &["rust"], &[("nv-fake-lsp", &[])])],
        },
        search: SearchPath::Verbatim,
        launcher: Arc::new(move |command: &ServerCommand, root: &Path| {
            roots.lock().unwrap().push(root.to_path_buf());
            fake_launcher(command, root)
        }),
    });
    let h = support::setup_with(cx, move |cx| cx.set_global(config));
    cx.executor().allow_parking();
    (h, env)
}

fn open_folder(h: &Harness, cx: &mut TestAppContext, folder: &Path) {
    git::open_folder(h, cx, folder);
}

fn settle(cx: &mut TestAppContext) {
    std::thread::sleep(Duration::from_millis(200));
    cx.run_until_parked();
}

fn trust_path(h: &Harness, cx: &mut TestAppContext, path: &Path, trusted: bool) {
    let path = path.to_path_buf();
    cx.update(|cx| {
        nv_shell::folder::update_storage(cx, move |s| {
            s.workspace_trust.set_paths_trust(&[path], trusted)
        })
    });
    h.window
        .update(cx, |wb, window, cx| wb.refresh_trust(window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn has_server(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window
        .update(cx, |wb, _, _| {
            let id = wb.active_document().unwrap().id;
            wb.server_for(id).is_some()
        })
        .unwrap()
}

#[gpui::test]
fn switching_from_an_untrusted_folder_leaves_no_server_rooted_in_it(cx: &mut TestAppContext) {
    let (h, env) = window(cx);
    let (u, u_file) = env.folder("u");
    open_folder(&h, cx, &u);
    h.open(cx, &u_file);
    settle(cx);
    assert!(env.roots().is_empty(), "restricted: no server");
    // The user trusts T, not U. U's tab stays open, and gets no server.
    open_folder(&h, cx, &h.dir.clone());
    settle(cx);
    assert!(
        env.roots().iter().all(|r| !r.starts_with(&u)),
        "a server was rooted in the untrusted folder: {:?}",
        env.roots()
    );
    assert_eq!(h.tabs(cx), 1, "the tab stays");
}

#[gpui::test]
fn an_outside_file_stays_serverless_after_the_workspace_is_trusted(cx: &mut TestAppContext) {
    let (h, env) = window(cx);
    let (w, w_file) = env.folder("w");
    let (_, outside) = env.folder("o");
    open_folder(&h, cx, &w);
    h.open(cx, &outside);
    h.open(cx, &w_file);
    settle(cx);
    assert!(env.roots().is_empty());
    h.window
        .update(cx, |wb, window, cx| {
            wb.set_workspace_trust(true, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    support::fake::until(cx, "the workspace's server", |_| !env.roots().is_empty());
    settle(cx);
    assert_eq!(
        env.roots(),
        std::slice::from_ref(&w),
        "only the workspace's server"
    );
}

#[gpui::test]
fn trusting_the_folder_of_an_outside_file_gives_it_a_server_and_distrusting_takes_it_away(
    cx: &mut TestAppContext,
) {
    let (h, env) = window(cx);
    let (w, _) = env.folder("w");
    let (o, outside) = env.folder("o");
    // The window itself stays restricted: only the outside folder is trusted.
    open_folder(&h, cx, &w);
    h.open(cx, &outside);
    settle(cx);
    assert!(!has_server(&h, cx));
    trust_path(&h, cx, &o, true);
    support::fake::ready(&h, cx);
    assert_eq!(env.roots(), std::slice::from_ref(&o));
    assert!(
        !h.window
            .update(cx, |wb, _, _| wb.is_workspace_trusted())
            .unwrap()
    );
    trust_path(&h, cx, &o, false);
    settle(cx);
    assert!(!has_server(&h, cx), "its trust was withdrawn");
}

#[gpui::test]
fn files_reached_by_links_and_quick_open_get_no_server_in_an_untrusted_folder(
    cx: &mut TestAppContext,
) {
    use nv_terminal::links::LinkTarget;
    let (h, env) = window(cx);
    let (_, outside) = env.folder("o");
    let (_, other) = env.folder("p");
    open_folder(&h, cx, &h.dir.clone());
    // A cmd+click on a terminal link, and the open Quick Open, recents and definitions end in.
    let link = outside.clone();
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_terminal_link(
                LinkTarget::File {
                    path: link,
                    line: None,
                    col: None,
                },
                window,
                cx,
            )
        })
        .unwrap();
    cx.run_until_parked();
    h.window
        .update(cx, |wb, window, cx| wb.open_path(other, window, cx))
        .unwrap();
    settle(cx);
    assert_eq!(h.tabs(cx), 2);
    assert!(env.roots().is_empty(), "{:?}", env.roots());
}

#[gpui::test]
fn the_workspace_folder_and_its_trusted_files_still_get_their_server(cx: &mut TestAppContext) {
    let (h, env) = window(cx);
    open_folder(&h, cx, &h.dir.clone());
    let file = h.file("a.rs", "fn a() {}\n");
    h.open(cx, &file);
    support::fake::ready(&h, cx);
    assert_eq!(env.roots(), std::slice::from_ref(&h.dir));
}
