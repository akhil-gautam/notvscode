//! Explorer Cut, Copy and Paste (`filesExplorer.cut/copy/paste`): a copy lands beside the
//! original under VS Code's `incrementFileName`, a cut moves, and nothing is replaced
//! without asking.
mod support;

use gpui::TestAppContext;
use std::path::PathBuf;
use support::{Harness, setup};

/// `docs/guide.md`, `src/main.rs`, `A.txt` and `b.txt`, opened. Rows: docs/, src/, A.txt, b.txt.
fn workspace(h: &Harness, cx: &mut TestAppContext) -> PathBuf {
    let ws = h.dir.join("ws");
    for d in ["src", "docs"] {
        std::fs::create_dir_all(ws.join(d)).unwrap();
    }
    for f in ["src/main.rs", "docs/guide.md", "b.txt", "A.txt"] {
        std::fs::write(ws.join(f), f).unwrap();
    }
    let dir = ws.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
    ws
}

fn keys(h: &Harness, cx: &mut TestAppContext, keys: &'static str) {
    cx.simulate_keystrokes(h.any, keys);
    cx.run_until_parked();
}

#[gpui::test]
fn copy_then_paste_into_a_folder_copies_and_keeps_the_original(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.click(cx, "explorer-row-3"); // b.txt
    keys(&h, cx, "cmd-c");
    assert!(h.context_true(cx, "fileCopied"));
    h.click(cx, "explorer-row-0"); // docs/
    keys(&h, cx, "cmd-v");
    assert_eq!(
        std::fs::read_to_string(ws.join("docs/b.txt")).unwrap(),
        "b.txt"
    );
    assert!(ws.join("b.txt").exists(), "a copy leaves the original");
    // Pasting again never overwrites: VS Code's `incrementFileName`.
    keys(&h, cx, "cmd-v");
    keys(&h, cx, "cmd-v");
    assert!(ws.join("docs/b copy.txt").is_file());
    assert!(ws.join("docs/b copy 2.txt").is_file());
    // A copy stays on the clipboard.
    assert!(h.context_true(cx, "fileCopied"));
}

#[gpui::test]
fn pasting_with_a_file_selected_pastes_beside_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.click(cx, "explorer-row-3"); // b.txt
    keys(&h, cx, "cmd-c");
    h.click(cx, "explorer-row-2"); // A.txt, in the root
    keys(&h, cx, "cmd-v");
    assert!(ws.join("b copy.txt").is_file());
}

#[gpui::test]
fn copying_a_folder_copies_what_is_in_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.click(cx, "explorer-row-1"); // src/
    keys(&h, cx, "cmd-c");
    h.click(cx, "explorer-row-3"); // A.txt (src/ opened: main.rs is row 2): the root
    keys(&h, cx, "cmd-v");
    assert!(ws.join("src copy/main.rs").is_file());
    assert!(ws.join("src/main.rs").is_file());
}

#[gpui::test]
fn cut_then_paste_moves_and_empties_the_clipboard(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.click(cx, "explorer-row-3"); // b.txt
    keys(&h, cx, "cmd-x");
    assert!(h.context_true(cx, "explorerResourceCut"));
    assert!(
        h.bounds(cx, "explorer-cut-3").is_some(),
        "the cut row is dimmed"
    );
    assert!(ws.join("b.txt").exists(), "nothing moves before the paste");
    h.click(cx, "explorer-row-1"); // src/
    keys(&h, cx, "cmd-v");
    assert!(ws.join("src/b.txt").is_file() && !ws.join("b.txt").exists());
    assert!(!h.context_true(cx, "fileCopied"));
    assert!(!h.context_true(cx, "explorerResourceCut"));
}

#[gpui::test]
fn a_cut_open_editor_follows_the_file(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.open(cx, &ws.join("b.txt"));
    keys(&h, cx, "shift-cmd-e");
    h.click(cx, "explorer-row-3");
    keys(&h, cx, "cmd-x");
    h.click(cx, "explorer-row-1");
    keys(&h, cx, "cmd-v");
    assert_eq!(h.title(cx), "b.txt — ws");
    assert_eq!(h.tabs(cx), 1);
}

#[gpui::test]
fn escape_cancels_a_cut(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.click(cx, "explorer-row-3");
    keys(&h, cx, "cmd-x");
    keys(&h, cx, "escape");
    assert!(!h.context_true(cx, "explorerResourceCut"));
    assert!(!h.context_true(cx, "fileCopied"));
    assert!(h.bounds(cx, "explorer-cut-3").is_none());
    h.click(cx, "explorer-row-1");
    keys(&h, cx, "cmd-v");
    assert!(ws.join("b.txt").exists() && !ws.join("src/b.txt").exists());
}

#[gpui::test]
fn a_cut_paste_that_would_replace_asks_first(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    std::fs::write(ws.join("src/b.txt"), "dest").unwrap();
    h.click(cx, "explorer-row-3");
    keys(&h, cx, "cmd-x");
    h.click(cx, "explorer-row-1");
    keys(&h, cx, "cmd-v");
    assert_eq!(
        cx.pending_prompt(),
        Some((
            "A file or folder with the name 'b.txt' already exists in the destination folder. Do you want to replace it?".to_string(),
            "This action is irreversible!".to_string()
        ))
    );
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(ws.join("src/b.txt")).unwrap(),
        "dest"
    );
    assert!(ws.join("b.txt").exists());
    // The cut survives a cancelled paste.
    keys(&h, cx, "cmd-v");
    cx.simulate_prompt_answer("Replace");
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(ws.join("src/b.txt")).unwrap(),
        "b.txt"
    );
    assert!(!ws.join("b.txt").exists());
}

#[gpui::test]
fn pasting_nothing_does_nothing(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.click(cx, "explorer-row-1");
    keys(&h, cx, "cmd-v");
    assert_eq!(std::fs::read_dir(ws.join("src")).unwrap().count(), 1);
}

#[gpui::test]
fn the_keys_are_off_while_a_name_is_being_typed(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.click(cx, "explorer-row-3");
    keys(&h, cx, "enter"); // rename box
    keys(&h, cx, "cmd-x");
    assert!(!h.context_true(cx, "explorerResourceCut"));
    keys(&h, cx, "escape");
    assert!(ws.join("b.txt").exists());
}

#[gpui::test]
fn open_to_the_side_opens_the_file_in_the_next_group(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.open(cx, &ws.join("A.txt"));
    keys(&h, cx, "shift-cmd-e");
    h.click(cx, "explorer-row-3");
    keys(&h, cx, "ctrl-enter");
    let groups: Vec<Vec<String>> = h
        .window
        .update(cx, |wb, _, _| {
            (0..wb.groups.len())
                .map(|g| {
                    wb.group_docs(g)
                        .into_iter()
                        .filter_map(|d| wb.doc(d).map(|d| d.file_name()))
                        .collect()
                })
                .collect()
        })
        .unwrap();
    assert_eq!(groups, [vec!["A.txt"], vec!["b.txt"]]);
    assert_eq!(h.title(cx), "b.txt — ws");
}
