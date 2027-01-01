//! The Source Control input (T23b): a simple-widget code editor on the commit message, with
//! its growth, fonts, placeholder, history, Escape, validation, quick fixes, read-only state
//! while a commit runs, and its routing (it is not a document). Real repositories.
use crate::support;

use gpui::{Focusable, TestAppContext, VisualTestContext, WindowHandle, px, size};
use nv_shell::{Workbench, scm_input::SetReason};
use std::{
    path::Path,
    time::{Duration, Instant},
};
use support::{
    Harness,
    git::{changed_repo, commit_all, git, init_repo, open_folder},
    setup,
};

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn until(cx: &mut TestAppContext, what: &str, mut done: impl FnMut(&mut TestAppContext) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn repaint(h: &Harness, cx: &mut TestAppContext) {
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
}

fn text(h: &Harness, cx: &mut TestAppContext) -> String {
    h.window
        .update(cx, |wb, _, cx| wb.scm_input_text(cx))
        .unwrap()
}

/// The input's caret (its primary selection's head).
fn caret(h: &Harness, cx: &mut TestAppContext) -> usize {
    h.window
        .update(cx, |wb, _, cx| {
            wb.scm_input()
                .unwrap()
                .read(cx)
                .editor()
                .selections()
                .primary()
                .head
        })
        .unwrap()
}

fn history(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, _| {
            wb.scm_input_history()
                .map(|h| h.nav.entries().map(str::to_string).collect())
                .unwrap_or_default()
        })
        .unwrap()
}

fn height(h: &Harness, cx: &mut TestAppContext) -> f32 {
    h.window
        .update(cx, |wb, _, cx| wb.scm_input_height(cx))
        .unwrap()
}

fn drawn_height(h: &Harness, cx: &mut TestAppContext, selector: &'static str) -> f32 {
    f32::from(h.bounds(cx, selector).expect(selector).size.height)
}

fn set_settings(h: &Harness, cx: &mut TestAppContext, json: &str) {
    h.window
        .update(cx, |wb, window, cx| {
            wb.settings.set_user(Some(json)).unwrap();
            wb.apply_settings(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn last_message(dir: &Path) -> String {
    git(dir, &["log", "-1", "--format=%B"])
        .trim_end()
        .to_string()
}

/// A repository with one commit and a change, the Source Control view shown and its input
/// focused (Ctrl+Shift+G).
fn repo(cx: &mut TestAppContext) -> Harness {
    let h = setup(cx);
    changed_repo(&h, cx);
    h
}

/// Type `message` and commit it with Cmd+Enter (a new change is staged first).
fn commit_typed(h: &Harness, cx: &mut TestAppContext, file: &str, message: &str) {
    h.file(file, message);
    git(&h.dir, &["add", file]);
    run(h, cx, "git.refresh");
    cx.simulate_input(h.any, message);
    cx.simulate_keystrokes(h.any, "cmd-enter");
    until(cx, "the commit", |_| last_message(&h.dir) == message);
    until(cx, "the input to take the template", |cx| {
        text(h, cx).is_empty()
    });
}

// ---- typing and committing ----

#[gpui::test]
fn enter_inserts_a_newline_and_cmd_enter_commits_the_whole_message(cx: &mut TestAppContext) {
    let h = repo(cx);
    cx.simulate_input(h.any, "subject");
    cx.simulate_keystrokes(h.any, "enter enter");
    cx.simulate_input(h.any, "body");
    assert_eq!(text(&h, cx), "subject\n\nbody");
    cx.simulate_keystrokes(h.any, "cmd-enter");
    until(cx, "the commit", |_| last_message(&h.dir) != "first");
    assert_eq!(last_message(&h.dir), "subject\n\nbody");
    assert_eq!(text(&h, cx), "");
}

#[gpui::test]
fn undo_last_commit_puts_the_multi_line_message_back_verbatim_and_recommit_keeps_it(
    cx: &mut TestAppContext,
) {
    let h = repo(cx);
    h.file("z.txt", "z\n");
    commit_all(&h.dir, "add z\n\nwith  two  spaces\nand a body");
    run(&h, cx, "git.refresh");
    run(&h, cx, "git.undoCommit");
    until(cx, "undone", |_| last_message(&h.dir) == "first");
    assert_eq!(text(&h, cx), "add z\n\nwith  two  spaces\nand a body");
    // The undone message is now history: the draft slot holds it.
    assert_eq!(
        history(&h, cx),
        ["", "add z\n\nwith  two  spaces\nand a body"]
    );
    run(&h, cx, "git.commit");
    until(cx, "recommitted", |_| last_message(&h.dir) != "first");
    assert_eq!(
        last_message(&h.dir),
        "add z\n\nwith  two  spaces\nand a body"
    );
    assert_eq!(text(&h, cx), "");
}

#[gpui::test]
fn a_commit_template_fills_the_input_after_a_commit(cx: &mut TestAppContext) {
    let h = repo(cx);
    h.file(".git/msg-template", "Template subject\n# a hint\n");
    git(&h.dir, &["config", "commit.template", ".git/msg-template"]);
    cx.simulate_input(h.any, "Add c");
    cx.simulate_keystrokes(h.any, "cmd-enter");
    until(cx, "the commit", |_| last_message(&h.dir) == "Add c");
    until(cx, "the template", |cx| text(&h, cx) == "Template subject");
    // The committed message is history; the template is the new draft.
    assert_eq!(history(&h, cx), ["Add c", "Template subject"]);
}

/// The `git config --get commit.template` runs the Git output channel logged.
fn template_config_runs(h: &Harness, cx: &mut TestAppContext) -> usize {
    config_runs_in(h.window, cx)
}

/// How many times `window`'s Git channel shows the template's `git config`.
fn config_runs_in(window: WindowHandle<Workbench>, cx: &mut TestAppContext) -> usize {
    window
        .update(cx, |wb, _, _| {
            let hub = wb.output_hub();
            let hub = hub.lock().unwrap();
            hub.get(&nv_output::ChannelId("git".into()))
                .map(|c| {
                    c.lines()
                        .filter(|l| l.text.contains("> git config --get commit.template"))
                        .count()
                })
                .unwrap_or_default()
        })
        .unwrap()
}

/// A repository with `commit.template` set (`.git/msg-template`), opened, the view shown.
fn templated_repo(cx: &mut TestAppContext) -> Harness {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_all(&h.dir, "first");
    h.file(".git/msg-template", "Template subject\n# a hint\n");
    git(&h.dir, &["config", "commit.template", ".git/msg-template"]);
    h.file("a.txt", "two\n");
    open_folder(&h, cx, &h.dir);
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
    h
}

#[gpui::test]
fn the_commit_template_is_in_the_empty_input_from_the_first_status(cx: &mut TestAppContext) {
    let h = templated_repo(cx);
    until(cx, "the template", |cx| text(&h, cx) == "Template subject");
    assert_eq!(history(&h, cx), [""], "the template is not history");
    // Emptied and the app started again: the template is back.
    cx.simulate_keystrokes(h.any, "cmd-a backspace");
    cx.update(nv_shell::session::save_all_windows);
    h.window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    let again = new_window(cx);
    let dir = h.dir.clone();
    again
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    again
        .update(cx, |wb, window, cx| wb.show_scm(window, cx))
        .unwrap();
    until(cx, "the template after a restart", |cx| {
        again.update(cx, |wb, _, cx| wb.scm_input_text(cx)).unwrap() == "Template subject"
    });
}

#[gpui::test]
fn a_stopped_merge_puts_its_message_in_the_input(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_all(&h.dir, "first");
    git(&h.dir, &["checkout", "-q", "-b", "topic"]);
    h.file("a.txt", "topic\n");
    commit_all(&h.dir, "topic change");
    git(&h.dir, &["checkout", "-q", "main"]);
    h.file("a.txt", "main\n");
    commit_all(&h.dir, "main change");
    open_folder(&h, cx, &h.dir);
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
    assert_eq!(text(&h, cx), "");
    let merged = std::process::Command::new("git")
        .args(["merge", "topic"])
        .current_dir(&h.dir)
        .output()
        .unwrap();
    assert!(!merged.status.success(), "the merge stops at the conflict");
    run(&h, cx, "git.refresh");
    until(cx, "the merge message", |cx| {
        text(&h, cx).starts_with("Merge branch 'topic'")
    });
    assert!(!text(&h, cx).contains('#'), "comments stripped");
}

/// Wait until `window`'s statuses and template reads have landed (bounded).
fn settle_template(window: WindowHandle<Workbench>, cx: &mut TestAppContext) {
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    until(cx, "the template read to land", |cx| {
        !window
            .update(cx, |wb, _, _| wb.scm_input_template_read_running_for_test())
            .unwrap()
    });
}

fn touch_template(h: &Harness, text: &str, secs: u64) {
    h.file(".git/msg-template", text);
    let f = std::fs::File::options()
        .write(true)
        .open(h.dir.join(".git/msg-template"))
        .unwrap();
    f.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(secs))
        .unwrap();
}

/// WB 16882687: the template the widget last saw (`h`) moves on with every status, a draft
/// or not; a new one goes in only when the box is empty or still shows the previous one.
#[gpui::test]
fn a_typed_draft_is_never_replaced_by_a_new_template(cx: &mut TestAppContext) {
    let h = templated_repo(cx);
    until(cx, "the template", |cx| text(&h, cx) == "Template subject");
    cx.simulate_keystrokes(h.any, "cmd-a");
    cx.simulate_input(h.any, "my draft");
    touch_template(&h, "New template\n", 1_000);
    let runs = template_config_runs(&h, cx);
    run(&h, cx, "git.refresh");
    settle_template(h.window, cx);
    assert_eq!(text(&h, cx), "my draft");
    assert_eq!(
        template_config_runs(&h, cx),
        runs + 1,
        "the changed template is read while the draft shows"
    );
    // Emptied: the template did not change since, so nothing comes in (F2-I1).
    cx.simulate_keystrokes(h.any, "cmd-a backspace");
    run(&h, cx, "git.refresh");
    settle_template(h.window, cx);
    assert_eq!(text(&h, cx), "", "the box stays empty");
}

/// F2-I1: a draft equal to the previous template is not a draft: the new template replaces it.
#[gpui::test]
fn a_draft_equal_to_the_template_takes_the_new_one(cx: &mut TestAppContext) {
    let h = templated_repo(cx);
    until(cx, "the template", |cx| text(&h, cx) == "Template subject");
    cx.simulate_keystrokes(h.any, "cmd-a");
    cx.simulate_input(h.any, "Template subject");
    touch_template(&h, "New template\n", 1_000);
    run(&h, cx, "git.refresh");
    until(cx, "the new template", |cx| text(&h, cx) == "New template");
}

/// F2-I1: after a restart the restored draft shows, and the first status records the
/// template; the draft deleted, the box stays empty (VS Code's autorun runs only when the
/// template changes).
#[gpui::test]
fn a_restored_draft_once_deleted_leaves_the_input_empty(cx: &mut TestAppContext) {
    let h = templated_repo(cx);
    until(cx, "the template", |cx| text(&h, cx) == "Template subject");
    cx.simulate_keystrokes(h.any, "cmd-a");
    cx.simulate_input(h.any, "wip");
    cx.update(nv_shell::session::save_all_windows);
    h.window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    let again = new_window(cx);
    let any: gpui::AnyWindowHandle = again.into();
    let runs = config_runs_in(again, cx);
    let dir = h.dir.clone();
    again
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    until(cx, "the repository", |cx| {
        again
            .update(cx, |wb, _, _| wb.scm.repository().is_some())
            .unwrap()
    });
    cx.simulate_keystrokes(any, "ctrl-shift-g");
    let text_of =
        |cx: &mut TestAppContext| again.update(cx, |wb, _, cx| wb.scm_input_text(cx)).unwrap();
    until(cx, "the restored draft", |cx| text_of(cx) == "wip");
    settle_template(again, cx);
    assert_eq!(text_of(cx), "wip", "the draft is kept");
    // F3-m2: the template was read (so the widget's `h` moved on), not skipped.
    assert!(
        config_runs_in(again, cx) > runs,
        "the restarted window read the template"
    );
    cx.simulate_keystrokes(any, "cmd-a backspace");
    assert_eq!(text_of(cx), "");
    again
        .update(cx, |wb, window, cx| {
            wb.run_command("git.refresh", window, cx)
        })
        .unwrap();
    settle_template(again, cx);
    assert_eq!(text_of(cx), "", "the box stays empty");
}

/// F2-m4: a template read started before a commit's cleanup does not land after it: the
/// cleanup's template is the input's, and a stale merge message must not come back.
#[gpui::test]
fn a_template_read_from_before_a_commit_does_not_land_after_it(cx: &mut TestAppContext) {
    let h = templated_repo(cx);
    until(cx, "the template", |cx| text(&h, cx) == "Template subject");
    h.window
        .update(cx, |wb, _, _| wb.hold_template_reads_for_test(true))
        .unwrap();
    h.file(".git/MERGE_MSG", "Merge stale\n");
    run(&h, cx, "git.refresh");
    until(cx, "the held read", |cx| {
        h.window
            .update(cx, |wb, _, _| wb.scm_input_template_read_running_for_test())
            .unwrap()
    });
    // The merge is committed: the cleanup puts the template in (here "").
    std::fs::remove_file(h.dir.join(".git/MERGE_MSG")).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            let generation = wb.scm_generation_for_test();
            wb.commit_cleanup_for_test(generation, Some(String::new()), window, cx);
        })
        .unwrap();
    assert_eq!(text(&h, cx), "");
    h.window
        .update(cx, |wb, _, _| wb.hold_template_reads_for_test(false))
        .unwrap();
    settle_template(h.window, cx);
    assert_eq!(
        text(&h, cx),
        "",
        "the read from before the commit is dropped"
    );
}

/// How many times the Git channel shows `git var` (VS Code never runs it).
fn git_var_lines(h: &Harness, cx: &mut TestAppContext) -> usize {
    h.window
        .update(cx, |wb, _, _| {
            let hub = wb.output_hub();
            let hub = hub.lock().unwrap();
            hub.get(&nv_output::ChannelId("git".into()))
                .map(|c| c.lines().filter(|l| l.text.contains("> git var")).count())
                .unwrap_or_default()
        })
        .unwrap()
}

/// F3-m1: the system config is asked for once per repository open, by the repository's
/// state: a first template read replaced before it lands does not ask again, and the
/// lookup is not in Output > Git.
#[gpui::test]
fn the_system_config_is_looked_up_once_per_open_and_not_logged(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_all(&h.dir, "first");
    h.file(".git/msg-template", "Template subject\n");
    git(&h.dir, &["config", "commit.template", ".git/msg-template"]);
    h.file("a.txt", "two\n");
    h.window
        .update(cx, |wb, _, _| wb.hold_template_reads_for_test(true))
        .unwrap();
    open_folder(&h, cx, &h.dir);
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    until(cx, "the first read, held", |cx| {
        h.window
            .update(cx, |wb, _, _| wb.scm_input_template_read_running_for_test())
            .unwrap()
    });
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    // A second status replaces the held read before it lands.
    h.file(".git/msg-template", "Template subject\n# changed\n");
    run(&h, cx, "git.refresh");
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    h.window
        .update(cx, |wb, _, _| wb.hold_template_reads_for_test(false))
        .unwrap();
    until(cx, "the template", |cx| text(&h, cx) == "Template subject");
    settle_template(h.window, cx);
    assert_eq!(git_var_lines(&h, cx), 0, "the lookup is not logged");
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.scm_system_config_lookups_for_test())
            .unwrap(),
        1,
        "asked once for the open, though the first read never landed"
    );
}

#[gpui::test]
fn an_unchanged_template_is_not_read_again(cx: &mut TestAppContext) {
    let h = templated_repo(cx);
    until(cx, "the template", |cx| text(&h, cx) == "Template subject");
    let runs = template_config_runs(&h, cx);
    assert!(runs >= 1, "read at the first status");
    for _ in 0..3 {
        run(&h, cx, "git.refresh");
        for _ in 0..10 {
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    assert_eq!(
        template_config_runs(&h, cx),
        runs,
        "three statuses, nothing changed: no git config"
    );
    assert_eq!(text(&h, cx), "Template subject");
}

#[gpui::test]
fn editor_commands_in_the_input_never_reach_the_active_document(cx: &mut TestAppContext) {
    let h = repo(cx);
    let file = h.dir.join("a.txt");
    h.open(cx, &file);
    cx.simulate_input(h.any, "doc edit");
    let doc_version = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.active_view().unwrap().read(cx).editor().version()
            })
            .unwrap()
    };
    let before = doc_version(&h, cx);
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
    cx.simulate_input(h.any, "msg");
    assert_eq!(text(&h, cx), "msg");
    cx.simulate_keystrokes(h.any, "cmd-z");
    assert_eq!(text(&h, cx), "", "the input's typing is undone");
    cx.simulate_keystrokes(h.any, "cmd-a");
    cx.simulate_input(h.any, "replaced");
    cx.simulate_keystrokes(h.any, "alt-left");
    assert_eq!(caret(&h, cx), 0, "a word move in the input");
    assert_eq!(doc_version(&h, cx), before, "the document is untouched");
    assert!(h.context_true(cx, "editorTextFocus"));
    assert!(h.context_true(cx, "scmRepository"));
}

/// Right-click the input and activate the menu row `label` with the keyboard.
fn input_menu(h: &Harness, cx: &mut TestAppContext, label: &str) {
    let b = h.bounds(cx, "scm-input").expect("the input is drawn");
    // Right of the text and left of the button that writes the message: a right click moves the caret there (the end of the line).
    let at = gpui::point(b.origin.x + b.size.width - px(40.), b.origin.y + px(10.));
    let vcx = &mut VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    vcx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    vcx.run_until_parked();
    // A frame with the menu open: the input's view has seen the focus leave.
    repaint(h, cx);
    let labels: Vec<String> = h
        .window
        .update(cx, |wb, _, cx| wb.context_menu_entries(cx))
        .unwrap()
        .expect("the input's menu opened")
        .iter()
        .filter_map(|e| match e {
            nv_widgets::context_menu::Entry::Item(i) if i.enabled => Some(i.label.to_string()),
            _ => None,
        })
        .collect();
    let n = labels
        .iter()
        .position(|l| l == label)
        .unwrap_or_else(|| panic!("no {label} in {labels:?}"));
    let keys = format!("{}enter", "down ".repeat(n + 1));
    cx.simulate_keystrokes(h.any, &keys);
    cx.run_until_parked();
}

/// F2-m6: the keys are resolved against the live focus. The input's menu took the focus
/// for a frame (its view's cached flag is false); it is dismissed, which gives the focus
/// back at once, and a key the shell resolves from the input's own context keys
/// (Cmd+.: `editorHasCodeActionsProvider && textInputFocus`) comes before the next frame.
#[gpui::test]
fn a_key_right_after_the_input_menu_closes_resolves_against_the_input(cx: &mut TestAppContext) {
    let h = repo(cx);
    set_settings(&h, cx, r#"{ "git.inputValidation": true }"#);
    cx.simulate_input(h.any, &"s".repeat(51));
    let b = h.bounds(cx, "scm-input").expect("the input is drawn");
    let at = gpui::point(b.origin.x + b.size.width - px(40.), b.origin.y + px(10.));
    let vcx = &mut VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    vcx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    vcx.run_until_parked();
    repaint(&h, cx);
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.context_menu_open())
            .unwrap()
    );
    // Dismissed and the key in the same update: no frame between them.
    cx.update(|cx| {
        h.any
            .update(cx, |root, window, cx| {
                let wb = root.downcast::<Workbench>().unwrap();
                wb.update(cx, |wb, cx| wb.dismiss_context_menu(window, cx));
                {
                    let w = wb.read(cx);
                    assert!(!w.context_menu_open());
                    assert!(w.scm_input_focused(window, cx), "the input has the focus");
                    assert!(
                        !w.scm_input().unwrap().read(cx).contains_focus(),
                        "the cached flag is stale"
                    );
                }
                window.dispatch_keystroke(gpui::Keystroke::parse("cmd-.").unwrap(), cx);
            })
            .unwrap()
    });
    cx.run_until_parked();
    let rows: Vec<String> = h
        .window
        .update(cx, |wb, _, cx| wb.context_menu_entries(cx))
        .unwrap()
        .expect("the quick fix menu opened")
        .iter()
        .filter_map(|e| match e {
            nv_widgets::context_menu::Entry::Item(i) => Some(i.label.to_string()),
            _ => None,
        })
        .collect();
    assert!(
        rows.iter().any(|r| r == "Hard wrap line"),
        "the input's quick fixes: {rows:?}"
    );
}

#[gpui::test]
fn the_input_menu_acts_on_the_input_never_on_the_document(cx: &mut TestAppContext) {
    let h = repo(cx);
    let file = h.dir.join("a.txt");
    h.open(cx, &file);
    cx.simulate_input(h.any, "doc ");
    let doc = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                let v = wb.active_view().unwrap().read(cx);
                (v.editor().version(), v.editor().text())
            })
            .unwrap()
    };
    let before = doc(&h, cx);
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
    cx.simulate_input(h.any, "msg");
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("CLIP".into()));
    input_menu(&h, cx, "Paste");
    assert_eq!(text(&h, cx), "msgCLIP", "Paste reaches the input");
    assert_eq!(doc(&h, cx), before, "the document is untouched by Paste");
    input_menu(&h, cx, "Undo");
    assert_eq!(text(&h, cx), "msg", "Undo undoes the input's paste");
    assert_eq!(doc(&h, cx), before, "the document is untouched by Undo");
    input_menu(&h, cx, "Select All");
    input_menu(&h, cx, "Cut");
    assert_eq!(text(&h, cx), "");
    assert_eq!(
        cx.read_from_clipboard().and_then(|i| i.text()).as_deref(),
        Some("msg"),
        "Cut takes only the input's text"
    );
    assert_eq!(doc(&h, cx), before);
}

/// The document's state a document-targeted command would change: its version, its
/// selections, the message shown in it, and the server requests of those commands.
type DocState = (
    u64,
    Vec<std::ops::Range<usize>>,
    Option<String>,
    Vec<String>,
);

fn doc_state(h: &Harness, cx: &mut TestAppContext) -> DocState {
    let (version, selections, message) = h
        .window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap().read(cx);
            let e = v.editor();
            let sel = e
                .selections()
                .ranges()
                .iter()
                .map(|r| r.anchor..r.head)
                .collect();
            (e.version(), sel, v.message().map(str::to_string))
        })
        .unwrap();
    let requests = support::fake::server_log(h, cx)
        .into_iter()
        .filter(|l| {
            ["selectionRange", "formatting", "codeAction", "hover"]
                .iter()
                .any(|m| l.contains(m))
        })
        .collect();
    (version, selections, message, requests)
}

/// A Rust document with problems open beside a repository, its server ready, and the focus
/// in the Source Control input (with text in it).
fn doc_and_input(cx: &mut TestAppContext) -> Harness {
    let h = support::fake::setup(cx, &["--log-requests", "textDocument/codeAction"]);
    init_repo(&h.dir);
    let file = h.file("a.rs", "warning x error\nfn a() {  \n    x;\t\n}\n");
    commit_all(&h.dir, "first");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &file);
    support::fake::ready(&h, cx);
    support::fake::until(cx, "diagnostics", |cx| {
        support::fake::counts(&h, cx).total() == 2
    });
    // The requests the document makes by itself (code actions for the lightbulb) are over.
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
    cx.simulate_input(h.any, "msg");
    assert!(
        h.context_true(cx, "editorTextFocus"),
        "the input has the focus"
    );
    h
}

/// `keys` in the input: the document, its server and its widgets are untouched.
fn untouched_by(h: &Harness, cx: &mut TestAppContext, keys: &str) {
    let before = doc_state(h, cx);
    cx.simulate_keystrokes(h.any, keys);
    // Long enough for a request to the in-process server and its reply.
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        doc_state(h, cx),
        before,
        "{keys}: the document is untouched"
    );
    let widgets = h
        .window
        .update(cx, |wb, _, _| {
            (
                wb.marker_widget().is_some(),
                wb.hover_widget().is_some(),
                wb.code_action_widget().is_some(),
            )
        })
        .unwrap();
    assert_eq!(
        widgets,
        (false, false, false),
        "{keys}: no widget in the document"
    );
    assert!(!cx.has_pending_prompt(), "{keys}: no prompt");
    assert_eq!(text(h, cx), "msg", "{keys}: the input keeps its text");
}

#[gpui::test]
fn problem_navigation_keys_in_the_input_leave_the_document(cx: &mut TestAppContext) {
    let h = doc_and_input(cx);
    for keys in ["f8", "shift-f8", "alt-f8"] {
        untouched_by(&h, cx, keys);
    }
}

#[gpui::test]
fn show_hover_in_the_input_leaves_the_document(cx: &mut TestAppContext) {
    let h = doc_and_input(cx);
    untouched_by(&h, cx, "cmd-k cmd-i");
}

#[gpui::test]
fn smart_select_in_the_input_leaves_the_document(cx: &mut TestAppContext) {
    let h = doc_and_input(cx);
    for keys in ["ctrl-shift-right", "ctrl-shift-left"] {
        untouched_by(&h, cx, keys);
    }
}

#[gpui::test]
fn format_in_the_input_leaves_the_document(cx: &mut TestAppContext) {
    let h = doc_and_input(cx);
    untouched_by(&h, cx, "shift-alt-f");
}

#[gpui::test]
fn refactor_in_the_input_leaves_the_document(cx: &mut TestAppContext) {
    let h = doc_and_input(cx);
    set_settings(&h, cx, r#"{ "git.inputValidation": true }"#);
    assert!(h.context_true(cx, "editorHasCodeActionsProvider"));
    untouched_by(&h, cx, "ctrl-shift-r");
}

// ---- size and appearance ----

#[gpui::test]
fn the_box_grows_one_line_per_line_from_24_to_204_px_then_scrolls(cx: &mut TestAppContext) {
    let h = repo(cx);
    repaint(&h, cx);
    assert_eq!(height(&h, cx), 24.);
    assert_eq!(drawn_height(&h, cx, "scm-input"), 26.);
    assert_eq!(drawn_height(&h, cx, "scm-input-row"), 34.);
    cx.simulate_input(h.any, "1");
    for n in 2..=10 {
        cx.simulate_keystrokes(h.any, "enter");
        cx.simulate_input(h.any, &n.to_string());
        repaint(&h, cx);
        let want = 20. * n as f32 + 4.;
        assert_eq!(height(&h, cx), want, "{n} lines");
        assert_eq!(drawn_height(&h, cx, "scm-input"), want + 2.);
        assert_eq!(drawn_height(&h, cx, "scm-input-row"), want + 10.);
    }
    let scroll = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.scm_input().unwrap().read(cx).scroll_position().0
            })
            .unwrap()
    };
    assert_eq!(scroll(&h, cx), 0., "all ten lines show");
    cx.simulate_keystrokes(h.any, "enter");
    cx.simulate_input(h.any, "11");
    repaint(&h, cx);
    assert_eq!(height(&h, cx), 204.);
    assert_eq!(drawn_height(&h, cx, "scm-input"), 206.);
    // The caret's line (the 11th) is visible: the content scrolled one row.
    let top = scroll(&h, cx);
    assert!((1.0..=1.0 + f32::EPSILON).contains(&top), "{top}");
}

#[gpui::test]
fn wrapped_rows_count_toward_growth(cx: &mut TestAppContext) {
    let h = repo(cx);
    cx.simulate_input(h.any, &"word ".repeat(5));
    repaint(&h, cx);
    assert_eq!(height(&h, cx), 24., "one row at the default width");
    // A narrow window wraps the subject: the box takes the rows.
    let vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_resize(size(px(420.), px(700.)));
    vcx.run_until_parked();
    h.window
        .update(cx, |wb, _, cx| {
            wb.set_part_sizes(
                nv_shell::part_sizes::PartSizes {
                    sidebar: 180.0,
                    aux: 200.0,
                    panel: 150.0,
                    panel_width: 300.0,
                },
                cx,
            )
        })
        .unwrap();
    repaint(&h, cx);
    repaint(&h, cx);
    let rows = h
        .window
        .update(cx, |wb, _, cx| {
            wb.scm_input().unwrap().read(cx).content_rows()
        })
        .unwrap();
    assert!(rows >= 2, "{rows} rows");
    assert_eq!(height(&h, cx), 20. * rows as f32 + 4.);
    assert_eq!(drawn_height(&h, cx, "scm-input"), 20. * rows as f32 + 6.);
}

#[gpui::test]
fn min_and_max_line_count_settings_clamp_1_to_50(cx: &mut TestAppContext) {
    let h = repo(cx);
    set_settings(&h, cx, r#"{ "scm.inputMinLineCount": 3 }"#);
    repaint(&h, cx);
    assert_eq!(height(&h, cx), 64.);
    cx.simulate_input(h.any, "1\n2\n3\n4\n5");
    set_settings(&h, cx, r#"{ "scm.inputMaxLineCount": 2 }"#);
    repaint(&h, cx);
    assert_eq!(height(&h, cx), 44.);
    set_settings(
        &h,
        cx,
        r#"{ "scm.inputMinLineCount": 0, "scm.inputMaxLineCount": 99 }"#,
    );
    repaint(&h, cx);
    assert_eq!(height(&h, cx), 104., "five lines; 0 is 1 and 99 is 50");
    cx.simulate_keystrokes(h.any, "cmd-a backspace");
    repaint(&h, cx);
    assert_eq!(height(&h, cx), 24.);
    set_settings(
        &h,
        cx,
        r#"{ "scm.inputMinLineCount": "x", "scm.inputMaxLineCount": "y" }"#,
    );
    cx.simulate_input(h.any, &"\n".repeat(20));
    repaint(&h, cx);
    assert_eq!(height(&h, cx), 204., "non-numbers: 1 and 10");
}

/// F1-M6: a setting the input does not use leaves its style alone (no restyle, so no
/// shaped line is thrown away); one it uses restyles it.
#[gpui::test]
fn an_unrelated_setting_does_not_restyle_the_input(cx: &mut TestAppContext) {
    let h = repo(cx);
    let sets = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.scm_input_style_sets_for_test())
            .unwrap()
    };
    let before = sets(cx);
    set_settings(&h, cx, r#"{ "workbench.tree.indent": 12 }"#);
    assert_eq!(sets(cx), before, "an unrelated setting");
    set_settings(&h, cx, r#"{ "scm.inputFontSize": 15 }"#);
    assert_eq!(sets(cx), before + 1, "the input's font size");
}

#[gpui::test]
fn input_font_settings(cx: &mut TestAppContext) {
    let h = repo(cx);
    let style = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                let s = wb.scm_input().unwrap().read(cx).style().clone();
                (
                    s.font_family.to_string(),
                    f32::from(s.font_size),
                    f32::from(s.line_height),
                )
            })
            .unwrap()
    };
    assert_eq!(style(&h, cx), (".SystemUIFont".to_string(), 13., 20.));
    set_settings(
        &h,
        cx,
        r#"{ "scm.inputFontFamily": " Editor ", "editor.fontFamily": "Menlo, monospace", "scm.inputFontSize": 15 }"#,
    );
    // `editor.fontFamily` resolved as the editor does: Menlo (first, or the fallback).
    assert_eq!(style(&h, cx), ("Menlo".to_string(), 15., 23.));
    repaint(&h, cx);
    assert_eq!(height(&h, cx), 27., "a live change lays the box out again");
    set_settings(
        &h,
        cx,
        r#"{ "scm.inputFontFamily": "'Not A Font', Other" }"#,
    );
    assert_eq!(style(&h, cx).0, "Not A Font", "a custom family as written");
}

#[gpui::test]
fn placeholder_follows_branch_detached_and_no_head(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    open_folder(&h, cx, &h.dir);
    run(&h, cx, "workbench.view.scm");
    let placeholder = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| wb.scm_placeholder(cx))
            .unwrap()
    };
    // An unborn branch is a HEAD with a name (the extension's `getHEADFS` reads
    // `ref: refs/heads/main`), so the empty repository's placeholder names it too.
    assert_eq!(
        placeholder(&h, cx),
        "Message (\u{2318}Enter to commit on \"main\")"
    );
    repaint(&h, cx);
    assert!(
        h.bounds(cx, "scm-input-placeholder").is_some(),
        "drawn while empty"
    );
    h.window
        .update(cx, |wb, window, cx| {
            let f = wb.scm_input().unwrap().focus_handle(cx);
            window.focus(&f, cx);
        })
        .unwrap();
    cx.simulate_input(h.any, "x");
    repaint(&h, cx);
    assert!(
        h.bounds(cx, "scm-input-placeholder").is_none(),
        "hidden with text"
    );
    h.file("a.txt", "a\n");
    commit_all(&h.dir, "first");
    run(&h, cx, "git.refresh");
    assert_eq!(
        placeholder(&h, cx),
        "Message (\u{2318}Enter to commit on \"main\")"
    );
    git(&h.dir, &["checkout", "-q", "--detach"]);
    run(&h, cx, "git.refresh");
    let head = git(&h.dir, &["rev-parse", "HEAD"]);
    assert_eq!(
        placeholder(&h, cx),
        format!("Message (\u{2318}Enter to commit on \"{}\")", &head[..8])
    );
}

#[gpui::test]
fn placeholder_label_follows_a_rebound_accept_input(cx: &mut TestAppContext) {
    let h = repo(cx);
    let keys = tempfile::tempdir().unwrap();
    let path = keys.path().join("keybindings.json");
    std::fs::write(
        &path,
        r#"[{ "key": "ctrl+enter", "command": "scm.acceptInput", "when": "scmRepository" },
            { "key": "cmd+enter", "command": "-scm.acceptInput" }]"#,
    )
    .unwrap();
    cx.update(|cx| nv_shell::load_user_keybindings(cx, &path));
    cx.run_until_parked();
    let placeholder = h
        .window
        .update(cx, |wb, _, cx| wb.scm_placeholder(cx))
        .unwrap();
    assert_eq!(placeholder, "Message (\u{2303}Enter to commit on \"main\")");
}

// ---- history ----

#[gpui::test]
fn up_at_first_position_shows_the_previous_commit_message_caret_at_start(cx: &mut TestAppContext) {
    let h = repo(cx);
    commit_typed(&h, cx, "one.txt", "one");
    commit_typed(&h, cx, "two.txt", "two\nbody");
    assert_eq!(history(&h, cx), ["one", "two\nbody", ""]);
    cx.simulate_keystrokes(h.any, "up");
    assert_eq!(text(&h, cx), "two\nbody");
    assert_eq!(
        caret(&h, cx),
        0,
        "the previous value puts the caret at the start"
    );
    cx.simulate_keystrokes(h.any, "up");
    assert_eq!(text(&h, cx), "one");
    cx.simulate_keystrokes(h.any, "down");
    assert_eq!(
        text(&h, cx),
        "one",
        "not at the last position: the caret moves"
    );
    assert_eq!(caret(&h, cx), 3);
    cx.simulate_keystrokes(h.any, "down");
    assert_eq!(text(&h, cx), "two\nbody");
    assert_eq!(
        caret(&h, cx),
        "two\nbody".len(),
        "the next value: caret at the end"
    );
    // Up elsewhere moves the caret, as in the editor.
    cx.simulate_keystrokes(h.any, "up");
    assert_eq!(text(&h, cx), "two\nbody");
    assert_eq!(caret(&h, cx), 3);
    // Alt+Up and Alt+Down work from anywhere.
    cx.simulate_keystrokes(h.any, "alt-up");
    assert_eq!(text(&h, cx), "one");
    cx.simulate_keystrokes(h.any, "right alt-down");
    assert_eq!(text(&h, cx), "two\nbody");
    cx.simulate_keystrokes(h.any, "alt-down");
    assert_eq!(text(&h, cx), "", "back to the draft");
}

#[gpui::test]
fn typing_never_adds_history_and_a_commit_adds_the_committed_message(cx: &mut TestAppContext) {
    let h = repo(cx);
    assert_eq!(history(&h, cx), [""]);
    cx.simulate_input(h.any, "typed but not sent");
    cx.simulate_keystrokes(h.any, "cmd-a backspace");
    cx.simulate_input(h.any, "Add c");
    assert_eq!(history(&h, cx), [""], "typing is transient");
    cx.simulate_keystrokes(h.any, "cmd-enter");
    until(cx, "the commit", |_| last_message(&h.dir) == "Add c");
    until(cx, "the history", |cx| history(&h, cx) == ["Add c", ""]);
    // The same message again is kept once, at the end.
    commit_typed(&h, cx, "x.txt", "other");
    commit_typed(&h, cx, "y.txt", "Add c");
    assert_eq!(history(&h, cx), ["other", "Add c", ""]);
}

fn stored_history(folder: &Path, cx: &mut TestAppContext) -> Option<String> {
    cx.update(|cx| {
        nv_shell::folder::storage(cx)
            .and_then(|s| s.view_state(Some(folder), "scm.history"))
            .map(str::to_string)
    })
}

fn new_window(cx: &mut TestAppContext) -> WindowHandle<Workbench> {
    let window = cx.add_window(Workbench::new);
    window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    window
}

#[gpui::test]
fn an_unsent_draft_survives_restart(cx: &mut TestAppContext) {
    let h = repo(cx);
    // A repository whose history is only [""] is not written.
    cx.update(nv_shell::session::save_all_windows);
    assert_eq!(stored_history(&h.dir, cx), None);
    commit_typed(&h, cx, "one.txt", "one");
    cx.simulate_input(h.any, "a draft\nof two lines");
    assert_eq!(
        stored_history(&h.dir, cx),
        None,
        "nothing is written per keystroke or commit"
    );
    cx.update(nv_shell::session::save_all_windows);
    let uri = nv_lsp::path_to_uri(&h.dir).as_str().to_string();
    let stored: serde_json::Value =
        serde_json::from_str(&stored_history(&h.dir, cx).expect("written at state save")).unwrap();
    assert_eq!(
        stored,
        serde_json::json!([["Git", uri, ["one", "a draft\nof two lines"]]])
    );
    // The window closes and another opens the folder (the app started again): the draft,
    // then the history.
    h.window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    let again = new_window(cx);
    let dir = h.dir.clone();
    again
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    until(cx, "the repository", |cx| {
        again
            .update(cx, |wb, _, _| wb.scm.repository().is_some())
            .unwrap()
    });
    again
        .update(cx, |wb, window, cx| wb.show_scm(window, cx))
        .unwrap();
    cx.run_until_parked();
    let text_of =
        |cx: &mut TestAppContext| again.update(cx, |wb, _, cx| wb.scm_input_text(cx)).unwrap();
    assert_eq!(text_of(cx), "a draft\nof two lines");
    again
        .update(cx, |wb, _, cx| wb.scm_input_show_previous(cx))
        .unwrap();
    assert_eq!(text_of(cx), "one");
}

#[gpui::test]
fn first_and_last_position_keys_use_view_rows(cx: &mut TestAppContext) {
    let h = repo(cx);
    assert!(
        h.context_true(cx, "scmInputIsInFirstPosition"),
        "an empty box: first"
    );
    assert!(h.context_true(cx, "scmInputIsInLastPosition"), "and last");
    cx.simulate_input(h.any, &"word ".repeat(60));
    repaint(&h, cx);
    assert!(!h.context_true(cx, "scmInputIsInFirstPosition"));
    assert!(h.context_true(cx, "scmInputIsInLastPosition"));
    // The start of the first line's wrapped continuation row is not the first position.
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.scm_input().unwrap().clone();
            view.update(cx, |v, cx| {
                let e = v.editor();
                assert!(e.display_row_count() > 1, "the line wraps");
                let second = e.display_map().row_range(&e.rope(), 1).start;
                v.update_editor(cx, |ed| {
                    ed.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(
                        second,
                    )))
                });
            });
        })
        .unwrap();
    assert!(!h.context_true(cx, "scmInputIsInFirstPosition"));
    assert!(!h.context_true(cx, "scmInputIsInLastPosition"));
    cx.simulate_keystrokes(h.any, "cmd-up");
    assert!(h.context_true(cx, "scmInputIsInFirstPosition"));
    assert!(!h.context_true(cx, "scmInputIsInLastPosition"));
}

// ---- Escape ----

#[gpui::test]
fn escape_clears_the_input_without_touching_history(cx: &mut TestAppContext) {
    let h = repo(cx);
    commit_typed(&h, cx, "one.txt", "one");
    cx.simulate_input(h.any, "draft");
    cx.simulate_keystrokes(h.any, "escape");
    assert_eq!(text(&h, cx), "");
    assert_eq!(history(&h, cx), ["one", ""], "a transient value");
    cx.simulate_keystrokes(h.any, "cmd-z");
    assert_eq!(text(&h, cx), "draft", "one undoable edit");
    // With a selection, Escape only cancels it.
    cx.simulate_keystrokes(h.any, "cmd-a escape");
    assert_eq!(text(&h, cx), "draft");
    cx.simulate_keystrokes(h.any, "escape");
    assert_eq!(text(&h, cx), "");
}

// ---- validation ----

#[gpui::test]
fn git_input_validation_is_off_by_default(cx: &mut TestAppContext) {
    let h = repo(cx);
    cx.simulate_input(h.any, &"s".repeat(90));
    let (diagnostics, squiggles) = h
        .window
        .update(cx, |wb, _, cx| {
            (
                wb.scm_input_diagnostics().len(),
                wb.scm_input()
                    .unwrap()
                    .read(cx)
                    .editor()
                    .diagnostics()
                    .len(),
            )
        })
        .unwrap();
    let provider = h.context_true(cx, "editorHasCodeActionsProvider");
    assert_eq!((diagnostics, squiggles, provider), (0, 0, false));
}

fn messages(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, _| {
            wb.scm_input_diagnostics()
                .iter()
                .map(|d| d.message.clone())
                .collect()
        })
        .unwrap()
}

#[gpui::test]
fn git_input_validation_warns_per_line(cx: &mut TestAppContext) {
    let h = repo(cx);
    set_settings(&h, cx, r#"{ "git.inputValidation": true }"#);
    cx.simulate_input(h.any, &"s".repeat(51));
    assert_eq!(messages(&h, cx), ["1 character over 50 in current line"]);
    cx.simulate_keystrokes(h.any, "enter enter");
    cx.simulate_input(h.any, &"b".repeat(80));
    assert_eq!(
        messages(&h, cx),
        [
            "1 character over 50 in current line",
            "8 characters over 72 in current line"
        ]
    );
    let squiggles = h
        .window
        .update(cx, |wb, _, cx| {
            let e = wb
                .scm_input()
                .unwrap()
                .read(cx)
                .editor()
                .diagnostics()
                .to_vec();
            e.iter()
                .map(|d| d.squiggle == Some(nv_editor::Squiggle::Warning))
                .collect::<Vec<_>>()
        })
        .unwrap();
    assert_eq!(squiggles, [true, true], "warning squiggles");
    assert!(h.context_true(cx, "editorHasCodeActionsProvider"));
    // A null subject length takes the line length.
    set_settings(
        &h,
        cx,
        r#"{ "git.inputValidation": true, "git.inputValidationSubjectLength": null }"#,
    );
    assert_eq!(messages(&h, cx), ["8 characters over 72 in current line"]);
    cx.simulate_keystrokes(h.any, "cmd-a");
    cx.simulate_input(h.any, "   \n  ");
    assert_eq!(
        messages(&h, cx),
        ["Current commit message only contains whitespace characters"]
    );
    cx.simulate_keystrokes(h.any, "cmd-a backspace");
    assert!(messages(&h, cx).is_empty(), "\"\" has none");
    // Off again: nothing.
    cx.simulate_input(h.any, &"s".repeat(60));
    set_settings(&h, cx, "{}");
    assert!(messages(&h, cx).is_empty());
}

#[gpui::test]
fn hard_wrap_line_and_hard_wrap_all_lines_quick_fixes(cx: &mut TestAppContext) {
    let h = repo(cx);
    set_settings(
        &h,
        cx,
        r#"{ "git.inputValidation": true, "git.inputValidationLength": 10, "git.inputValidationSubjectLength": 10 }"#,
    );
    cx.simulate_input(h.any, "aaaa bbbb cccc\nok\ndddd eeee ffff");
    cx.simulate_keystrokes(h.any, "cmd-up");
    cx.simulate_keystrokes(h.any, "cmd-.");
    let rows = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.context_menu_entries(cx)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|e| match e {
                        nv_widgets::context_menu::Entry::Item(i) => Some(i.label.to_string()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap()
    };
    assert_eq!(
        rows(&h, cx),
        [
            "4 characters over 10 in current line",
            "Hard wrap line",
            "Hard wrap all lines"
        ]
    );
    cx.simulate_keystrokes(h.any, "down down enter");
    assert_eq!(text(&h, cx), "aaaa bbbb\ncccc\nok\ndddd eeee\nffff");
    cx.simulate_keystrokes(h.any, "cmd-z");
    assert_eq!(
        text(&h, cx),
        "aaaa bbbb cccc\nok\ndddd eeee ffff",
        "one undo step"
    );
    cx.simulate_keystrokes(h.any, "cmd-.");
    cx.simulate_keystrokes(h.any, "down enter");
    assert_eq!(text(&h, cx), "aaaa bbbb\ncccc\nok\ndddd eeee ffff");
}

/// Where the input's `offset` is on screen: just right of its x, mid-line.
fn input_point(h: &Harness, cx: &mut TestAppContext, offset: usize) -> gpui::Point<gpui::Pixels> {
    repaint(h, cx);
    h.window
        .update(cx, |wb, _, cx| {
            let v = wb.scm_input().unwrap().read(cx);
            let origin = v.last_bounds().unwrap().origin;
            let l = v.line_box(offset).unwrap();
            origin + gpui::point(px(l.x + 2.0), px((l.top + l.bottom) / 2.0))
        })
        .unwrap()
}

fn mouse_to(h: &Harness, cx: &mut TestAppContext, at: gpui::Point<gpui::Pixels>) {
    let vcx = &mut VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_move(at, None, gpui::Modifiers::none());
    vcx.run_until_parked();
}

fn input_hover(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    h.window
        .update(cx, |wb, _, _| wb.scm_input_hover().map(str::to_string))
        .unwrap()
}

/// A 51-character subject with validation on, and its hover shown with Show Hover.
fn input_hover_shown(cx: &mut TestAppContext) -> Harness {
    let h = repo(cx);
    set_settings(&h, cx, r#"{ "git.inputValidation": true }"#);
    cx.simulate_input(h.any, &"s".repeat(51));
    cx.simulate_keystrokes(h.any, "cmd-k cmd-i");
    assert_eq!(
        input_hover(&h, cx).as_deref(),
        Some("1 character over 50 in current line")
    );
    h
}

// F2-m3: a hover goes with what it was about.

/// The repository's input is swapped for another's (here: the repository goes) while the
/// hover shows over a restored, unedited draft: a fresh editor has the same version as the
/// draft's, so an edit check alone would keep the hover.
#[gpui::test]
fn the_hover_goes_when_the_repositorys_input_is_swapped(cx: &mut TestAppContext) {
    let h = repo(cx);
    cx.simulate_input(h.any, &"s".repeat(51));
    cx.update(nv_shell::session::save_all_windows);
    h.window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    let again = new_window(cx);
    let any: gpui::AnyWindowHandle = again.into();
    let dir = h.dir.clone();
    again
        .update(cx, |wb, window, cx| {
            wb.settings
                .set_user(Some(r#"{ "git.inputValidation": true }"#))
                .unwrap();
            wb.apply_settings(window, cx);
            wb.open_folder(dir, window, cx)
        })
        .unwrap();
    until(cx, "the repository", |cx| {
        again
            .update(cx, |wb, _, _| wb.scm.repository().is_some())
            .unwrap()
    });
    cx.simulate_keystrokes(any, "ctrl-shift-g");
    let hover = |cx: &mut TestAppContext| {
        again
            .update(cx, |wb, _, _| wb.scm_input_hover().map(str::to_string))
            .unwrap()
    };
    until(cx, "the restored draft", |cx| {
        again.update(cx, |wb, _, cx| wb.scm_input_text(cx)).unwrap() == "s".repeat(51)
    });
    // The caret to the end (no edit), where the problem is.
    cx.simulate_keystrokes(any, "cmd-down cmd-k cmd-i");
    assert_eq!(
        hover(cx).as_deref(),
        Some("1 character over 50 in current line")
    );
    let away = h.dir.join(".git-away");
    std::fs::rename(h.dir.join(".git"), &away).unwrap();
    again
        .update(cx, |wb, window, cx| {
            wb.run_command("git.refresh", window, cx)
        })
        .unwrap();
    until(cx, "the repository to go", |cx| {
        again
            .update(cx, |wb, _, _| wb.scm.repository().is_none())
            .unwrap()
    });
    assert_eq!(hover(cx), None);
}

#[gpui::test]
fn the_hover_goes_when_validation_turns_off(cx: &mut TestAppContext) {
    let h = input_hover_shown(cx);
    set_settings(&h, cx, r#"{ "git.inputValidation": false }"#);
    assert_eq!(input_hover(&h, cx), None);
}

#[gpui::test]
fn the_hover_goes_when_its_problem_does(cx: &mut TestAppContext) {
    let h = input_hover_shown(cx);
    set_settings(
        &h,
        cx,
        r#"{ "git.inputValidation": true, "git.inputValidationSubjectLength": 60 }"#,
    );
    assert_eq!(input_hover(&h, cx), None, "51 characters are fine now");
}

#[gpui::test]
fn a_keyboard_hover_goes_when_the_caret_moves(cx: &mut TestAppContext) {
    let h = input_hover_shown(cx);
    cx.simulate_keystrokes(h.any, "left");
    assert_eq!(input_hover(&h, cx), None);
}

#[gpui::test]
fn hovering_a_validation_squiggle_shows_its_message(cx: &mut TestAppContext) {
    let h = repo(cx);
    set_settings(&h, cx, r#"{ "git.inputValidation": true }"#);
    cx.simulate_input(h.any, &"s".repeat(51));
    let at = input_point(&h, cx, 10);
    mouse_to(&h, cx, at);
    assert_eq!(input_hover(&h, cx), None, "not before the hover delay");
    cx.executor().advance_clock(Duration::from_millis(350));
    cx.run_until_parked();
    assert_eq!(
        input_hover(&h, cx).as_deref(),
        Some("1 character over 50 in current line")
    );
    repaint(&h, cx);
    assert!(h.bounds(cx, "scm-input-hover").is_some(), "drawn");
    // Off the text: it goes.
    mouse_to(&h, cx, gpui::point(px(2.), px(2.)));
    cx.executor().advance_clock(Duration::from_millis(350));
    cx.run_until_parked();
    assert_eq!(input_hover(&h, cx), None);
    // Show Hover at the caret shows it at once.
    cx.simulate_keystrokes(h.any, "cmd-k cmd-i");
    assert_eq!(
        input_hover(&h, cx).as_deref(),
        Some("1 character over 50 in current line")
    );
    // Typing hides it.
    cx.simulate_input(h.any, "s");
    assert_eq!(input_hover(&h, cx), None);
}

#[gpui::test]
fn the_quick_fix_menu_leads_with_the_problem(cx: &mut TestAppContext) {
    let h = repo(cx);
    set_settings(&h, cx, r#"{ "git.inputValidation": true }"#);
    cx.simulate_input(h.any, &"s".repeat(51));
    cx.simulate_keystrokes(h.any, "cmd-.");
    let rows: Vec<(String, bool)> = h
        .window
        .update(cx, |wb, _, cx| {
            wb.context_menu_entries(cx)
                .unwrap_or_default()
                .iter()
                .filter_map(|e| match e {
                    nv_widgets::context_menu::Entry::Item(i) => {
                        Some((i.label.to_string(), i.enabled))
                    }
                    _ => None,
                })
                .collect()
        })
        .unwrap();
    assert_eq!(
        rows,
        [
            ("1 character over 50 in current line".to_string(), false),
            ("Hard wrap line".to_string(), true)
        ]
    );
}

/// A rebase stopped at a conflict on `topic`'s commit "topic change".
fn stopped_rebase(h: &Harness, cx: &mut TestAppContext) {
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_all(&h.dir, "first");
    git(&h.dir, &["checkout", "-q", "-b", "topic"]);
    h.file("a.txt", "topic\n");
    commit_all(&h.dir, "topic change\n\nwith a body");
    git(&h.dir, &["checkout", "-q", "main"]);
    h.file("a.txt", "main\n");
    commit_all(&h.dir, "main change");
    git(&h.dir, &["checkout", "-q", "topic"]);
    let status = std::process::Command::new("git")
        .args(["-c", "core.editor=true", "rebase", "main"])
        .current_dir(&h.dir)
        .output()
        .unwrap()
        .status;
    assert!(!status.success(), "the rebase stops at the conflict");
    open_folder(h, cx, &h.dir);
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
}

#[gpui::test]
fn rebase_in_progress_shows_the_warning_while_focused(cx: &mut TestAppContext) {
    let h = setup(cx);
    stopped_rebase(&h, cx);
    assert_eq!(
        text(&h, cx),
        "topic change\n\nwith a body",
        "the rebase commit's message"
    );
    let validation = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.scm_input_validation())
            .unwrap()
    };
    cx.simulate_keystrokes(h.any, "cmd-down");
    cx.simulate_input(h.any, "!");
    cx.executor().advance_clock(Duration::from_millis(150));
    cx.run_until_parked();
    assert_eq!(validation(&h, cx), (None, false), "debounced 200 ms");
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    let (message, shown) = validation(&h, cx);
    assert_eq!(
        message,
        Some(
            "It's not possible to change the commit message in the middle of a rebase. Please complete the rebase operation and use interactive rebase instead."
        )
    );
    assert!(shown);
    assert!(h.context_true(cx, "scmInputHasValidationMessage"));
    repaint(&h, cx);
    assert!(h.bounds(cx, "scm-input-validation").is_some());
    // Escape hides it and leaves the text.
    cx.simulate_keystrokes(h.any, "escape");
    assert!(!validation(&h, cx).1);
    assert_eq!(text(&h, cx), "topic change\n\nwith a body!");
    // Typing brings it back; the focus leaving hides it.
    cx.simulate_input(h.any, "?");
    cx.executor().advance_clock(Duration::from_millis(250));
    cx.run_until_parked();
    assert!(validation(&h, cx).1);
    h.window
        .update(cx, |wb, window, cx| {
            let row = wb.scm_rows().into_iter().next().expect("a row");
            wb.click_scm_row(row, false, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!validation(&h, cx).1, "hidden on blur");
    assert!(!h.context_true(cx, "scmInputHasValidationMessage"));
    repaint(&h, cx);
    assert!(h.bounds(cx, "scm-input-validation").is_none());
    // The rebase's own message has no warning.
    h.window
        .update(cx, |wb, window, cx| {
            let f = wb.scm_input().unwrap().focus_handle(cx);
            window.focus(&f, cx);
            wb.scm_input_set_value("topic change\n\nwith a body", true, SetReason::Other, cx);
        })
        .unwrap();
    cx.executor().advance_clock(Duration::from_millis(250));
    cx.run_until_parked();
    assert_eq!(validation(&h, cx), (None, false));
    // The rebase ends: the input empties.
    git(&h.dir, &["rebase", "--abort"]);
    run(&h, cx, "git.refresh");
    assert_eq!(text(&h, cx), "");
}

// ---- state, RAM and visibility ----

#[gpui::test]
fn the_input_is_read_only_while_a_commit_runs(cx: &mut TestAppContext) {
    use nv_shell::scm_sync::LocalOp;
    let h = repo(cx);
    cx.simulate_input(h.any, "msg");
    h.window
        .update(cx, |wb, _, cx| {
            wb.hold_local_op_for_test(Some(LocalOp::Commit), cx)
        })
        .unwrap();
    cx.simulate_input(h.any, " more");
    assert_eq!(text(&h, cx), "msg");
    assert!(h.context_true(cx, "editorReadonly"));
    // Another kind of operation leaves it editable.
    h.window
        .update(cx, |wb, _, cx| {
            wb.hold_local_op_for_test(Some(LocalOp::History), cx)
        })
        .unwrap();
    cx.simulate_input(h.any, "!");
    assert_eq!(text(&h, cx), "msg!");
    h.window
        .update(cx, |wb, _, cx| wb.hold_local_op_for_test(None, cx))
        .unwrap();
    assert!(!h.context_true(cx, "editorReadonly"));
}

/// F1-M5: a Commit waiting behind another operation has its message: the input is read-only
/// until it ran, so what is typed meanwhile cannot become the message history records.
#[gpui::test]
fn the_input_is_read_only_while_a_commit_waits_its_turn(cx: &mut TestAppContext) {
    let h = repo(cx);
    h.window
        .update(cx, |wb, _, cx| {
            wb.hold_local_op_for_test(Some(nv_shell::scm_sync::LocalOp::Checkout), cx)
        })
        .unwrap();
    cx.simulate_input(h.any, "msg");
    cx.simulate_keystrokes(h.any, "cmd-enter");
    assert_eq!(
        h.window.update(cx, |wb, _, _| wb.queued_git_ops()).unwrap(),
        1,
        "the commit waits for the checkout"
    );
    cx.simulate_input(h.any, " more");
    assert_eq!(text(&h, cx), "msg", "typing does nothing while it waits");
    assert!(h.context_true(cx, "editorReadonly"));
    h.window
        .update(cx, |wb, window, cx| {
            wb.release_local_op_for_test(window, cx)
        })
        .unwrap();
    until(cx, "the commit", |_| last_message(&h.dir) == "msg");
    until(cx, "the input to empty", |cx| text(&h, cx).is_empty());
    assert_eq!(
        history(&h, cx),
        ["msg", ""],
        "the committed message is history"
    );
    assert!(!h.context_true(cx, "editorReadonly"));
}

#[gpui::test]
fn the_input_is_not_a_document(cx: &mut TestAppContext) {
    let h = support::fake::setup(cx, &[]);
    init_repo(&h.dir);
    let file = h.file("main.rs", "fn main() {}\n");
    commit_all(&h.dir, "first");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &file);
    support::fake::ready(&h, cx);
    let opens = |h: &Harness, cx: &mut TestAppContext| {
        support::fake::server_log(h, cx)
            .iter()
            .filter(|l| l.contains("didOpen"))
            .count()
    };
    let (docs, opened) = (h.tabs(cx), opens(&h, cx));
    let documents = h.window.update(cx, |wb, _, _| wb.documents.len()).unwrap();
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
    let open = support::fake::server_open_documents(&h, cx);
    assert_eq!(open, [nv_lsp::path_to_uri(&file).as_str().to_string()]);
    cx.simulate_input(h.any, "fn not_rust() {}\nmore");
    cx.run_until_parked();
    assert_eq!(text(&h, cx), "fn not_rust() {}\nmore");
    // Asked after the typing: anything the client sent for the input is in the answer.
    assert_eq!(
        support::fake::server_open_documents(&h, cx),
        open,
        "the server has only the file open"
    );
    assert_eq!(opens(&h, cx), opened, "no didOpen for the input");
    assert_eq!(h.tabs(cx), docs);
    h.window
        .update(cx, |wb, _, cx| {
            assert_eq!(
                wb.documents.len(),
                documents,
                "the documents map does not grow"
            );
            let input = wb.scm_input().unwrap().clone();
            input.update(cx, |view, cx| {
                let d = view.decorations();
                assert!(
                    d.marks.is_empty() && d.lines.is_empty() && d.text.is_empty(),
                    "no quick diff, blame or link decorations"
                );
                view.update_editor(cx, |ed| {
                    assert_eq!(ed.language().id, "plaintext");
                    assert!(ed.syntax().is_none(), "no syntax tree");
                    assert!(ed.zones().is_empty(), "no zones");
                });
            });
        })
        .unwrap();
}

#[gpui::test]
fn show_commit_input_off_hides_the_input(cx: &mut TestAppContext) {
    let h = repo(cx);
    repaint(&h, cx);
    assert!(h.bounds(cx, "scm-input").is_some());
    set_settings(&h, cx, r#"{ "git.showCommitInput": false }"#);
    repaint(&h, cx);
    assert!(h.bounds(cx, "scm-input").is_none());
    assert!(
        h.bounds(cx, "scm-commit-button").is_some(),
        "the button stays"
    );
}

#[gpui::test]
fn only_a_scminput_block_sets_word_wrap_and_rulers(cx: &mut TestAppContext) {
    let h = repo(cx);
    let display = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                let s = wb.scm_input().unwrap().read(cx).style().clone();
                (
                    s.word_wrap,
                    s.display
                        .rulers
                        .iter()
                        .map(|r| r.column)
                        .collect::<Vec<_>>(),
                )
            })
            .unwrap()
    };
    set_settings(
        &h,
        cx,
        r#"{ "editor.wordWrap": "off", "editor.rulers": [80] }"#,
    );
    assert_eq!(display(&h, cx), (nv_settings::WordWrap::On, vec![]));
    set_settings(
        &h,
        cx,
        r#"{ "editor.rulers": [80], "[scminput]": { "editor.rulers": [50, 72], "editor.wordWrap": "off" } }"#,
    );
    assert_eq!(display(&h, cx), (nv_settings::WordWrap::Off, vec![50, 72]));
}

#[gpui::test]
fn only_the_cursor_display_settings_reach_the_input(cx: &mut TestAppContext) {
    let h = repo(cx);
    set_settings(
        &h,
        cx,
        r#"{
            "editor.renderControlCharacters": false,
            "editor.wordWrapIndicator": true,
            "editor.selectedTextMatchMode": "caseSensitive",
            "editor.cursorStyle": "block",
            "editor.cursorWidth": 3
        }"#,
    );
    let display = h
        .window
        .update(cx, |wb, _, cx| {
            wb.scm_input().unwrap().read(cx).style().display.clone()
        })
        .unwrap();
    let default = nv_settings::DisplaySettings::default();
    assert_eq!(
        (
            display.render_control_characters,
            display.word_wrap_indicator,
            display.selected_text_match_mode
        ),
        (
            default.render_control_characters,
            default.word_wrap_indicator,
            default.selected_text_match_mode
        ),
        "the user's editor display settings stay out"
    );
    assert_eq!(
        (display.cursor_style, display.cursor_width),
        (nv_settings::CursorStyle::Block, 3),
        "the cursor settings (S-4) come in"
    );
}

/// The repository goes (its `.git` moved away) and comes back, as when it drops out of
/// status or trust is revoked and granted again.
fn lose_and_regain_the_repository(h: &Harness, cx: &mut TestAppContext) {
    let away = h.dir.join(".git-away");
    std::fs::rename(h.dir.join(".git"), &away).unwrap();
    run(h, cx, "git.refresh");
    until(cx, "the repository to go", |cx| {
        h.window
            .update(cx, |wb, _, _| wb.scm.repository().is_none())
            .unwrap()
    });
    assert_eq!(text(h, cx), "", "no repository, no text");
    std::fs::rename(&away, h.dir.join(".git")).unwrap();
    run(h, cx, "git.refresh");
    until(cx, "the repository to come back", |cx| {
        h.window
            .update(cx, |wb, _, _| wb.scm.repository().is_some())
            .unwrap()
    });
}

fn kept(h: &Harness, cx: &mut TestAppContext) -> usize {
    h.window
        .update(cx, |wb, _, _| wb.scm_input_kept_count())
        .unwrap()
}

#[gpui::test]
fn the_text_and_its_undo_survive_the_repository_going_and_coming_back(cx: &mut TestAppContext) {
    let h = setup(cx);
    stopped_rebase(&h, cx);
    assert_eq!(text(&h, cx), "topic change\n\nwith a body");
    cx.simulate_keystrokes(h.any, "cmd-down");
    cx.simulate_input(h.any, "!");
    lose_and_regain_the_repository(&h, cx);
    assert_eq!(
        text(&h, cx),
        "topic change\n\nwith a body!",
        "the typed text, not the rebase message again"
    );
    cx.simulate_keystrokes(h.any, "cmd-z");
    assert_eq!(text(&h, cx), "topic change\n\nwith a body", "its undo too");
    assert_eq!(kept(&h, cx), 0, "nothing is kept once it is back");
}

#[gpui::test]
fn an_edited_old_message_survives_the_repository_going_and_coming_back(cx: &mut TestAppContext) {
    let h = repo(cx);
    commit_typed(&h, cx, "one.txt", "one");
    cx.simulate_keystrokes(h.any, "up");
    assert_eq!(text(&h, cx), "one");
    cx.simulate_keystrokes(h.any, "cmd-down");
    cx.simulate_input(h.any, " edited");
    h.window
        .update(cx, |wb, _, _| assert!(wb.scm.repository().is_some()))
        .unwrap();
    let away = h.dir.join(".git-away");
    std::fs::rename(h.dir.join(".git"), &away).unwrap();
    run(&h, cx, "git.refresh");
    until(cx, "the repository to go", |cx| {
        h.window
            .update(cx, |wb, _, _| wb.scm.repository().is_none())
            .unwrap()
    });
    assert_eq!(kept(&h, cx), 1, "one repository's state is kept");
    std::fs::rename(&away, h.dir.join(".git")).unwrap();
    run(&h, cx, "git.refresh");
    until(cx, "the repository to come back", |cx| {
        h.window
            .update(cx, |wb, _, _| wb.scm.repository().is_some())
            .unwrap()
    });
    assert_eq!(text(&h, cx), "one edited");
}

#[gpui::test]
fn a_kept_input_state_goes_with_the_folder(cx: &mut TestAppContext) {
    let h = repo(cx);
    cx.simulate_input(h.any, "draft");
    let away = h.dir.join(".git-away");
    std::fs::rename(h.dir.join(".git"), &away).unwrap();
    run(&h, cx, "git.refresh");
    until(cx, "the repository to go", |cx| {
        h.window
            .update(cx, |wb, _, _| wb.scm.repository().is_none())
            .unwrap()
    });
    assert_eq!(kept(&h, cx), 1);
    let other = h.dir.join("other");
    std::fs::create_dir(&other).unwrap();
    init_repo(&other);
    std::fs::write(other.join("f.txt"), "f\n").unwrap();
    commit_all(&other, "other first");
    open_folder(&h, cx, &other);
    until(cx, "the other repository", |cx| {
        h.window
            .update(cx, |wb, _, _| wb.scm.repository().is_some())
            .unwrap()
    });
    assert_eq!(kept(&h, cx), 0, "the folder left the workspace");
}

/// A template read that lands while the app is busy still fills the input, a frame later.
#[gpui::test]
fn a_template_read_that_lands_while_the_app_is_busy_still_fills_the_input(cx: &mut TestAppContext) {
    let h = templated_repo(cx);
    until(cx, "the template", |cx| text(&h, cx) == "Template subject");
    h.window
        .update(cx, |wb, _, _| wb.hold_template_reads_for_test(true))
        .unwrap();
    touch_template(&h, "New template\n", 1_000);
    run(&h, cx, "git.refresh");
    until(cx, "the held read", |cx| {
        h.window
            .update(cx, |wb, _, _| wb.scm_input_template_read_running_for_test())
            .unwrap()
    });
    // The read lands inside an update of the window.
    h.window
        .update(cx, |wb, _, cx| {
            wb.hold_template_reads_for_test(false);
            cx.background_executor().run_until_parked();
        })
        .unwrap();
    crate::busy_app::next_frame(cx);
    until(cx, "the new template", |cx| text(&h, cx) == "New template");
}

/// The stash message box's starting text with `git.useCommitInputAsStashMessage` on (C3-R19):
/// `_stash` takes the input's value only when there is no `commitTemplate` or the value differs
/// from it (1.143.0 GE 682122), so an untouched template starts an empty box and an edited
/// text starts the box.
#[gpui::test]
fn the_stash_message_box_takes_the_input_unless_it_is_the_untouched_template(
    cx: &mut TestAppContext,
) {
    let h = templated_repo(cx);
    until(cx, "the template", |cx| text(&h, cx) == "Template subject");
    set_settings(&h, cx, r#"{ "git.useCommitInputAsStashMessage": true }"#);
    let stash_box = |h: &Harness, cx: &mut TestAppContext| -> String {
        h.window
            .update(cx, |wb, window, cx| wb.run_command("git.stash", window, cx))
            .unwrap();
        cx.run_until_parked();
        let query = h
            .window
            .update(cx, |wb, _, cx| {
                let q = wb.quick.as_ref().expect("the stash message box is open");
                q.picker.read(cx).query(cx)
            })
            .unwrap();
        cx.simulate_keystrokes(h.any, "escape");
        cx.run_until_parked();
        query
    };
    assert_eq!(
        stash_box(&h, cx),
        "",
        "the untouched template is not the message"
    );
    h.window
        .update(cx, |wb, _, cx| {
            wb.scm_input_set_value("Edited note", false, SetReason::Other, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(stash_box(&h, cx), "Edited note");
}
