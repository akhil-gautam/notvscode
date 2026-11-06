//! Workspace Trust through the folder lifecycle: the startup dialog, opening and closing
//! folders, and files that are not in the trusted set.
use crate::support;

use gpui::TestAppContext;
use nv_lsp::{HubConfig, Registry, SearchPath, ServerCommand, ServerSpec};
use nv_settings::{StartupPrompt, UntrustedFiles};
use nv_shell::lsp::LspConfig;
use nv_shell::trust::{
    OpenFilesTrust, StartupDecision, UntrustedFilesAction, startup_decision, untrusted_files_action,
};
use nv_workspace::{
    WorkspaceId,
    session::{WindowPlan, WindowSession},
};
use support::{Harness, fake::fake_launcher, git};

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex},
};

// Pure rules.

#[test]
fn startup_decision_table() {
    use StartupDecision::{Indicators, Modal};
    use StartupPrompt::{Always, Never, Once};
    // (can_set, transient, empty_window, prompt, shown_before)
    let cases = [
        (true, false, false, Always, false, Modal),
        (true, false, false, Always, true, Modal),
        (true, false, false, Once, false, Modal),
        (true, false, false, Once, true, Indicators),
        (true, false, false, Never, false, Indicators),
        (true, false, false, Never, true, Indicators),
        (false, false, false, Always, false, Indicators),
        (true, true, false, Always, false, Indicators),
        (true, false, true, Always, false, Indicators),
        (true, false, true, Once, false, Indicators),
    ];
    for (can_set, transient, empty, prompt, shown, want) in cases {
        assert_eq!(
            startup_decision(can_set, transient, empty, prompt, shown),
            want,
            "{can_set} {transient} {empty} {prompt:?} {shown}"
        );
    }
}

#[test]
fn untrusted_files_follow_the_setting_table() {
    use UntrustedFiles::{NewWindow, Open, Prompt};
    use UntrustedFilesAction as A;
    // (workspace trusted, files trusted, setting, accepted, action)
    let cases = [
        (false, false, Prompt, false, A::Open),
        (false, false, NewWindow, false, A::Open),
        (true, true, NewWindow, false, A::Open),
        (true, false, NewWindow, false, A::NewWindow),
        (true, false, NewWindow, true, A::NewWindow),
        (true, false, Open, false, A::Open),
        (true, false, Prompt, true, A::Open),
        (true, false, Prompt, false, A::Prompt),
    ];
    for (workspace, files, setting, accepted, want) in cases {
        assert_eq!(
            untrusted_files_action(workspace, files, setting, accepted),
            want,
            "{workspace} {files} {setting:?} {accepted}"
        );
    }
}

// Windows.

struct Env {
    /// Keeps the user's settings (and the untrusted files) alive.
    dir: tempfile::TempDir,
    roots: Arc<Mutex<Vec<PathBuf>>>,
}

impl Env {
    fn settings_path(&self) -> PathBuf {
        self.dir.path().join("settings.json")
    }
    fn outside(&self) -> PathBuf {
        let dir = self.dir.path().canonicalize().unwrap().join("outside");
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
    fn roots(&self) -> Vec<PathBuf> {
        self.roots.lock().unwrap().clone()
    }
}

/// A window with the user's settings `user`, and a fake language server that records the
/// root each start was given. The harness's own directory is trusted; nothing else is.
fn window(cx: &mut TestAppContext, user: &str) -> (Harness, Env) {
    let env = Env {
        dir: tempfile::tempdir().unwrap(),
        roots: Arc::default(),
    };
    std::fs::write(env.settings_path(), user).unwrap();
    let settings = env.settings_path();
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
    let h = support::setup_with(cx, move |cx| {
        nv_shell::load_user_settings(cx, settings);
        cx.set_global(config);
    });
    cx.executor().allow_parking();
    (h, env)
}

fn trusted(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window
        .update(cx, |wb, _, _| wb.is_workspace_trusted())
        .unwrap()
}

fn dialog_open(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window.update(cx, |wb, _, _| wb.dialog_open()).unwrap()
}

fn press(h: &Harness, cx: &mut TestAppContext, keys: &str) {
    cx.simulate_keystrokes(h.any, keys);
    cx.run_until_parked();
}

fn open_folder(h: &Harness, cx: &mut TestAppContext, folder: &Path) {
    let folder = folder.to_path_buf();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(folder, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn close_folder(h: &Harness, cx: &mut TestAppContext) {
    h.window
        .update(cx, |wb, window, cx| wb.close_folder(window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn open_paths(h: &Harness, cx: &mut TestAppContext, paths: Vec<PathBuf>) {
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_paths_or_folder(paths, false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
}

/// Whether the folder `folder` accepts out-of-workspace files.
fn accepted(cx: &mut TestAppContext, folder: &Path) -> bool {
    let ws = WorkspaceId::Folder(folder.canonicalize().unwrap());
    cx.update(|cx| {
        nv_shell::folder::storage(cx)
            .unwrap()
            .workspace_trust
            .accepts_out_of_workspace_files(&ws)
    })
}

fn user_settings_text(env: &Env) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(env.settings_path()).unwrap()).unwrap()
}

/// A folder, with a Rust file, that the harness does not trust.
fn other_folder(env: &Env, name: &str) -> (PathBuf, PathBuf) {
    let folder = env.outside().join(name);
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("main.rs");
    std::fs::write(&file, "fn main() {}\n").unwrap();
    (folder, file)
}

// The startup dialog.

#[gpui::test]
fn the_default_settings_never_show_the_startup_modal(cx: &mut TestAppContext) {
    let (h, env) = window(cx, "{}");
    let (folder, _) = other_folder(&env, "repo");
    open_folder(&h, cx, &folder);
    assert!(!trusted(&h, cx));
    assert!(!dialog_open(&h, cx));
}

#[gpui::test]
fn with_once_the_modal_shows_the_first_time_and_not_the_second(cx: &mut TestAppContext) {
    let (h, env) = window(
        cx,
        r#"{ "security.workspace.trust.startupPrompt": "once" }"#,
    );
    let (folder, _) = other_folder(&env, "repo");
    open_folder(&h, cx, &folder);
    assert!(dialog_open(&h, cx), "the first time asks");
    // "No, I don't trust the authors".
    press(&h, cx, "tab enter");
    assert!(!dialog_open(&h, cx));
    assert!(!trusted(&h, cx));
    // Opening it again does not ask again.
    open_folder(&h, cx, &folder);
    assert!(!dialog_open(&h, cx));
}

#[gpui::test]
fn with_always_the_modal_shows_every_time(cx: &mut TestAppContext) {
    let (h, env) = window(
        cx,
        r#"{ "security.workspace.trust.startupPrompt": "always" }"#,
    );
    let (folder, _) = other_folder(&env, "repo");
    open_folder(&h, cx, &folder);
    assert!(dialog_open(&h, cx));
    press(&h, cx, "tab enter");
    open_folder(&h, cx, &folder);
    assert!(dialog_open(&h, cx));
    // Yes trusts it.
    press(&h, cx, "enter");
    assert!(trusted(&h, cx));
    // A trusted folder is not asked about.
    open_folder(&h, cx, &folder);
    assert!(!dialog_open(&h, cx));
}

#[gpui::test]
fn the_modal_waits_for_window_focus(cx: &mut TestAppContext) {
    let (h, env) = window(
        cx,
        r#"{ "security.workspace.trust.startupPrompt": "once" }"#,
    );
    let (folder, _) = other_folder(&env, "repo");
    // Another window takes the focus.
    let other = cx.add_window(nv_shell::Workbench::new);
    other
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    assert!(!h.window.update(cx, |_, w, _| w.is_window_active()).unwrap());
    open_folder(&h, cx, &folder);
    assert!(!dialog_open(&h, cx), "an unfocused window does not ask");
    h.window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    assert!(dialog_open(&h, cx), "it asks once focused");
}

// Folders.

#[gpui::test]
fn open_folder_decides_trust_before_workspace_settings_and_servers(cx: &mut TestAppContext) {
    let (h, env) = window(cx, "{}");
    let (b, b_file) = other_folder(&env, "b");
    std::fs::create_dir_all(b.join(".vscode")).unwrap();
    std::fs::write(
        b.join(".vscode").join("settings.json"),
        r#"{ "terminal.integrated.cwd": "/b-cwd" }"#,
    )
    .unwrap();
    // A trusted folder with a file open and its server running.
    let a = h.dir.clone();
    let a_file = h.file("a.rs", "fn a() {}\n");
    git::open_folder(&h, cx, &a);
    h.open(cx, &a_file);
    support::fake::ready(&h, cx);
    assert_eq!(env.roots(), std::slice::from_ref(&a));

    // Switching to an untrusted folder: its settings do not apply and no server starts,
    // neither rooted at the old folder (stale) nor the new one.
    open_folder(&h, cx, &b);
    assert!(!trusted(&h, cx));
    let cwd = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.settings.settings().terminal.cwd.clone())
            .unwrap()
    };
    assert_ne!(cwd(&h, cx).as_deref(), Some("/b-cwd"));
    std::thread::sleep(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    assert_eq!(env.roots(), std::slice::from_ref(&a), "no server started");
    h.open(cx, &b_file);
    cx.run_until_parked();
    assert_eq!(
        env.roots(),
        std::slice::from_ref(&a),
        "no server for the untrusted file"
    );

    // Trust turns the workspace layer and the servers on, rooted at the new folder only.
    h.window
        .update(cx, |wb, window, cx| {
            wb.set_workspace_trust(true, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(cwd(&h, cx).as_deref(), Some("/b-cwd"));
    support::fake::until(cx, "a server for the new folder", |_| {
        env.roots().iter().any(|r| r == &b)
    });
    // The file of the old folder is now outside the workspace, so the default client
    // (rooted at its own folder) serves it; the new folder's file has the new root. Nothing
    // else is rooted anywhere.
    assert!(
        env.roots().iter().all(|r| r == &a || r == &b),
        "{:?}",
        env.roots()
    );
}

#[gpui::test]
fn a_switch_that_grants_trust_starts_the_servers_at_the_new_root(cx: &mut TestAppContext) {
    let (h, env) = window(cx, "{}");
    // An untrusted folder, and a file of the (trusted) folder we are about to open, open
    // already: when the folder is opened the server for it is rooted at the new folder.
    let (a, _) = other_folder(&env, "a");
    open_folder(&h, cx, &a);
    assert!(!trusted(&h, cx));
    let sub = h.dir.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let file = sub.join("x.rs");
    std::fs::write(&file, "fn x() {}\n").unwrap();
    h.open(cx, &file);
    cx.run_until_parked();
    // The window is restricted, so no server starts, whoever's folder the file is in.
    std::thread::sleep(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    assert!(env.roots().is_empty());
    git::open_folder(&h, cx, &h.dir);
    assert!(trusted(&h, cx));
    support::fake::until(cx, "the server to start", |_| !env.roots().is_empty());
    assert_eq!(env.roots(), std::slice::from_ref(&h.dir));
}

#[gpui::test]
fn switching_from_a_trusted_to_an_untrusted_folder_revokes_at_once(cx: &mut TestAppContext) {
    let (h, env) = window(cx, "{}");
    let (b, _) = other_folder(&env, "b");
    git::open_folder(&h, cx, &h.dir);
    assert!(trusted(&h, cx));
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.language_servers_trusted())
            .unwrap()
            == Some(true)
    );
    open_folder(&h, cx, &b);
    assert!(!trusted(&h, cx));
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.language_servers_trusted())
            .unwrap(),
        Some(false)
    );
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.scm.status.clone())
            .unwrap(),
        nv_shell::scm::ScmStatus::Restricted
    );
    // And back.
    git::open_folder(&h, cx, &h.dir);
    assert!(trusted(&h, cx));
}

#[gpui::test]
fn closing_the_folder_follows_the_empty_window_setting(cx: &mut TestAppContext) {
    let (h, env) = window(cx, "{}");
    let (b, _) = other_folder(&env, "b");
    open_folder(&h, cx, &b);
    assert!(!trusted(&h, cx));
    close_folder(&h, cx);
    assert!(trusted(&h, cx), "an empty window is trusted by default");

    let (h, env) = window(cx, r#"{ "security.workspace.trust.emptyWindow": false }"#);
    git::open_folder(&h, cx, &h.dir);
    assert!(trusted(&h, cx));
    close_folder(&h, cx);
    assert!(!trusted(&h, cx), "the user said empty windows are not");
    drop(env);
}

// Files.

fn untrusted_file(env: &Env) -> PathBuf {
    let path = env.outside().join("loose.txt");
    std::fs::write(&path, "loose\n").unwrap();
    path
}

#[gpui::test]
fn restricted_folders_open_files_inside_them_without_asking(cx: &mut TestAppContext) {
    let (h, env) = window(cx, "{}");
    let (b, b_file) = other_folder(&env, "b");
    open_folder(&h, cx, &b);
    assert!(!trusted(&h, cx));
    open_paths(&h, cx, vec![b_file]);
    assert!(!dialog_open(&h, cx));
    assert_eq!(h.tabs(cx), 1);
    // An untrusted window opens any file: nothing more to lose.
    open_paths(&h, cx, vec![untrusted_file(&env)]);
    assert!(!dialog_open(&h, cx));
    assert_eq!(h.tabs(cx), 2);
}

#[gpui::test]
fn the_setting_decides_files_outside_the_trusted_set(cx: &mut TestAppContext) {
    for (setting, tabs, dialog) in [
        ("open", 1, false),
        ("newWindow", 0, false),
        ("prompt", 0, true),
    ] {
        let (h, env) = window(
            cx,
            &format!(r#"{{ "security.workspace.trust.untrustedFiles": "{setting}" }}"#),
        );
        git::open_folder(&h, cx, &h.dir);
        assert!(trusted(&h, cx));
        let windows_before = cx.update(|cx| cx.windows().len());
        open_paths(&h, cx, vec![untrusted_file(&env)]);
        assert_eq!(h.tabs(cx), tabs, "{setting}");
        assert_eq!(dialog_open(&h, cx), dialog, "{setting}");
        if setting == "newWindow" {
            // A new window opens the file (WB 7200236 `openWindow(files, {forceNewWindow})`).
            assert_eq!(cx.update(|cx| cx.windows().len()), windows_before + 1);
            assert_eq!(
                files_of_new_window(cx),
                (
                    vec!["loose.txt".to_string()],
                    Some("loose.txt".to_string()),
                    None
                )
            );
            assert_eq!(h.status_message(cx), None);
        }
        // A file inside the trusted folder never asks.
        let inside = h.file("inside.txt", "x\n");
        if dialog {
            press(&h, cx, "escape");
        }
        open_paths(&h, cx, vec![inside]);
        assert!(!dialog_open(&h, cx), "{setting}");
    }
}

/// The newest window's files (not panes), its active document and its folder.
fn files_of_new_window(cx: &mut TestAppContext) -> (Vec<String>, Option<String>, Option<PathBuf>) {
    let new = cx
        .update(|cx| cx.windows())
        .last()
        .unwrap()
        .downcast::<nv_shell::Workbench>()
        .unwrap();
    new.update(cx, |wb, _, _| {
        let files = wb
            .documents
            .iter()
            .filter(|d| d.pane.is_none())
            .map(|d| d.file_name())
            .collect();
        let active = wb.active_document().map(|d| d.file_name());
        (files, active, wb.folder.clone())
    })
    .unwrap()
}

#[gpui::test]
fn choosing_open_in_new_window_opens_the_files_in_a_new_window(cx: &mut TestAppContext) {
    let (h, env) = window(cx, "{}");
    git::open_folder(&h, cx, &h.dir);
    let windows_before = cx.update(|cx| cx.windows().len());
    open_paths(&h, cx, vec![untrusted_file(&env)]);
    assert!(dialog_open(&h, cx));
    // The dialog's second button, "Open in New Window".
    press(&h, cx, "tab enter");
    assert!(!dialog_open(&h, cx));
    assert_eq!(h.tabs(cx), 0, "this window does not open it");
    assert_eq!(cx.update(|cx| cx.windows().len()), windows_before + 1);
    assert_eq!(
        files_of_new_window(cx),
        (
            vec!["loose.txt".to_string()],
            Some("loose.txt".to_string()),
            None
        ),
        "the new window has the file"
    );
}

/// The new window was opened for the files: they are its startup files, which decide its
/// trust (VS Code's `_canonicalStartupFiles`, read with the new window's own empty memento),
/// so it never sends them on to yet another window, whatever other empty windows decided:
/// untrusted, they make the window untrusted, and an untrusted window opens anything.
#[gpui::test]
fn the_new_window_opens_the_files_it_was_opened_for_and_sends_them_nowhere_else(
    cx: &mut TestAppContext,
) {
    let (h, env) = window(
        cx,
        r#"{ "security.workspace.trust.untrustedFiles": "newWindow" }"#,
    );
    cx.update(|cx| {
        nv_shell::folder::update_storage(cx, |s| {
            s.workspace_trust
                .set_workspace_trust(&WorkspaceId::EmptyWindow("other".into()), true)
        })
    });
    git::open_folder(&h, cx, &h.dir);
    let windows_before = cx.update(|cx| cx.windows().len());
    open_paths(&h, cx, vec![untrusted_file(&env)]);
    assert_eq!(cx.update(|cx| cx.windows().len()), windows_before + 1);
    assert_eq!(
        files_of_new_window(cx),
        (
            vec!["loose.txt".to_string()],
            Some("loose.txt".to_string()),
            None
        )
    );
}

#[gpui::test]
fn choosing_open_remembers_the_acceptance_and_the_checkbox_writes_the_setting(
    cx: &mut TestAppContext,
) {
    let (h, env) = window(cx, "{}");
    git::open_folder(&h, cx, &h.dir);
    let loose = untrusted_file(&env);
    open_paths(&h, cx, vec![loose.clone()]);
    assert!(dialog_open(&h, cx), "prompt is the default");
    assert_eq!(h.tabs(cx), 0, "nothing opens before the answer");
    // Open, without the checkbox.
    press(&h, cx, "enter");
    assert_eq!(h.tabs(cx), 1);
    assert!(accepted(cx, &h.dir));
    assert!(
        user_settings_text(&env)
            .get("security.workspace.trust.untrustedFiles")
            .is_none()
    );
    // Accepted: the next one opens without asking.
    let second = env.outside().join("second.txt");
    std::fs::write(&second, "2\n").unwrap();
    open_paths(&h, cx, vec![second]);
    assert!(!dialog_open(&h, cx));
    assert_eq!(h.tabs(cx), 2);
}

#[gpui::test]
fn remembering_open_writes_the_setting(cx: &mut TestAppContext) {
    let (h, env) = window(cx, "{}");
    git::open_folder(&h, cx, &h.dir);
    open_paths(&h, cx, vec![untrusted_file(&env)]);
    press(&h, cx, "shift-tab space tab enter");
    assert_eq!(h.tabs(cx), 1);
    assert_eq!(
        user_settings_text(&env)["security.workspace.trust.untrustedFiles"],
        "open"
    );
}

#[gpui::test]
fn remembering_restricted_writes_new_window(cx: &mut TestAppContext) {
    let (h, env) = window(cx, "{}");
    git::open_folder(&h, cx, &h.dir);
    open_paths(&h, cx, vec![untrusted_file(&env)]);
    press(&h, cx, "shift-tab space tab tab enter");
    assert_eq!(h.tabs(cx), 0);
    assert_eq!(
        user_settings_text(&env)["security.workspace.trust.untrustedFiles"],
        "newWindow"
    );
}

#[gpui::test]
fn cancel_opens_nothing_and_changes_nothing(cx: &mut TestAppContext) {
    let (h, env) = window(cx, "{}");
    git::open_folder(&h, cx, &h.dir);
    open_paths(&h, cx, vec![untrusted_file(&env)]);
    assert!(dialog_open(&h, cx));
    press(&h, cx, "shift-tab space escape");
    assert!(!dialog_open(&h, cx));
    assert_eq!(h.tabs(cx), 0);
    assert!(!accepted(cx, &h.dir));
    assert_eq!(std::fs::read_to_string(env.settings_path()).unwrap(), "{}");
}

// P7C-FWB-1 (I3): `acceptsOutOfWorkspaceFiles` and `isEmptyWorkspaceTrusted` are kept per
// workspace (the `workspaceTrust` memento is WORKSPACE scoped, WB 4449519).

#[gpui::test]
fn accepting_open_in_one_folder_leaves_another_folder_asking(cx: &mut TestAppContext) {
    let (h, env) = window(cx, "{}");
    // Both trusted: `c` through the harness's directory.
    let c = h.dir.join("c");
    std::fs::create_dir_all(&c).unwrap();
    git::open_folder(&h, cx, &h.dir);
    open_paths(&h, cx, vec![untrusted_file(&env)]);
    assert!(dialog_open(&h, cx));
    press(&h, cx, "enter");
    assert!(accepted(cx, &h.dir));

    open_folder(&h, cx, &c);
    assert!(trusted(&h, cx));
    assert!(!accepted(cx, &c));
    let second = env.outside().join("second.txt");
    std::fs::write(&second, "2\n").unwrap();
    open_paths(&h, cx, vec![second.clone()]);
    assert!(
        dialog_open(&h, cx),
        "the other folder has not accepted anything"
    );
    press(&h, cx, "escape");

    // The first folder still has.
    open_folder(&h, cx, &h.dir);
    open_paths(&h, cx, vec![second]);
    assert!(!dialog_open(&h, cx));
}

fn window_trusted(w: gpui::WindowHandle<nv_shell::Workbench>, cx: &mut TestAppContext) -> bool {
    w.read_with(cx, |wb, _| wb.is_workspace_trusted()).unwrap()
}

fn open_window(
    cx: &mut TestAppContext,
    plan: WindowPlan,
) -> gpui::WindowHandle<nv_shell::Workbench> {
    let w = cx
        .update(|cx| nv_shell::window::open_workbench_window(cx, plan, None))
        .expect("a window");
    cx.run_until_parked();
    w
}

fn restored(id: &str) -> WindowPlan {
    WindowPlan {
        session: Some(WindowSession {
            backup_id: id.into(),
            ..Default::default()
        }),
        restore_editors: true,
        ..Default::default()
    }
}

#[gpui::test]
fn restricting_one_empty_window_leaves_another_trusted(cx: &mut TestAppContext) {
    let (h, _env) = window(cx, "{}");
    assert!(trusted(&h, cx), "an empty window is trusted by default");
    h.window
        .update(cx, |wb, window, cx| {
            wb.set_workspace_trust(false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!trusted(&h, cx));

    let other = open_window(cx, WindowPlan::default());
    assert!(
        window_trusted(other, cx),
        "a new empty window has no decision"
    );
    assert!(!trusted(&h, cx), "the restricted window stays restricted");
    let undecided = open_window(cx, restored("undecided"));
    assert!(
        window_trusted(undecided, cx),
        "a saved empty window that decided nothing (a session saved by an earlier version)"
    );

    // A saved empty window comes back with its own decision.
    cx.update(|cx| {
        nv_shell::folder::update_storage(cx, |s| {
            s.workspace_trust
                .set_workspace_trust(&WorkspaceId::EmptyWindow("saved".into()), false)
        })
    });
    let saved = open_window(cx, restored("saved"));
    assert!(!window_trusted(saved, cx));
}

// P7C-FWB-2 (FWA-B1): a restored window with a trust decision of its own asks about an
// untrusted launch file; a new one, whose trust its launch files decide, opens it.

fn documents(w: gpui::WindowHandle<nv_shell::Workbench>, cx: &mut TestAppContext) -> usize {
    w.read_with(cx, |wb, _| {
        wb.documents.iter().filter(|d| d.pane.is_none()).count()
    })
    .unwrap()
}

#[gpui::test]
fn a_restored_trusted_empty_window_asks_before_opening_an_untrusted_launch_file(
    cx: &mut TestAppContext,
) {
    let (_h, env) = window(cx, "{}");
    let loose = untrusted_file(&env);
    cx.update(|cx| {
        nv_shell::folder::update_storage(cx, |s| {
            s.workspace_trust
                .set_workspace_trust(&WorkspaceId::EmptyWindow("saved".into()), true)
        })
    });
    let saved = open_window(
        cx,
        WindowPlan {
            open_files: vec![loose.clone()],
            ..restored("saved")
        },
    );
    assert!(window_trusted(saved, cx), "its own decision");
    assert!(
        saved.read_with(cx, |wb, _| wb.dialog_open()).unwrap(),
        "the untrusted file is asked about"
    );
    assert_eq!(documents(saved, cx), 0, "nothing opens before the answer");

    // A window without a decision opens the files it was opened with: they decide its trust.
    let fresh = open_window(
        cx,
        WindowPlan {
            open_files: vec![loose],
            ..Default::default()
        },
    );
    assert!(!window_trusted(fresh, cx));
    assert!(!fresh.read_with(cx, |wb, _| wb.dialog_open()).unwrap());
    assert_eq!(documents(fresh, cx), 1);
}

// P7C-FWB-F1-D2: an empty window's computed trust is its stored decision once its startup
// files have decided it (WB ~4436520 `_workspaceTrustInitializedPromise.then(...)`, and the
// `isTrusted` setter on every change, WB ~4441520).

#[gpui::test]
fn a_window_restricted_by_its_untrusted_startup_file_is_restricted_again_after_a_restart(
    cx: &mut TestAppContext,
) {
    let (h, env) = window(
        cx,
        r#"{ "security.workspace.trust.untrustedFiles": "newWindow" }"#,
    );
    git::open_folder(&h, cx, &h.dir);
    open_paths(&h, cx, vec![untrusted_file(&env)]);
    let new = cx
        .update(|cx| cx.windows())
        .last()
        .unwrap()
        .downcast::<nv_shell::Workbench>()
        .unwrap();
    assert!(!window_trusted(new, cx), "its untrusted startup file");
    let session = new
        .update(cx, |wb, window, cx| {
            nv_shell::session::capture_window(wb, window, cx)
        })
        .unwrap();
    let id = session.backup_id.clone();
    // Quit: the window goes, its session stays.
    new.update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();

    let back = open_window(
        cx,
        WindowPlan {
            session: Some(session),
            restore_editors: true,
            ..Default::default()
        },
    );
    let back_id = back
        .update(cx, |wb, window, cx| {
            nv_shell::session::capture_window(wb, window, cx).backup_id
        })
        .unwrap();
    assert_eq!(back_id, id, "the same window");
    assert!(
        !window_trusted(back, cx),
        "restricted again, with no launch files"
    );
    assert!(!back.read_with(cx, |wb, _| wb.dialog_open()).unwrap());
    assert_eq!(
        cx.update(|cx| {
            nv_shell::folder::storage(cx)
                .unwrap()
                .workspace_trust
                .stored_empty_window_trust(&id)
        }),
        Some(false)
    );
}

#[gpui::test]
fn a_change_of_an_empty_windows_trust_is_stored_as_its_decision(cx: &mut TestAppContext) {
    let (h, _env) = window(cx, r#"{ "security.workspace.trust.emptyWindow": false }"#);
    let w = open_window(
        cx,
        WindowPlan {
            open_folder: Some(h.dir.clone()),
            ..Default::default()
        },
    );
    assert!(window_trusted(w, cx), "the harness's folder");
    let id = w
        .update(cx, |wb, window, cx| {
            nv_shell::session::capture_window(wb, window, cx).backup_id
        })
        .unwrap();
    let stored = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            nv_shell::folder::storage(cx)
                .unwrap()
                .workspace_trust
                .stored_empty_window_trust(&id)
        })
    };
    assert_eq!(
        stored(cx),
        None,
        "a folder window stores no empty-window decision"
    );
    w.update(cx, |wb, window, cx| wb.close_folder(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(!window_trusted(w, cx));
    assert_eq!(stored(cx), Some(false));
}

#[gpui::test]
fn the_mementos_of_workspaces_that_are_gone_are_pruned(cx: &mut TestAppContext) {
    let (h, env) = window(cx, "{}");
    let gone = env.outside().join("gone");
    let folder = |p: &Path| WorkspaceId::Folder(p.to_path_buf());
    let empty = |id: &str| WorkspaceId::EmptyWindow(id.into());
    cx.update(|cx| {
        nv_shell::folder::update_storage(cx, |s| {
            let t = &mut s.workspace_trust;
            t.set_accepts_out_of_workspace_files(&folder(&gone), true);
            t.set_accepts_out_of_workspace_files(&folder(&h.dir), true);
            t.set_workspace_trust(&empty("closed"), true);
            t.set_workspace_trust(&empty("saved"), false);
            t.set_workspace_trust(&empty("last"), true);
            s.session.windows.push(WindowSession {
                backup_id: "saved".into(),
                ..Default::default()
            });
            s.session.last_active = Some(WindowSession {
                backup_id: "last".into(),
                ..Default::default()
            });
        });
        nv_shell::trust::prune_workspace_trust(cx);
    });
    let t = cx.update(|cx| {
        nv_shell::folder::storage(cx)
            .unwrap()
            .workspace_trust
            .clone()
    });
    assert!(!t.accepts_out_of_workspace_files(&folder(&gone)));
    assert!(t.accepts_out_of_workspace_files(&folder(&h.dir)));
    assert_eq!(t.stored_empty_window_trust("closed"), None);
    assert_eq!(t.stored_empty_window_trust("saved"), Some(false));
    assert_eq!(t.stored_empty_window_trust("last"), Some(true));
}

#[gpui::test]
fn a_second_untrusted_files_request_shares_the_dialog(cx: &mut TestAppContext) {
    let (h, env) = window(cx, "{}");
    git::open_folder(&h, cx, &h.dir);
    let loose = untrusted_file(&env);
    let answers: Rc<RefCell<Vec<OpenFilesTrust>>> = Rc::default();
    for _ in 0..2 {
        let paths = vec![loose.clone()];
        let task = h
            .window
            .update(cx, |wb, window, cx| {
                wb.request_open_files_trust(paths, window, cx)
            })
            .unwrap();
        let out = answers.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                let answer = task.await;
                out.borrow_mut().push(answer);
            })
            .detach()
        });
        cx.run_until_parked();
    }
    assert!(dialog_open(&h, cx));
    assert!(answers.borrow().is_empty());
    press(&h, cx, "tab enter");
    assert!(!dialog_open(&h, cx), "one dialog served both");
    assert_eq!(
        *answers.borrow(),
        [OpenFilesTrust::NewWindow, OpenFilesTrust::NewWindow]
    );
}

/// B-3: an untrusted-files answer that lands while the app is busy still completes the
/// request, so a later open asks again instead of waiting forever.
#[gpui::test]
fn an_untrusted_files_answer_that_finds_the_app_busy_still_completes(cx: &mut TestAppContext) {
    let (h, env) = window(cx, "{}");
    git::open_folder(&h, cx, &h.dir);
    let loose = untrusted_file(&env);
    let ask = |h: &Harness, cx: &mut TestAppContext| {
        let answers: Rc<RefCell<Vec<OpenFilesTrust>>> = Rc::default();
        let paths = vec![loose.clone()];
        let task = h
            .window
            .update(cx, |wb, window, cx| {
                wb.request_open_files_trust(paths, window, cx)
            })
            .unwrap();
        let out = answers.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                let answer = task.await;
                out.borrow_mut().push(answer);
            })
            .detach()
        });
        cx.run_until_parked();
        answers
    };
    let first = ask(&h, cx);
    assert!(dialog_open(&h, cx));
    // The answer is sent when the key's update flushes, and reaches its task inside an
    // update of the window.
    for key in ["tab", "enter"] {
        h.any
            .update(cx, |_, window, cx| {
                window.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(), cx);
            })
            .unwrap();
    }
    h.any
        .update(cx, |_, _, cx| cx.background_executor().run_until_parked())
        .unwrap();
    crate::busy_app::next_frame(cx);
    assert_eq!(*first.borrow(), [OpenFilesTrust::NewWindow]);
    let second = ask(&h, cx);
    assert!(
        dialog_open(&h, cx),
        "a new dialog, not a wait behind the old one"
    );
    press(&h, cx, "tab enter");
    assert_eq!(*second.borrow(), [OpenFilesTrust::NewWindow]);
}
