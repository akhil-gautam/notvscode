//! Explorer file operations: New File / New Folder / Rename in the inline box with
//! validation, delete with VS Code's confirmation, and drag and drop moves.
mod support;

use gpui::TestAppContext;
use support::{Harness, setup};

fn workspace(h: &Harness, cx: &mut TestAppContext) -> std::path::PathBuf {
    let ws = h.dir.join("ws");
    for d in ["src/deep", "docs", ".git", "target"] {
        std::fs::create_dir_all(ws.join(d)).unwrap();
    }
    for (f, text) in [
        ("src/main.rs", "fn main() {}\n"),
        ("src/deep/inner.rs", "// inner\n"),
        ("docs/guide.md", "# guide\n"),
        ("b.txt", "b"),
        ("A.txt", "a"),
        (".gitignore", "target/\n"),
        ("target/out", ""),
        (".git/HEAD", ""),
    ] {
        std::fs::write(ws.join(f), text).unwrap();
    }
    let dir = ws.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
    ws
}

/// Visible rows as `"  name"` (two spaces per level) with `/` after folders and `~` after
/// .gitignored entries.
fn tree(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, _| {
            wb.explorer
                .as_ref()
                .map(|e| {
                    e.tree
                        .rows()
                        .iter()
                        .map(|r| {
                            format!(
                                "{}{}{}{}",
                                "  ".repeat(r.depth),
                                r.name,
                                if r.kind == nv_workspace::EntryKind::Dir {
                                    "/"
                                } else {
                                    ""
                                },
                                if r.ignored { "~" } else { "" }
                            )
                        })
                        .collect()
                })
                .unwrap_or_default()
        })
        .unwrap()
}

fn selected(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    h.window
        .update(cx, |wb, _, _| {
            let e = wb.explorer.as_ref()?;
            let root = e.tree.root().to_path_buf();
            let sel = e.tree.selected()?;
            Some(sel.strip_prefix(&root).ok()?.display().to_string())
        })
        .unwrap()
}

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn select(h: &Harness, cx: &mut TestAppContext, rel: &str) {
    let rel = rel.to_string();
    h.window
        .update(cx, |wb, _, _| {
            let e = wb.explorer.as_mut().unwrap();
            let p = e.tree.root().join(&rel);
            e.tree.select(&p);
        })
        .unwrap();
}

fn edit_text(h: &Harness, cx: &mut TestAppContext) -> Option<(String, std::ops::Range<usize>)> {
    h.window
        .update(cx, |wb, _, cx| {
            let e = wb.explorer.as_ref()?.edit.as_ref()?;
            let i = e.input.read(cx);
            Some((i.text().to_string(), i.selected_range()))
        })
        .unwrap()
}

#[gpui::test]
fn new_file_goes_in_the_selected_folder_and_opens(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-e down");
    assert_eq!(selected(&h, cx).as_deref(), Some("src"));
    run(&h, cx, "explorer.newFile");
    assert!(h.bounds(cx, "explorer-edit").is_some(), "the box is drawn");
    // The box is the folder's first child.
    assert_eq!(tree(&h, cx)[2], "  deep/");
    cx.simulate_input(h.any, "new.rs");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert!(ws.join("src/new.rs").is_file());
    assert_eq!(selected(&h, cx).as_deref(), Some("src/new.rs"));
    assert!(tree(&h, cx).contains(&"  new.rs".to_string()));
    assert_eq!(h.title(cx), "new.rs — ws");
    assert!(h.context_true(cx, "editorTextFocus"));
}

#[gpui::test]
fn an_existing_name_is_refused_and_escape_cancels(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    select(&h, cx, "A.txt");
    run(&h, cx, "explorer.newFile");
    cx.simulate_input(h.any, "b.txt");
    let message = h.bounds(cx, "explorer-edit-message");
    assert!(message.is_some(), "the validation message shows");
    cx.simulate_keystrokes(h.any, "enter");
    assert!(edit_text(&h, cx).is_some(), "Enter is blocked");
    cx.simulate_keystrokes(h.any, "escape");
    assert!(edit_text(&h, cx).is_none());
    assert!(h.context_true(cx, "listFocus"), "focus returns to the tree");
    run(&h, cx, "explorer.newFolder");
    cx.simulate_input(h.any, "x/y");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert!(ws.join("x/y").is_dir());
    assert_eq!(selected(&h, cx).as_deref(), Some("x/y"));
}

#[gpui::test]
fn enter_renames_with_the_name_preselected(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.open(cx, &ws.join("A.txt"));
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    assert_eq!(selected(&h, cx).as_deref(), Some("A.txt"));
    cx.simulate_keystrokes(h.any, "enter");
    assert_eq!(edit_text(&h, cx), Some(("A.txt".to_string(), 0..1)));
    cx.simulate_input(h.any, "C");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert!(ws.join("C.txt").is_file() && !ws.join("A.txt").exists());
    assert_eq!(selected(&h, cx).as_deref(), Some("C.txt"));
    // The open editor follows the file.
    assert_eq!(h.title(cx), "C.txt — ws");
}

#[gpui::test]
fn delete_asks_first(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    select(&h, cx, "b.txt");
    cx.simulate_keystrokes(h.any, "cmd-backspace");
    assert_eq!(
        cx.pending_prompt(),
        Some((
            "Are you sure you want to delete 'b.txt'?".to_string(),
            "You can restore this file from the Trash.".to_string()
        ))
    );
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(ws.join("b.txt").exists());
    select(&h, cx, "docs");
    cx.simulate_keystrokes(h.any, "alt-cmd-backspace");
    assert_eq!(
        cx.pending_prompt(),
        Some((
            "Are you sure you want to permanently delete 'docs' and its contents?".to_string(),
            "This action is irreversible!".to_string()
        ))
    );
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    assert!(!ws.join("docs").exists());
    assert!(!tree(&h, cx).contains(&"docs/".to_string()));
}

#[gpui::test]
fn dragging_onto_a_folder_moves_after_confirming(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.bounds(cx, "explorer");
    let from = h.bounds(cx, "explorer-row-5").unwrap(); // b.txt
    let to = h.bounds(cx, "explorer-row-0").unwrap(); // docs/
    let vcx = &mut gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_down(
        from.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    vcx.simulate_mouse_move(
        to.center(),
        Some(gpui::MouseButton::Left),
        gpui::Modifiers::none(),
    );
    vcx.simulate_mouse_move(
        to.center(),
        Some(gpui::MouseButton::Left),
        gpui::Modifiers::none(),
    );
    vcx.simulate_mouse_up(
        to.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    cx.run_until_parked();
    assert_eq!(
        cx.pending_prompt().map(|p| p.0),
        Some("Are you sure you want to move 'b.txt' into 'docs'?".to_string())
    );
    cx.simulate_prompt_answer("Move");
    cx.run_until_parked();
    assert!(ws.join("docs/b.txt").is_file() && !ws.join("b.txt").exists());
    assert_eq!(selected(&h, cx).as_deref(), Some("docs/b.txt"));
}
