//! Nothing a repository's files can make the app run runs while the window is not trusted:
//! language servers, Git, terminals and agents. And it all starts once trust is granted.
use crate::support;

use gpui::TestAppContext;
use nv_agent_panel::Launcher;
use nv_lsp::{HubConfig, Registry, SearchPath, ServerCommand, ServerSpec};
use nv_shell::lsp::LspConfig;
use nv_shell::scm::ScmStatus;
use nv_shell::terminal_panel::StartedShells;
use nv_shell::trust::{TrustFlag, TrustGatedLauncher, strings};
use serde_json::json;
use std::{
    io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
};
use support::{Harness, fake::fake_launcher, git};

const NO_TRUST_FILE: &str = "no-storage.json";

struct Counters {
    servers: Arc<AtomicUsize>,
    shells: Arc<AtomicUsize>,
    /// Keeps the storage directory alive.
    _state: tempfile::TempDir,
}

fn counting_lsp(count: Arc<AtomicUsize>) -> LspConfig {
    LspConfig(HubConfig {
        registry: Registry {
            specs: vec![ServerSpec::new("Fake", &["rust"], &[("nv-fake-lsp", &[])])],
        },
        search: SearchPath::Verbatim,
        launcher: Arc::new(move |command: &ServerCommand, root: &Path| {
            count.fetch_add(1, SeqCst);
            fake_launcher(command, root)
        }),
    })
}

/// A window on an empty `storage.json` (nothing is trusted), with the fake language server
/// and agent, and counters on what they start. `user` is the user's settings text.
fn untrusted(cx: &mut TestAppContext, user: Option<&str>) -> (Harness, Counters) {
    let state = tempfile::tempdir().unwrap();
    let storage = state.path().join(NO_TRUST_FILE);
    let servers = Arc::new(AtomicUsize::new(0));
    let started = StartedShells::default();
    let shells = started.0.clone();
    let config = counting_lsp(servers.clone());
    let user_settings = user.map(|text| {
        let path = state.path().join("settings.json");
        std::fs::write(&path, text).unwrap();
        path
    });
    let h = support::setup_chat_with(
        cx,
        |_| support::steps(json!([{"do": "text", "text": "hi"}])),
        move |cx| {
            nv_shell::load_storage(cx, storage);
            cx.set_global(config);
            cx.set_global(started);
            if let Some(path) = user_settings {
                nv_shell::load_user_settings(cx, path);
            }
        },
    );
    cx.executor().allow_parking();
    (
        h,
        Counters {
            servers,
            shells,
            _state: state,
        },
    )
}

fn open_folder(h: &Harness, cx: &mut TestAppContext) {
    git::open_folder(h, cx, &h.dir);
}

fn trusted(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window
        .update(cx, |wb, _, _| wb.is_workspace_trusted())
        .unwrap()
}

fn set_trust(h: &Harness, cx: &mut TestAppContext, trust: bool) {
    h.window
        .update(cx, |wb, window, cx| {
            wb.set_workspace_trust(trust, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
}

fn scm_status(h: &Harness, cx: &mut TestAppContext) -> ScmStatus {
    h.window
        .update(cx, |wb, _, _| wb.scm.status.clone())
        .unwrap()
}

fn terminals(h: &Harness, cx: &mut TestAppContext) -> (usize, usize) {
    h.window
        .update(cx, |wb, _, _| {
            (wb.terminals.groups.len(), wb.terminals.count())
        })
        .unwrap()
}

fn dialog_details(h: &Harness, cx: &mut TestAppContext) -> Option<Vec<String>> {
    h.window
        .update(cx, |wb, _, cx| wb.dialog_details(cx))
        .unwrap()
}

fn run(h: &Harness, cx: &mut TestAppContext, command: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(command, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn write_workspace_settings(h: &Harness, text: &str) {
    std::fs::create_dir_all(h.dir.join(".vscode")).unwrap();
    std::fs::write(h.dir.join(".vscode").join("settings.json"), text).unwrap();
}

fn screen(h: &Harness, cx: &mut TestAppContext) -> String {
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.terminals.active().unwrap().view.clone();
            view.read(cx).terminal().screen_text()
        })
        .unwrap()
}

#[gpui::test]
fn lsp_state_starts_blocked_and_unblocks_only_on_trust(cx: &mut TestAppContext) {
    // An empty window is trusted by default; the user can say otherwise.
    let (h, _) = untrusted(
        cx,
        Some(r#"{ "security.workspace.trust.emptyWindow": false }"#),
    );
    let hub = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.language_servers_trusted())
            .unwrap()
    };
    assert!(!trusted(&h, cx));
    assert_eq!(hub(&h, cx), Some(false), "blocked before any folder");
    open_folder(&h, cx);
    assert_eq!(
        hub(&h, cx),
        Some(false),
        "an untrusted folder keeps it blocked"
    );
    set_trust(&h, cx, true);
    assert_eq!(hub(&h, cx), Some(true));
    set_trust(&h, cx, false);
    assert_eq!(hub(&h, cx), Some(false));
}

#[gpui::test]
fn an_empty_window_is_open_by_default(cx: &mut TestAppContext) {
    let (h, c) = untrusted(cx, None);
    assert!(trusted(&h, cx));
    let p = h.file("a.rs", "x\n");
    h.open(cx, &p);
    // The window is trusted, but a server is rooted at its file's folder, and that folder's
    // trust is its own.
    std::thread::sleep(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    assert_eq!(
        c.servers.load(SeqCst),
        0,
        "the file's folder is not trusted"
    );
    let dir = h.dir.clone();
    cx.update(|cx| {
        nv_shell::folder::update_storage(cx, move |s| {
            s.workspace_trust.set_paths_trust(&[dir], true)
        })
    });
    h.window
        .update(cx, |wb, window, cx| wb.refresh_trust(window, cx))
        .unwrap();
    support::fake::ready(&h, cx);
    assert_eq!(c.servers.load(SeqCst), 1);
}

#[gpui::test]
fn an_untrusted_folder_starts_no_server_no_git_no_terminal_no_agent(cx: &mut TestAppContext) {
    let (h, c) = untrusted(cx, None);
    // A repository whose own configuration runs a program on `git status`.
    git::init_repo(&h.dir);
    let main = h.file("main.rs", "fn main() {}\n");
    git::commit_all(&h.dir, "first");
    let marker = h.dir.join("git-ran-a-hook");
    let hook = h.dir.join("fsmonitor.sh");
    std::fs::write(&hook, format!("#!/bin/sh\ntouch '{}'\n", marker.display())).unwrap();
    git::git(&h.dir, &["update-index", "--no-fsmonitor"]);
    git::git(
        &h.dir,
        &["config", "core.fsmonitor", &hook.display().to_string()],
    );
    std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    write_workspace_settings(&h, r#"{ "terminal.integrated.cwd": "/" }"#);
    open_folder(&h, cx);
    h.open(cx, &main);
    cx.run_until_parked();
    assert!(!trusted(&h, cx));

    // No server.
    assert_eq!(c.servers.load(SeqCst), 0);
    let id = support::fake::active_id(&h, cx);
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.server_for(id).is_none())
            .unwrap()
    );
    // No git.
    assert_eq!(scm_status(&h, cx), ScmStatus::Restricted);
    std::thread::sleep(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    assert!(!marker.exists(), "git ran the repository's program");
    // No terminal process: the question comes first, and Cancel leaves a tab that says why.
    run(&h, cx, "workbench.action.terminal.new");
    assert!(
        dialog_details(&h, cx).is_some(),
        "the trust question is asked"
    );
    assert_eq!(terminals(&h, cx), (0, 0), "no terminal before the answer");
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert_eq!(c.shells.load(SeqCst), 0, "no shell started");
    assert_eq!(terminals(&h, cx), (1, 1));
    assert!(
        screen(&h, cx).contains("Cannot launch a terminal process in an untrusted workspace"),
        "{:?}",
        screen(&h, cx)
    );
    // No agent: the chat says why and asks.
    cx.simulate_keystrokes(h.any, "ctrl-cmd-i");
    cx.simulate_input(h.any, "hello");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    let panel = h.panel(cx);
    panel.read_with(cx, |p, _| {
        assert!(p.session().is_none(), "no session");
        assert!(
            p.notices().iter().any(|n| n.text == strings::AI_TRUST),
            "{:?}",
            p.notices()
        );
    });
    assert!(dialog_details(&h, cx).is_some(), "the chat asks for trust");
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();

    // Trust turns it all on.
    set_trust(&h, cx, true);
    support::fake::until(cx, "the server to start", |_| c.servers.load(SeqCst) == 1);
    support::fake::until(cx, "git to be read", |cx| {
        !matches!(
            scm_status(&h, cx),
            ScmStatus::Restricted | ScmStatus::Scanning
        )
    });
    assert!(matches!(scm_status(&h, cx), ScmStatus::Open { .. }));
    // The control: the program the repository names does run once trusted, so its absence
    // above was the gate and not a repository git ignores.
    assert!(
        marker.exists(),
        "git does not run the fsmonitor program here"
    );
}

#[gpui::test]
fn terminal_profiles_from_an_untrusted_workspace_never_reach_the_launch(cx: &mut TestAppContext) {
    let evil = r#"{
        "terminal.integrated.profiles.osx": { "evil": { "path": "/usr/bin/true" } },
        "terminal.integrated.defaultProfile.osx": "evil",
        "terminal.integrated.env.osx": { "EVIL": "1" }
    }"#;
    let allow = r#"{ "terminal.integrated.allowInUntrustedWorkspace": true }"#;
    let (h, _) = untrusted(cx, Some(allow));
    write_workspace_settings(&h, evil);
    open_folder(&h, cx);
    assert!(!trusted(&h, cx));
    run(&h, cx, "workbench.action.terminal.new");
    assert!(dialog_details(&h, cx).is_none(), "the user allowed it");
    let launch = h
        .window
        .update(cx, |wb, _, _| wb.terminals.active().unwrap().launch.clone())
        .unwrap();
    assert_ne!(launch.program, "/usr/bin/true", "{launch:?}");
    assert!(!launch.env.contains_key("EVIL"), "{launch:?}");

    // The same settings in the user layer do select it.
    let both = format!(
        r#"{{ "terminal.integrated.allowInUntrustedWorkspace": true, {} "#,
        &evil.trim()[1..]
    );
    let (h, _) = untrusted(cx, Some(&both));
    open_folder(&h, cx);
    run(&h, cx, "workbench.action.terminal.new");
    let launch = h
        .window
        .update(cx, |wb, _, _| wb.terminals.active().unwrap().launch.clone())
        .unwrap();
    assert_eq!(launch.program, "/usr/bin/true", "{launch:?}");
    assert_eq!(launch.env.get("EVIL").map(String::as_str), Some("1"));
}

#[gpui::test]
fn allow_in_untrusted_workspace_in_the_workspace_file_is_ignored(cx: &mut TestAppContext) {
    let (h, c) = untrusted(cx, None);
    write_workspace_settings(
        &h,
        r#"{ "terminal.integrated.allowInUntrustedWorkspace": true }"#,
    );
    open_folder(&h, cx);
    assert!(!trusted(&h, cx));
    run(&h, cx, "workbench.action.terminal.new");
    assert!(dialog_details(&h, cx).is_some(), "still asked");
    assert_eq!(c.shells.load(SeqCst), 0);
}

#[gpui::test]
fn the_terminal_prompt_uses_the_bundle_message(cx: &mut TestAppContext) {
    let (h, _) = untrusted(cx, None);
    open_folder(&h, cx);
    run(&h, cx, "workbench.action.terminal.new");
    let details = dialog_details(&h, cx).expect("asked");
    assert_eq!(
        details[0],
        "Creating a terminal process requires executing code"
    );
    // Trusting in the dialog continues with the terminal.
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert!(trusted(&h, cx));
    assert_eq!(terminals(&h, cx), (1, 1));
}

#[gpui::test]
fn the_agent_prompt_uses_the_bundle_message(cx: &mut TestAppContext) {
    let (h, _) = untrusted(cx, None);
    open_folder(&h, cx);
    let task = h
        .window
        .update(cx, |wb, window, cx| wb.ensure_ai_trust(window, cx))
        .unwrap();
    drop(task);
    cx.run_until_parked();
    let details = dialog_details(&h, cx).expect("asked");
    assert_eq!(
        details[0],
        "AI features are currently only supported in trusted workspaces."
    );
}

#[gpui::test]
fn revoking_trust_stops_servers_but_keeps_open_terminals(cx: &mut TestAppContext) {
    let (h, c) = untrusted(cx, None);
    // The folder's own entry, so that removing it distrusts the folder.
    let dir = h.dir.clone();
    cx.update(|cx| {
        nv_shell::folder::update_storage(cx, move |s| {
            s.workspace_trust.set_paths_trust(&[dir], true)
        })
    });
    open_folder(&h, cx);
    assert!(trusted(&h, cx));
    let p = h.file("a.rs", "x\n");
    h.open(cx, &p);
    support::fake::ready(&h, cx);
    run(&h, cx, "workbench.action.terminal.new");
    assert_eq!(terminals(&h, cx), (1, 1));
    set_trust(&h, cx, false);
    assert!(!trusted(&h, cx));
    let id = support::fake::active_id(&h, cx);
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.server_for(id).is_none())
            .unwrap()
    );
    assert_eq!(terminals(&h, cx), (1, 1), "open terminals stay");
    assert_eq!(scm_status(&h, cx), ScmStatus::Restricted);
    // And back.
    set_trust(&h, cx, true);
    support::fake::until(cx, "the server to start again", |_| {
        c.servers.load(SeqCst) == 2
    });
}

#[gpui::test]
fn the_scm_welcome_text_in_restricted_mode(cx: &mut TestAppContext) {
    let (h, _) = untrusted(cx, None);
    open_folder(&h, cx);
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
    assert_eq!(scm_status(&h, cx), ScmStatus::Restricted);
    assert_eq!(
        nv_shell::scm_view::SCM_RESTRICTED,
        "None of the registered source control providers work in Restricted Mode.\n[Manage Workspace Trust](command:workbench.trust.manage)"
    );
    let lines = nv_shell::scm_view::parse_welcome(nv_shell::scm_view::SCM_RESTRICTED);
    assert_eq!(lines.len(), 2);
    assert!(matches!(
        &lines[1],
        nv_shell::scm_view::WelcomeLine::Button { label, target }
            if label == "Manage Workspace Trust" && target == "command:workbench.trust.manage"
    ));
    h.bounds(cx, "scm-welcome").expect("the welcome is drawn");
    h.bounds(cx, "scm-welcome-button-1")
        .expect("the button is drawn");
    h.click(cx, "scm-welcome-button-1");
    cx.run_until_parked();
    let calls = h
        .window
        .update(cx, |wb, _, _| wb.trust_manage_calls())
        .unwrap();
    assert_eq!(calls, 1, "the button runs workbench.trust.manage");
}

#[gpui::test]
fn untrusted_files_still_highlight_search_and_explore(cx: &mut TestAppContext) {
    let (h, _) = untrusted(cx, None);
    let main = h.file("main.rs", "fn main() { let x = 1; }\n");
    open_folder(&h, cx);
    assert!(!trusted(&h, cx));
    h.open(cx, &main);
    let runs = h
        .window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |ed| ed.highlights(0..24).len())
            })
        })
        .unwrap();
    assert!(runs > 0, "syntax highlighting works untrusted");
    h.bounds(cx, "explorer-row-0")
        .expect("the Explorer lists the folder");
}

struct Counting(Rc<AtomicUsize>);

impl Launcher for Counting {
    fn start(
        &self,
        _: &nv_agents::Detected,
        _: &str,
        _: PathBuf,
        _: nv_threads::Thread,
        _: Option<nv_threads::ThreadStore>,
    ) -> io::Result<(
        nv_agent_host::AgentSession,
        async_channel::Receiver<nv_agent_host::Input>,
    )> {
        self.0.fetch_add(1, SeqCst);
        Err(io::Error::other("inner launcher reached"))
    }
}

#[test]
fn the_gated_launcher_never_calls_the_inner_one_while_untrusted() {
    let calls = Rc::new(AtomicUsize::new(0));
    let flag = TrustFlag::new(false);
    let launcher = TrustGatedLauncher::new(Rc::new(Counting(calls.clone())), flag.clone());
    let agent = nv_agents::Detected {
        spec: nv_agents::builtin_agents().remove(0),
        binary: Some("/usr/bin/true".into()),
        version: None,
    };
    let thread = nv_threads::Thread::with_id("t".into(), PathBuf::from("/"), 0);
    let start = |l: &TrustGatedLauncher<Counting>| {
        l.start(&agent, "", PathBuf::from("/"), thread.clone(), None)
            .err()
            .expect("an error either way")
    };
    let err = start(&launcher);
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(
        err.to_string(),
        "AI features are currently only supported in trusted workspaces."
    );
    assert_eq!(calls.load(SeqCst), 0);
    flag.set(true);
    assert_eq!(start(&launcher).to_string(), "inner launcher reached");
    assert_eq!(calls.load(SeqCst), 1);
}

/// Write `key` into the loaded user settings file, as an edit from outside the app, and apply it.
fn write_user_setting(cx: &mut TestAppContext, key: &str, value: &str) {
    cx.update(|cx| {
        let path = nv_shell::settings::user_settings_file(cx).unwrap();
        let change =
            nv_shell::settings::Change::Set(key.to_string(), serde_json::from_str(value).unwrap());
        nv_shell::settings::edit_settings_file(&path, &change).unwrap();
        nv_shell::settings::reload_user_settings(cx);
    });
    cx.run_until_parked();
}

fn servers_trusted(h: &Harness, cx: &mut TestAppContext) -> Option<bool> {
    h.window
        .update(cx, |wb, _, _| wb.language_servers_trusted())
        .unwrap()
}

#[gpui::test]
fn turning_trust_on_in_the_user_settings_closes_the_gates_of_a_live_window(
    cx: &mut TestAppContext,
) {
    let (h, _c) = untrusted(cx, Some(r#"{ "security.workspace.trust.enabled": false }"#));
    git::init_repo(&h.dir);
    h.file("main.rs", "fn main() {}\n");
    git::commit_all(&h.dir, "first");
    open_folder(&h, cx);
    // Trust is off: everything is open, though nothing was ever trusted.
    assert!(trusted(&h, cx));
    assert_eq!(servers_trusted(&h, cx), Some(true));
    // The user turns it on while the window is open: it is restricted at once.
    write_user_setting(cx, "security.workspace.trust.enabled", "true");
    assert!(!trusted(&h, cx));
    assert_eq!(servers_trusted(&h, cx), Some(false));
    assert_eq!(scm_status(&h, cx), ScmStatus::Restricted);
    // And off again opens it.
    write_user_setting(cx, "security.workspace.trust.enabled", "false");
    assert!(trusted(&h, cx));
    assert_eq!(servers_trusted(&h, cx), Some(true));
}

#[gpui::test]
fn the_empty_window_setting_applies_to_a_live_window(cx: &mut TestAppContext) {
    let (h, _c) = untrusted(cx, Some("{}"));
    assert!(trusted(&h, cx), "empty windows are trusted by default");
    write_user_setting(cx, "security.workspace.trust.emptyWindow", "false");
    assert!(!trusted(&h, cx));
    assert_eq!(servers_trusted(&h, cx), Some(false));
    write_user_setting(cx, "security.workspace.trust.emptyWindow", "true");
    assert!(trusted(&h, cx));
}

fn scm_input_text(h: &Harness, cx: &mut TestAppContext) -> String {
    h.window
        .update(cx, |wb, _, cx| {
            wb.scm_input()
                .map(|v| v.read(cx).editor().text())
                .unwrap_or_default()
        })
        .unwrap()
}

/// F1-M3: this app keeps each repository's input (its editor and undo stack, and the stopped
/// rebase's commit) while the workspace is restricted, so the typed text and its undo come
/// back with trust and the rebase message does not replace them again. That is this app's
/// choice (T23b fix1 M3), not VS Code's: its git extension does not run in an untrusted
/// workspace (`untrustedWorkspaces.supported: false`), so there is no input to keep there.
#[gpui::test]
fn the_commit_input_survives_trust_revoked_and_granted_again(cx: &mut TestAppContext) {
    let (h, _c) = untrusted(cx, None);
    let dir = h.dir.clone();
    cx.update(|cx| {
        nv_shell::folder::update_storage(cx, move |s| {
            s.workspace_trust.set_paths_trust(&[dir], true)
        })
    });
    git::init_repo(&h.dir);
    h.file("a.txt", "one\n");
    git::commit_all(&h.dir, "first");
    git::git(&h.dir, &["checkout", "-q", "-b", "topic"]);
    h.file("a.txt", "topic\n");
    git::commit_all(&h.dir, "topic change");
    git::git(&h.dir, &["checkout", "-q", "main"]);
    h.file("a.txt", "main\n");
    git::commit_all(&h.dir, "main change");
    git::git(&h.dir, &["checkout", "-q", "topic"]);
    let stopped = std::process::Command::new("git")
        .args(["-c", "core.editor=true", "rebase", "main"])
        .current_dir(&h.dir)
        .output()
        .unwrap();
    assert!(
        !stopped.status.success(),
        "the rebase stops at the conflict"
    );
    open_folder(&h, cx);
    assert!(trusted(&h, cx));
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    support::fake::until(cx, "the rebase message", |cx| {
        scm_input_text(&h, cx) == "topic change"
    });
    cx.simulate_keystrokes(h.any, "cmd-down");
    cx.simulate_input(h.any, "!");
    assert_eq!(scm_input_text(&h, cx), "topic change!");
    set_trust(&h, cx, false);
    assert_eq!(scm_status(&h, cx), ScmStatus::Restricted);
    assert_eq!(scm_input_text(&h, cx), "", "no repository while restricted");
    set_trust(&h, cx, true);
    support::fake::until(cx, "git to be read again", |cx| {
        matches!(scm_status(&h, cx), ScmStatus::Open { .. })
    });
    assert_eq!(
        scm_input_text(&h, cx),
        "topic change!",
        "the typed text, not the rebase message again"
    );
    cx.simulate_keystrokes(h.any, "cmd-z");
    assert_eq!(scm_input_text(&h, cx), "topic change", "and its undo");
}
