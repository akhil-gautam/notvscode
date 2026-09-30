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
    // A file created at the old name is another file, not the renamed one's editor.
    std::fs::write(ws.join("A.txt"), "new A").unwrap();
    h.open(cx, &ws.join("A.txt"));
    assert_eq!(h.title(cx), "A.txt — ws");
    assert_eq!(h.text(cx), "new A");
    assert_eq!(h.tabs(cx), 2);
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

/// Drag tree row `from` onto row `to` (indexes of the drawn rows).
fn drag_row(h: &Harness, cx: &mut TestAppContext, from: &'static str, to: &'static str) {
    h.bounds(cx, "explorer");
    let from = h.bounds(cx, from).unwrap();
    let to = h.bounds(cx, to).unwrap();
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
}

/// Every open document as (path relative to `ws`, dirty, text).
fn documents(
    h: &Harness,
    cx: &mut TestAppContext,
    ws: &std::path::Path,
) -> Vec<(String, bool, String)> {
    let ws = ws.to_path_buf();
    h.window
        .update(cx, |wb, _, cx| {
            wb.documents
                .iter()
                .map(|d| {
                    let rel = d
                        .path
                        .as_deref()
                        .and_then(|p| p.strip_prefix(&ws).ok())
                        .map(|p| p.display().to_string())
                        .unwrap_or_default();
                    (rel, d.is_dirty(cx), d.view.read(cx).editor().text())
                })
                .collect()
        })
        .unwrap()
}

#[gpui::test]
fn dragging_onto_a_folder_moves_after_confirming(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    // An open editor follows the file it shows.
    h.open(cx, &ws.join("b.txt"));
    cx.simulate_input(h.any, "edit ");
    drag_row(&h, cx, "explorer-row-5", "explorer-row-0"); // b.txt onto docs/
    assert_eq!(
        cx.pending_prompt().map(|p| p.0),
        Some("Are you sure you want to move 'b.txt' into 'docs'?".to_string())
    );
    cx.simulate_prompt_answer("Move");
    cx.run_until_parked();
    assert!(ws.join("docs/b.txt").is_file() && !ws.join("b.txt").exists());
    assert_eq!(selected(&h, cx).as_deref(), Some("docs/b.txt"));
    assert_eq!(
        documents(&h, cx, &ws),
        [("docs/b.txt".to_string(), true, "edit b".to_string())]
    );
    assert_eq!(h.title(cx), "b.txt — ws");
    // A file created at the old name is another file.
    std::fs::write(ws.join("b.txt"), "new b").unwrap();
    h.open(cx, &ws.join("b.txt"));
    assert_eq!(h.text(cx), "new b");
    assert_eq!(h.tabs(cx), 2);
}

/// Replacing a file of the same name deletes it for good: its editor closes (its unsaved
/// text went with it, as the dialog warned), leaving one editor for the moved file.
#[gpui::test]
fn a_drop_that_replaces_asks_again_and_closes_the_replaced_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    std::fs::write(ws.join("docs/b.txt"), "dest").unwrap();
    h.open(cx, &ws.join("docs/b.txt"));
    cx.simulate_input(h.any, "EDIT ");
    h.open(cx, &ws.join("b.txt"));
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    cx.run_until_parked();
    // docs/ is expanded by the reveal: docs/, b.txt, guide.md, src/, .gitignore, A.txt, b.txt
    let rows = tree(&h, cx);
    let b = rows.iter().rposition(|r| r == "b.txt").unwrap();
    let from: &'static str = format!("explorer-row-{b}").leak();
    drag_row(&h, cx, from, "explorer-row-0");
    cx.simulate_prompt_answer("Move");
    cx.run_until_parked();
    assert_eq!(
        cx.pending_prompt(),
        Some((
            "A file or folder with the name 'b.txt' already exists in the destination folder. Do you want to replace it?".to_string(),
            "This action is irreversible!".to_string()
        ))
    );
    // Cancel keeps both.
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(ws.join("docs/b.txt")).unwrap(),
        "dest"
    );
    assert!(ws.join("b.txt").exists());
    assert_eq!(documents(&h, cx, &ws).len(), 2);
    drag_row(&h, cx, from, "explorer-row-0");
    cx.simulate_prompt_answer("Move");
    cx.run_until_parked();
    cx.simulate_prompt_answer("Replace");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(ws.join("docs/b.txt")).unwrap(), "b");
    assert!(!ws.join("b.txt").exists());
    assert_eq!(
        documents(&h, cx, &ws),
        [("docs/b.txt".to_string(), false, "b".to_string())]
    );
}
