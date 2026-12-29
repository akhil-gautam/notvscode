//! The shell with real files: open (path and cmd+o), save, close with the dirty prompt, tabs
//! and the window title.
use crate::support;

use gpui::TestAppContext;
use nv_shell::load_user_keybindings;
use std::time::Duration;
use support::setup;

#[gpui::test]
fn opening_a_file_shows_it_with_title_and_context(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file("main.rs", "fn main() {}\n");
    h.open(cx, &path);
    assert_eq!(h.text(cx), "fn main() {}\n");
    assert_eq!(h.title(cx), "main.rs");
    assert!(h.context_true(cx, "editorTextFocus"));
    let lang = h.context(cx).get("editorLangId").cloned();
    assert_eq!(lang, Some(nv_keymap::Value::Str("rust".into())));
}

#[gpui::test]
fn typing_saving_and_the_dirty_marker(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file("a.txt", "hello\n");
    h.open(cx, &path);
    cx.simulate_input(h.any, "well ");
    assert_eq!(h.text(cx), "well hello\n");
    assert_eq!(h.title(cx), "a.txt");
    assert!(h.edited(cx));
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "well hello\n");
    assert_eq!(h.title(cx), "a.txt");
    assert!(!h.edited(cx));
}

#[gpui::test]
fn cmd_o_opens_the_file_panel(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.md", "# A\n");
    let b = h.file("b.json", "{}\n");
    cx.simulate_keystrokes(h.any, "cmd-o");
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|opts| {
        assert!(opts.files && opts.directories && opts.multiple);
        Some(vec![a.clone(), b.clone()])
    });
    cx.run_until_parked();
    assert_eq!(h.tabs(cx), 2);
    // VS Code's `openEditors` activates the first of several files.
    assert_eq!(h.title(cx), "a.md");
    // Opening an open file switches to its tab.
    h.open(cx, &b);
    assert_eq!(h.tabs(cx), 2);
    assert_eq!(h.title(cx), "b.json");
}

#[gpui::test]
fn cancelled_open_panel_does_nothing(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-o");
    cx.simulate_path_prompt_response(|_| None);
    cx.run_until_parked();
    assert_eq!(h.tabs(cx), 0);
    assert_eq!(h.title(cx), "notvscode");
}

#[gpui::test]
fn closing_clean_and_dirty_editors(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    let b = h.file("b.txt", "b");
    h.open(cx, &a);
    h.open(cx, &b);
    cx.simulate_keystrokes(h.any, "cmd-w");
    cx.run_until_parked();
    assert_eq!(h.tabs(cx), 1);
    assert_eq!(h.title(cx), "a.txt");

    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "cmd-w");
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(h.tabs(cx), 1, "cancel keeps the editor");

    cx.simulate_keystrokes(h.any, "cmd-w");
    cx.simulate_prompt_answer("Save");
    cx.run_until_parked();
    assert_eq!(h.tabs(cx), 0);
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "xa");
    assert_eq!(h.title(cx), "notvscode");
    assert!(!h.context_true(cx, "editorTextFocus"));
}

#[gpui::test]
fn cmd_w_with_no_editor_open_closes_the_window(cx: &mut TestAppContext) {
    // VS Code: `cmd+w` runs `workbench.action.closeWindow` when
    // `!editorIsOpen && !multipleEditorGroups`.
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    h.open(cx, &a);
    assert!(h.context_true(cx, "editorIsOpen"));
    cx.simulate_keystrokes(h.any, "cmd-w");
    assert_eq!(h.tabs(cx), 0);
    assert!(!h.context_true(cx, "editorIsOpen"));
    cx.simulate_keystrokes(h.any, "cmd-w");
    cx.run_until_parked();
    assert!(h.window.update(cx, |_, _, _| ()).is_err(), "window closed");
}

#[gpui::test]
fn close_window_asks_about_dirty_editors_first(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "shift-cmd-w");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(h.tabs(cx), 1, "cancel keeps the window");
    cx.simulate_keystrokes(h.any, "shift-cmd-w");
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    assert!(h.window.update(cx, |_, _, _| ()).is_err(), "window closed");
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "a");
}

#[gpui::test]
fn dont_save_discards(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "cmd-w");
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    assert_eq!(h.tabs(cx), 0);
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "a");
}

#[gpui::test]
fn open_errors_show_in_the_status_bar(cx: &mut TestAppContext) {
    let h = setup(cx);
    let missing = h.dir.join("nope.rs");
    h.open(cx, &missing);
    assert_eq!(h.tabs(cx), 0);
    let message = h.window.update(cx, |wb, _, _| wb.status_message()).unwrap();
    assert!(message.unwrap().contains("nope.rs"));
}

#[gpui::test]
fn a_load_that_finishes_while_the_app_is_busy_still_opens(cx: &mut TestAppContext) {
    // AppKit runs the main queue inside nested run loops (an app activation, a window
    // animation) while gpui is updating the app: a load's completion that runs then finds
    // the app busy. It must arrive later, not leave the tab on its placeholder for good.
    let h = setup(cx);
    let a = h.file("a.rs", "fn a() {}\n");
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_paths(vec![a.clone()], true, window, cx);
            cx.background_executor().run_until_parked();
        })
        .unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(h.text(cx), "fn a() {}\n");
    assert_eq!(h.status(cx).last().map(String::as_str), Some("Rust"));
    let loading = h
        .window
        .update(cx, |wb, _, _| wb.active_document().map(|d| d.loading))
        .unwrap();
    assert_eq!(loading, Some(false));
}

#[gpui::test]
fn a_command_line_path_that_cannot_be_read_shows_why(cx: &mut TestAppContext) {
    // Only a missing file opens as a new one; any other load error closes the tab and says
    // so in the status bar.
    let h = setup(cx);
    let folder = h.dir.join("folder");
    std::fs::create_dir(&folder).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_paths(vec![folder.clone()], true, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(h.tabs(cx), 0);
    let message = h.window.update(cx, |wb, _, _| wb.status_message()).unwrap();
    let message = message.expect("an error in the status bar");
    assert!(
        message.contains("folder") && message.contains("directory"),
        "{message}"
    );
}

#[gpui::test]
fn the_skipped_keybindings_notice_outlives_opens_and_saves(cx: &mut TestAppContext) {
    let h = setup(cx);
    let json = h.file("keybindings.json", "[{ \"key\": 3 }]");
    cx.update(|cx| load_user_keybindings(cx, &json)).unwrap();
    let notice = Some("1 keybinding in keybindings.json was skipped".to_string());
    let a = h.file("a.txt", "a");
    h.open(cx, &a);
    let message =
        |cx: &mut TestAppContext| h.window.update(cx, |wb, _, _| wb.status_message()).unwrap();
    assert_eq!(message(cx), notice);
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "xa");
    assert_eq!(message(cx), notice);
    // An open error shows over it, and when that file opens the notice is back.
    let missing = h.dir.join("b.txt");
    h.open(cx, &missing);
    assert!(message(cx).unwrap().contains("b.txt"));
    std::fs::write(&missing, "b").unwrap();
    h.open(cx, &missing);
    assert_eq!(message(cx), notice);
}

#[gpui::test]
fn one_files_open_does_not_clear_anothers_error(cx: &mut TestAppContext) {
    let h = setup(cx);
    let missing = h.dir.join("gone").join("a.txt");
    let good = h.file("good.txt", "g");
    h.open(cx, &missing);
    h.open(cx, &good);
    let message = h.window.update(cx, |wb, _, _| wb.status_message()).unwrap();
    assert!(message.is_some_and(|m| m.contains("a.txt")));
}

#[gpui::test(iterations = 50)]
fn saves_of_one_document_run_one_at_a_time(cx: &mut TestAppContext) {
    // Both saves reach the sequentializer after both edits (a save resolves its path in a
    // task first), so they join one write of "12a"; the queue itself is tested below.
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    h.open(cx, &a);
    h.window
        .update(cx, |wb, window, cx| {
            let view = wb.active_view().unwrap();
            for text in ["1", "2"] {
                view.update(cx, |v, cx| {
                    v.update_editor(cx, |ed| ed.input_text(None, text))
                })
                .unwrap();
                wb.save_active(window, cx);
            }
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "12a");
    assert!(!h.edited(cx), "the last save wrote the current text");
}

#[gpui::test(iterations = 20)]
fn a_save_during_a_write_queues_and_runs_when_that_write_finishes(cx: &mut TestAppContext) {
    // VS Code `doSave`: `if(this.saveSequentializer.isRunning())return …
    // this.saveSequentializer.queue(()=>this.doSave(e))`. Save 1 is in flight when the
    // document changes and save 2 is issued; save 2 must queue, and its write starts when
    // save 1's finishes, with the text as it is then.
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    h.open(cx, &a);
    let type_and_save = |cx: &mut TestAppContext, text: &str| {
        h.window
            .update(cx, |wb, window, cx| {
                let view = wb.active_view().unwrap();
                view.update(cx, |v, cx| {
                    v.update_editor(cx, |ed| ed.input_text(None, text))
                })
                .unwrap();
                wb.save_active(window, cx);
            })
            .unwrap();
    };
    let saves = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| {
                let doc = wb.active_document().unwrap();
                (doc.save_in_flight(), doc.save_queued())
            })
            .unwrap()
    };
    let tick_until = |cx: &mut TestAppContext, want: (bool, bool)| {
        for _ in 0..1_000 {
            if saves(cx) == want {
                return;
            }
            assert!(cx.executor().tick(), "stalled before {want:?}");
        }
        panic!("never reached {want:?}");
    };

    type_and_save(cx, "1");
    tick_until(cx, (true, false));
    type_and_save(cx, "2");
    // Foreground tasks run in order, so save 2 reaches the sequentializer before save 1's
    // write can report back.
    tick_until(cx, (true, true));
    // Save 1 finishes and the queued save starts its own write, which has not run yet.
    tick_until(cx, (true, false));
    assert_eq!(
        std::fs::read_to_string(&a).unwrap(),
        "1a",
        "save 1 wrote its snapshot"
    );
    cx.run_until_parked();
    assert_eq!(saves(cx), (false, false));
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "12a");
    assert!(!h.edited(cx), "the queued save wrote the current text");
    assert_eq!(h.title(cx), "a.txt");
}

#[gpui::test]
fn non_utf8_files_open_read_only(cx: &mut TestAppContext) {
    let h = setup(cx);
    let bin = h.dir.join("latin1.txt");
    std::fs::write(&bin, b"caf\xe9\n").unwrap();
    h.open(cx, &bin);
    cx.simulate_input(h.any, "x");
    assert_eq!(h.text(cx), "caf\u{fffd}\n", "typing is ignored");
    assert!(h.context_true(cx, "editorReadonly"));
    // Saving would write U+FFFD over the original byte: refused, with the reason shown.
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert_eq!(std::fs::read(&bin).unwrap(), b"caf\xe9\n");
    let message = h.window.update(cx, |wb, _, _| wb.status_message()).unwrap();
    assert!(message.is_some());
}

#[gpui::test]
fn undo_back_to_the_saved_text_is_clean(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    assert!(h.edited(cx));
    cx.simulate_keystrokes(h.any, "cmd-z");
    assert_eq!(h.text(cx), "a");
    assert!(!h.edited(cx), "undo to the opened text");
    cx.simulate_keystrokes(h.any, "cmd-shift-z");
    assert!(h.edited(cx));

    // Saved at "xa": typing more then undoing returns to the saved state, clean again;
    // undoing past it is dirty.
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert!(!h.edited(cx));
    cx.simulate_input(h.any, "y");
    assert!(h.edited(cx));
    cx.simulate_keystrokes(h.any, "cmd-z");
    assert_eq!(h.text(cx), "xa");
    assert!(!h.edited(cx), "undo to the saved text");
    cx.simulate_keystrokes(h.any, "cmd-z");
    assert_eq!(h.text(cx), "a");
    assert!(h.edited(cx), "undo past the save");
    cx.simulate_keystrokes(h.any, "cmd-shift-z");
    assert!(!h.edited(cx), "redo to the saved text");

    // The close prompt follows: clean after undo closes without asking.
    cx.simulate_input(h.any, "z");
    cx.simulate_keystrokes(h.any, "cmd-z");
    cx.simulate_keystrokes(h.any, "cmd-w");
    assert!(!cx.has_pending_prompt());
    cx.run_until_parked();
    assert_eq!(h.tabs(cx), 0);
}

fn tab_names(h: &support::Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, _| {
            wb.group_docs(0)
                .into_iter()
                .filter_map(|id| wb.doc(id))
                .map(|d| d.file_name())
                .collect()
        })
        .unwrap()
}

fn activate(h: &support::Harness, cx: &mut TestAppContext, ix: usize) {
    h.window
        .update(cx, |wb, window, cx| wb.activate(0, ix, window, cx))
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn cmd_n_opens_untitled_documents(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-n");
    assert_eq!(h.title(cx), "Untitled-1");
    assert!(!h.edited(cx), "an empty untitled editor is clean");
    assert!(h.context_true(cx, "editorTextFocus"));
    cx.simulate_keystrokes(h.any, "cmd-n");
    assert_eq!(tab_names(&h, cx), ["Untitled-1", "Untitled-2"]);
    // Named after its first line (VS Code `untitled.labelFormat: content`), and dirty.
    cx.simulate_input(h.any, "  hello   world ");
    assert_eq!(tab_names(&h, cx), ["Untitled-1", "hello world"]);
    assert_eq!(h.title(cx), "hello world \u{2022} Untitled-2");
    assert!(h.edited(cx));
    // Emptied again: clean, and the number is free once the tab closes.
    activate(&h, cx, 0);
    cx.simulate_keystrokes(h.any, "cmd-w");
    assert!(!cx.has_pending_prompt());
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "cmd-n");
    assert_eq!(h.title(cx), "Untitled-1", "the lowest free number");
}

#[gpui::test]
fn saving_an_untitled_document_asks_where(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-n");
    cx.simulate_input(h.any, "notes");
    cx.simulate_keystrokes(h.any, "cmd-s");
    assert!(cx.did_prompt_for_new_path());
    let target = h.dir.join("notes.txt");
    let chosen = target.clone();
    cx.simulate_new_path_selection(move |_| Some(chosen));
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "notes");
    assert_eq!(h.title(cx), "notes.txt");
    assert!(!h.edited(cx));
    // Now a file: typing is dirty, undo is clean again.
    cx.simulate_input(h.any, "!");
    assert!(h.edited(cx));
    cx.simulate_keystrokes(h.any, "cmd-z");
    assert!(!h.edited(cx));
}

#[gpui::test]
fn cancelling_the_save_panel_keeps_the_document(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-n");
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "cmd-w");
    cx.simulate_prompt_answer("Save");
    cx.run_until_parked();
    cx.simulate_new_path_selection(|_| None);
    cx.run_until_parked();
    assert_eq!(h.tabs(cx), 1);
    assert!(h.edited(cx));
}

#[gpui::test]
fn save_as_writes_a_copy_under_the_new_name(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "cmd-shift-s");
    let b = h.dir.join("b.txt");
    let chosen = b.clone();
    cx.simulate_new_path_selection(move |dir| {
        assert_eq!(dir, chosen.parent().unwrap(), "starts in the file's folder");
        Some(chosen)
    });
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "xa");
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "a");
    assert_eq!(h.title(cx), "b.txt");
    assert!(!h.edited(cx));
}

#[gpui::test]
fn quitting_with_dirty_documents_asks_like_vs_code(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    let b = h.file("b.txt", "b");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "cmd-q");
    assert_eq!(
        cx.pending_prompt(),
        Some((
            "Do you want to save the changes you made to a.txt?".to_string(),
            "Your changes will be lost if you don't save them.".to_string()
        ))
    );
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 1, "cancel keeps the window");

    h.open(cx, &b);
    cx.simulate_input(h.any, "y");
    cx.simulate_keystrokes(h.any, "cmd-q");
    assert_eq!(
        cx.pending_prompt(),
        Some((
            "Do you want to save the changes to the following 2 files?".to_string(),
            "a.txt\nb.txt\n\nYour changes will be lost if you don't save them.".to_string()
        ))
    );
    cx.simulate_prompt_answer("Save All");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "xa");
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "yb");
    assert!(cx.windows().is_empty(), "saved, then quit");
}

#[gpui::test]
fn quitting_without_saving_discards(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "cmd-q");
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    assert!(cx.windows().is_empty());
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "a");
}

#[gpui::test]
fn closing_the_window_with_dirty_documents_asks_first(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    h.open(cx, &a);
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    assert!(vcx.simulate_close(), "a clean window closes at once");
    cx.simulate_input(h.any, "x");
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    assert!(!vcx.simulate_close(), "a dirty window asks first");
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 1);
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    assert!(!vcx.simulate_close());
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    assert!(cx.windows().is_empty());
}

#[gpui::test]
fn a_file_is_read_only_until_it_loads(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "loaded");
    let path = a.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_path(path, window, cx))
        .unwrap();
    // The tab is there at once; typing into the placeholder is ignored.
    assert_eq!(h.tabs(cx), 1);
    assert_eq!(h.title(cx), "a.txt");
    assert!(h.context_true(cx, "editorReadonly"));
    cx.dispatch_keystroke(h.any, gpui::Keystroke::parse("x").unwrap());
    cx.run_until_parked();
    assert_eq!(h.text(cx), "loaded");
    assert!(!h.context_true(cx, "editorReadonly"));
    assert!(!h.edited(cx));
}

#[gpui::test]
fn the_file_asked_for_last_is_active_whatever_loads_first(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    let b = h.file("b.txt", "b");
    for path in [a, b] {
        h.window
            .update(cx, |wb, window, cx| wb.open_path(path, window, cx))
            .unwrap();
    }
    cx.run_until_parked();
    assert_eq!(tab_names(&h, cx), ["a.txt", "b.txt"]);
    assert_eq!(h.title(cx), "b.txt");
    assert_eq!(h.text(cx), "b");
}

#[gpui::test]
fn one_file_under_two_names_opens_once(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    std::fs::create_dir(h.dir.join("sub")).unwrap();
    h.open(cx, &a);
    h.open(cx, &h.dir.join("sub/../a.txt"));
    h.open(cx, &h.dir.join("A.TXT"));
    let link = h.dir.join("link.txt");
    std::os::unix::fs::symlink(&a, &link).unwrap();
    h.open(cx, &link);
    assert_eq!(h.tabs(cx), 1);
    assert_eq!(h.title(cx), "a.txt");
}

#[gpui::test]
fn a_file_keeps_the_path_it_was_opened_by(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    let link = h.dir.join("link.txt");
    std::os::unix::fs::symlink(&a, &link).unwrap();
    h.open(cx, &link);
    // VS Code names the editor after the path it was given; saving writes through the link.
    assert_eq!(h.title(cx), "link.txt");
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "xa");
    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    h.open(cx, &a);
    assert_eq!(h.tabs(cx), 1);
}

#[gpui::test]
fn closing_activates_the_most_recently_used_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    for name in ["a.txt", "b.txt", "c.txt"] {
        let p = h.file(name, name);
        h.open(cx, &p);
    }
    activate(&h, cx, 0);
    activate(&h, cx, 2);
    cx.simulate_keystrokes(h.any, "cmd-w");
    cx.run_until_parked();
    // VS Code `focusRecentEditorAfterClose`: a.txt, not the left neighbour b.txt.
    assert_eq!(h.title(cx), "a.txt");
    cx.simulate_keystrokes(h.any, "cmd-w");
    cx.run_until_parked();
    assert_eq!(h.title(cx), "b.txt");
}

#[gpui::test]
fn new_tabs_open_right_of_the_active_one(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    let b = h.file("b.txt", "b");
    let c = h.file("c.txt", "c");
    h.open(cx, &a);
    h.open(cx, &b);
    activate(&h, cx, 0);
    h.open(cx, &c);
    assert_eq!(tab_names(&h, cx), ["a.txt", "c.txt", "b.txt"]);
}

#[gpui::test]
fn typing_while_the_close_save_writes_keeps_the_tab(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "cmd-w");
    cx.simulate_prompt_answer("Save");
    // Run until the file is written, then type before the save's completion runs.
    while std::fs::read_to_string(&a).unwrap() != "xa" {
        assert!(cx.executor().tick(), "the save never ran");
    }
    cx.dispatch_keystroke(h.any, gpui::Keystroke::parse("y").unwrap());
    cx.run_until_parked();
    assert_eq!(h.tabs(cx), 1, "the tab stays with the new text");
    assert_eq!(h.text(cx), "xya");
    assert!(h.edited(cx));
}

#[gpui::test]
fn same_name_tabs_show_their_folders(cx: &mut TestAppContext) {
    let h = setup(cx);
    for dir in ["one", "two"] {
        std::fs::create_dir(h.dir.join(dir)).unwrap();
        let p = h.dir.join(dir).join("main.rs");
        std::fs::write(&p, "").unwrap();
        h.open(cx, &p);
    }
    let lib = h.file("lib.rs", "");
    h.open(cx, &lib);
    let descriptions = h
        .window
        .update(cx, |wb, _, _| wb.tab_descriptions(0))
        .unwrap();
    // VS Code's `shorten` keeps the first segment of an absolute path.
    let root = h
        .dir
        .components()
        .nth(1)
        .unwrap()
        .as_os_str()
        .to_string_lossy();
    assert_eq!(
        descriptions,
        [
            format!("/{root}/…/one"),
            format!("/{root}/…/two"),
            String::new()
        ]
    );
    assert!(h.bounds(cx, "tab-description-0").is_some());
    assert!(h.bounds(cx, "tab-description-1").is_some());
    assert!(h.bounds(cx, "tab-description-2").is_none());
}

/// What `notvscode a b missing` does (crates/ui/app/src/main.rs).
fn open_cli(h: &support::Harness, cx: &mut TestAppContext, paths: Vec<std::path::PathBuf>) {
    h.window
        .update(cx, |wb, window, cx| wb.open_paths(paths, true, window, cx))
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn every_command_line_path_opens(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    let b = h.file("b.txt", "b");
    open_cli(&h, cx, vec![a, b]);
    assert_eq!(tab_names(&h, cx), ["a.txt", "b.txt"]);
    assert_eq!(h.title(cx), "a.txt");
}

#[gpui::test]
fn a_missing_command_line_path_is_created_on_save(cx: &mut TestAppContext) {
    let h = setup(cx);
    let missing = h.dir.join("new.rs");
    open_cli(&h, cx, vec![missing.clone()]);
    assert_eq!(h.tabs(cx), 1);
    assert_eq!(h.title(cx), "new.rs");
    assert_eq!(h.text(cx), "");
    // VS Code's untitled editor with an associated path is dirty from the start.
    assert!(h.edited(cx));
    let lang = h.context(cx).get("editorLangId").cloned();
    assert_eq!(lang, Some(nv_keymap::Value::Str("rust".into())));
    assert!(!missing.exists());
    cx.simulate_input(h.any, "fn");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert!(
        !cx.did_prompt_for_new_path(),
        "saves to its path without asking"
    );
    assert_eq!(std::fs::read_to_string(&missing).unwrap(), "fn");
    assert!(!h.edited(cx));
    // Only the command line creates: opening a missing path otherwise is an error.
    h.open(cx, &h.dir.join("nope.txt"));
    assert_eq!(h.tabs(cx), 1);
}

/// Save As onto a file another tab shows (the user confirmed the overwrite in the save
/// panel): that tab goes, so one document holds the file (VS Code replaces the editor that
/// showed the target).
#[gpui::test]
fn save_as_over_a_file_another_tab_shows_closes_that_tab(cx: &mut TestAppContext) {
    let h = setup(cx);
    let x = h.file("x.txt", "x on disk\n");
    let y = h.file("y.txt", "y on disk\n");
    h.open(cx, &x);
    cx.simulate_input(h.any, "unsaved ");
    h.open(cx, &y);
    cx.simulate_keystrokes(h.any, "cmd-shift-s");
    let chosen = x.clone();
    cx.simulate_new_path_selection(move |_| Some(chosen));
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&x).unwrap(), "y on disk\n");
    assert_eq!(tab_names(&h, cx), ["x.txt"], "one tab for the file");
    assert_eq!(h.tabs(cx), 1);
    assert_eq!(h.title(cx), "x.txt");
    assert!(!h.edited(cx));
    // Typing and saving go to the one document.
    cx.simulate_input(h.any, "z");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&x).unwrap(), "zy on disk\n");
}

/// Closing several tabs asks about the unsaved ones before it closes any: Cancel leaves
/// every tab (the clean ones too), as VS Code's close-editors confirmation does.
#[gpui::test]
fn closing_several_tabs_asks_before_closing_the_clean_ones(cx: &mut TestAppContext) {
    let h = setup(cx);
    let (a, b, c) = (
        h.file("a.txt", "a"),
        h.file("b.txt", "b"),
        h.file("c.txt", "c"),
    );
    h.open(cx, &a);
    h.open(cx, &b);
    cx.simulate_input(h.any, "x");
    h.open(cx, &c);
    let names = |h: &support::Harness, cx: &mut TestAppContext| -> Vec<String> {
        h.window
            .update(cx, |wb, _, _| {
                wb.group_docs(0)
                    .into_iter()
                    .filter_map(|d| wb.doc(d).map(|d| d.file_name()))
                    .collect()
            })
            .unwrap()
    };
    let close_all = |h: &support::Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, window, cx| {
                let ids = wb.group_docs(0);
                wb.close_docs(0, ids, window, cx)
            })
            .unwrap();
        cx.run_until_parked();
    };
    close_all(&h, cx);
    assert!(cx.has_pending_prompt());
    assert_eq!(
        names(&h, cx),
        ["a.txt", "b.txt", "c.txt"],
        "nothing closed yet"
    );
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(names(&h, cx), ["a.txt", "b.txt", "c.txt"]);
    close_all(&h, cx);
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    assert!(names(&h, cx).is_empty());
}

/// A rename or move that lands while a save is writing keeps the document at its new path;
/// the finished write does not put the old one back.
#[gpui::test]
fn a_rename_during_a_save_keeps_the_new_path(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    let b = a.with_file_name("b.txt");
    h.open(cx, &a);
    let a_key = a.canonicalize().unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |ed| ed.input_text(None, "1"))
            })
            .unwrap();
            wb.save_active(window, cx);
        })
        .unwrap();
    for _ in 0..1_000 {
        let flying = h
            .window
            .update(cx, |wb, _, _| {
                wb.active_document().unwrap().save_in_flight()
            })
            .unwrap();
        if flying {
            break;
        }
        assert!(cx.executor().tick(), "never started");
    }
    let before = h
        .window
        .update(cx, |wb, _, _| wb.begin_move_for_test(&a, &a_key))
        .unwrap();
    std::fs::rename(&a, &b).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.repoint_documents_for_test(&a, &a_key, &b, &before, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let (path, name) = h
        .window
        .update(cx, |wb, _, _| {
            let d = wb.active_document().unwrap();
            (d.path.clone(), d.file_name())
        })
        .unwrap();
    assert_eq!(path, Some(b.clone()), "the new path");
    assert_eq!(name, "b.txt");
    assert!(!a.exists(), "the write did not put the old path back");
    assert_eq!(
        std::fs::read_to_string(&b).unwrap(),
        "a",
        "the edit is not in the new file"
    );
    assert!(
        h.edited(cx),
        "the edit is not saved anywhere, so the document is still dirty"
    );
    // The next save writes the new path.
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "1a");
    assert!(!a.exists());
    assert!(!h.edited(cx));
}

/// Starts the active document's save and ticks until its write is in flight.
fn start_save_and_wait(h: &support::Harness, cx: &mut TestAppContext) {
    h.window
        .update(cx, |wb, window, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |ed| ed.input_text(None, "1"))
            })
            .unwrap();
            wb.save_active(window, cx);
        })
        .unwrap();
    for _ in 0..1_000 {
        let flying = h
            .window
            .update(cx, |wb, _, _| {
                wb.active_document().unwrap().save_in_flight()
            })
            .unwrap();
        if flying {
            return;
        }
        assert!(cx.executor().tick(), "never started");
    }
    panic!("the save never started");
}

/// The write in flight is dropped when the move begins, while the file is still where it was:
/// dropping it after the rename leaves a window in which it replaces the file at the old path.
#[gpui::test]
fn a_save_in_flight_is_dropped_before_the_file_moves(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    h.open(cx, &a);
    let a_key = a.canonicalize().unwrap();
    start_save_and_wait(&h, cx);
    h.window
        .update(cx, |wb, _, _| {
            assert!(!wb.active_document().unwrap().save_abandoned());
            wb.begin_move_for_test(&a, &a_key);
            assert!(wb.active_document().unwrap().save_abandoned());
        })
        .unwrap();
    assert!(a.exists(), "the file has not moved yet");
}

/// A rename or move that fails after the write was dropped does not lose the save: it runs
/// again, at the path the document still has.
#[gpui::test]
fn a_save_dropped_for_a_move_that_failed_runs_again(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    h.open(cx, &a);
    let a_key = a.canonicalize().unwrap();
    start_save_and_wait(&h, cx);
    let before = h
        .window
        .update(cx, |wb, _, _| wb.begin_move_for_test(&a, &a_key))
        .unwrap();
    // While the move is under way the dropped write waits, even though the file is still
    // there (a restart now could land in a file the move is about to delete).
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "a");
    assert!(h.edited(cx));
    // The move fails: the file stays, the document is not repointed.
    h.window
        .update(cx, |wb, window, cx| {
            wb.end_move_for_test(&a, &before, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "1a");
    assert!(!h.edited(cx), "the save went through");
}

/// A Save As to a file the user chose is not the file that moves: the write in flight is not
/// dropped, and the document ends up at the file it was saved as.
#[gpui::test]
fn a_save_as_in_flight_survives_a_rename_of_the_old_file(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    let b = a.with_file_name("b.txt");
    let c = a.with_file_name("c.txt");
    h.open(cx, &a);
    let a_key = a.canonicalize().unwrap();
    cx.simulate_input(h.any, "1");
    cx.simulate_keystrokes(h.any, "cmd-shift-s");
    let chosen = b.clone();
    cx.simulate_new_path_selection(move |_| Some(chosen));
    for _ in 0..1_000 {
        let flying = h
            .window
            .update(cx, |wb, _, _| {
                wb.active_document().unwrap().save_in_flight()
            })
            .unwrap();
        if flying {
            break;
        }
        assert!(cx.executor().tick(), "never started");
    }
    let before = h
        .window
        .update(cx, |wb, _, _| {
            let before = wb.begin_move_for_test(&a, &a_key);
            assert!(
                !wb.active_document().unwrap().save_abandoned(),
                "b is not the entry that moves"
            );
            before
        })
        .unwrap();
    std::fs::rename(&a, &c).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.repoint_documents_for_test(&a, &a_key, &c, &before, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "1a");
    let path = h
        .window
        .update(cx, |wb, _, _| wb.active_document().unwrap().path.clone())
        .unwrap();
    assert_eq!(path, Some(b), "the document is the file it was saved as");
    assert!(!h.edited(cx));
}

/// A save requested while a move is under way waits for it: it must not write the file that
/// is being copied away (the mover would delete the copy it just changed). Once the document is
/// repointed it runs at the new path.
#[gpui::test]
fn a_save_requested_during_a_move_runs_after_it_at_the_new_path(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    let b = a.with_file_name("b.txt");
    h.open(cx, &a);
    let a_key = a.canonicalize().unwrap();
    let before = h
        .window
        .update(cx, |wb, _, _| wb.begin_move_for_test(&a, &a_key))
        .unwrap();
    cx.simulate_input(h.any, "1");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(&a).unwrap(),
        "a",
        "nothing written meanwhile"
    );
    assert!(h.edited(cx));
    let moving = h
        .window
        .update(cx, |wb, _, _| wb.active_document().unwrap().moving())
        .unwrap();
    assert!(moving);
    std::fs::rename(&a, &b).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.repoint_documents_for_test(&a, &a_key, &b, &before, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(&b).unwrap(),
        "1a",
        "the edit is at the new path"
    );
    assert!(!a.exists());
    assert!(!h.edited(cx));
    assert!(!cx.has_pending_prompt(), "no false 'newer' prompt");
}

/// Or, when the move fails, at the old one.
#[gpui::test]
fn a_save_requested_during_a_failed_move_runs_at_the_old_path(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    h.open(cx, &a);
    let a_key = a.canonicalize().unwrap();
    let before = h
        .window
        .update(cx, |wb, _, _| wb.begin_move_for_test(&a, &a_key))
        .unwrap();
    cx.simulate_input(h.any, "1");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "a");
    h.window
        .update(cx, |wb, window, cx| {
            wb.end_move_for_test(&a, &before, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "1a");
    assert!(!h.edited(cx));
}

/// The race behind both: a write in flight is dropped by the move and reports before the move
/// ends. It must not start over at the file's old path then, but wait with its callers and run
/// at the new one.
#[gpui::test]
fn a_dropped_write_waits_for_the_move_and_runs_at_the_new_path(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    let b = a.with_file_name("b.txt");
    h.open(cx, &a);
    let a_key = a.canonicalize().unwrap();
    start_save_and_wait(&h, cx);
    let before = h
        .window
        .update(cx, |wb, _, _| wb.begin_move_for_test(&a, &a_key))
        .unwrap();
    // The write reports now, with the file still at `a` (a cross-volume move is copying it).
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(&a).unwrap(),
        "a",
        "the dropped write did not start over in the file being moved"
    );
    assert!(h.edited(cx));
    std::fs::rename(&a, &b).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.repoint_documents_for_test(&a, &a_key, &b, &before, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "1a");
    assert!(!a.exists());
    assert!(!h.edited(cx));
}

/// The dropped write's result can arrive after the document was repointed and before the move
/// is over (the restamp is still running, or a second move of the same file is). It is queued
/// for the document's new path: the old name is neither recreated nor overwritten.
#[gpui::test]
fn a_dropped_write_that_reports_after_the_repoint_runs_at_the_new_path(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    let b = a.with_file_name("b.txt");
    h.open(cx, &a);
    let a_key = a.canonicalize().unwrap();
    start_save_and_wait(&h, cx);
    // Two moves of the file overlap; the first one ends at its repoint.
    let (first, second) = h
        .window
        .update(cx, |wb, _, _| {
            (
                wb.begin_move_for_test(&a, &a_key),
                wb.begin_move_for_test(&a, &a_key),
            )
        })
        .unwrap();
    std::fs::rename(&a, &b).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.repoint_documents_for_test(&a, &a_key, &b, &[], window, cx)
        })
        .unwrap();
    // The dropped write reports now: the document is at `b`, a move is still under way.
    cx.run_until_parked();
    // Someone makes a file at the old name meanwhile.
    std::fs::write(&a, "stranger").unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.end_move_for_test(&a, &first, window, cx);
            wb.end_move_for_test(&a, &second, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(&a).unwrap(),
        "stranger",
        "the old name was not overwritten"
    );
    assert_eq!(
        std::fs::read_to_string(&b).unwrap(),
        "1a",
        "the edit is at the new path"
    );
    let path = h
        .window
        .update(cx, |wb, _, _| wb.active_document().unwrap().path.clone())
        .unwrap();
    assert_eq!(
        path,
        Some(b),
        "the document did not flip back to the old name"
    );
    assert!(!h.edited(cx));
}

/// Rename a still-loading document `a` to `b` the way Explorer's move does.
fn rename_loading(
    h: &support::Harness,
    cx: &mut TestAppContext,
    a: &std::path::Path,
    b: &std::path::Path,
) {
    let a_key = std::fs::canonicalize(a).unwrap();
    let before = h
        .window
        .update(cx, |wb, _, _| wb.begin_move_for_test(a, &a_key))
        .unwrap();
    std::fs::rename(a, b).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.repoint_documents_for_test(a, &a_key, b, &before, window, cx)
        })
        .unwrap();
}

#[gpui::test]
fn a_rename_while_loading_drops_old_result_and_loads_the_new_path(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "content of a\n");
    let b = h.dir.join("b.txt");
    let (id, loaded, key_a) = h
        .window
        .update(cx, |wb, window, cx| {
            let id = wb.start_open_without_load_for_test(a.clone(), window, cx);
            let loaded = nv_fs::load(&a).unwrap();
            (id, loaded, std::fs::canonicalize(&a).unwrap())
        })
        .unwrap();
    rename_loading(&h, cx, &a, &b);
    std::fs::write(&b, "content at b after rename\n").unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.finish_open_for_test(id, &a, key_a, Ok(loaded), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    h.window
        .update(cx, |wb, _, cx| {
            let d = wb.doc(id).expect("the tab stays open");
            assert!(!d.loading, "finished loading");
            assert_eq!(d.path.as_deref(), Some(b.as_path()));
            assert_eq!(
                d.primary_view().read(cx).editor().text(),
                "content at b after rename\n"
            );
            assert!(wb.doc_for_any_path(&b) == Some(id), "key is the new path's");
            assert!(
                wb.doc_for_any_path(&a).is_none(),
                "old key does not match this doc"
            );
        })
        .unwrap();
}

#[gpui::test]
fn a_rename_while_loading_missing_old_path_keeps_tab_and_loads_new_path(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "content of a\n");
    let b = h.dir.join("b.txt");
    let (id, key_a) = h
        .window
        .update(cx, |wb, window, cx| {
            let id = wb.start_open_without_load_for_test(a.clone(), window, cx);
            (id, std::fs::canonicalize(&a).unwrap())
        })
        .unwrap();
    rename_loading(&h, cx, &a, &b);
    let failed = nv_fs::load(&a);
    assert!(failed.is_err(), "old path is gone from disk");
    h.window
        .update(cx, |wb, window, cx| {
            wb.finish_open_for_test(id, &a, key_a, failed, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    h.window
        .update(cx, |wb, _, cx| {
            let d = wb.doc(id).expect("a rename must not close the tab");
            assert!(!d.loading, "finished loading the new path");
            assert_eq!(d.path.as_deref(), Some(b.as_path()));
            assert_eq!(d.primary_view().read(cx).editor().text(), "content of a\n");
            assert!(wb.doc_for_any_path(&b) == Some(id));
            assert!(wb.doc_for_any_path(&a).is_none());
        })
        .unwrap();
}
