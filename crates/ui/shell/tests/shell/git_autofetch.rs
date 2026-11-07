//! `git.autofetch`: the silent fetch loop and the first-use question, against local bare
//! repositories only. Timers are virtual: `advance_clock` is the wait.
use crate::support;

use gpui::TestAppContext;
use nv_output::ChannelId;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use support::{
    Harness,
    git::{commit_all, git, init_repo, open_folder},
    setup_with,
};

fn scratch() -> tempfile::TempDir {
    support::git::isolate();
    tempfile::tempdir().unwrap()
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

/// How many fetches the Git channel shows (the commands it logs start with "git fetch").
fn fetches(h: &Harness, cx: &mut TestAppContext) -> usize {
    git_log(h, cx)
        .iter()
        .filter(|l| l.contains("git fetch"))
        .count()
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

/// Move the virtual clock and let what it wakes run.
fn wait(cx: &mut TestAppContext, d: Duration) {
    cx.executor().advance_clock(d);
    cx.run_until_parked();
}

/// A window with `settings` whose folder is a clone of a bare `origin.git` (with upstream).
fn window(cx: &mut TestAppContext, settings_json: &str) -> (Harness, tempfile::TempDir, PathBuf) {
    let root = scratch();
    let settings = root.path().join("settings.json");
    std::fs::write(&settings, settings_json).unwrap();
    let s = settings.clone();
    let h = setup_with(cx, move |cx| nv_shell::load_user_settings(cx, s));
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_all(&h.dir, "first");
    let bare = root.path().join("origin.git");
    git(
        root.path(),
        &["init", "-q", "--bare", "-b", "main", "origin.git"],
    );
    git(&h.dir, &["remote", "add", "origin", bare.to_str().unwrap()]);
    git(&h.dir, &["push", "-q", "-u", "origin", "main"]);
    (h, root, bare)
}

/// Another clone pushes a commit to `bare`.
fn push_elsewhere(root: &Path, bare: &Path, file: &str) {
    let other = root.join(format!("other-{file}"));
    git(
        root,
        &[
            "clone",
            "-q",
            bare.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    git(&other, &["config", "user.name", "t"]);
    git(&other, &["config", "user.email", "t@example.com"]);
    std::fs::write(other.join(file), "x\n").unwrap();
    git(&other, &["add", "."]);
    git(&other, &["commit", "-q", "-m", file]);
    git(&other, &["push", "-q", "origin", "main"]);
}

fn rev(dir: &Path, name: &str) -> String {
    let out = std::process::Command::new("git")
        .args(["rev-parse", name])
        .current_dir(dir)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[gpui::test]
fn autofetch_is_off_by_default(cx: &mut TestAppContext) {
    let (h, _root, _bare) = window(cx, "{}");
    open_folder(&h, cx, &h.dir);
    cx.run_until_parked();
    wait(cx, Duration::from_secs(1000));
    assert_eq!(fetches(&h, cx), 0);
}

#[gpui::test]
fn true_fetches_at_once_then_every_period(cx: &mut TestAppContext) {
    let (h, _root, _bare) = window(
        cx,
        r#"{ "git.autofetch": true, "git.autofetchPeriod": 60 }"#,
    );
    open_folder(&h, cx, &h.dir);
    until(&h, cx, "the first fetch", |h, cx| fetches(h, cx) == 1);
    wait(cx, Duration::from_secs(59));
    assert_eq!(fetches(&h, cx), 1, "still waiting");
    wait(cx, Duration::from_secs(1));
    until(&h, cx, "the second fetch", |h, cx| fetches(h, cx) == 2);
    wait(cx, Duration::from_secs(60));
    until(&h, cx, "the third fetch", |h, cx| fetches(h, cx) == 3);
}

#[gpui::test]
fn the_default_period_is_180_seconds(cx: &mut TestAppContext) {
    let (h, _root, _bare) = window(cx, r#"{ "git.autofetch": true }"#);
    open_folder(&h, cx, &h.dir);
    until(&h, cx, "the first fetch", |h, cx| fetches(h, cx) == 1);
    wait(cx, Duration::from_secs(179));
    assert_eq!(fetches(&h, cx), 1);
    wait(cx, Duration::from_secs(1));
    until(&h, cx, "the second fetch", |h, cx| fetches(h, cx) == 2);
}

#[gpui::test]
fn the_fetch_brings_in_what_another_clone_pushed(cx: &mut TestAppContext) {
    let (h, root, bare) = window(cx, r#"{ "git.autofetch": true }"#);
    push_elsewhere(root.path(), &bare, "b.txt");
    open_folder(&h, cx, &h.dir);
    until(&h, cx, "the fetch", |h, cx| fetches(h, cx) == 1);
    assert_eq!(rev(&h.dir, "origin/main"), rev(&bare, "main"));
    assert_ne!(
        rev(&h.dir, "origin/main"),
        rev(&h.dir, "main"),
        "nothing merged"
    );
}

#[gpui::test]
fn all_fetches_every_remote(cx: &mut TestAppContext) {
    let (h, _root, _bare) = window(cx, r#"{ "git.autofetch": "all" }"#);
    open_folder(&h, cx, &h.dir);
    until(&h, cx, "the fetch", |h, cx| {
        git_log(h, cx).iter().any(|l| l.contains("git fetch --all"))
    });
}

#[gpui::test]
fn a_fetch_shows_nothing_and_leaves_no_notification(cx: &mut TestAppContext) {
    let (h, _root, _bare) = window(cx, r#"{ "git.autofetch": true }"#);
    open_folder(&h, cx, &h.dir);
    until(&h, cx, "the fetch", |h, cx| fetches(h, cx) == 1);
    let shown = notifications(&h, cx);
    // The only notification a good fetch may raise is the first-use question.
    assert!(shown.is_empty(), "{shown:?}");
    assert!(
        !h.window
            .update(cx, |wb, _, _| wb.scm_progress_shown())
            .unwrap()
    );
}

#[gpui::test]
fn turning_it_off_stops_the_loop(cx: &mut TestAppContext) {
    let root = scratch();
    let settings = root.path().join("settings.json");
    std::fs::write(
        &settings,
        r#"{ "git.autofetch": true, "git.autofetchPeriod": 60 }"#,
    )
    .unwrap();
    let s = settings.clone();
    let h = setup_with(cx, move |cx| nv_shell::load_user_settings(cx, s));
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_all(&h.dir, "first");
    git(
        root.path(),
        &["init", "-q", "--bare", "-b", "main", "o.git"],
    );
    git(
        &h.dir,
        &[
            "remote",
            "add",
            "origin",
            root.path().join("o.git").to_str().unwrap(),
        ],
    );
    git(&h.dir, &["push", "-q", "-u", "origin", "main"]);
    open_folder(&h, cx, &h.dir);
    until(&h, cx, "the first fetch", |h, cx| fetches(h, cx) == 1);
    std::fs::write(&settings, r#"{ "git.autofetch": false }"#).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            nv_shell::reload_user_settings(cx);
            wb.apply_settings(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    wait(cx, Duration::from_secs(600));
    assert_eq!(fetches(&h, cx), 1);
}

// ---- the first-use question ----

fn press(h: &Harness, cx: &mut TestAppContext, label: &str) {
    h.window
        .update(cx, |wb, window, cx| {
            let (id, ix) = wb
                .notifications()
                .items()
                .iter()
                .find(|n| n.raw_message().contains("periodically run"))
                .and_then(|n| {
                    let ix = n.actions().primary.iter().position(|a| a.label == label)?;
                    Some((n.id(), ix))
                })
                .unwrap_or_else(|| panic!("no question with a {label:?} button"));
            wb.run_notification_action(id, ix, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn dismiss(h: &Harness, cx: &mut TestAppContext) {
    h.window
        .update(cx, |wb, window, cx| {
            let id = wb
                .notifications()
                .items()
                .iter()
                .find(|n| n.raw_message().contains("periodically run"))
                .map(|n| n.id())
                .expect("the question");
            wb.close_notification(id, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn informed(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window
        .update(cx, |_, _, cx| {
            nv_shell::folder::storage(cx).is_some_and(|s| s.git_autofetch_informed)
        })
        .unwrap()
}

/// With autofetch off, a manual fetch is the first good remote operation.
fn first_good(cx: &mut TestAppContext) -> (Harness, tempfile::TempDir, PathBuf) {
    let (h, root, bare) = window(cx, "{}");
    open_folder(&h, cx, &h.dir);
    cx.run_until_parked();
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("git.fetchAll", window, cx)
        })
        .unwrap();
    until(&h, cx, "the question", |h, cx| {
        notifications(h, cx)
            .iter()
            .any(|m| m.contains("periodically run"))
    });
    (h, root, bare)
}

#[gpui::test]
fn the_first_good_remote_operation_asks_once_with_the_bundle_text(cx: &mut TestAppContext) {
    let (h, _root, _bare) = first_good(cx);
    let shown: Vec<(String, String, Vec<String>)> = h
        .window
        .update(cx, |wb, _, _| {
            wb.notifications()
                .items()
                .iter()
                .map(|n| {
                    (
                        n.raw_message().to_string(),
                        format!("{:?}", n.severity()),
                        n.actions()
                            .primary
                            .iter()
                            .map(|a| a.label.clone())
                            .collect(),
                    )
                })
                .collect()
        })
        .unwrap();
    assert_eq!(
        shown,
        vec![(
            "Would you like notvscode to [periodically run \"git fetch\"](https://go.microsoft.com/fwlink/?linkid=865294)?".to_string(),
            "Info".to_string(),
            vec!["Yes".to_string(), "No".to_string(), "Ask Me Later".to_string()],
        )]
    );
    assert!(!informed(&h, cx), "not answered yet");
}

#[gpui::test]
fn yes_turns_autofetch_on_and_remembers(cx: &mut TestAppContext) {
    let (h, root, _bare) = first_good(cx);
    press(&h, cx, "Yes");
    assert!(informed(&h, cx));
    let written = std::fs::read_to_string(root.path().join("settings.json")).unwrap();
    assert!(written.contains("\"git.autofetch\": true"), "{written}");
    assert!(notifications(&h, cx).is_empty());
}

#[gpui::test]
fn no_remembers_and_writes_nothing(cx: &mut TestAppContext) {
    let (h, root, _bare) = first_good(cx);
    press(&h, cx, "No");
    assert!(informed(&h, cx));
    let written = std::fs::read_to_string(root.path().join("settings.json")).unwrap();
    assert!(!written.contains("autofetch"), "{written}");
}

#[gpui::test]
fn closing_the_question_is_no(cx: &mut TestAppContext) {
    let (h, _root, _bare) = first_good(cx);
    dismiss(&h, cx);
    assert!(informed(&h, cx));
}

#[gpui::test]
fn ask_me_later_remembers_nothing(cx: &mut TestAppContext) {
    let (h, _root, _bare) = first_good(cx);
    press(&h, cx, "Ask Me Later");
    assert!(!informed(&h, cx));
}

#[gpui::test]
fn an_answered_question_is_not_asked_again(cx: &mut TestAppContext) {
    let (h, _root, _bare) = first_good(cx);
    press(&h, cx, "No");
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("git.fetchAll", window, cx)
        })
        .unwrap();
    for _ in 0..8 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(notifications(&h, cx).is_empty());
}

#[gpui::test]
fn with_autofetch_on_the_first_good_operation_only_remembers(cx: &mut TestAppContext) {
    let (h, _root, _bare) = window(cx, r#"{ "git.autofetch": true }"#);
    open_folder(&h, cx, &h.dir);
    until(&h, cx, "the fetch", |h, cx| fetches(h, cx) == 1);
    until(&h, cx, "remembered", informed);
    assert!(notifications(&h, cx).is_empty());
}

// ---- fix round 1: authentication, busy, a failing fetch, once per session ----

/// A loopback HTTP server that refuses every login with 401, the way a host that rejects the
/// credentials does; it counts the requests and stops answering after `limit` (so a loop that
/// does not stop ends in a different failure instead of running for ever).
struct RefusingHost {
    url: String,
    requests: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

fn refusing_host(limit: usize) -> RefusingHost {
    use std::io::{Read, Write};
    use std::sync::{Arc, atomic::AtomicUsize, atomic::Ordering};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "http://someone:wrong@127.0.0.1:{}/repo.git",
        listener.local_addr().unwrap().port()
    );
    let requests = Arc::new(AtomicUsize::new(0));
    let counted = requests.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            if counted.fetch_add(1, Ordering::SeqCst) >= limit {
                return;
            }
            std::thread::spawn(move || {
                let mut seen = Vec::new();
                let mut chunk = [0u8; 1024];
                while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut chunk) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => seen.extend_from_slice(&chunk[..n]),
                    }
                }
                let _ = stream.write_all(
                    b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"x\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            });
        }
    });
    RefusingHost { url, requests }
}

fn apply_settings_file(h: &Harness, cx: &mut TestAppContext, root: &Path, json: &str) {
    std::fs::write(root.join("settings.json"), json).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            nv_shell::reload_user_settings(cx);
            wb.apply_settings(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn refresh(h: &Harness, cx: &mut TestAppContext) {
    h.window
        .update(cx, |wb, window, cx| wb.refresh_scm(window, cx))
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn an_authentication_failure_stops_it_until_the_setting_changes(cx: &mut TestAppContext) {
    let (h, root, _bare) = window(
        cx,
        r#"{ "git.autofetch": true, "git.autofetchPeriod": 60 }"#,
    );
    let host = refusing_host(30);
    git(&h.dir, &["remote", "set-url", "origin", &host.url]);
    open_folder(&h, cx, &h.dir);
    until(&h, cx, "the first fetch", |h, cx| fetches(h, cx) >= 1);
    assert!(host.requests.load(std::sync::atomic::Ordering::SeqCst) >= 1);
    assert!(
        git_log(&h, cx)
            .iter()
            .any(|l| l.contains("Authentication failed")),
        "{:?}",
        git_log(&h, cx)
    );
    // Refreshes, an unrelated setting and a long wait do not start it again.
    refresh(&h, cx);
    refresh(&h, cx);
    apply_settings_file(
        &h,
        cx,
        root.path(),
        r#"{ "git.autofetch": true, "git.autofetchPeriod": 60, "editor.fontSize": 15 }"#,
    );
    wait(cx, Duration::from_secs(1000));
    assert_eq!(fetches(&h, cx), 1, "stopped by the refusal");
    // `git.autofetch` itself changing starts it again.
    apply_settings_file(&h, cx, root.path(), r#"{ "git.autofetch": false }"#);
    apply_settings_file(&h, cx, root.path(), r#"{ "git.autofetch": true }"#);
    until(&h, cx, "the fetch after the change", |h, cx| {
        fetches(h, cx) == 2
    });
}

#[gpui::test]
fn a_failing_silent_fetch_shows_nothing(cx: &mut TestAppContext) {
    let (h, root, _bare) = window(cx, r#"{ "git.autofetch": true }"#);
    let missing = root.path().join("not-a-repository.git");
    git(
        &h.dir,
        &["remote", "set-url", "origin", missing.to_str().unwrap()],
    );
    open_folder(&h, cx, &h.dir);
    until(&h, cx, "the fetch", |h, cx| fetches(h, cx) == 1);
    cx.run_until_parked();
    assert!(
        notifications(&h, cx).is_empty(),
        "{:?}",
        notifications(&h, cx)
    );
    assert!(!cx.has_pending_prompt());
    assert!(
        git_log(&h, cx)
            .iter()
            .any(|l| l.contains("does not appear to be a git repository")),
        "the Git channel has the error"
    );
    // A failure that is no refusal keeps the loop going.
    wait(cx, Duration::from_secs(180));
    until(&h, cx, "the next fetch", |h, cx| fetches(h, cx) == 2);
}

#[gpui::test]
fn it_waits_while_a_local_operation_runs(cx: &mut TestAppContext) {
    let (h, _root, _bare) = window(
        cx,
        r#"{ "git.autofetch": true, "git.autofetchPeriod": 60 }"#,
    );
    open_folder(&h, cx, &h.dir);
    until(&h, cx, "the first fetch", |h, cx| fetches(h, cx) == 1);
    // A merge, a rebase or a stash runs: the view shows progress and no fetch starts.
    h.window
        .update(cx, |wb, _, cx| {
            wb.hold_local_op_for_test(Some(nv_shell::scm_sync::LocalOp::History), cx)
        })
        .unwrap();
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.scm_progress_shown())
            .unwrap()
    );
    wait(cx, Duration::from_secs(600));
    assert_eq!(fetches(&h, cx), 1, "busy");
    h.window
        .update(cx, |wb, _, cx| wb.hold_local_op_for_test(None, cx))
        .unwrap();
    until(&h, cx, "the fetch once idle", |h, cx| fetches(h, cx) == 2);
}

fn steps(h: &Harness, cx: &mut TestAppContext) -> usize {
    h.window
        .update(cx, |wb, _, _| wb.autofetch_steps_for_test())
        .unwrap()
}

/// FW-17 (`whenIdleAndFocused`): a window that is not focused is not looked at again on a
/// timer; focusing it starts the fetch.
#[gpui::test]
fn an_unfocused_window_waits_for_focus_without_waking(cx: &mut TestAppContext) {
    let (h, _root, _bare) = window(
        cx,
        r#"{ "git.autofetch": true, "git.autofetchPeriod": 60 }"#,
    );
    gpui::VisualTestContext::from_window(h.any, cx).deactivate_window();
    open_folder(&h, cx, &h.dir);
    cx.run_until_parked();
    wait(cx, Duration::from_secs(10));
    assert!(steps(&h, cx) <= 1, "{} steps", steps(&h, cx));
    assert_eq!(fetches(&h, cx), 0, "not focused");
    h.window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    until(&h, cx, "the fetch once focused", |h, cx| {
        fetches(h, cx) == 1
    });
}

/// FW-17: while an operation runs the loop sleeps until it ends, not on a timer.
#[gpui::test]
fn a_busy_repository_is_not_looked_at_until_the_operation_ends(cx: &mut TestAppContext) {
    let (h, _root, _bare) = window(
        cx,
        r#"{ "git.autofetch": true, "git.autofetchPeriod": 60 }"#,
    );
    open_folder(&h, cx, &h.dir);
    until(&h, cx, "the first fetch", |h, cx| fetches(h, cx) == 1);
    h.window
        .update(cx, |wb, _, cx| {
            wb.hold_local_op_for_test(Some(nv_shell::scm_sync::LocalOp::History), cx)
        })
        .unwrap();
    // The period ends while the operation runs: one look, then sleep.
    wait(cx, Duration::from_secs(60));
    let busy = steps(&h, cx);
    wait(cx, Duration::from_secs(10));
    assert_eq!(steps(&h, cx), busy, "no wakeup while busy");
    assert_eq!(fetches(&h, cx), 1);
    h.window
        .update(cx, |wb, _, cx| wb.hold_local_op_for_test(None, cx))
        .unwrap();
    until(&h, cx, "the fetch once idle", |h, cx| fetches(h, cx) == 2);
}

#[gpui::test]
fn ask_me_later_is_asked_again_only_next_session(cx: &mut TestAppContext) {
    let (h, _root, _bare) = first_good(cx);
    press(&h, cx, "Ask Me Later");
    assert!(!informed(&h, cx));
    for _ in 0..2 {
        h.window
            .update(cx, |wb, window, cx| {
                wb.run_command("git.fetchAll", window, cx)
            })
            .unwrap();
        for _ in 0..8 {
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(25));
        }
    }
    assert!(
        !notifications(&h, cx)
            .iter()
            .any(|m| m.contains("periodically run")),
        "the question is asked once per session: {:?}",
        notifications(&h, cx)
    );
}
