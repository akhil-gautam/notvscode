//! Explorer file operations: New File / New Folder / Rename in the inline box with
//! validation, delete with VS Code's confirmation, and drag and drop moves.
use crate::support;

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
                    (
                        rel,
                        d.is_dirty(cx),
                        d.primary_view().read(cx).editor().text(),
                    )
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
            "You are replacing b.txt with unsaved changes. Do you want to continue?".to_string(),
            "Your changes will be lost if you don't save them.".to_string()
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

/// Deleting a file with unsaved changes says so first (VS Code's `dirtyMessageFileDelete`)
/// and that one question is the confirmation; the unsaved editor goes with the file.
#[gpui::test]
fn deleting_an_unsaved_file_warns_about_its_changes(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.open(cx, &ws.join("b.txt"));
    cx.simulate_input(h.any, "edit ");
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    select(&h, cx, "b.txt");
    cx.simulate_keystrokes(h.any, "cmd-backspace");
    assert_eq!(
        cx.pending_prompt(),
        Some((
            "You are deleting b.txt with unsaved changes. Do you want to continue?".to_string(),
            "Your changes will be lost if you don't save them.".to_string()
        ))
    );
    cx.simulate_prompt_answer("Move to Trash");
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt(), "no second question");
    assert!(!ws.join("b.txt").exists());
    in_fake_trash(&ws.join("b.txt"));
    assert!(documents(&h, cx, &ws).is_empty());
    // A folder counts its unsaved files.
    h.open(cx, &ws.join("src/main.rs"));
    cx.simulate_input(h.any, "x");
    h.open(cx, &ws.join("src/deep/inner.rs"));
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    select(&h, cx, "src");
    cx.simulate_keystrokes(h.any, "alt-cmd-backspace");
    assert_eq!(
        cx.pending_prompt().map(|p| p.0),
        Some(
            "You are deleting a folder src with unsaved changes in 2 files. Do you want to continue?"
                .to_string()
        )
    );
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(ws.join("src").exists());
    // One unsaved file (`dirtyMessageFolderOneDelete`).
    h.open(cx, &ws.join("src/deep/inner.rs"));
    cx.simulate_keystrokes(h.any, "cmd-z");
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    cx.run_until_parked();
    select(&h, cx, "src");
    cx.simulate_keystrokes(h.any, "alt-cmd-backspace");
    assert_eq!(
        cx.pending_prompt().map(|p| p.0),
        Some(
            "You are deleting a folder src with unsaved changes in 1 file. Do you want to continue?"
                .to_string()
        )
    );
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
}

/// After a delete the selection moves on from the deleted row, even when it was moved
/// while the question was up.
#[gpui::test]
fn a_delete_selects_the_row_after_the_deleted_one(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    select(&h, cx, "A.txt");
    cx.simulate_keystrokes(h.any, "cmd-backspace");
    select(&h, cx, "docs");
    cx.simulate_prompt_answer("Move to Trash");
    cx.run_until_parked();
    assert!(!ws.join("A.txt").exists());
    in_fake_trash(&ws.join("A.txt"));
    assert_eq!(selected(&h, cx).as_deref(), Some("b.txt"));
    // An expanded folder passes it past its own rows.
    select(&h, cx, "docs");
    cx.simulate_keystrokes(h.any, "right");
    cx.run_until_parked();
    assert_eq!(tree(&h, cx)[..2], ["docs/", "  guide.md"]);
    cx.simulate_keystrokes(h.any, "cmd-backspace");
    cx.simulate_prompt_answer("Move to Trash");
    cx.run_until_parked();
    assert!(!ws.join("docs").exists());
    assert!(in_fake_trash(&ws.join("docs")).join("guide.md").exists());
    assert_eq!(selected(&h, cx).as_deref(), Some("src"));
}

/// `path` went to the test fuse's fake Trash (P7-TRASH-FUSE), not the user's real one:
/// where it is now.
fn in_fake_trash(path: &std::path::Path) -> std::path::PathBuf {
    let at = nv_workspace::trash_fuse::fake_trash_location(path)
        .unwrap_or_else(|| panic!("{} did not go to the fake Trash", path.display()));
    assert!(at.exists(), "{}", at.display());
    at
}

/// A folder dropped into its own subtree is refused before any question (VS Code shows
/// no drop target there); new and renamed files reach Quick Open's index at once.
#[gpui::test]
fn a_folder_cannot_be_dropped_into_itself_and_new_files_are_indexed(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    select(&h, cx, "src");
    cx.simulate_keystrokes(h.any, "right");
    cx.run_until_parked();
    let rows = tree(&h, cx);
    assert_eq!(rows[2], "  deep/");
    drag_row(&h, cx, "explorer-row-1", "explorer-row-2"); // src/ onto src/deep/
    assert!(!cx.has_pending_prompt());
    assert!(ws.join("src/deep").is_dir());
    let indexed = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.indexed_files())
            .unwrap()
            .unwrap_or_default()
    };
    select(&h, cx, "docs");
    run(&h, cx, "explorer.newFile");
    cx.simulate_input(h.any, "fresh.md");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert!(indexed(&h, cx).contains(&"docs/fresh.md".to_string()));
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    select(&h, cx, "docs/fresh.md");
    cx.simulate_keystrokes(h.any, "enter");
    cx.simulate_keystrokes(h.any, "cmd-a");
    cx.simulate_input(h.any, "renamed.md");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    let files = indexed(&h, cx);
    assert!(files.contains(&"docs/renamed.md".to_string()), "{files:?}");
    assert!(!files.contains(&"docs/fresh.md".to_string()));
}

/// Replace and delete find a file's editors by the file, not by how its path was spelled:
/// another letter case on a case-insensitive volume, or a path through a symlink.
#[gpui::test]
fn replace_and_delete_find_editors_by_the_file_they_show(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    // A symlinked path to src/, outside the workspace.
    let alias = h.dir.join("alias");
    std::os::unix::fs::symlink(ws.join("src"), &alias).unwrap();
    h.open(cx, &alias.join("main.rs"));
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    select(&h, cx, "src");
    cx.simulate_keystrokes(h.any, "alt-cmd-backspace");
    assert_eq!(
        cx.pending_prompt().map(|p| p.1),
        Some("Your changes will be lost if you don't save them.".to_string()),
        "the unsaved editor is under the deleted folder"
    );
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    assert!(!ws.join("src").exists());
    assert!(documents(&h, cx, &ws).is_empty());

    if !ws.join("B.TXT").exists() {
        return; // a case-sensitive volume: `B.txt` is another file
    }
    std::fs::write(ws.join("docs/b.txt"), "dest").unwrap();
    // The same file as docs/b.txt, spelled another way.
    h.open(cx, &ws.join("docs/B.txt"));
    h.open(cx, &ws.join("b.txt"));
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    cx.run_until_parked();
    let rows = tree(&h, cx);
    let b = rows.iter().rposition(|r| r == "b.txt").unwrap();
    let from: &'static str = format!("explorer-row-{b}").leak();
    drag_row(&h, cx, from, "explorer-row-0");
    cx.simulate_prompt_answer("Move");
    cx.run_until_parked();
    cx.simulate_prompt_answer("Replace");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(ws.join("docs/b.txt")).unwrap(), "b");
    assert_eq!(
        documents(&h, cx, &ws),
        [("docs/b.txt".to_string(), false, "b".to_string())],
        "one editor for the file"
    );
}

/// A symlink entry is the link, not the file it points to: deleting it, or replacing it
/// with a drop, leaves the editors open on its target (and their unsaved text) alone.
#[gpui::test]
fn deleting_or_replacing_a_symlink_keeps_the_editors_of_its_target(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    std::os::unix::fs::symlink(ws.join("docs/guide.md"), ws.join("link.md")).unwrap();
    std::os::unix::fs::symlink(ws.join("A.txt"), ws.join("docs/b.txt")).unwrap();
    run(&h, cx, "workbench.files.action.refreshFilesExplorer");
    h.open(cx, &ws.join("docs/guide.md"));
    cx.simulate_input(h.any, "x");
    h.open(cx, &ws.join("A.txt"));
    cx.simulate_input(h.any, "y");
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    select(&h, cx, "link.md");
    cx.simulate_keystrokes(h.any, "alt-cmd-backspace");
    assert_eq!(
        cx.pending_prompt(),
        Some((
            "Are you sure you want to permanently delete 'link.md'?".to_string(),
            "This action is irreversible!".to_string()
        )),
        "no unsaved changes are deleted"
    );
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    assert!(std::fs::symlink_metadata(ws.join("link.md")).is_err());
    assert!(ws.join("docs/guide.md").is_file());
    // b.txt onto docs/, replacing the link docs/b.txt (to A.txt).
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    cx.run_until_parked();
    let rows = tree(&h, cx);
    let b = rows.iter().rposition(|r| r == "b.txt").unwrap();
    let docs = rows.iter().position(|r| r == "docs/").unwrap();
    let from: &'static str = format!("explorer-row-{b}").leak();
    let to: &'static str = format!("explorer-row-{docs}").leak();
    drag_row(&h, cx, from, to);
    cx.simulate_prompt_answer("Move");
    cx.run_until_parked();
    cx.simulate_prompt_answer("Replace");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(ws.join("docs/b.txt")).unwrap(), "b");
    assert_eq!(std::fs::read_to_string(ws.join("A.txt")).unwrap(), "a");
    assert_eq!(
        documents(&h, cx, &ws),
        [
            ("docs/guide.md".to_string(), true, "x# guide\n".to_string()),
            ("A.txt".to_string(), true, "ya".to_string()),
        ],
        "both target editors stay, unsaved"
    );
}

/// A rename or move takes along the editors of the moved file however their path was
/// spelled: through a symlink, or in another letter case on a case-insensitive volume.
#[gpui::test]
fn a_rename_moves_editors_opened_through_a_symlink_or_another_case(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    let alias = h.dir.join("alias");
    std::os::unix::fs::symlink(ws.join("docs"), &alias).unwrap();
    h.open(cx, &alias.join("guide.md"));
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    select(&h, cx, "docs");
    cx.simulate_keystrokes(h.any, "enter");
    assert_eq!(edit_text(&h, cx).map(|e| e.0).as_deref(), Some("docs"));
    cx.simulate_keystrokes(h.any, "cmd-a");
    cx.simulate_input(h.any, "manual");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert!(ws.join("manual/guide.md").is_file());
    assert_eq!(
        documents(&h, cx, &ws),
        [(
            "manual/guide.md".to_string(),
            true,
            "x# guide\n".to_string()
        )],
        "the editor opened through the link follows the folder"
    );
    if !ws.join("B.TXT").exists() {
        return; // a case-sensitive volume: `B.TXT` is another file
    }
    h.open(cx, &ws.join("B.TXT"));
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    select(&h, cx, "b.txt");
    cx.simulate_keystrokes(h.any, "enter");
    cx.simulate_keystrokes(h.any, "cmd-a");
    cx.simulate_input(h.any, "c.txt");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert!(ws.join("c.txt").is_file());
    let docs = documents(&h, cx, &ws);
    assert_eq!(docs[1], ("c.txt".to_string(), false, "b".to_string()));
    assert_eq!(h.title(cx), "c.txt — ws");
}

/// A case-only rename (the same entry on a case-insensitive volume) moves the editors
/// opened in another case or through a symlink, and their identity with them: opening the
/// new name again finds the same editor.
#[gpui::test]
fn a_case_only_rename_moves_editors_opened_through_an_alias(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    if !ws.join("B.TXT").exists() {
        return; // a case-sensitive volume: `B.txt` is another file
    }
    let alias = h.dir.join("alias");
    std::os::unix::fs::symlink(ws.join("docs"), &alias).unwrap();
    h.open(cx, &ws.join("B.TXT"));
    cx.simulate_input(h.any, "x");
    h.open(cx, &alias.join("guide.md"));
    cx.simulate_input(h.any, "y");
    // A rename leaves the focus in the explorer.
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    for (entry, name) in [("b.txt", "B.txt"), ("docs", "Docs")] {
        select(&h, cx, entry);
        cx.simulate_keystrokes(h.any, "enter");
        cx.simulate_keystrokes(h.any, "cmd-a");
        cx.simulate_input(h.any, name);
        cx.simulate_keystrokes(h.any, "enter");
        cx.run_until_parked();
    }
    let names: Vec<_> = std::fs::read_dir(&ws)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    assert!(names.contains(&"B.txt".to_string()) && names.contains(&"Docs".to_string()));
    let both = [
        ("B.txt".to_string(), true, "xb".to_string()),
        ("Docs/guide.md".to_string(), true, "y# guide\n".to_string()),
    ];
    assert_eq!(
        documents(&h, cx, &ws),
        both,
        "both editors follow the new case"
    );
    h.open(cx, &ws.join("B.txt"));
    h.open(cx, &ws.join("Docs/guide.md"));
    assert_eq!(
        documents(&h, cx, &ws),
        both,
        "the new names open the same editors"
    );
}

/// A dangling symlink is only the link: deleting it touches no editor, not even one open
/// on the (deleted) file it points to.
#[gpui::test]
fn deleting_a_dangling_symlink_matches_no_editors(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    std::fs::write(ws.join("gone.txt"), "g").unwrap();
    h.open(cx, &ws.join("gone.txt"));
    cx.simulate_input(h.any, "x");
    std::fs::remove_file(ws.join("gone.txt")).unwrap();
    std::os::unix::fs::symlink(ws.join("gone.txt"), ws.join("dangling")).unwrap();
    run(&h, cx, "workbench.files.action.refreshFilesExplorer");
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    select(&h, cx, "dangling");
    cx.simulate_keystrokes(h.any, "alt-cmd-backspace");
    assert_eq!(
        cx.pending_prompt(),
        Some((
            "Are you sure you want to permanently delete 'dangling'?".to_string(),
            "This action is irreversible!".to_string()
        )),
        "no unsaved changes are deleted"
    );
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    assert!(std::fs::symlink_metadata(ws.join("dangling")).is_err());
    assert_eq!(
        documents(&h, cx, &ws),
        [("gone.txt".to_string(), true, "xg".to_string())]
    );
}

/// Deleting a symlink to a folder removes the link: the editors open in the folder it
/// points to stay, unsaved.
#[gpui::test]
fn deleting_a_symlink_to_a_folder_keeps_the_editors_of_the_folder(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    std::os::unix::fs::symlink(ws.join("docs"), ws.join("docslink")).unwrap();
    run(&h, cx, "workbench.files.action.refreshFilesExplorer");
    h.open(cx, &ws.join("docs/guide.md"));
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    select(&h, cx, "docslink");
    cx.simulate_keystrokes(h.any, "alt-cmd-backspace");
    assert_eq!(
        cx.pending_prompt(),
        Some((
            // A link to a folder is a folder in the explorer (VS Code's stat follows it).
            "Are you sure you want to permanently delete 'docslink' and its contents?".to_string(),
            "This action is irreversible!".to_string()
        )),
        "no unsaved changes are deleted"
    );
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    assert!(std::fs::symlink_metadata(ws.join("docslink")).is_err());
    assert!(ws.join("docs/guide.md").is_file());
    assert_eq!(
        documents(&h, cx, &ws),
        [("docs/guide.md".to_string(), true, "x# guide\n".to_string())]
    );
}

/// Renaming a folder takes along the editors opened through a symlink inside it; the
/// link's target is unchanged, so they stay the same documents.
#[gpui::test]
fn renaming_a_folder_moves_the_editors_opened_through_a_link_in_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    std::os::unix::fs::symlink(ws.join("src"), ws.join("docs/code")).unwrap();
    run(&h, cx, "workbench.files.action.refreshFilesExplorer");
    h.open(cx, &ws.join("docs/code/main.rs"));
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    select(&h, cx, "docs");
    cx.simulate_keystrokes(h.any, "enter");
    cx.simulate_keystrokes(h.any, "cmd-a");
    cx.simulate_input(h.any, "manual");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert!(ws.join("manual/code/main.rs").is_file());
    let moved = [(
        "manual/code/main.rs".to_string(),
        true,
        "xfn main() {}\n".to_string(),
    )];
    assert_eq!(documents(&h, cx, &ws), moved);
    h.open(cx, &ws.join("src/main.rs"));
    assert_eq!(
        documents(&h, cx, &ws),
        moved,
        "the target is the same document"
    );
    assert_eq!(h.title(cx), "main.rs — ws");
}

/// The delete itself runs off the UI thread: when the entry has gone from the disk, the
/// tree has not moved on yet (that is the UI thread applying the result).
#[gpui::test]
fn a_delete_is_done_off_the_ui_thread(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    select(&h, cx, "docs");
    cx.simulate_keystrokes(h.any, "alt-cmd-backspace");
    cx.simulate_prompt_answer("Delete");
    while ws.join("docs").exists() && cx.executor().tick() {}
    assert!(!ws.join("docs").exists());
    assert_eq!(selected(&h, cx).as_deref(), Some("docs"), "not applied yet");
    cx.run_until_parked();
    assert_eq!(selected(&h, cx).as_deref(), Some("src"));
}

/// A pasted copy is made off the UI thread, and its result is dropped when the folder
/// was switched meanwhile: the old folder's file does not open in the new window state.
#[gpui::test]
fn a_paste_copies_off_the_ui_thread_and_drops_a_stale_result(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    select(&h, cx, "b.txt");
    run(&h, cx, "filesExplorer.copy");
    select(&h, cx, "docs");
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("filesExplorer.paste", window, cx)
        })
        .unwrap();
    while !ws.join("docs/b.txt").exists() && cx.executor().tick() {}
    assert!(ws.join("docs/b.txt").exists());
    assert!(
        !tree(&h, cx).iter().any(|r| r == "  b.txt"),
        "not applied yet"
    );
    let other = h.dir.join("other");
    std::fs::create_dir_all(&other).unwrap();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(other, window, cx))
        .unwrap();
    cx.run_until_parked();
    let opened = h
        .window
        .update(cx, |wb, _, _| wb.active_document().map(|d| d.file_name()))
        .unwrap();
    assert_eq!(opened, None, "the pasted file of the old folder stays shut");
}

/// A move is made off the UI thread: when it has happened on the disk, the editors of
/// the moved file still point at the old path.
#[gpui::test]
fn a_move_is_done_off_the_ui_thread(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.open(cx, &ws.join("b.txt"));
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    select(&h, cx, "b.txt");
    run(&h, cx, "filesExplorer.cut");
    select(&h, cx, "docs");
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("filesExplorer.paste", window, cx)
        })
        .unwrap();
    while ws.join("b.txt").exists() && cx.executor().tick() {}
    assert!(ws.join("docs/b.txt").exists());
    let path = h
        .window
        .update(cx, |wb, _, _| {
            wb.active_document().and_then(|d| d.path.clone())
        })
        .unwrap();
    assert_eq!(path, Some(ws.join("b.txt")), "not applied yet");
    cx.run_until_parked();
    let path = h
        .window
        .update(cx, |wb, _, _| {
            wb.active_document().and_then(|d| d.path.clone())
        })
        .unwrap();
    assert_eq!(path, Some(ws.join("docs/b.txt")));
}

fn history(cx: &mut TestAppContext, ws: &std::path::Path) -> Vec<std::path::PathBuf> {
    let ws = ws.to_path_buf();
    cx.update(|cx| {
        nv_shell::folder::storage(cx)
            .map(|s| s.editor_history(&ws).to_vec())
            .unwrap_or_default()
    })
}

/// Quick Open's history follows the Explorer: a rename and a move rewrite the entries (a
/// folder's files too) and a delete drops them.
#[gpui::test]
fn quick_open_history_follows_rename_move_and_delete(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    for f in ["b.txt", "src/main.rs", "docs/guide.md"] {
        h.open(cx, &ws.join(f));
        cx.run_until_parked();
    }
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    // Rename b.txt.
    select(&h, cx, "b.txt");
    cx.simulate_keystrokes(h.any, "enter cmd-a");
    cx.simulate_input(h.any, "renamed.txt");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    let hist = history(cx, &ws);
    assert!(hist.contains(&ws.join("renamed.txt")), "{hist:?}");
    assert!(!hist.contains(&ws.join("b.txt")), "{hist:?}");
    // Move the docs folder into src (drag and drop).
    run(&h, cx, "workbench.files.action.collapseExplorerFolders");
    assert_eq!(tree(&h, cx)[..2], ["docs/", "src/"]);
    drag_row(&h, cx, "explorer-row-0", "explorer-row-1");
    cx.simulate_prompt_answer("Move");
    cx.run_until_parked();
    let hist = history(cx, &ws);
    assert!(hist.contains(&ws.join("src/docs/guide.md")), "{hist:?}");
    assert!(!hist.contains(&ws.join("docs/guide.md")), "{hist:?}");
    // Delete src: everything under it leaves.
    select(&h, cx, "src");
    cx.simulate_keystrokes(h.any, "alt-cmd-backspace");
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    let hist = history(cx, &ws);
    assert!(
        !hist.iter().any(|p| p.starts_with(ws.join("src"))),
        "{hist:?}"
    );
    assert!(hist.contains(&ws.join("renamed.txt")), "{hist:?}");
}

/// A renamed file takes the language of its new name; the text and the undo history stay.
#[gpui::test]
fn a_rename_re_detects_the_language(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.open(cx, &ws.join("b.txt"));
    let lang = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.active_view().unwrap().read(cx).editor().language().id
            })
            .unwrap()
    };
    assert_eq!(lang(&h, cx), "plaintext");
    cx.simulate_input(h.any, "fn x() {}");
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    cx.simulate_keystrokes(h.any, "enter cmd-a");
    cx.simulate_input(h.any, "b.rs");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert!(ws.join("b.rs").is_file());
    assert_eq!(lang(&h, cx), "rust");
    assert!(h.text(cx).starts_with("fn x() {}"));
    // Back to a name without a language.
    cx.simulate_keystrokes(h.any, "enter cmd-a");
    cx.simulate_input(h.any, "b.txt");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(lang(&h, cx), "plaintext");
}

/// Every view of a renamed file takes the new language, not only the first.
#[gpui::test]
fn a_rename_re_detects_the_language_in_every_view(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.open(cx, &ws.join("b.txt"));
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    cx.simulate_keystrokes(h.any, "enter cmd-a");
    cx.simulate_input(h.any, "b.rs");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert!(ws.join("b.rs").is_file());
    let languages: Vec<&str> = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_document()
                .unwrap()
                .views()
                .map(|(_, v)| v.read(cx).editor().language().id)
                .collect()
        })
        .unwrap();
    assert_eq!(languages, ["rust", "rust"]);
}
