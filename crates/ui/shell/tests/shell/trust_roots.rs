//! A language server is rooted at a directory, and that directory's trust decides: not the
//! window's. Files outside the workspace folder get no server unless their folder is trusted.
use crate::support;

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
    open_folder(&h, cx, &w);
    h.open(cx, &outside);
    settle(cx);
    assert!(!has_server(&h, cx));
    // A restricted window starts no server, even for a trusted folder (as VS Code's
    // Restricted Mode runs no extension).
    trust_path(&h, cx, &o, true);
    settle(cx);
    assert!(!has_server(&h, cx));
    // Once the window is trusted too, the outside folder's file is served.
    trust_path(&h, cx, &w, true);
    support::fake::ready(&h, cx);
    assert_eq!(env.roots(), std::slice::from_ref(&o));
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

/// A path to `target` that goes up out of the harness's folder and back down: `<dir>/../<tmp
/// name>/...`.
fn dotdot(h: &Harness, env: &Env, target: &Path) -> PathBuf {
    let tmp_name = env.dir.path().file_name().unwrap();
    // Both temp directories sit in the same parent, which is what makes `..` come back down.
    assert_eq!(
        h.dir.parent(),
        env.dir.path().canonicalize().unwrap().parent(),
        "the harness and the test folder share a parent"
    );
    let rest = target
        .strip_prefix(env.dir.path().canonicalize().unwrap())
        .unwrap();
    h.dir.join("..").join(tmp_name).join(rest)
}

#[gpui::test]
fn a_dotdot_path_is_judged_by_the_folder_it_names(cx: &mut TestAppContext) {
    use nv_terminal::links::LinkTarget;
    let (h, env) = window(cx);
    open_folder(&h, cx, &h.dir.clone());
    let (_, u_file) = env.folder("u");
    let sneaky = dotdot(&h, &env, &u_file);
    assert!(sneaky.components().any(|c| c.as_os_str() == ".."));
    // A file link in the agent panel and Quick Open end in `open_path`; a terminal link has
    // its own entry.
    let p = sneaky.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_path(p, window, cx))
        .unwrap();
    cx.run_until_parked();
    let p = sneaky.clone();
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_terminal_link(
                LinkTarget::File {
                    path: p,
                    line: None,
                    col: None,
                },
                window,
                cx,
            )
        })
        .unwrap();
    settle(cx);
    assert!(env.roots().is_empty(), "{:?}", env.roots());
    // The tab is named by the folder it is in.
    let path = h
        .window
        .update(cx, |wb, _, _| wb.active_document().unwrap().path.clone())
        .unwrap();
    assert_eq!(path, Some(u_file));
}

/// A server-supplied URI (a workspace edit, go-to-definition into an unopened file) reaches
/// `open_background`, which names the document by the folder it is in.
#[gpui::test]
fn a_dotdot_uri_from_a_server_is_judged_by_the_folder_it_names(cx: &mut TestAppContext) {
    use nv_lsp::lsp::{Position, Range, TextEdit, WorkspaceEdit};
    let (h, env) = window(cx);
    open_folder(&h, cx, &h.dir.clone());
    let (_, u_file) = env.folder("u");
    let sneaky = dotdot(&h, &env, &u_file);
    assert!(sneaky.components().any(|c| c.as_os_str() == ".."));
    let at = Position::new(0, 0);
    let edit = WorkspaceEdit {
        changes: Some(std::collections::HashMap::from([(
            nv_lsp::path_to_uri(&sneaky),
            vec![TextEdit::new(Range::new(at, at), "// edited\n".into())],
        )])),
        ..Default::default()
    };
    let done = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = done.clone();
    h.window
        .update(cx, |wb, window, cx| {
            wb.apply_workspace_edit(
                &edit,
                Box::new(move |_, result, _, _| *out.borrow_mut() = Some(result)),
                window,
                cx,
            )
        })
        .unwrap();
    support::fake::until(cx, "the edit", |_| done.borrow().is_some());
    settle(cx);
    assert_eq!(done.borrow().clone(), Some(Ok(())));
    // The document the edit opened is U's file, under its real name, and no server runs in U.
    let names = h
        .window
        .update(cx, |wb, _, _| {
            wb.documents
                .iter()
                .map(|d| d.path.clone())
                .collect::<Vec<_>>()
        })
        .unwrap();
    assert_eq!(names, vec![Some(u_file)]);
    assert!(env.roots().is_empty(), "{:?}", env.roots());
}

#[gpui::test]
fn a_directory_is_looked_up_by_its_real_path(cx: &mut TestAppContext) {
    let (h, env) = window(cx);
    open_folder(&h, cx, &h.dir.clone());
    let (t, _) = env.folder("t");
    let (u, _) = env.folder("u");
    trust_path(&h, cx, &t, true);
    // A link in the trusted folder to an untrusted one: its files are U's.
    let to_u = t.join("to-u");
    std::os::unix::fs::symlink(&u, &to_u).unwrap();
    h.open(cx, &to_u.join("main.rs"));
    settle(cx);
    assert!(env.roots().is_empty(), "{:?}", env.roots());
    // A link outside, to a trusted folder: its files are T's.
    let l = env.dir.path().canonicalize().unwrap().join("l");
    std::os::unix::fs::symlink(&t, &l).unwrap();
    h.open(cx, &l.join("main.rs"));
    support::fake::until(cx, "a server for the linked folder", |_| {
        !env.roots().is_empty()
    });
    assert_eq!(env.roots(), std::slice::from_ref(&l));
}

#[gpui::test]
fn a_directory_that_cannot_be_resolved_is_not_trusted(cx: &mut TestAppContext) {
    let (h, env) = window(cx);
    open_folder(&h, cx, &h.dir.clone());
    let (o, file) = env.folder("o");
    trust_path(&h, cx, &o, true);
    h.open(cx, &file);
    support::fake::ready(&h, cx);
    // The folder goes (its entry stays in the store, and its lexical path still matches):
    // a lookup that fails is a "no", not a "yes".
    std::fs::remove_dir_all(&o).unwrap();
    h.window
        .update(cx, |wb, window, cx| wb.refresh_trust(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(!has_server(&h, cx));
}
