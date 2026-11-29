//! The chat view in the secondary side bar, driven through the keymap as a user would.
use crate::support;

use gpui::TestAppContext;
use nv_agent_panel::AgentPanel;
use serde_json::json;
use std::fs;

fn said(p: &AgentPanel) -> String {
    p.thread()
        .entries
        .iter()
        .rev()
        .find_map(|e| match e {
            nv_threads::Entry::Agent { parts, .. } => Some(
                parts
                    .iter()
                    .filter_map(|p| match p {
                        nv_threads::Part::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<String>(),
            ),
            _ => None,
        })
        .unwrap_or_default()
}

fn pending(p: &AgentPanel) -> usize {
    p.session().map_or(0, |s| s.review().pending().count())
}

/// `ctrl+cmd+i`, then type `text` and press enter.
fn send(h: &support::Harness, cx: &mut TestAppContext, text: &str) {
    cx.simulate_keystrokes(h.any, "ctrl-cmd-i");
    cx.simulate_input(h.any, text);
    cx.simulate_keystrokes(h.any, "enter");
}

#[gpui::test]
fn ctrl_cmd_i_opens_the_chat_and_enter_sends(cx: &mut TestAppContext) {
    let h = support::setup_chat(cx, |_| {
        support::steps(json!([{"do": "text", "text": "Hi there"}]))
    });
    cx.simulate_keystrokes(h.any, "alt-cmd-b");
    assert!(!h.window.update(cx, |wb, _, _| wb.aux_visible).unwrap());
    cx.simulate_keystrokes(h.any, "ctrl-cmd-i");
    assert!(h.window.update(cx, |wb, _, _| wb.aux_visible).unwrap());
    assert!(h.bounds(cx, "chat-input").is_some());
    assert!(h.context_true(cx, "inChatInput") && h.context_true(cx, "inChat"));
    assert!(!h.context_true(cx, "editorTextFocus"));
    // An empty input sends nothing; with text, enter is `workbench.action.chat.submit`.
    assert_eq!(h.resolves(cx, "enter"), None);
    cx.simulate_input(h.any, "hello");
    assert_eq!(
        h.resolves(cx, "enter").as_deref(),
        Some("workbench.action.chat.submit")
    );
    cx.simulate_keystrokes(h.any, "enter");
    h.until(cx, "the agent answers", |p, _| {
        !p.is_busy() && said(p) == "Hi there"
    });
    let panel = h.panel(cx);
    assert_eq!(
        panel.read_with(cx, |p, cx| p.input().read(cx).text().to_string()),
        ""
    );
}

#[gpui::test]
fn undo_in_the_chat_input_is_the_inputs_not_the_editors(cx: &mut TestAppContext) {
    let h = support::setup_chat(cx, |_| support::steps(json!([])));
    let file = h.file("a.txt", "text\n");
    h.open(cx, &file);
    cx.simulate_input(h.any, "x");
    assert_eq!(h.text(cx), "xtext\n");
    cx.simulate_keystrokes(h.any, "ctrl-cmd-i");
    cx.simulate_input(h.any, "hello");
    let input = |cx: &mut TestAppContext| {
        h.panel(cx)
            .read_with(cx, |p, cx| p.input().read(cx).text().to_string())
    };
    cx.simulate_keystrokes(h.any, "cmd-z");
    assert_eq!(input(cx), "");
    assert_eq!(h.text(cx), "xtext\n");
    cx.simulate_keystrokes(h.any, "shift-cmd-z");
    assert_eq!(input(cx), "hello");
}

const BEFORE: &str = "one\ntwo\nthree\n";
const AFTER: &str = "ONE\ntwo\nthree\n";

/// `a.txt` open in an editor, then changed by the agent.
fn edited(cx: &mut TestAppContext) -> (support::Harness, std::path::PathBuf) {
    let h = support::setup_chat(cx, |dir| {
        support::steps(json!([
            {"do": "write", "path": dir.join("a.txt"), "content": AFTER},
            {"do": "text", "text": "edited"}
        ]))
    });
    let file = h.file("a.txt", BEFORE);
    h.open(cx, &file);
    send(&h, cx, "Shout the first line");
    h.until(cx, "the agent edits", |p, _| {
        !p.is_busy() && pending(p) == 1
    });
    (h, file)
}

#[gpui::test]
fn agent_edits_land_in_the_open_editor_and_cmd_enter_keeps_them(cx: &mut TestAppContext) {
    let (h, file) = edited(cx);
    assert_eq!(h.text(cx), AFTER);
    assert_eq!(fs::read_to_string(&file).unwrap(), AFTER);
    // Saved: the window shows no unsaved-changes dot.
    assert!(!h.window.update(cx, |wb, _, _| wb.edited).unwrap());
    assert!(h.context_true(cx, "hasUndecidedChatEditingResource"));
    assert_eq!(
        h.resolves(cx, "cmd-enter").as_deref(),
        Some("chatEditing.acceptAllFiles")
    );
    cx.simulate_keystrokes(h.any, "cmd-enter");
    h.until(cx, "the edits are kept", |p, _| pending(p) == 0);
    assert_eq!(h.text(cx), AFTER);
    assert!(!h.context_true(cx, "hasUndecidedChatEditingResource"));
}

#[gpui::test]
fn cmd_backspace_undoes_the_edits_after_asking(cx: &mut TestAppContext) {
    let (h, file) = edited(cx);
    assert_eq!(
        h.resolves(cx, "cmd-backspace").as_deref(),
        Some("chatEditing.discardAllFiles")
    );
    cx.simulate_keystrokes(h.any, "cmd-backspace");
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Yes");
    h.until(cx, "the edits are undone", |p, _| pending(p) == 0);
    assert_eq!(h.text(cx), BEFORE);
    assert_eq!(fs::read_to_string(&file).unwrap(), BEFORE);
}

#[gpui::test]
fn cmd_enter_allows_the_tool(cx: &mut TestAppContext) {
    let h = support::setup_chat(cx, |_| {
        support::steps(json!([
            {"do": "permission", "tool": "t1", "title": "Run ls"},
            {"do": "text", "text": "done"}
        ]))
    });
    send(&h, cx, "list files");
    h.until(cx, "the agent asks", |p, _| {
        p.session().is_some_and(|s| !s.permissions().is_empty())
    });
    assert_eq!(
        h.resolves(cx, "cmd-enter").as_deref(),
        Some("workbench.action.chat.acceptTool")
    );
    cx.simulate_keystrokes(h.any, "cmd-enter");
    h.until(cx, "the turn ends", |p, _| !p.is_busy());
    let panel = h.panel(cx);
    assert_eq!(panel.read_with(cx, |p, _| said(p)), "done");
}

#[gpui::test]
fn the_chat_works_in_the_open_folder(cx: &mut TestAppContext) {
    let h = support::setup_chat(cx, |_| {
        support::steps(json!([{"do": "text", "text": "Hi there"}]))
    });
    let panel = h.panel(cx);
    let cwd = |cx: &mut TestAppContext| panel.read_with(cx, |p, _| p.cwd().to_path_buf());
    assert_eq!(cwd(cx), h.dir, "no folder: the host's fallback");
    let folder = h.dir.join("project");
    fs::create_dir(&folder).unwrap();
    let open = folder.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(open, window, cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(cwd(cx), folder);
    assert_eq!(panel.read_with(cx, |p, _| p.thread().cwd.clone()), folder);
    send(&h, cx, "hello");
    h.until(cx, "the agent answers", |p, _| {
        !p.is_busy() && said(p) == "Hi there"
    });
    assert_eq!(
        panel.read_with(cx, |p, _| p.session().map(|s| s.cwd().to_path_buf())),
        Some(folder.clone())
    );
    // Closing the folder starts over outside it, as VS Code's window reload does.
    h.window
        .update(cx, |wb, window, cx| wb.close_folder(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(cwd(cx), h.dir);
    panel.read_with(cx, |p, _| {
        assert!(p.session().is_none());
        assert!(p.thread().entries.is_empty());
    });
}

#[gpui::test]
fn enter_in_a_picker_opened_from_the_keyboard_picks_instead_of_sending(cx: &mut TestAppContext) {
    let h = support::setup_chat(cx, |_| {
        let mut script = support::steps(json!([{"do": "text", "text": "Hi there"}]));
        script.models = vec![
            ("fast".into(), "Fast".into()),
            ("smart".into(), "Smart".into()),
        ];
        script
    });
    let panel = h.panel(cx);
    send(&h, cx, "hello");
    h.until(cx, "the agent answers", |p, _| {
        !p.is_busy() && said(p) == "Hi there"
    });
    cx.simulate_input(h.any, "draft");
    cx.simulate_keystrokes(h.any, "alt-cmd-.");
    assert!(
        h.bounds(cx, "chat-picker-menu").is_some(),
        "the model menu is open"
    );
    cx.simulate_keystrokes(h.any, "down enter");
    let model = |p: &AgentPanel| {
        p.pickers()
            .into_iter()
            .find(|x| x.title == "Open Model Picker")
            .map(|x| x.current)
    };
    h.until(cx, "the model changes", |p, _| {
        model(p).as_deref() == Some("smart")
    });
    panel.read_with(cx, |p, cx| {
        assert_eq!(
            p.thread().user_messages().count(),
            1,
            "the draft was not sent"
        );
        assert_eq!(p.input().read(cx).text(), "draft");
    });
    assert!(h.bounds(cx, "chat-picker-menu").is_none());
}

#[gpui::test]
fn changing_the_folder_mid_request_asks_first(cx: &mut TestAppContext) {
    let h = support::setup_chat(cx, |_| {
        support::steps(json!([{"do": "text", "text": "Working"}, {"do": "sleep", "ms": 30000}]))
    });
    let panel = h.panel(cx);
    let folder = h.dir.join("project");
    fs::create_dir(&folder).unwrap();
    send(&h, cx, "hello");
    h.until(cx, "the agent is working", |p, _| {
        p.is_busy() && said(p) == "Working"
    });
    let open = folder.clone();
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_folder(open.clone(), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(
        cx.has_pending_prompt(),
        "a running request is not dropped unasked"
    );
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(panel.read_with(cx, |p, _| p.cwd().to_path_buf()), h.dir);
    assert!(
        panel.read_with(cx, |p, _| p.is_busy()),
        "the request goes on"
    );

    h.window
        .update(cx, |wb, window, cx| wb.open_folder(open, window, cx))
        .unwrap();
    cx.run_until_parked();
    cx.simulate_prompt_answer("Yes");
    cx.run_until_parked();
    panel.read_with(cx, |p, _| {
        assert_eq!(p.cwd(), folder);
        assert!(!p.is_busy() && p.session().is_none());
    });

    // Idle, the folder changes without asking.
    h.window
        .update(cx, |wb, window, cx| wb.close_folder(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    assert_eq!(panel.read_with(cx, |p, _| p.cwd().to_path_buf()), h.dir);
}

#[gpui::test]
fn without_a_folder_agents_work_in_home(cx: &mut TestAppContext) {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let folder = std::path::PathBuf::from("/work/project");
    cx.update(|cx| {
        assert_eq!(Some(nv_shell::chat::agent_cwd(None, cx)), home);
        assert_eq!(nv_shell::chat::agent_cwd(Some(&folder), cx), folder);
    });
}

#[gpui::test]
fn the_secondary_side_bar_title_is_a_chat_tab_like_the_panels(cx: &mut TestAppContext) {
    let h = support::setup_chat(cx, |_| support::steps(json!([])));
    let title = h.bounds(cx, "aux-title").expect("drawn");
    assert_eq!(title.size.height, gpui::px(32.));
    let label = h.bounds(cx, "aux-tab-label-chat").expect("the Chat tab");
    let indicator = h.bounds(cx, "aux-active-indicator").expect("underlined");
    assert_eq!(indicator.size.height, gpui::px(1.));
    assert_eq!(indicator.origin.x, label.origin.x);
    assert_eq!(indicator.size.width, label.size.width);
    let new_chat = h.bounds(cx, "aux-new-chat").unwrap();
    assert!(label.right() < new_chat.left(), "the tab, then the actions");
    // Clicking the tab puts the cursor in the chat input.
    h.click(cx, "aux-tab-label-chat");
    assert!(h.context_true(cx, "inChatInput"));
}

/// X3-I1: the palette and Quick Open give the focus back to the chat input they were opened
/// from, not to the editor behind.
#[gpui::test]
fn the_palette_gives_the_focus_back_to_the_chat_input(cx: &mut TestAppContext) {
    let h = support::setup_chat(cx, |_| support::steps(json!([])));
    let file = h.file("a.txt", "text\n");
    h.open(cx, &file);
    cx.simulate_keystrokes(h.any, "ctrl-cmd-i");
    cx.simulate_input(h.any, "draft");
    assert!(h.context_true(cx, "inChatInput"));
    for open in ["cmd-shift-p", "cmd-p"] {
        cx.simulate_keystrokes(h.any, open);
        assert!(h.context_true(cx, "inQuickOpen"), "{open}");
        cx.simulate_keystrokes(h.any, "escape");
        assert!(!h.context_true(cx, "inQuickOpen"));
        assert!(h.context_true(cx, "inChatInput"), "{open}: the chat input");
    }
    // Typing goes on in the prompt, not into the file.
    cx.simulate_input(h.any, "!");
    assert_eq!(h.text(cx), "text\n");
    h.panel(cx).read_with(cx, |p, cx| {
        assert_eq!(p.input().read(cx).text(), "draft!");
    });
}

/// X3-I2: hiding the secondary side bar (command or close button) moves the keyboard out of
/// the chat, as VS Code's `focusPanelOrEditor()` does, and the chat's context keys clear;
/// showing it again puts the cursor in the chat input.
#[gpui::test]
fn hiding_the_secondary_side_bar_moves_the_focus_to_the_editor(cx: &mut TestAppContext) {
    let h = support::setup_chat(cx, |_| support::steps(json!([])));
    let file = h.file("a.txt", "text\n");
    h.open(cx, &file);
    for close in [false, true] {
        cx.simulate_keystrokes(h.any, "ctrl-cmd-i");
        cx.simulate_input(h.any, "draft");
        assert!(h.context_true(cx, "inChatInput"));
        if close {
            h.click(cx, "aux-close");
        } else {
            cx.simulate_keystrokes(h.any, "alt-cmd-b");
        }
        assert!(!h.window.update(cx, |wb, _, _| wb.aux_visible).unwrap());
        assert!(!h.context_true(cx, "inChat") && !h.context_true(cx, "inChatInput"));
        assert!(
            h.context_true(cx, "editorTextFocus"),
            "the editor has the focus"
        );
        // The keys of the chat do nothing; the editor's and the workbench's do.
        assert_eq!(h.resolves(cx, "enter"), None);
        assert_eq!(
            h.resolves(cx, "cmd-n").as_deref(),
            Some("workbench.action.files.newUntitledFile")
        );
        assert_ne!(
            h.resolves(cx, "cmd-enter").as_deref(),
            Some("chatEditing.acceptAllFiles")
        );
        // Showing it again puts the cursor in the input.
        cx.simulate_keystrokes(h.any, "alt-cmd-b");
        assert!(h.window.update(cx, |wb, _, _| wb.aux_visible).unwrap());
        assert!(
            h.context_true(cx, "inChatInput"),
            "shown with the cursor in the input"
        );
        h.panel(cx).update(cx, |p, cx| {
            p.input().update(cx, |i, cx| i.set_text("", cx));
        });
    }
}

/// X3-I2: with edits waiting for review, Cmd+Enter after hiding the chat is not Keep.
#[gpui::test]
fn cmd_enter_after_hiding_the_chat_does_not_keep_the_agents_edits(cx: &mut TestAppContext) {
    let (h, _file) = edited(cx);
    assert!(h.context_true(cx, "inChatInput"));
    cx.simulate_keystrokes(h.any, "alt-cmd-b");
    assert!(
        !h.context_true(cx, "hasUndecidedChatEditingResource"),
        "a chat-scoped key: gone with the chat's focus"
    );
    assert_ne!(
        h.resolves(cx, "cmd-enter").as_deref(),
        Some("chatEditing.acceptAllFiles")
    );
    cx.simulate_keystrokes(h.any, "cmd-enter");
    cx.run_until_parked();
    let panel = h.panel(cx);
    assert_eq!(
        panel.read_with(cx, |p, _| pending(p)),
        1,
        "nothing was kept"
    );
}

/// X3-M2: an IME that declines Enter while it composes in the chat input (or any text
/// input) must not make the interceptor send the half-composed message: the composition
/// owns the key, as it does in editors and terminals.
#[gpui::test]
fn enter_during_an_ime_composition_in_the_chat_input_does_not_send(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    let h = support::setup_chat(cx, |_| {
        support::steps(json!([{"do": "text", "text": "Hi there"}]))
    });
    cx.simulate_keystrokes(h.any, "ctrl-cmd-i");
    cx.simulate_input(h.any, "hello ");
    let input = h.panel(cx).read_with(cx, |p, _| p.input().clone());
    h.window
        .update(cx, |_, window, cx| {
            input.update(cx, |i, cx| {
                i.replace_and_mark_text_in_range(None, "k", None, window, cx)
            })
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(input.read_with(cx, |i, _| i.text().to_string()), "hello k");
    // The IME declines Enter and the app gets it.
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    h.panel(cx).read_with(cx, |p, cx| {
        assert_eq!(p.thread().user_messages().count(), 0, "nothing was sent");
        // (The test platform types the key's own text over the composition; what matters is
        // that the draft was not sent.)
        assert!(p.input().read(cx).text().starts_with("hello "));
    });
}

/// X3-I3 (R-I2): the Edit menu acts on the chat input when it has the focus, item by item,
/// and the file behind is not touched.
#[gpui::test]
fn the_edit_menu_acts_on_the_chat_input(cx: &mut TestAppContext) {
    use nv_shell::menus::RunCommand;
    let h = support::setup_chat(cx, |_| support::steps(json!([])));
    let file = h.file("a.txt", "file text\n");
    h.open(cx, &file);
    cx.simulate_keystrokes(h.any, "ctrl-cmd-i");
    assert!(h.context_true(cx, "inChatInput"));
    let menu = |cx: &mut TestAppContext, id: &'static str| {
        cx.update(|cx| cx.dispatch_action(&RunCommand(id)));
        cx.run_until_parked();
    };
    let draft = |h: &support::Harness, cx: &mut TestAppContext| {
        h.panel(cx)
            .read_with(cx, |p, cx| p.input().read(cx).text().to_string())
    };
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("pasted".into()));
    menu(cx, "editor.action.clipboardPasteAction");
    assert_eq!(draft(&h, cx), "pasted");
    assert_eq!(h.text(cx), "file text\n", "not the file");
    menu(cx, "undo");
    assert_eq!(draft(&h, cx), "");
    menu(cx, "redo");
    assert_eq!(draft(&h, cx), "pasted");
    menu(cx, "editor.action.selectAll");
    menu(cx, "editor.action.clipboardCopyAction");
    assert_eq!(
        cx.read_from_clipboard().and_then(|i| i.text()).as_deref(),
        Some("pasted")
    );
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("other".into()));
    menu(cx, "editor.action.clipboardCutAction");
    assert_eq!(draft(&h, cx), "");
    assert_eq!(
        cx.read_from_clipboard().and_then(|i| i.text()).as_deref(),
        Some("pasted"),
        "cut put the selection on the clipboard"
    );
    assert_eq!(h.text(cx), "file text\n");
    assert!(!h.edited(cx));
}

#[gpui::test]
fn manage_worktrees_is_a_chat_command(_: &mut TestAppContext) {
    let mut reg = nv_command::Registry::new();
    nv_shell::chat::register_chat_commands(&mut reg);
    let entry = reg
        .get("workbench.action.chat.worktrees")
        .expect("registered");
    assert_eq!(entry.meta.title, "Manage Worktrees");
    assert_eq!(entry.meta.category, Some("Chat"));
}

#[gpui::test]
fn a_chat_worktree_opens_in_a_new_window(cx: &mut TestAppContext) {
    let h = support::setup_chat(cx, |_| support::steps(json!([])));
    let folder = h.dir.join("wt");
    fs::create_dir_all(&folder).unwrap();
    let before = cx.update(|cx| cx.windows().len());
    let folder_before = h.window.update(cx, |wb, _, _| wb.folder.clone()).unwrap();
    let wb = h
        .window
        .update(cx, |_, _, cx| cx.entity().downgrade())
        .unwrap();
    h.any
        .update(cx, |_, window, cx| {
            use nv_agent_panel::Documents;
            nv_shell::chat::WorkbenchDocuments(wb).open_folder(&folder, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        cx.update(|cx| cx.windows().len()),
        before + 1,
        "no new window"
    );
    assert_eq!(
        h.window.update(cx, |wb, _, _| wb.folder.clone()).unwrap(),
        folder_before,
        "this window's folder changed (its chats would stop)"
    );
}
