//! The Terminal panel view: creating, focusing and killing terminals, the keys a focused
//! terminal keeps, and a shell's exit. Terminals here have no process (the test backend).
use crate::support;

use gpui::TestAppContext;
use nv_shell::panel::PanelView;
use nv_shell::terminal_panel::StartedShells;
use nv_terminal::shell_env::{Probe, SHELL_ENV_TIMEOUT, ShellEnvError};
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    time::Duration,
};
use support::{Harness, setup};

fn count(h: &Harness, cx: &mut TestAppContext) -> (usize, usize) {
    h.window
        .update(cx, |wb, _, _| {
            (wb.terminals.groups.len(), wb.terminals.count())
        })
        .unwrap()
}

fn written(h: &Harness, cx: &mut TestAppContext) -> Vec<u8> {
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.terminals.active().unwrap().view.clone();
            view.update(cx, |v, cx| v.update_terminal(cx, |t| t.take_written()))
        })
        .unwrap()
}

fn active_focused(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window
        .update(cx, |wb, _, cx| {
            wb.terminals
                .active()
                .is_some_and(|t| t.view.read(cx).is_focused())
        })
        .unwrap()
}

fn run(h: &Harness, cx: &mut TestAppContext, command: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(command, window, cx))
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn toggle_terminal_creates_and_focuses_one(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("a.txt", "x\n");
    h.open(cx, &p);
    assert!(!h.context_true(cx, "terminalHasBeenCreated"));
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    assert_eq!(count(&h, cx), (1, 1));
    assert!(active_focused(&h, cx));
    for key in [
        "terminalFocus",
        "terminalIsOpen",
        "terminalHasBeenCreated",
        "terminalProcessSupported",
    ] {
        assert!(h.context_true(cx, key), "{key}");
    }
    h.bounds(cx, "terminal-body")
        .expect("the terminal is drawn");
    // Toggling again hides the panel and gives the editor focus back; the terminal lives on.
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    assert!(!h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
    assert!(!h.context_true(cx, "terminalFocus"));
    assert!(h.context_true(cx, "editorTextFocus"));
    assert_eq!(count(&h, cx), (1, 1));
    // cmd+j shows the panel on the terminal, focused, without a second terminal.
    cx.simulate_keystrokes(h.any, "cmd-j");
    cx.run_until_parked();
    assert_eq!(count(&h, cx), (1, 1));
    assert!(active_focused(&h, cx));
}

#[gpui::test]
fn keys_go_to_the_shell_unless_the_workbench_takes_them(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    cx.simulate_input(h.any, "ls");
    cx.simulate_keystrokes(h.any, "enter ctrl-c ctrl-p");
    assert_eq!(written(&h, cx), b"ls\r\x03\x10");
    // Quick Open is in commandsToSkipShell, and cmd bindings always reach the workbench.
    cx.simulate_keystrokes(h.any, "cmd-p");
    cx.run_until_parked();
    assert!(h.window.update(cx, |wb, _, _| wb.quick.is_some()).unwrap());
    assert_eq!(written(&h, cx), b"");
}

#[gpui::test]
fn send_keybindings_to_shell_keeps_the_keys_the_terminal_uses(cx: &mut TestAppContext) {
    let h = setup(cx);
    h.window
        .update(cx, |wb, _, _| {
            wb.settings
                .set_user(Some(
                    r#"{ "terminal.integrated.sendKeybindingsToShell": true }"#,
                ))
                .unwrap()
        })
        .unwrap();
    // Quick Open skips the shell, so ctrl+g bound to it would reach the workbench; with the
    // setting the shell gets it (xterm.js encodes it).
    let keybindings = h.file(
        "keybindings.json",
        r#"[{ "key": "ctrl+g", "command": "workbench.action.quickOpen" }]"#,
    );
    cx.update(|cx| nv_shell::load_user_keybindings(cx, &keybindings))
        .unwrap();
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "ctrl-g");
    cx.run_until_parked();
    assert!(h.window.update(cx, |wb, _, _| wb.quick.is_none()).unwrap());
    assert_eq!(written(&h, cx), b"\x07");
    // Keys xterm.js has no encoding for still reach the workbench (its `_keyDown` lets
    // them bubble): ctrl+` hides the terminal, cmd+p opens Quick Open.
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    assert!(!h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    assert!(active_focused(&h, cx));
    cx.simulate_keystrokes(h.any, "cmd-p");
    cx.run_until_parked();
    assert!(h.window.update(cx, |wb, _, _| wb.quick.is_some()).unwrap());
    assert_eq!(written(&h, cx), b"");
}

#[gpui::test]
fn new_focus_next_and_kill(cx: &mut TestAppContext) {
    let h = setup(cx);
    run(&h, cx, "workbench.action.terminal.new");
    run(&h, cx, "workbench.action.terminal.new");
    assert_eq!(count(&h, cx), (2, 2));
    let ids = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| {
                (
                    wb.terminals.active().map(|t| t.id),
                    wb.terminals.all().map(|t| t.id).collect::<Vec<_>>(),
                )
            })
            .unwrap()
    };
    let (active, all) = ids(cx);
    assert_eq!(active, Some(all[1]), "the new terminal is active");
    run(&h, cx, "workbench.action.terminal.focusNext");
    assert_eq!(ids(cx).0, Some(all[0]), "wraps around");
    assert!(active_focused(&h, cx));
    run(&h, cx, "workbench.action.terminal.focusPrevious");
    assert_eq!(ids(cx).0, Some(all[1]));
    run(&h, cx, "workbench.action.terminal.kill");
    assert_eq!(count(&h, cx), (1, 1));
    assert_eq!(ids(cx).0, Some(all[0]));
    assert!(active_focused(&h, cx), "the next terminal takes focus");
    run(&h, cx, "workbench.action.terminal.kill");
    assert_eq!(count(&h, cx), (0, 0));
    assert!(
        !h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap(),
        "the last one closing hides the panel"
    );
}

#[gpui::test]
fn killing_the_active_group_selects_the_next(cx: &mut TestAppContext) {
    // VS Code `_removeGroup`: the group now at the killed one's index, else the last.
    let h = setup(cx);
    for _ in 0..3 {
        run(&h, cx, "workbench.action.terminal.new");
    }
    let all = h
        .window
        .update(cx, |wb, _, _| {
            wb.terminals.all().map(|t| t.id).collect::<Vec<_>>()
        })
        .unwrap();
    let active = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.terminals.active().map(|t| t.id))
            .unwrap()
    };
    run(&h, cx, "workbench.action.terminal.focusPrevious");
    assert_eq!(active(cx), Some(all[1]));
    run(&h, cx, "workbench.action.terminal.kill");
    assert_eq!(active(cx), Some(all[2]), "the next group");
    run(&h, cx, "workbench.action.terminal.kill");
    assert_eq!(active(cx), Some(all[0]), "the last group");
}

#[gpui::test]
fn a_failing_shell_exit_is_reported(cx: &mut TestAppContext) {
    let h = setup(cx);
    run(&h, cx, "workbench.action.terminal.new");
    run(&h, cx, "workbench.action.terminal.new");
    let exit = |cx: &mut TestAppContext, code: Option<i32>| {
        h.window
            .update(cx, |wb, _, cx| {
                let view = wb.terminals.active().unwrap().view.clone();
                view.update(cx, |v, cx| {
                    v.update_terminal(cx, |t| t.simulate_exit(code));
                    v.flush_events(cx);
                });
            })
            .unwrap();
        cx.run_until_parked();
    };
    // Past VS Code's launch window (500 ms), an exit is a normal one.
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    exit(cx, Some(0));
    assert_eq!(count(&h, cx), (1, 1), "the terminal closes");
    assert_eq!(
        h.window.update(cx, |wb, _, _| wb.status_message()).unwrap(),
        None
    );
    exit(cx, Some(127));
    assert_eq!(count(&h, cx), (0, 0));
    let message = h
        .window
        .update(cx, |wb, _, _| wb.status_message())
        .unwrap()
        .unwrap();
    assert!(
        message.starts_with("The terminal process \"")
            && message.ends_with("\" terminated with exit code: 127."),
        "{message}"
    );
}

#[gpui::test]
fn a_shell_that_dies_at_once_failed_to_launch(cx: &mut TestAppContext) {
    // VS Code `KilledDuringLaunch`: its own message, shown even without the exit alert.
    let h = setup(cx);
    h.window
        .update(cx, |wb, _, _| {
            wb.settings
                .set_user(Some(r#"{ "terminal.integrated.showExitAlert": false }"#))
                .unwrap()
        })
        .unwrap();
    run(&h, cx, "workbench.action.terminal.new");
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.terminals.active().unwrap().view.clone();
            view.update(cx, |v, cx| {
                v.update_terminal(cx, |t| t.simulate_exit(Some(2)));
                v.flush_events(cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    let message = h
        .window
        .update(cx, |wb, _, _| wb.status_message())
        .unwrap()
        .unwrap_or_default();
    assert!(
        message.starts_with("The terminal process \"")
            && message.ends_with("\" failed to launch (exit code: 2)."),
        "{message}"
    );
}

#[gpui::test]
fn hide_on_last_closed_can_be_turned_off(cx: &mut TestAppContext) {
    let h = setup(cx);
    h.window
        .update(cx, |wb, _, _| {
            wb.settings
                .set_user(Some(r#"{ "terminal.integrated.hideOnLastClosed": false }"#))
                .unwrap()
        })
        .unwrap();
    run(&h, cx, "workbench.action.terminal.new");
    run(&h, cx, "workbench.action.terminal.kill");
    assert_eq!(count(&h, cx), (0, 0));
    assert!(h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
}

#[gpui::test]
fn maximizing_the_hidden_terminal_panel_focuses_a_terminal(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("a.txt", "x\n");
    h.open(cx, &p);
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    assert!(!active_focused(&h, cx));
    run(&h, cx, "workbench.action.toggleMaximizedPanel");
    assert!(h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
    assert!(active_focused(&h, cx), "like showing the view");
}

#[gpui::test]
fn a_shell_that_cannot_start_says_why(cx: &mut TestAppContext) {
    let h = setup(cx);
    // Real shells, without `enable_pty`'s read of the login shell's environment (the
    // terminal would wait for it).
    cx.update(|cx| cx.set_global(nv_shell::terminal_panel::TerminalBackend::Pty));
    h.window
        .update(cx, |wb, _, _| {
            wb.settings
                .set_user(Some(
                    r#"{ "terminal.integrated.cwd": "/nonexistent-nv-dir" }"#,
                ))
                .unwrap()
        })
        .unwrap();
    run(&h, cx, "workbench.action.terminal.new");
    assert_eq!(count(&h, cx), (0, 0));
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.status_message())
            .unwrap()
            .as_deref(),
        Some(
            "The terminal process failed to launch: Starting directory (cwd) \
             \"/nonexistent-nv-dir\" does not exist."
        )
    );
    assert_eq!(
        h.window.update(cx, |wb, _, _| wb.panel_view).unwrap(),
        PanelView::Terminal
    );
}

fn launch_env(h: &Harness, cx: &mut TestAppContext) -> BTreeMap<String, String> {
    h.window
        .update(cx, |wb, _, _| {
            wb.terminals.active().map(|t| t.launch.env.clone()).unwrap()
        })
        .unwrap()
}

fn waiting(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window
        .update(cx, |wb, _, _| wb.terminals.active().unwrap().is_waiting())
        .unwrap()
}

fn panel_visible(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap()
}

/// A login shell's environment being read, as `enable_pty` starts one at launch.
fn reading(cx: &mut TestAppContext) -> Arc<Probe> {
    let probe = Arc::new(Probe::default());
    cx.update(|cx| nv_shell::terminal_panel::use_shell_env(probe.clone(), cx));
    probe
}

fn land(probe: &Probe, cx: &mut TestAppContext) {
    probe.finish(Ok(BTreeMap::from([(
        "FROM_LOGIN_SHELL".to_string(),
        "yes".to_string(),
    )])));
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
}

#[gpui::test]
fn a_terminal_waits_for_the_login_shells_environment(cx: &mut TestAppContext) {
    // The app reads it at launch, so the first terminal usually asks before it is read.
    // As in VS Code the terminal shows and takes focus at once, and what is typed meanwhile
    // goes to its shell when that starts.
    let h = setup(cx);
    let probe = reading(cx);
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    assert_eq!(count(&h, cx), (1, 1));
    assert!(waiting(&h, cx));
    assert!(active_focused(&h, cx));
    assert_eq!(launch_env(&h, cx).get("FROM_LOGIN_SHELL"), None);
    cx.simulate_input(h.any, "ls");
    cx.run_until_parked();
    // Showing the view again does not ask for a second one.
    run(&h, cx, "workbench.action.terminal.focus");
    land(&probe, cx);
    assert_eq!(count(&h, cx), (1, 1));
    assert!(!waiting(&h, cx));
    assert!(active_focused(&h, cx));
    assert_eq!(
        launch_env(&h, cx)
            .get("FROM_LOGIN_SHELL")
            .map(String::as_str),
        Some("yes")
    );
    assert_eq!(written(&h, cx), b"ls");
    // Once it is read, a terminal starts at once.
    run(&h, cx, "workbench.action.terminal.new");
    assert_eq!(count(&h, cx), (2, 2));
    assert!(!waiting(&h, cx));
}

#[gpui::test]
fn a_waiting_terminal_leaves_the_panel_and_focus_as_the_user_left_them(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("a.txt", "x\n");
    h.open(cx, &p);
    let probe = reading(cx);
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    // The user hides the panel while the shell waits: it stays hidden when the shell starts.
    cx.simulate_keystrokes(h.any, "cmd-j");
    cx.run_until_parked();
    assert!(!panel_visible(&h, cx));
    land(&probe, cx);
    assert!(!panel_visible(&h, cx));
    assert!(!active_focused(&h, cx));
    assert_eq!(count(&h, cx), (1, 1));
    assert!(!waiting(&h, cx));
}

/// Counts the shells terminals start from now on.
fn count_started_shells(cx: &mut TestAppContext) -> Arc<AtomicUsize> {
    let started = StartedShells::default();
    let count = started.0.clone();
    cx.update(|cx| cx.set_global(started));
    count
}

#[gpui::test]
fn a_terminal_closed_while_it_waits_never_starts(cx: &mut TestAppContext) {
    let h = setup(cx);
    let started = count_started_shells(cx);
    let probe = reading(cx);
    run(&h, cx, "workbench.action.terminal.new");
    run(&h, cx, "workbench.action.terminal.kill");
    assert_eq!(count(&h, cx), (0, 0));
    land(&probe, cx);
    assert_eq!(count(&h, cx), (0, 0));
    assert_eq!(
        h.window.update(cx, |wb, _, _| wb.status_message()).unwrap(),
        None
    );
    assert_eq!(
        started.load(SeqCst),
        0,
        "a shell started for a closed terminal"
    );
    // Nor does one whose window closed.
    let probe = reading(cx);
    run(&h, cx, "workbench.action.terminal.new");
    h.window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    land(&probe, cx);
    assert!(h.window.update(cx, |_, _, _| ()).is_err());
    assert_eq!(
        started.load(SeqCst),
        0,
        "a shell started in a closed window"
    );
}

#[gpui::test]
fn a_terminal_that_waits_starts_one_shell_when_the_read_lands(cx: &mut TestAppContext) {
    // The counter counts: a shell for the waiting terminal is the one that starts.
    let h = setup(cx);
    let started = count_started_shells(cx);
    let probe = reading(cx);
    run(&h, cx, "workbench.action.terminal.new");
    assert_eq!(
        started.load(SeqCst),
        0,
        "no shell starts before the read lands"
    );
    land(&probe, cx);
    assert_eq!(started.load(SeqCst), 1);
}

#[gpui::test]
fn a_terminal_closed_while_it_waits_stops_waiting(cx: &mut TestAppContext) {
    // The wait holds the read until it ends: it ends with the terminal, not at its timeout.
    let h = setup(cx);
    let probe = reading(cx);
    let idle = Arc::strong_count(&probe);
    run(&h, cx, "workbench.action.terminal.new");
    assert!(Arc::strong_count(&probe) > idle, "the terminal waits");
    run(&h, cx, "workbench.action.terminal.kill");
    assert_eq!(
        Arc::strong_count(&probe),
        idle,
        "the wait outlives its terminal"
    );
    // The same when its window closes.
    run(&h, cx, "workbench.action.terminal.new");
    assert!(Arc::strong_count(&probe) > idle);
    h.window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        Arc::strong_count(&probe),
        idle,
        "the wait outlives its window"
    );
}

#[gpui::test]
fn a_terminal_waits_for_the_login_shells_environment_up_to_its_timeout(cx: &mut TestAppContext) {
    let h = setup(cx);
    let probe = reading(cx);
    run(&h, cx, "workbench.action.terminal.new");
    cx.executor()
        .advance_clock(SHELL_ENV_TIMEOUT - Duration::from_millis(100));
    cx.run_until_parked();
    assert!(waiting(&h, cx));
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert!(!waiting(&h, cx), "it starts with the app's environment");
    assert_eq!(count(&h, cx), (1, 1));
    // A read that fails says why (VS Code's notification).
    probe.finish(Err(ShellEnvError::Timeout));
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.status_message())
            .unwrap()
            .as_deref(),
        Some(
            "Unable to resolve your shell environment in a reasonable time. Please review \
             your shell configuration and restart."
        )
    );
}

#[gpui::test]
fn real_shells_wait_for_the_login_shells_environment(cx: &mut TestAppContext) {
    // `enable_pty`'s wiring: real shells, and the read it started is the one terminals
    // wait for.
    let h = setup(cx);
    let probe = Arc::new(Probe::default());
    cx.update(|cx| nv_shell::terminal_panel::enable_pty_with(Some(probe.clone()), cx));
    assert_eq!(
        cx.update(|cx| *cx.global::<nv_shell::terminal_panel::TerminalBackend>()),
        nv_shell::terminal_panel::TerminalBackend::Pty
    );
    run(&h, cx, "workbench.action.terminal.new");
    assert!(waiting(&h, cx), "no shell starts before the read lands");
    // Never landing it: the shell would be a real one.
    run(&h, cx, "workbench.action.terminal.kill");
    assert_eq!(count(&h, cx), (0, 0));
}

fn active_id(h: &Harness, cx: &mut TestAppContext) -> Option<u32> {
    h.window
        .update(cx, |wb, _, _| wb.terminals.active().map(|t| t.id))
        .unwrap()
}

#[gpui::test]
fn split_terminals_sit_side_by_side_with_a_tabs_list(cx: &mut TestAppContext) {
    let h = setup(cx);
    run(&h, cx, "workbench.action.terminal.new");
    assert!(
        h.bounds(cx, "terminal-tabs").is_none(),
        "one terminal: no tabs"
    );
    for id in [
        "terminal-single-tab",
        "terminal-new",
        "terminal-split",
        "terminal-kill",
    ] {
        assert!(h.bounds(cx, id).is_some(), "{id}");
    }
    let first = active_id(&h, cx);
    // cmd+\ splits a focused terminal.
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.run_until_parked();
    assert_eq!(count(&h, cx), (1, 2));
    assert!(h.context_true(cx, "terminalSplitPaneActive"));
    let left = h.bounds(cx, "terminal-pane-0").unwrap();
    let right = h.bounds(cx, "terminal-pane-1").unwrap();
    assert_eq!(left.top(), right.top());
    assert!(left.right() <= right.left(), "{left:?} {right:?}");
    let tabs = h.bounds(cx, "terminal-tabs").expect("the tabs list shows");
    assert_eq!(tabs.size.width, gpui::px(120.));
    assert!(right.right() <= tabs.left());
    assert_eq!(
        h.bounds(cx, "terminal-tab-0").unwrap().size.height,
        gpui::px(22.)
    );
    let second = active_id(&h, cx);
    assert_ne!(first, second);
    assert!(active_focused(&h, cx));
    // One group still shows the inline actions.
    assert!(h.bounds(cx, "terminal-split").is_some());
    run(&h, cx, "workbench.action.terminal.focusNextPane");
    assert_eq!(active_id(&h, cx), first, "wraps around");
    assert!(active_focused(&h, cx));
    run(&h, cx, "workbench.action.terminal.focusPreviousPane");
    assert_eq!(active_id(&h, cx), second);
    // A second group: the title keeps New Terminal only.
    run(&h, cx, "workbench.action.terminal.new");
    assert_eq!(count(&h, cx), (2, 3));
    assert!(h.bounds(cx, "terminal-new").is_some());
    for id in ["terminal-single-tab", "terminal-split", "terminal-kill"] {
        assert!(h.bounds(cx, id).is_none(), "{id}");
    }
    assert!(!h.context_true(cx, "terminalSplitPaneActive"));
    // Clicking the first row focuses that terminal and shows its group.
    h.click(cx, "terminal-tab-0");
    assert_eq!(active_id(&h, cx), first);
    assert!(active_focused(&h, cx));
    assert!(
        h.bounds(cx, "terminal-pane-1").is_some(),
        "its group is shown"
    );
}

#[gpui::test]
fn the_title_actions_run_their_commands(cx: &mut TestAppContext) {
    let h = setup(cx);
    run(&h, cx, "workbench.action.terminal.new");
    h.click(cx, "terminal-split");
    assert_eq!(count(&h, cx), (1, 2));
    h.click(cx, "terminal-kill");
    assert_eq!(count(&h, cx), (1, 1));
    h.click(cx, "terminal-new");
    assert_eq!(count(&h, cx), (2, 2));
}

fn with_terminal<R>(
    h: &Harness,
    cx: &mut TestAppContext,
    f: impl FnOnce(&mut nv_terminal::Terminal) -> R,
) -> R {
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.terminals.active().unwrap().view.clone();
            view.update(cx, |v, cx| v.update_terminal(cx, f))
        })
        .unwrap()
}

#[gpui::test]
fn the_default_keymap_sends_sequences(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    for (key, sent) in [
        ("alt-left", &b"\x1bb"[..]),
        ("alt-right", b"\x1bf"),
        ("cmd-left", b"\x01"),
        ("cmd-right", b"\x05"),
        ("cmd-backspace", b"\x15"),
        ("alt-backspace", b"\x17"),
        ("alt-up", b"\x1b[1;5A"),
    ] {
        cx.simulate_keystrokes(h.any, key);
        cx.run_until_parked();
        assert_eq!(written(&h, cx), sent, "{key}");
    }
}

#[gpui::test]
fn select_copy_paste_and_clear(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    with_terminal(&h, cx, |t| t.feed(b"hello\r\n$ "));
    cx.simulate_keystrokes(h.any, "cmd-a");
    cx.run_until_parked();
    assert!(h.context_true(cx, "terminalTextSelected"));
    cx.simulate_keystrokes(h.any, "cmd-c");
    cx.run_until_parked();
    assert_eq!(
        cx.read_from_clipboard().and_then(|i| i.text()).as_deref(),
        Some("hello\n$")
    );
    assert_eq!(written(&h, cx), b"", "cmd+c with a selection copies");
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert!(!h.context_true(cx, "terminalTextSelected"));
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("echo 1\nx".into()));
    cx.simulate_keystrokes(h.any, "cmd-v");
    cx.run_until_parked();
    assert!(cx.has_pending_prompt(), "several lines ask first");
    cx.simulate_prompt_answer("Paste");
    cx.run_until_parked();
    assert_eq!(written(&h, cx), b"echo 1\rx");
    cx.simulate_keystrokes(h.any, "cmd-k");
    cx.run_until_parked();
    assert_eq!(with_terminal(&h, cx, |t| t.screen_text()), "$");
}

#[gpui::test]
fn page_keys_scroll_the_normal_buffer(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    let lines: String = (0..60).map(|i| format!("{i}\r\n")).collect();
    with_terminal(&h, cx, |t| t.feed(lines.as_bytes()));
    let offset = |cx: &mut TestAppContext| with_terminal(&h, cx, |t| t.display_offset());
    cx.simulate_keystrokes(h.any, "pageup");
    cx.run_until_parked();
    let page = offset(cx);
    assert!(page > 0);
    assert_eq!(written(&h, cx), b"", "the shell does not see it");
    cx.simulate_keystrokes(h.any, "alt-cmd-pagedown");
    cx.run_until_parked();
    assert_eq!(offset(cx), page - 1);
    cx.simulate_keystrokes(h.any, "cmd-home");
    cx.run_until_parked();
    let top = offset(cx);
    assert_eq!(top, with_terminal(&h, cx, |t| t.history_size()));
    cx.simulate_keystrokes(h.any, "cmd-end");
    cx.run_until_parked();
    assert_eq!(offset(cx), 0);
    // A full-screen program gets the page keys.
    with_terminal(&h, cx, |t| t.feed(b"\x1b[?1049h"));
    cx.simulate_keystrokes(h.any, "pageup");
    cx.run_until_parked();
    assert_eq!(written(&h, cx), b"\x1b[5~");
}

#[gpui::test]
fn links_open_files_at_their_line(cx: &mut TestAppContext) {
    use nv_terminal::links::LinkTarget;
    let h = setup(cx);
    let p = h.file("src.txt", "one\ntwo\nthree\n");
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    // The view's cmd+click event reaches the workbench.
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.terminals.active().unwrap().view.clone();
            view.update(cx, |_, cx| {
                cx.emit(nv_terminal_view::TerminalViewEvent::OpenLink(
                    LinkTarget::File {
                        path: p.clone(),
                        line: Some(3),
                        col: Some(2),
                    },
                ))
            });
        })
        .unwrap();
    cx.run_until_parked();
    let (name, sel) = h
        .window
        .update(cx, |wb, _, cx| {
            let doc = wb.active_document().unwrap();
            let r = doc
                .primary_view()
                .read(cx)
                .editor()
                .selections()
                .primary()
                .range();
            (doc.file_name(), r)
        })
        .unwrap();
    assert_eq!(name, "src.txt");
    assert_eq!(sel, 9..9, "line 3, column 2");
    assert!(h.context_true(cx, "editorTextFocus"));
}

#[gpui::test]
fn settings_and_kill_all_reach_every_terminal(cx: &mut TestAppContext) {
    let h = setup(cx);
    run(&h, cx, "workbench.action.terminal.new");
    run(&h, cx, "workbench.action.terminal.split");
    h.window
        .update(cx, |wb, window, cx| {
            wb.settings
                .set_user(Some(
                    r#"{ "terminal.integrated.fontSize": 20, "terminal.integrated.scrollback": 10 }"#,
                ))
                .unwrap();
            wb.apply_settings(window, cx);
        })
        .unwrap();
    let sizes = h
        .window
        .update(cx, |wb, _, cx| {
            wb.terminals
                .all()
                .map(|t| t.view.read(cx).style().font_size)
                .collect::<Vec<_>>()
        })
        .unwrap();
    assert_eq!(sizes, vec![gpui::px(20.), gpui::px(20.)]);
    let lines: String = (0..50).map(|i| format!("{i}\r\n")).collect();
    let history = h
        .window
        .update(cx, |wb, _, cx| {
            let views: Vec<_> = wb.terminals.all().map(|t| t.view.clone()).collect();
            views
                .iter()
                .map(|v| {
                    v.update(cx, |v, cx| {
                        v.update_terminal(cx, |t| {
                            t.feed(lines.as_bytes());
                            t.history_size()
                        })
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap();
    assert_eq!(
        history,
        vec![10, 10],
        "the scrollback reaches every terminal"
    );
    run(&h, cx, "workbench.action.terminal.killAll");
    assert_eq!(count(&h, cx), (0, 0));
}

/// X3-I3: the native Edit menu acts on what has the focus, as the keys do: with the terminal
/// focused, Paste goes to the shell, Copy copies its selection and Select All selects its
/// screen; the open file behind is not touched. With the focus in neither an editor nor a
/// text input, they do nothing.
#[gpui::test]
fn the_edit_menu_acts_on_the_focused_terminal(cx: &mut TestAppContext) {
    use nv_shell::menus::RunCommand;
    let h = setup(cx);
    let p = h.file("a.txt", "file text\n");
    h.open(cx, &p);
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    assert!(active_focused(&h, cx));
    with_terminal(&h, cx, |t| t.feed(b"hello\r\n$ "));
    let menu = |cx: &mut TestAppContext, id: &'static str| {
        cx.update(|cx| cx.dispatch_action(&RunCommand(id)));
        cx.run_until_parked();
    };
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("echo 1".into()));
    menu(cx, "editor.action.clipboardPasteAction");
    assert_eq!(written(&h, cx), b"echo 1", "the shell got the paste");
    assert_eq!(h.text(cx), "file text\n", "the open file did not");
    menu(cx, "editor.action.selectAll");
    assert!(h.context_true(cx, "terminalTextSelected"));
    menu(cx, "editor.action.clipboardCopyAction");
    assert_eq!(
        cx.read_from_clipboard().and_then(|i| i.text()).as_deref(),
        Some("hello\n$")
    );
    // Undo, Redo and Cut mean nothing to a terminal; the file stays as it is.
    for id in ["undo", "redo", "editor.action.clipboardCutAction"] {
        menu(cx, id);
    }
    assert_eq!(h.text(cx), "file text\n");
    assert!(!h.edited(cx));
    // Focus in the Explorer (not an editor, not a text input): the menu does nothing.
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    cx.run_until_parked();
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("stray".into()));
    menu(cx, "editor.action.clipboardPasteAction");
    assert_eq!(h.text(cx), "file text\n");
    assert!(!h.edited(cx));
}

/// X3-M1: Ctrl+Cmd+Left/Right belong to the terminal's pane resize while it has the focus
/// (VS Code's `resizePaneLeft/Right`); the unimplemented command must not let the global
/// "move editor into group" binding underneath run instead.
#[gpui::test]
fn ctrl_cmd_arrows_in_the_terminal_do_not_move_the_editor_tab(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a\n");
    let b = h.file("b.txt", "b\n");
    h.open(cx, &a);
    h.open(cx, &b);
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    assert!(active_focused(&h, cx));
    let layout = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| (wb.groups.len(), wb.groups.active_index()))
            .unwrap()
    };
    let before = layout(cx);
    for key in ["ctrl-cmd-right", "ctrl-cmd-left"] {
        cx.simulate_keystrokes(h.any, key);
        cx.run_until_parked();
        assert_eq!(layout(cx), before, "{key} moved the active editor");
    }
    // With an editor focused, the same keys still move it.
    h.window
        .update(cx, |wb, window, cx| wb.focus_active_editor(window, cx))
        .unwrap();
    cx.simulate_keystrokes(h.any, "ctrl-cmd-right");
    cx.run_until_parked();
    assert_ne!(layout(cx), before);
}

/// X3-M1, the other chords of the finding: `terminal.openDetectedLink` (Shift+Cmd+O) and
/// `terminal.searchWorkspace` (Shift+Cmd+F with text selected) are bound while the terminal
/// has the focus and are not implemented; Go to Symbol and Find in Files must not run in
/// their place. (VS Code runs the global command when the terminal's `when` is false: Find in
/// Files with nothing selected still does.)
#[gpui::test]
fn terminal_chords_that_are_not_implemented_do_not_run_the_global_commands(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let a = h.file("a.txt", "a\n");
    h.open(cx, &a);
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    assert!(active_focused(&h, cx));
    with_terminal(&h, cx, |t| t.feed(b"hello\r\n$ "));
    cx.simulate_keystrokes(h.any, "shift-cmd-o");
    cx.run_until_parked();
    assert!(!h.context_true(cx, "inQuickOpen"), "Go to Symbol opened");
    assert!(active_focused(&h, cx));
    // Nothing selected: the terminal's binding does not apply, Find in Files runs.
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    assert!(!active_focused(&h, cx), "Find in Files took the focus");
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    assert!(active_focused(&h, cx));
    cx.simulate_keystrokes(h.any, "cmd-a");
    assert!(h.context_true(cx, "terminalTextSelected"));
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    assert!(
        active_focused(&h, cx),
        "Find in Files ran over the selection"
    );
}

fn click_link(h: &Harness, cx: &mut TestAppContext, url: &str) {
    use nv_terminal::links::LinkTarget;
    let url = url.to_string();
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.terminals.active().unwrap().view.clone();
            view.update(cx, |_, cx| {
                cx.emit(nv_terminal_view::TerminalViewEvent::OpenLink(
                    LinkTarget::Url(url),
                ))
            });
        })
        .unwrap();
    cx.run_until_parked();
}

/// X2-I7: a terminal link (an OSC 8 hyperlink, a URL in the output) opens without asking only
/// for a scheme in `terminal.integrated.allowedLinkSchemes`; any other asks first, in VS
/// Code's words, and "Allow" remembers the scheme.
#[gpui::test]
fn terminal_links_open_only_allowed_schemes_or_after_a_prompt(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    click_link(&h, cx, "https://example.com/a");
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/a"));

    // A scheme that is not allowed asks, and Cancel opens nothing.
    click_link(&h, cx, "smb://evil/share");
    assert_eq!(
        cx.pending_prompt().map(|p| p.0).as_deref(),
        Some(
            "Opening URIs can be insecure, do you want to allow opening links with the scheme smb?"
        )
    );
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/a"));

    // Allow opens it, and the scheme is not asked about again.
    click_link(&h, cx, "smb://evil/share");
    cx.simulate_prompt_answer("Allow smb");
    cx.run_until_parked();
    assert_eq!(cx.opened_url().as_deref(), Some("smb://evil/share"));
    click_link(&h, cx, "smb://other/share");
    assert!(!cx.has_pending_prompt());
    assert_eq!(cx.opened_url().as_deref(), Some("smb://other/share"));

    // A scheme the user listed is allowed from the start.
    h.window
        .update(cx, |wb, window, cx| {
            wb.settings
                .set_user(Some(
                    r#"{ "terminal.integrated.allowedLinkSchemes": ["ssh"] }"#,
                ))
                .unwrap();
            wb.apply_settings(window, cx);
        })
        .unwrap();
    click_link(&h, cx, "ssh://host");
    assert!(!cx.has_pending_prompt());
    assert_eq!(cx.opened_url().as_deref(), Some("ssh://host"));
    // The default list is replaced, not added to (as in VS Code).
    click_link(&h, cx, "https://example.com/b");
    assert_eq!(
        cx.pending_prompt()
            .map(|p| p.0)
            .as_deref()
            .map(|m| m.ends_with("scheme https?")),
        Some(true)
    );
    cx.simulate_prompt_answer("Cancel");
}

/// X2-M2: pasting several lines into a shell that has not turned on bracketed paste asks
/// first (`terminal.integrated.enableMultiLinePasteWarning`, `auto`), with VS Code's text and
/// buttons; "Paste as one line" removes the line breaks and Cancel pastes nothing.
#[gpui::test]
fn pasting_several_lines_asks_first(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    written(&h, cx);
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("one\ntwo\nthree".into()));
    run(&h, cx, "workbench.action.terminal.paste");
    let (message, detail) = cx.pending_prompt().expect("asks");
    assert_eq!(
        message,
        "Are you sure you want to paste 3 lines of text into the terminal?"
    );
    assert_eq!(detail, "Preview:\none\ntwo\nthree");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(written(&h, cx), b"", "cancelled");

    run(&h, cx, "workbench.action.terminal.paste");
    cx.simulate_prompt_answer("Paste as one line");
    cx.run_until_parked();
    assert_eq!(written(&h, cx), b"onetwothree");

    run(&h, cx, "workbench.action.terminal.paste");
    cx.simulate_prompt_answer("Paste");
    cx.run_until_parked();
    assert_eq!(written(&h, cx), b"one\rtwo\rthree");

    // A copied line with its newline is one line, without a prompt.
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("ls\n".into()));
    run(&h, cx, "workbench.action.terminal.paste");
    assert!(!cx.has_pending_prompt());
    assert_eq!(written(&h, cx), b"ls");

    // With the warning off, several lines paste at once.
    h.window
        .update(cx, |wb, window, cx| {
            wb.settings
                .set_user(Some(
                    r#"{ "terminal.integrated.enableMultiLinePasteWarning": "never" }"#,
                ))
                .unwrap();
            wb.apply_settings(window, cx);
        })
        .unwrap();
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("one\ntwo".into()));
    run(&h, cx, "workbench.action.terminal.paste");
    assert!(!cx.has_pending_prompt());
    assert_eq!(written(&h, cx), b"one\rtwo");
}

#[gpui::test]
fn a_paste_answered_while_the_app_is_busy_still_pastes(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    written(&h, cx);
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("one\ntwo".into()));
    run(&h, cx, "workbench.action.terminal.paste");
    cx.simulate_prompt_answer("Paste as one line");
    crate::busy_app::elapse_while_busy(&h, cx, Duration::ZERO);
    crate::busy_app::next_frame(cx);
    assert_eq!(written(&h, cx), b"onetwo");
}

#[gpui::test]
fn a_shell_environment_failure_found_while_the_app_is_busy_is_still_reported(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let probe = reading(cx);
    probe.finish(Err(ShellEnvError::Timeout));
    // The poll sees the failure inside an update of the app.
    crate::busy_app::elapse_while_busy(&h, cx, Duration::from_millis(100));
    crate::busy_app::next_frame(cx);
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.status_message())
            .unwrap()
            .as_deref(),
        Some(
            "Unable to resolve your shell environment in a reasonable time. Please review \
             your shell configuration and restart."
        )
    );
}

type CapturedLinkLogs = std::sync::Arc<std::sync::Mutex<Vec<Vec<(String, String)>>>>;

struct LinkLogCapture {
    events: CapturedLinkLogs,
}

struct LinkFieldVisitor(Vec<(String, String)>);

impl tracing::field::Visit for LinkFieldVisitor {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0
            .push((field.name().to_string(), format!("{value:?}")));
    }
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.push((field.name().to_string(), value.to_string()));
    }
}

impl tracing::Subscriber for LinkLogCapture {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::Id {
        tracing::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::Id, _: &tracing::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        let mut visitor = LinkFieldVisitor(Vec::new());
        event.record(&mut visitor);
        self.events.lock().unwrap().push(visitor.0);
    }
    fn enter(&self, _: &tracing::Id) {}
    fn exit(&self, _: &tracing::Id) {}
}

#[gpui::test]
fn schemeless_terminal_link_log_refuses_without_logging_the_url(cx: &mut TestAppContext) {
    use nv_terminal::links::LinkTarget;

    let h = setup(cx);
    let secret = "/private/home/project/sk-live-secret-token-123";
    let events = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let capture = LinkLogCapture {
        events: events.clone(),
    };
    tracing::subscriber::with_default(capture, || {
        h.window
            .update(cx, |wb, window, cx| {
                wb.open_terminal_link(LinkTarget::Url(secret.to_string()), window, cx);
            })
            .unwrap();
    });

    let events = events.lock().unwrap();
    assert!(!events.is_empty(), "a refusal was logged");
    let mut found_kind = false;
    for event in events.iter() {
        let fields: Vec<&str> = event.iter().map(|(name, _)| name.as_str()).collect();
        let joined: String = event
            .iter()
            .map(|(name, value)| format!("{name}={value} "))
            .collect();
        assert!(!joined.contains(secret), "secret URL leaked in {joined}");
        assert!(
            !joined.contains("sk-live-secret-token-123"),
            "token leaked in {joined}"
        );
        assert!(
            !fields.contains(&"url"),
            "raw url field logged in {fields:?}"
        );
        if event
            .iter()
            .any(|(name, value)| name == "kind" && value == "url")
            && joined.to_lowercase().contains("refus")
        {
            found_kind = true;
        }
    }
    assert!(found_kind, "log names the refusal and its kind: {events:?}");
}
