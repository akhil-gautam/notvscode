//! `git.clone` and `git.cloneRecursive`, against local bare repositories only (a path, or a
//! `git://` address on a 127.0.0.1 listener that never answers).
use crate::support;

use gpui::{TestAppContext, VisualTestContext};
use nv_output::ChannelId;
use nv_shell::git_clone::{PostClone, post_clone_action};
use nv_workspace::notifications::Progress;
use std::{
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use support::{
    Harness,
    git::{commit_all, git, init_repo, isolate},
    setup, setup_with,
};

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn until(
    h: &Harness,
    cx: &mut TestAppContext,
    what: &str,
    f: impl Fn(&Harness, &mut TestAppContext) -> bool,
) {
    for _ in 0..400 {
        cx.run_until_parked();
        if f(h, cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("timed out: {what}");
}

/// The progress notification stays 800 ms at least (a virtual timer in tests), then closes.
fn toast_closes(h: &Harness, cx: &mut TestAppContext) {
    for _ in 0..400 {
        cx.run_until_parked();
        cx.executor()
            .advance_clock(nv_shell::git_clone::NOTIFICATION_MIN);
        cx.run_until_parked();
        if notifications(h, cx).is_empty() {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("timed out: the toast closes");
}

fn scratch() -> tempfile::TempDir {
    isolate();
    tempfile::tempdir().unwrap()
}

/// A bare repository `origin.git` under `root` with one commit on `main`.
fn bare_origin(root: &Path) -> PathBuf {
    let work = root.join("work");
    std::fs::create_dir(&work).unwrap();
    init_repo(&work);
    std::fs::write(work.join("a.txt"), "one\n").unwrap();
    commit_all(&work, "first");
    git(root, &["clone", "-q", "--bare", "work", "origin.git"]);
    root.join("origin.git")
}

/// A window with `settings`, run `git.clone`, type `typed`, and answer the folder panel with
/// `parent`; the clone starts.
fn start_clone(
    h: &Harness,
    cx: &mut TestAppContext,
    command: &'static str,
    typed: &str,
    parent: &Path,
) {
    run(h, cx, command);
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_input(typed);
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let parent = parent.to_path_buf();
    cx.simulate_path_prompt_response(move |opts| {
        assert_eq!(
            opts.prompt.as_ref().map(|p| p.to_string()).as_deref(),
            Some("Select as Repository Destination")
        );
        assert!(opts.directories && !opts.files && !opts.multiple);
        Some(vec![parent])
    });
    cx.run_until_parked();
}

fn with_settings(cx: &mut TestAppContext, json: &str) -> (Harness, tempfile::TempDir) {
    let dir = scratch();
    let settings = dir.path().join("settings.json");
    std::fs::write(&settings, json).unwrap();
    let s = settings.clone();
    (
        setup_with(cx, move |cx| nv_shell::load_user_settings(cx, s)),
        dir,
    )
}

fn notifications(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, _| {
            wb.notifications()
                .items()
                .iter()
                .map(|n| n.raw_message().to_string())
                .collect()
        })
        .unwrap()
}

fn git_log(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, _| {
            let hub = wb.output_hub();
            let hub = hub.lock().unwrap();
            hub.get(&ChannelId("git".into()))
                .map(|c| c.lines().map(|l| l.text.clone()).collect())
                .unwrap_or_default()
        })
        .unwrap()
}

fn folder(h: &Harness, cx: &mut TestAppContext) -> Option<PathBuf> {
    h.window.update(cx, |wb, _, _| wb.folder.clone()).unwrap()
}

fn workbench_windows(cx: &mut TestAppContext) -> usize {
    cx.update(|cx| {
        cx.windows()
            .into_iter()
            .filter(|w| w.downcast::<nv_shell::Workbench>().is_some())
            .count()
    })
}

// ---- pure ----

#[test]
fn open_after_clone_modes() {
    use nv_scm::OpenAfterClone::*;
    for (setting, folder_open, want) in [
        (Always, false, PostClone::ThisWindow),
        (Always, true, PostClone::ThisWindow),
        (AlwaysNewWindow, false, PostClone::NewWindow),
        (AlwaysNewWindow, true, PostClone::NewWindow),
        (WhenNoFolderOpen, false, PostClone::ThisWindow),
        (WhenNoFolderOpen, true, PostClone::Ask),
        (Prompt, false, PostClone::Ask),
        (Prompt, true, PostClone::Ask),
    ] {
        assert_eq!(post_clone_action(setting, folder_open), want);
    }
}

// ---- the commands ----

#[gpui::test]
fn the_clone_commands_are_registered_and_listed_without_a_repository(cx: &mut TestAppContext) {
    use nv_keymap::ContextKeys;
    use nv_shell::git_remote::palette_lists;
    let h = setup(cx);
    let titles: Vec<(String, String)> = cx.update(|cx| {
        cx.global::<nv_shell::Commands>()
            .0
            .iter()
            .filter(|e| e.meta.id.0.starts_with("git.clone"))
            .map(|e| (e.meta.id.0.to_string(), e.meta.display_title()))
            .collect()
    });
    assert!(
        titles.contains(&("git.clone".into(), "Git: Clone".into())),
        "{titles:?}"
    );
    assert!(
        titles.contains(&("git.cloneRecursive".into(), "Git: Clone (Recursive)".into())),
        "{titles:?}"
    );
    let _ = h;
    // `config.git.enabled && !git.missing`: no repository needed.
    let mut ctx = ContextKeys::new();
    ctx.set_bool("config.git.enabled", true);
    ctx.set_bool("git.missing", false);
    ctx.set("gitOpenRepositoryCount", "0");
    assert!(palette_lists("git.clone", &ctx));
    assert!(palette_lists("git.cloneRecursive", &ctx));
    ctx.set_bool("git.missing", true);
    assert!(!palette_lists("git.clone", &ctx));
}

#[gpui::test]
fn the_url_box_offers_clone_from_url_for_what_is_typed(cx: &mut TestAppContext) {
    let h = setup(cx);
    run(&h, cx, "git.clone");
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_input("https://example.com/r.git");
    vcx.run_until_parked();
    let (placeholder, rows, message) = h
        .window
        .update(&mut vcx, |wb, _, cx| {
            let p = wb.quick.as_ref().expect("a box is open").picker.read(cx);
            (
                p.placeholder(cx).to_string(),
                p.items()
                    .iter()
                    .map(|i| (i.label.clone(), i.description.clone().unwrap_or_default()))
                    .collect::<Vec<_>>(),
                p.message().map(str::to_string),
            )
        })
        .unwrap();
    assert_eq!(placeholder, "Provide repository URL");
    assert_eq!(
        rows,
        [(
            "Clone from URL".to_string(),
            "https://example.com/r.git".to_string()
        )]
    );
    assert_eq!(message, None, "a quick pick has no prompt line");
}

#[gpui::test]
fn an_empty_url_asks_for_nothing(cx: &mut TestAppContext) {
    let h = setup(cx);
    run(&h, cx, "git.cloneRecursive");
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_input("   ");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(
        !cx.did_prompt_for_paths(),
        "no folder panel for an empty URL"
    );
}

#[gpui::test]
fn cloning_through_the_command_asks_for_the_url_strips_git_clone_and_opens_after(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let root = scratch();
    let origin = bare_origin(root.path());
    let parent = root.path().join("clones");
    std::fs::create_dir(&parent).unwrap();
    start_clone(
        &h,
        cx,
        "git.clone",
        &format!("  git clone {}  ", origin.display()),
        &parent,
    );
    // The default `git.openAfterClone` is `prompt`: a modal question, "Open" opens it here.
    until(&h, cx, "the question", |_, cx| cx.has_pending_prompt());
    assert_eq!(
        cx.pending_prompt().map(|p| p.0).as_deref(),
        Some("Would you like to open the repository?")
    );
    let cloned = parent.join("origin");
    assert!(cloned.join("a.txt").exists(), "cloned into <parent>/<name>");
    assert!(
        git_log(&h, cx).iter().any(|l| l.contains("> git clone ")),
        "the clone is in the Git log: {:?}",
        git_log(&h, cx)
    );
    cx.simulate_prompt_answer("Open");
    cx.run_until_parked();
    assert_eq!(folder(&h, cx), Some(cloned.canonicalize().unwrap()));
    // The progress notification is gone once the clone has been over for 800 ms.
    toast_closes(&h, cx);
}

#[gpui::test]
fn the_prompt_can_open_the_clone_in_a_new_window(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    let origin = bare_origin(root.path());
    let parent = root.path().join("clones");
    std::fs::create_dir(&parent).unwrap();
    start_clone(
        &h,
        cx,
        "git.cloneRecursive",
        &origin.display().to_string(),
        &parent,
    );
    until(&h, cx, "the question", |_, cx| cx.has_pending_prompt());
    assert_eq!(workbench_windows(cx), 1);
    cx.simulate_prompt_answer("Open in New Window");
    cx.run_until_parked();
    assert_eq!(workbench_windows(cx), 2, "a window of its own");
    assert_eq!(folder(&h, cx), None, "this window stays as it was");
    // Dismissing the question (Cancel) opens nothing.
}

#[gpui::test]
fn cancel_on_the_question_opens_nothing(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    let origin = bare_origin(root.path());
    let parent = root.path().join("clones");
    std::fs::create_dir(&parent).unwrap();
    start_clone(&h, cx, "git.clone", &origin.display().to_string(), &parent);
    until(&h, cx, "the question", |_, cx| cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(folder(&h, cx), None);
    assert_eq!(workbench_windows(cx), 1);
}

#[gpui::test]
fn always_opens_the_clone_in_this_window_without_asking(cx: &mut TestAppContext) {
    let (h, _settings) = with_settings(cx, r#"{"git.openAfterClone": "always"}"#);
    let root = scratch();
    let origin = bare_origin(root.path());
    let parent = root.path().join("clones");
    std::fs::create_dir(&parent).unwrap();
    start_clone(&h, cx, "git.clone", &origin.display().to_string(), &parent);
    let want = parent.join("origin");
    until(&h, cx, "the folder opens", |h, cx| {
        folder(h, cx) == want.canonicalize().ok()
    });
    assert!(!cx.has_pending_prompt());
}

#[gpui::test]
fn always_new_window_opens_a_window_without_asking(cx: &mut TestAppContext) {
    let (h, _settings) = with_settings(cx, r#"{"git.openAfterClone": "alwaysNewWindow"}"#);
    let root = scratch();
    let origin = bare_origin(root.path());
    let parent = root.path().join("clones");
    std::fs::create_dir(&parent).unwrap();
    start_clone(&h, cx, "git.clone", &origin.display().to_string(), &parent);
    until(&h, cx, "the new window", |_, cx| workbench_windows(cx) == 2);
    assert!(!cx.has_pending_prompt());
    assert_eq!(folder(&h, cx), None);
}

#[gpui::test]
fn when_no_folder_open_opens_here_only_with_no_folder(cx: &mut TestAppContext) {
    let (h, _settings) = with_settings(cx, r#"{"git.openAfterClone": "whenNoFolderOpen"}"#);
    let root = scratch();
    let origin = bare_origin(root.path());
    let parent = root.path().join("clones");
    std::fs::create_dir(&parent).unwrap();
    // A folder is open: it asks.
    support::git::open_folder(&h, cx, &h.dir);
    start_clone(&h, cx, "git.clone", &origin.display().to_string(), &parent);
    until(&h, cx, "the question", |_, cx| cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(folder(&h, cx), h.dir.canonicalize().ok());
}

#[gpui::test]
fn a_failed_clone_shows_gits_error_with_its_buttons(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    let parent = root.path().join("clones");
    std::fs::create_dir(&parent).unwrap();
    let missing = root.path().join("nope.git");
    start_clone(&h, cx, "git.clone", &missing.display().to_string(), &parent);
    until(&h, cx, "the error", |_, cx| cx.has_pending_prompt());
    let (message, _) = cx.pending_prompt().unwrap();
    assert!(message.starts_with("Git: fatal: "), "{message}");
    assert!(message.contains("does not exist"), "{message}");
    cx.simulate_prompt_answer("Cancel");
    toast_closes(&h, cx);
}

// ---- progress and cancel, against a server that never answers ----

/// A listener on 127.0.0.1 that accepts one connection and holds it; `closed` says when git
/// hung up (it was killed).
struct Stalled {
    url: String,
    closed: std::sync::mpsc::Receiver<()>,
}

fn stalled_server() -> Stalled {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "git://127.0.0.1:{}/repo.git",
        listener.local_addr().unwrap().port()
    );
    let (tx, closed) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let mut sink = [0; 4096];
        // Read what git sends, then wait for it to hang up.
        while let Ok(n) = stream.read(&mut sink) {
            if n == 0 {
                break;
            }
        }
        let _ = tx.send(());
    });
    Stalled { url, closed }
}

/// Start the clone without waiting for it: the test's background executor runs it on the thread
/// that parks, so a stalled one is cancelled from another thread ([`cancel_and_finish`]).
fn begin_clone(h: &Harness, cx: &mut TestAppContext, url: &str, parent: &Path) {
    let (url, parent) = (url.to_string(), parent.to_path_buf());
    h.window
        .update(cx, |wb, window, cx| {
            wb.start_clone(url, parent, false, window, cx)
        })
        .unwrap();
}

/// Cancel the running clone from another thread once git has had time to connect, and let it
/// end.
fn cancel_and_finish(h: &Harness, cx: &mut TestAppContext) {
    let token = h
        .window
        .update(cx, |wb, _, _| wb.clone_cancel_token())
        .unwrap()
        .expect("running");
    let canceller = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(600));
        token.cancel();
    });
    cx.run_until_parked();
    canceller.join().unwrap();
}

fn shown(h: &Harness, cx: &mut TestAppContext) -> Vec<(String, Option<Progress>, Vec<String>)> {
    h.window
        .update(cx, |wb, _, _| {
            wb.notifications()
                .items()
                .iter()
                .map(|n| {
                    (
                        n.raw_message().to_string(),
                        n.progress().cloned(),
                        n.actions()
                            .primary
                            .iter()
                            .map(|a| a.label.clone())
                            .collect(),
                    )
                })
                .collect()
        })
        .unwrap()
}

#[gpui::test]
fn the_progress_notification_has_cancel_and_its_bar_follows_git(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    let parent = root.path().join("clones");
    std::fs::create_dir(&parent).unwrap();
    let server = stalled_server();
    begin_clone(&h, cx, &server.url, &parent);
    assert_eq!(
        shown(&h, cx),
        [(
            format!("Cloning git repository \"{}\"...", server.url),
            Some(Progress::Infinite),
            vec!["Cancel".to_string()]
        )]
    );
    h.window
        .update(cx, |wb, _, cx| wb.clone_progress(40, cx))
        .unwrap();
    assert_eq!(
        shown(&h, cx)[0].1,
        Some(Progress::Total {
            total: 100,
            worked: 40
        })
    );
    cancel_and_finish(&h, cx);
    server
        .closed
        .recv_timeout(Duration::from_secs(10))
        .expect("git was killed and hung up");
    toast_closes(&h, cx);
}

#[gpui::test]
fn cancelling_the_notification_stops_the_clone(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    let parent = root.path().join("clones");
    std::fs::create_dir(&parent).unwrap();
    let server = stalled_server();
    begin_clone(&h, cx, &server.url, &parent);
    let started = Instant::now();
    cancel_and_finish(&h, cx);
    server
        .closed
        .recv_timeout(Duration::from_secs(10))
        .expect("git hung up: the process is gone");
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(
        !cx.has_pending_prompt(),
        "a cancelled clone is not an error"
    );
    toast_closes(&h, cx);
    assert_eq!(
        std::fs::read_dir(&parent).unwrap().count(),
        0,
        "no half-made clone is left"
    );
}

#[gpui::test]
fn the_cancel_command_cancels_a_clone(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    let parent = root.path().join("clones");
    std::fs::create_dir(&parent).unwrap();
    let origin = bare_origin(root.path());
    begin_clone(&h, cx, &origin.display().to_string(), &parent);
    // The button of the notification is this command; it runs before the clone gets going.
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command(nv_shell::git_clone::CANCEL_CLONE_COMMAND, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(
        !cx.has_pending_prompt(),
        "a cancelled clone is not an error"
    );
    assert!(!cx.has_pending_prompt() && !parent.join("origin").exists());
    toast_closes(&h, cx);
}

#[gpui::test]
fn a_second_clone_while_one_runs_waits_its_turn(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    let parent = root.path().join("clones");
    std::fs::create_dir(&parent).unwrap();
    let origin = bare_origin(root.path());
    let server = stalled_server();
    begin_clone(&h, cx, &server.url, &parent);
    // FW-4: no refusal (the extension has none): it runs once the first one ends. G2F1 M-7:
    // its progress shows while it waits, as each clone of the extension shows its own.
    begin_clone(&h, cx, &origin.display().to_string(), &parent);
    // Newest first.
    assert_eq!(
        notifications(&h, cx),
        [
            format!("Cloning git repository \"{}\"...", origin.display()),
            format!("Cloning git repository \"{}\"...", server.url),
        ]
    );
    cancel_and_finish(&h, cx);
    server.closed.recv_timeout(Duration::from_secs(10)).unwrap();
    cx.run_until_parked();
    assert!(
        parent.join("origin").join(".git").exists(),
        "the second clone ran"
    );
}

/// G2F1 M-7: the Cancel button of a waiting clone's notification takes that clone out of the
/// queue; the running one goes on.
#[gpui::test]
fn cancelling_a_waiting_clone_takes_it_out_of_the_queue(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    let parent = root.path().join("clones");
    std::fs::create_dir(&parent).unwrap();
    let origin = bare_origin(root.path());
    let server = stalled_server();
    begin_clone(&h, cx, &server.url, &parent);
    begin_clone(&h, cx, &origin.display().to_string(), &parent);
    let waiting_message = format!("Cloning git repository \"{}\"...", origin.display());
    let waiting = h
        .window
        .update(cx, |wb, _, _| {
            wb.notifications()
                .items()
                .iter()
                .find(|n| n.raw_message() == waiting_message)
                .expect("the waiting clone's notification")
                .id()
        })
        .unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_notification_action(waiting, 0, window, cx)
        })
        .unwrap();
    assert_eq!(
        notifications(&h, cx),
        [format!("Cloning git repository \"{}\"...", server.url)],
        "the waiting clone's notification closed"
    );
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.clone_cancel_token())
            .unwrap()
            .is_some_and(|t| !t.is_cancelled()),
        "the running clone goes on"
    );
    cancel_and_finish(&h, cx);
    server.closed.recv_timeout(Duration::from_secs(10)).unwrap();
    cx.run_until_parked();
    assert!(
        !parent.join("origin").exists(),
        "the cancelled clone never ran"
    );
}

#[gpui::test]
fn the_empty_scm_view_button_is_live(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
    h.bounds(cx, "scm-welcome-button-2")
        .expect("Clone Repository");
    h.click(cx, "scm-welcome-button-2");
    cx.run_until_parked();
    let placeholder = h
        .window
        .update(cx, |wb, _, cx| {
            wb.quick
                .as_ref()
                .map(|q| q.picker.read(cx).placeholder(cx).to_string())
        })
        .unwrap();
    assert_eq!(placeholder.as_deref(), Some("Provide repository URL"));
}

// ---- fix round 1: each Cancel cancels its own operation; a closed window cancels both ----

#[gpui::test]
fn cancelling_a_sync_does_not_cancel_the_clone_and_the_clone_has_its_own_command(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let root = scratch();
    let parent = root.path().join("clones");
    std::fs::create_dir(&parent).unwrap();
    let server = stalled_server();
    begin_clone(&h, cx, &server.url, &parent);
    let token = h
        .window
        .update(cx, |wb, _, _| wb.clone_cancel_token())
        .unwrap()
        .expect("running");
    // The sync notification's Cancel is another command.
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command(nv_shell::git_remote::CANCEL_COMMAND, window, cx)
        })
        .unwrap();
    assert!(!token.is_cancelled(), "a clone is not a remote operation");
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command(nv_shell::git_clone::CANCEL_CLONE_COMMAND, window, cx)
        })
        .unwrap();
    assert!(token.is_cancelled());
    cx.run_until_parked();
    toast_closes(&h, cx);
}

/// Let a watchdog end an operation that closing the window failed to cancel, so the failure is
/// an assertion and not a hang.
fn assert_closing_cancels(
    h: &Harness,
    cx: &mut TestAppContext,
    token: nv_process::CancelToken,
    what: &str,
) {
    let watchdog = token.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(8));
        watchdog.cancel();
    });
    h.window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    let started = Instant::now();
    cx.run_until_parked();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{what} was still running after its window closed"
    );
    assert!(token.is_cancelled());
}

#[gpui::test]
fn closing_the_window_cancels_a_running_clone(cx: &mut TestAppContext) {
    let h = setup(cx);
    let root = scratch();
    let parent = root.path().join("clones");
    std::fs::create_dir(&parent).unwrap();
    let server = stalled_server();
    begin_clone(&h, cx, &server.url, &parent);
    let token = h
        .window
        .update(cx, |wb, _, _| wb.clone_cancel_token())
        .unwrap()
        .expect("running");
    assert_closing_cancels(&h, cx, token, "the clone");
    assert_eq!(std::fs::read_dir(&parent).unwrap().count(), 0);
}

#[gpui::test]
fn closing_the_window_cancels_a_running_remote_operation(cx: &mut TestAppContext) {
    let h = setup(cx);
    let _root = scratch();
    init_repo(&h.dir);
    std::fs::write(h.dir.join("a.txt"), "one\n").unwrap();
    commit_all(&h.dir, "first");
    let server = stalled_server();
    git(&h.dir, &["remote", "add", "origin", &server.url]);
    support::git::open_folder(&h, cx, &h.dir);
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_remote(
                nv_shell::git_remote::RemoteKind::Fetch,
                "Fetching",
                |repo, p| repo.fetch(&nv_scm::FetchOptions::default(), p),
                |_, _, _, _| {},
                window,
                cx,
            )
        })
        .unwrap();
    let token = h
        .window
        .update(cx, |wb, _, _| wb.remote_cancel_token())
        .unwrap()
        .expect("the fetch runs");
    assert_closing_cancels(&h, cx, token, "the fetch");
}
