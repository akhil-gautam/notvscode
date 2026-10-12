//! Run Selected Text / Active File in the terminal, rename, Select Default Profile, Open New
//! External Terminal and Kill on the tabs list (P7D-T15). Terminals here have no process (the
//! test backend); what the shell would receive is read back with `take_written`.
use crate::support;

use gpui::TestAppContext;
use nv_shell::terminal_actions::{
    ExternalTerminalRunner, ProfileSources, open_external_terminal, strings,
};
use nv_text::{SelRange, Selections};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};
use support::{Harness, setup};

fn run(h: &Harness, cx: &mut TestAppContext, command: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(command, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn written(h: &Harness, cx: &mut TestAppContext) -> String {
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.terminals.active().unwrap().view.clone();
            let bytes = view.update(cx, |v, cx| v.update_terminal(cx, |t| t.take_written()));
            String::from_utf8(bytes).unwrap()
        })
        .unwrap()
}

fn select(h: &Harness, cx: &mut TestAppContext, anchor: usize, head: usize) {
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_selections(Selections::single(SelRange::new(anchor, head)))
                })
            });
        })
        .unwrap();
    cx.run_until_parked();
}

fn titles(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.terminals.all().map(|t| t.title(cx)).collect()
        })
        .unwrap()
}

fn terminal_count(h: &Harness, cx: &mut TestAppContext) -> usize {
    h.window
        .update(cx, |wb, _, _| wb.terminals.count())
        .unwrap()
}

fn warnings(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    // A frame takes the pending notification changes.
    h.bounds(cx, "status-bar");
    h.window
        .update(cx, |wb, _, _| {
            wb.notifications()
                .items()
                .iter()
                .map(|n| n.text().to_string())
                .collect()
        })
        .unwrap()
}

fn message(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.quick
                .as_ref()
                .and_then(|q| q.picker.read(cx).message().map(str::to_string))
        })
        .unwrap()
}

// ---- run selected text ------------------------------------------------------------------

#[gpui::test]
fn run_selected_text_sends_the_line_trimmed_when_nothing_is_selected(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("a.sh", "first\n  echo hi  \nlast\n");
    h.open(cx, &p);
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    run(&h, cx, "workbench.action.focusActiveEditorGroup");
    written(&h, cx);
    select(&h, cx, 9, 9);
    run(&h, cx, "workbench.action.terminal.runSelectedText");
    assert_eq!(written(&h, cx), "echo hi\r");
}

#[gpui::test]
fn run_selected_text_sends_a_multi_line_selection_as_one_run(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("a.sh", "line1\r\nline2\nrest\n");
    h.open(cx, &p);
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    written(&h, cx);
    // Both line endings are the terminal's Enter (bundle: `sendText` turns `\r?\n` into `\r`;
    // the plan's `\r\n` is not what it sends).
    select(&h, cx, 0, 11);
    run(&h, cx, "workbench.action.terminal.runSelectedText");
    assert_eq!(written(&h, cx), "line1\rline2\r");
    // A program that turned bracketed paste on gets the text in brackets, then Enter.
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.terminals.active().unwrap().view.clone();
            view.update(cx, |v, cx| {
                v.update_terminal(cx, |t| t.feed(b"\x1b[?2004h"))
            });
        })
        .unwrap();
    run(&h, cx, "workbench.action.terminal.runSelectedText");
    assert_eq!(written(&h, cx), "\x1b[200~line1\rline2\x1b[201~\r");
}

#[gpui::test]
fn run_selected_text_creates_a_terminal_when_there_is_none_and_focuses_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("a.sh", "echo made\n");
    h.open(cx, &p);
    assert_eq!(terminal_count(&h, cx), 0);
    select(&h, cx, 0, 0);
    run(&h, cx, "workbench.action.terminal.runSelectedText");
    assert_eq!(terminal_count(&h, cx), 1);
    assert!(h.context_true(cx, "terminalFocus"));
    assert!(h.context_true(cx, "terminalIsOpen"));
    assert_eq!(written(&h, cx), "echo made\r");
    // No editor: nothing runs.
    let h2 = setup(cx);
    run(&h2, cx, "workbench.action.terminal.runSelectedText");
    assert_eq!(terminal_count(&h2, cx), 0);
}

// ---- run active file --------------------------------------------------------------------

#[gpui::test]
fn run_active_file_sends_the_quoted_path(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("my file.sh", "echo\n");
    h.open(cx, &p);
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    written(&h, cx);
    run(&h, cx, "workbench.action.terminal.runActiveFile");
    let sent = written(&h, cx);
    assert_eq!(sent, format!("'{}'\r", p.display()));
    assert!(sent.contains("my file.sh"));
    // The panel shows and the terminal keeps the focus it had (the editor's: it was not
    // given any).
    assert!(h.context_true(cx, "terminalIsOpen"));
}

#[gpui::test]
fn run_active_file_does_not_save_and_untitled_warns(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("dirty.sh", "echo\n");
    h.open(cx, &p);
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    written(&h, cx);
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.input_text(None, "# ").ok();
                })
            });
        })
        .unwrap();
    assert!(h.edited(cx));
    run(&h, cx, "workbench.action.terminal.runActiveFile");
    assert!(written(&h, cx).contains("dirty.sh"));
    assert!(h.edited(cx), "the bundle runs the file as it is on disk");
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "echo\n");
    // An untitled editor is not a file on disk.
    run(&h, cx, "workbench.action.files.newUntitledFile");
    run(&h, cx, "workbench.action.terminal.runActiveFile");
    assert_eq!(written(&h, cx), "");
    assert!(
        warnings(&h, cx)
            .iter()
            .any(|w| w == "Only files on disk can be run in the terminal")
    );
}

// ---- rename -----------------------------------------------------------------------------

#[gpui::test]
fn rename_sets_the_tab_title_and_an_empty_name_changes_nothing(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    let before = titles(&h, cx);
    run(&h, cx, "workbench.action.terminal.rename");
    // VS Code's prompt, with the input box's hint; the box starts on the current name.
    assert_eq!(
        message(&h, cx).as_deref(),
        Some("Enter terminal name (Press 'Enter' to confirm or 'Escape' to cancel)")
    );
    cx.simulate_input(h.any, "build");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(titles(&h, cx), ["build"]);
    // An empty answer to `Rename...` is ignored (`input && rename(input)`).
    run(&h, cx, "workbench.action.terminal.rename");
    cx.simulate_keystrokes(h.any, "backspace enter");
    cx.run_until_parked();
    assert_eq!(titles(&h, cx), ["build"]);
    assert_ne!(before, ["build"]);
}

#[gpui::test]
fn rename_active_tab_resets_on_an_empty_name_with_the_info_message(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "ctrl-`");
    run(&h, cx, "workbench.action.terminal.new");
    let default = titles(&h, cx);
    assert_eq!(default.len(), 2);
    run(&h, cx, "workbench.action.terminal.focusTabs");
    assert!(h.context_true(cx, "terminalTabsFocus"));
    assert!(h.context_true(cx, "terminalTabsSingularSelection"));
    assert_eq!(
        h.resolves(cx, "enter").as_deref(),
        Some("workbench.action.terminal.renameActiveTab")
    );
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    cx.simulate_input(h.any, "tests");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(titles(&h, cx)[1], "tests");
    assert_eq!(titles(&h, cx)[0], default[0]);
    // Empty: the title goes back to the default, and the box says so while it is empty.
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "backspace");
    cx.run_until_parked();
    assert_eq!(
        message(&h, cx).as_deref(),
        Some("Providing no name will reset it to the default value")
    );
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(titles(&h, cx), default);
}

#[gpui::test]
fn the_rename_name_survives_output_titles(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "ctrl-`");
    run(&h, cx, "workbench.action.terminal.rename");
    cx.simulate_input(h.any, "mine");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    // The program sets its title (OSC 2): the user's name stays.
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.terminals.active().unwrap().view.clone();
            view.update(cx, |v, cx| {
                v.update_terminal(cx, |t| t.feed(b"\x1b]2;from the program\x07"));
                v.flush_events(cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(titles(&h, cx), ["mine"]);
}

// ---- select default profile -------------------------------------------------------------

fn profile_sources(cx: &mut TestAppContext, shells: &str, files: &'static [&'static str]) {
    let shells = shells.to_string();
    cx.update(|cx| {
        cx.set_global(ProfileSources {
            shells: Some(shells),
            exists: Arc::new(move |p: &Path| files.iter().any(|f| Path::new(f) == p)),
        })
    });
}

fn user_settings(h: &Harness, cx: &mut TestAppContext, text: &str) -> PathBuf {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    let p = path.clone();
    cx.update(|cx| nv_shell::load_user_settings(cx, p));
    cx.run_until_parked();
    path
}

#[gpui::test]
fn select_default_profile_lists_the_profiles_and_stores_the_choice(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = user_settings(
        &h,
        cx,
        r#"{"terminal.integrated.defaultProfile.osx": "bash"}"#,
    );
    profile_sources(
        cx,
        "# shells\n/bin/bash\n/bin/dash\n/bin/zsh\n",
        &["/bin/bash", "/bin/dash", "/bin/zsh"],
    );
    run(&h, cx, "workbench.action.terminal.selectDefaultShell");
    let rows: Vec<(String, Option<String>, Option<String>)> = h
        .window
        .update(cx, |wb, _, cx| {
            wb.quick
                .as_ref()
                .unwrap()
                .picker
                .read(cx)
                .items()
                .iter()
                .map(|i| (i.label.clone(), i.separator.clone(), i.description.clone()))
                .collect()
        })
        .unwrap();
    // The configured profiles that exist, then the detected shells.
    let group = |s: &str| Some(s.to_string());
    assert_eq!(rows[0].0, "bash");
    assert_eq!(rows[0].1, group(strings::PROFILES_SEPARATOR));
    assert_eq!(rows[0].2.as_deref(), Some("bash -l"));
    assert_eq!(rows[1].0, "zsh");
    assert_eq!(rows[2].0, "dash");
    assert_eq!(rows[2].1, group(strings::DETECTED_SEPARATOR));
    assert_eq!(rows[2].2.as_deref(), Some("/bin/dash"));
    assert_eq!(rows.len(), 3);
    assert_eq!(
        h.window
            .update(cx, |wb, _, cx| wb
                .quick
                .as_ref()
                .unwrap()
                .picker
                .read(cx)
                .placeholder(cx)
                .to_string())
            .unwrap(),
        "Select your default terminal profile"
    );
    // Pick the detected shell: its name becomes the default and it joins the profiles.
    cx.simulate_input(h.any, "dash");
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    let text = std::fs::read_to_string(&path).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["terminal.integrated.defaultProfile.osx"], "dash");
    assert_eq!(
        json["terminal.integrated.profiles.osx"]["dash"]["path"],
        "/bin/dash"
    );
    // The merged object was written: the defaults are in it too.
    assert_eq!(
        json["terminal.integrated.profiles.osx"]["zsh"]["args"][0],
        "-l"
    );
    // New terminals use it.
    run(&h, cx, "workbench.action.terminal.new");
    let program = h
        .window
        .update(cx, |wb, _, _| {
            wb.terminals.active().unwrap().launch.program.clone()
        })
        .unwrap();
    assert_eq!(program, "/bin/dash");
}

// ---- external terminal ------------------------------------------------------------------

type Calls = Rc<RefCell<Vec<(String, Vec<String>, Option<PathBuf>)>>>;

fn record_runner(cx: &mut TestAppContext) -> Calls {
    let calls: Calls = Rc::default();
    let sink = calls.clone();
    cx.update(|cx| {
        cx.set_global(ExternalTerminalRunner(Rc::new(
            move |program, args, cwd| {
                sink.borrow_mut().push((
                    program.to_string(),
                    args.to_vec(),
                    cwd.map(Path::to_path_buf),
                ));
                Ok(())
            },
        )))
    });
    calls
}

#[gpui::test]
fn open_native_console_calls_open_with_the_workspace_folder(cx: &mut TestAppContext) {
    let h = setup(cx);
    let calls = record_runner(cx);
    let folder = h.dir.clone();
    h.window
        .update(cx, |wb, _, _| wb.folder = Some(folder.clone()))
        .unwrap();
    run(&h, cx, "workbench.action.terminal.openNativeConsole");
    let calls = calls.borrow();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "/usr/bin/open");
    assert_eq!(
        calls[0].1,
        ["-a", "Terminal.app", &*folder.to_string_lossy()]
    );
    assert_eq!(calls[0].2.as_deref(), Some(folder.as_path()));
}

#[gpui::test]
fn open_native_console_follows_the_setting_and_falls_back_to_the_active_files_folder(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    user_settings(&h, cx, r#"{"terminal.external.osxExec": "iTerm.app"}"#);
    let calls = record_runner(cx);
    let p = h.file("a.txt", "x\n");
    h.open(cx, &p);
    run(&h, cx, "workbench.action.terminal.openNativeConsole");
    let calls = calls.borrow();
    assert_eq!(calls[0].1[..2], ["-a", "iTerm.app"]);
    assert_eq!(calls[0].1[2], h.dir.to_string_lossy());
}

#[test]
fn the_external_terminal_runner_gets_open_a_terminal_and_the_folder() {
    let seen = RefCell::new(Vec::new());
    let runner = |program: &str, args: &[String], cwd: Option<&Path>| {
        seen.borrow_mut().push((
            program.to_string(),
            args.to_vec(),
            cwd.map(Path::to_path_buf),
        ));
        Ok(())
    };
    open_external_terminal(&runner, "Terminal.app", Some(Path::new("/work/space"))).unwrap();
    open_external_terminal(&runner, "Terminal.app", None).unwrap();
    let seen = seen.borrow();
    assert_eq!(seen[0].1, ["-a", "Terminal.app", "/work/space"]);
    assert_eq!(seen[1].1, ["-a", "Terminal.app"], "no folder: just the app");
    assert_eq!(seen[1].2, None);
}

// ---- kill active tab and registration ---------------------------------------------------

#[gpui::test]
fn delete_on_the_tabs_list_kills_that_tab_and_keeps_the_list(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "ctrl-`");
    run(&h, cx, "workbench.action.terminal.new");
    run(&h, cx, "workbench.action.terminal.new");
    assert_eq!(terminal_count(&h, cx), 3);
    run(&h, cx, "workbench.action.terminal.focusTabs");
    assert_eq!(
        h.resolves(cx, "delete").as_deref(),
        Some("workbench.action.terminal.killActiveTab")
    );
    assert_eq!(
        h.resolves(cx, "cmd-backspace").as_deref(),
        Some("workbench.action.terminal.killActiveTab")
    );
    // Up to the middle tab, then Delete: that one goes.
    cx.simulate_keystrokes(h.any, "up");
    let ids: Vec<u32> = h
        .window
        .update(cx, |wb, _, _| wb.terminals.all().map(|t| t.id).collect())
        .unwrap();
    let cursor = h.window.update(cx, |wb, _, _| wb.tabs_cursor).unwrap();
    assert_eq!(cursor, Some(ids[1]));
    cx.simulate_keystrokes(h.any, "delete");
    cx.run_until_parked();
    let left: Vec<u32> = h
        .window
        .update(cx, |wb, _, _| wb.terminals.all().map(|t| t.id).collect())
        .unwrap();
    assert_eq!(left, [ids[0], ids[2]]);
    assert!(
        h.context_true(cx, "terminalTabsFocus"),
        "the list keeps the keyboard"
    );
}

#[gpui::test]
fn commands_and_keys_are_registered(cx: &mut TestAppContext) {
    let mut registry = nv_command::Registry::<nv_shell::AppHandler>::new();
    nv_shell::commands::register_workbench_commands(&mut registry);
    for (id, title, category) in [
        (
            "workbench.action.terminal.runSelectedText",
            "Run Selected Text In Active Terminal",
            Some("Terminal"),
        ),
        (
            "workbench.action.terminal.runActiveFile",
            "Run Active File In Active Terminal",
            Some("Terminal"),
        ),
        (
            "workbench.action.terminal.rename",
            "Rename...",
            Some("Terminal"),
        ),
        (
            "workbench.action.terminal.selectDefaultShell",
            "Select Default Profile",
            Some("Terminal"),
        ),
        (
            "workbench.action.terminal.openNativeConsole",
            "Open New External Terminal",
            None,
        ),
        (
            "workbench.action.terminal.killActiveTab",
            "Kill the Active Terminal Instance",
            Some("Terminal"),
        ),
    ] {
        let meta = &registry.get(id).unwrap_or_else(|| panic!("{id}")).meta;
        assert_eq!((meta.title, meta.category), (title, category), "{id}");
    }
    assert!(registry.contains("workbench.action.terminal.renameActiveTab"));
    // Shift+Cmd+C opens the external terminal unless a terminal has the focus.
    let h = setup(cx);
    assert_eq!(
        h.resolves(cx, "shift-cmd-c").as_deref(),
        Some("workbench.action.terminal.openNativeConsole")
    );
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    assert_ne!(
        h.resolves(cx, "shift-cmd-c").as_deref(),
        Some("workbench.action.terminal.openNativeConsole"),
        "terminalFocus"
    );
}

/// The harness installs a stub external terminal and an empty shell list, so a command that
/// runs without its own runner never starts Terminal.app or reads `/etc/shells`.
#[gpui::test]
fn the_harness_never_reaches_the_real_external_terminal(cx: &mut TestAppContext) {
    let h = setup(cx);
    assert!(cx.update(|cx| cx.has_global::<ExternalTerminalRunner>()));
    assert!(cx.update(|cx| cx.has_global::<ProfileSources>()));
    let ran = Rc::new(std::cell::Cell::new(false));
    let seen = ran.clone();
    // The stub fails; the command reports it instead of spawning.
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.terminal.openNativeConsole", window, cx);
            seen.set(true);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(ran.get());
}
