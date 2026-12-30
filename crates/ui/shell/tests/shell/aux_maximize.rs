//! The maximized secondary side bar: the chat in the room of the side bar, the editor and the
//! panel, and everything that gives the room back.
use crate::support;

use gpui::{TestAppContext, VisualTestContext, px, size};
use nv_shell::layout;
use nv_workspace::session::{LayoutSession, WindowSession};
use support::{Harness, setup};

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

/// Which of the side bar, the editor, the panel and the chat are drawn.
fn drawn(h: &Harness, cx: &mut TestAppContext) -> [bool; 4] {
    ["explorer", "editor-card", "panel-card", "aux-card"].map(|s| h.bounds(cx, s).is_some())
}

/// A folder with two files, the first open, and the panel showing.
fn window(cx: &mut TestAppContext) -> Harness {
    let h = setup(cx);
    let (w, hgt) = layout::REFERENCE_WINDOW;
    VisualTestContext::from_window(h.any, cx).simulate_resize(size(px(w), px(hgt)));
    let ws = h.dir.join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    for f in ["a.txt", "b.txt"] {
        std::fs::write(ws.join(f), "text\n").unwrap();
    }
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(ws.clone(), window, cx))
        .unwrap();
    cx.run_until_parked();
    h.open(cx, &ws.join("a.txt"));
    run(&h, cx, "workbench.action.problems.focus");
    assert_eq!(drawn(&h, cx), [true; 4]);
    h
}

const ONLY_CHAT: [bool; 4] = [false, false, false, true];

#[gpui::test]
fn the_button_gives_the_chat_the_window_and_gives_it_back(cx: &mut TestAppContext) {
    let h = window(cx);
    let parts = ["explorer", "editor-card", "panel-card", "aux-card"];
    let before = parts.map(|s| h.bounds(cx, s));
    assert!(!h.context_true(cx, "auxiliaryBarMaximized"));
    h.click(cx, "aux-maximize");
    assert_eq!(drawn(&h, cx), ONLY_CHAT);
    assert!(h.context_true(cx, "auxiliaryBarMaximized"));
    assert!(h.context_true(cx, "auxiliaryBarFocus"), "ready to type");
    // From the activity bar to the window's edge.
    let bar = h.bounds(cx, "left-card").expect("the activity bar stays");
    let chat = h.bounds(cx, "aux-card").unwrap();
    assert_eq!(chat.left(), bar.right() + px(layout::CARD_MARGIN));
    assert_eq!(
        chat.right(),
        px(layout::REFERENCE_WINDOW.0 - layout::CARD_MARGIN)
    );
    h.click(cx, "aux-maximize");
    assert_eq!(parts.map(|s| h.bounds(cx, s)), before, "as it was");
    assert!(!h.context_true(cx, "auxiliaryBarMaximized"));
}

#[gpui::test]
fn parts_that_were_hidden_stay_hidden(cx: &mut TestAppContext) {
    let h = window(cx);
    run(&h, cx, "workbench.action.togglePanel");
    run(&h, cx, "workbench.action.toggleAuxiliaryBar");
    // Maximizing shows a hidden chat.
    run(&h, cx, "workbench.action.maximizeAuxiliaryBar");
    assert_eq!(drawn(&h, cx), ONLY_CHAT);
    // `cmd-w` is Restore while the chat is maximized: no editor closes.
    cx.simulate_keystrokes(h.any, "cmd-w");
    cx.run_until_parked();
    assert_eq!(drawn(&h, cx), [true, true, false, true]);
    assert_eq!(h.title(cx), "a.txt — ws");
}

#[gpui::test]
fn opening_a_file_brings_the_editor_back(cx: &mut TestAppContext) {
    let h = window(cx);
    for file in ["b.txt", "b.txt"] {
        run(&h, cx, "workbench.action.maximizeAuxiliaryBar");
        assert_eq!(drawn(&h, cx), ONLY_CHAT);
        // The second time it is the active editor already.
        h.open(cx, &h.dir.join("ws").join(file));
        assert_eq!(drawn(&h, cx), [true; 4]);
        assert_eq!(h.title(cx), "b.txt — ws");
    }
}

#[gpui::test]
fn showing_or_hiding_a_part_ends_it(cx: &mut TestAppContext) {
    let h = window(cx);
    for (command, after) in [
        ("workbench.action.toggleSidebarVisibility", [true; 4]),
        ("workbench.view.search", [false, true, true, true]),
        ("workbench.view.explorer", [true; 4]),
        ("workbench.action.togglePanel", [true; 4]),
        (
            "workbench.action.toggleAuxiliaryBar",
            [true, true, true, false],
        ),
    ] {
        run(&h, cx, "workbench.action.maximizeAuxiliaryBar");
        assert_eq!(drawn(&h, cx), ONLY_CHAT, "before {command}");
        run(&h, cx, command);
        assert_eq!(drawn(&h, cx), after, "{command}");
        assert!(!h.context_true(cx, "auxiliaryBarMaximized"), "{command}");
    }
}

#[gpui::test]
fn closing_the_command_palette_keeps_it(cx: &mut TestAppContext) {
    let h = window(cx);
    run(&h, cx, "workbench.action.maximizeAuxiliaryBar");
    run(&h, cx, "workbench.action.showCommands");
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert_eq!(drawn(&h, cx), ONLY_CHAT);
    assert!(h.context_true(cx, "auxiliaryBarFocus"));
}

#[gpui::test]
fn zen_mode_leaves_the_layout_from_before(cx: &mut TestAppContext) {
    let h = window(cx);
    run(&h, cx, "workbench.action.maximizeAuxiliaryBar");
    run(&h, cx, "workbench.action.toggleZenMode");
    assert_eq!(drawn(&h, cx), [false, true, false, false]);
    run(&h, cx, "workbench.action.toggleZenMode");
    assert_eq!(drawn(&h, cx), [true; 4]);
}

#[gpui::test]
fn a_reopened_window_is_still_maximized(cx: &mut TestAppContext) {
    let h = window(cx);
    run(&h, cx, "workbench.action.maximizeAuxiliaryBar");
    let session: WindowSession = h
        .window
        .update(cx, |wb, window, cx| {
            nv_shell::session::capture_window(wb, window, cx)
        })
        .unwrap();
    // Through the file's format.
    let text = serde_json::to_string(&session).unwrap();
    let session: WindowSession = serde_json::from_str(&text).unwrap();
    assert_ne!(session.layout, LayoutSession::default());
    let h2 = setup(cx);
    h2.window
        .update(cx, |wb, window, cx| {
            wb.restore_session(session, true, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(drawn(&h2, cx), ONLY_CHAT);
    run(&h2, cx, "workbench.action.restoreAuxiliaryBar");
    assert_eq!(drawn(&h2, cx), [true; 4]);
    assert_eq!(h2.title(cx), "a.txt — ws", "the tab came back too");
}

/// 1.151.1 at the user's window: the conversation is centred, at most 950 px wide, with the
/// sessions at the outer edge.
#[gpui::test]
fn with_room_the_chat_is_a_column_with_the_sessions_beside_it(cx: &mut TestAppContext) {
    let h = window(cx);
    assert!(h.bounds(cx, "chat-sessions").is_none(), "no room");
    h.click(cx, "aux-maximize");
    let card = h.bounds(cx, "aux-card").unwrap();
    let list = h.bounds(cx, "chat-sessions").expect("the sessions");
    let chat = h.bounds(cx, "chat-column").unwrap();
    assert_eq!(list.right(), card.right() - px(1.));
    assert_eq!(list.size.width, px(301.));
    assert_eq!(chat.size.width, px(950.));
    let (before, after) = (
        chat.left() - card.left() - px(1.),
        list.left() - chat.right(),
    );
    assert!((before - after).abs() <= px(1.), "{before:?} {after:?}");
    // The history button hides and shows the list.
    h.click(cx, "aux-chat-history");
    assert!(h.bounds(cx, "chat-sessions").is_none());
    h.click(cx, "aux-chat-history");
    assert!(h.bounds(cx, "chat-sessions").is_some());
    h.click(cx, "chat-sessions-hide");
    assert!(h.bounds(cx, "chat-sessions").is_none());
}
