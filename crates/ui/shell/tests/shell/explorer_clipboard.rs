//! Explorer Cut, Copy and Paste (`filesExplorer.cut/copy/paste`): a copy lands beside the
//! original under VS Code's `incrementFileName`, a cut moves, and nothing is replaced
//! without asking.
use crate::support;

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

/// The whole row is the file's: the blank space right of a short name selects it too.
#[gpui::test]
fn a_click_right_of_the_name_selects_the_row(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.assert_row_fills(
        cx,
        "explorer-row-3",
        "explorer",
        nv_shell::layout::LIST_ROW_INSET,
    );
    let view = h.bounds(cx, "explorer").unwrap();
    let row = h.bounds(cx, "explorer-row-3").unwrap(); // b.txt
    let at = gpui::point(view.right() - gpui::px(12.), row.center().y);
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_click(at, gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(selected(&h, cx, &ws).as_deref(), Some("b.txt"));
}

/// Click the Explorer row of `rel` (relative to the workspace folder).
fn click_row(h: &Harness, cx: &mut TestAppContext, rel: &str) {
    let rel = rel.to_string();
    let ix = h
        .window
        .update(cx, |wb, _, _| {
            let e = wb.explorer.as_ref().unwrap();
            let path = e.tree.root().join(&rel);
            e.tree.rows().iter().position(|r| r.path == path)
        })
        .unwrap()
        .unwrap_or_else(|| panic!("no row {rel}"));
    let selector: &'static str = format!("explorer-row-{ix}").leak();
    h.click(cx, selector);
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

fn selected(h: &Harness, cx: &mut TestAppContext, ws: &std::path::Path) -> Option<String> {
    let ws = ws.to_path_buf();
    h.window
        .update(cx, |wb, _, _| {
            let sel = wb.explorer.as_ref()?.tree.selected()?;
            Some(sel.strip_prefix(&ws).ok()?.display().to_string())
        })
        .unwrap()
}

/// A replace that would drop the unsaved text of the replaced file's editor says so first
/// (as Delete does), and a cancelled one keeps the file, its editor and the text.
#[gpui::test]
fn replacing_a_file_with_unsaved_changes_warns_and_keeps_them_on_cancel(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    std::fs::write(ws.join("src/b.txt"), "dest").unwrap();
    h.open(cx, &ws.join("src/b.txt"));
    cx.simulate_input(h.any, "EDIT ");
    keys(&h, cx, "shift-cmd-e");
    click_row(&h, cx, "b.txt");
    keys(&h, cx, "cmd-x");
    click_row(&h, cx, "src");
    keys(&h, cx, "cmd-v");
    assert_eq!(
        cx.pending_prompt(),
        Some((
            "You are replacing b.txt with unsaved changes. Do you want to continue?".to_string(),
            "Your changes will be lost if you don't save them.".to_string()
        ))
    );
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(ws.join("src/b.txt")).unwrap(),
        "dest"
    );
    assert!(ws.join("b.txt").exists());
    assert!(
        documents(&h, cx, &ws).contains(&("src/b.txt".to_string(), true, "EDIT dest".to_string())),
        "the unsaved text is still in its editor"
    );
    // Confirmed, it is the user's choice: the file and its editor are replaced.
    keys(&h, cx, "cmd-v");
    cx.simulate_prompt_answer("Replace");
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(ws.join("src/b.txt")).unwrap(),
        "b.txt"
    );
}

/// An editor that only became unsaved while the question was up was not warned about: the
/// replace then leaves everything as it is.
#[gpui::test]
fn text_typed_while_the_replace_question_is_up_is_not_dropped(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    std::fs::write(ws.join("src/b.txt"), "dest").unwrap();
    h.open(cx, &ws.join("src/b.txt"));
    keys(&h, cx, "shift-cmd-e");
    click_row(&h, cx, "b.txt");
    keys(&h, cx, "cmd-x");
    click_row(&h, cx, "src");
    keys(&h, cx, "cmd-v");
    assert_eq!(
        cx.pending_prompt().map(|p| p.0),
        Some("A file or folder with the name 'b.txt' already exists in the destination folder. Do you want to replace it?".to_string())
    );
    h.open(cx, &ws.join("src/b.txt"));
    cx.simulate_input(h.any, "LATE ");
    cx.simulate_prompt_answer("Replace");
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(ws.join("src/b.txt")).unwrap(),
        "dest"
    );
    assert!(ws.join("b.txt").exists());
    assert!(documents(&h, cx, &ws).contains(&(
        "src/b.txt".to_string(),
        true,
        "LATE dest".to_string()
    )));
}

/// `Lln`: the paste target is the selection's folder, but when the selection is the copied
/// entry itself it is that entry's parent, so copying a folder and pasting right away makes
/// `src copy` instead of an error.
#[gpui::test]
fn pasting_with_the_copied_folder_selected_copies_it_beside_itself(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    click_row(&h, cx, "src");
    keys(&h, cx, "cmd-c");
    keys(&h, cx, "cmd-v");
    assert!(!cx.has_pending_prompt(), "no error");
    assert_eq!(
        std::fs::read_to_string(ws.join("src copy/main.rs")).unwrap(),
        "src/main.rs"
    );
    assert!(ws.join("src/main.rs").exists());
    // The same for a file.
    click_row(&h, cx, "b.txt");
    keys(&h, cx, "cmd-c");
    keys(&h, cx, "cmd-v");
    assert!(ws.join("b copy.txt").is_file());
    // A cut folder pasted onto itself stays where it is.
    click_row(&h, cx, "docs");
    keys(&h, cx, "cmd-x");
    keys(&h, cx, "cmd-v");
    assert!(!cx.has_pending_prompt());
    assert!(ws.join("docs/guide.md").exists());
}

/// A copied folder pasted into one of its own subfolders is refused with VS Code's text
/// (`fileToPasteAncestor`), and nothing is created.
#[gpui::test]
fn pasting_a_folder_into_its_own_subfolder_says_it_is_an_ancestor(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    std::fs::create_dir_all(ws.join("src/deep")).unwrap();
    click_row(&h, cx, "src");
    keys(&h, cx, "cmd-c");
    keys(&h, cx, "right"); // expand
    cx.run_until_parked();
    click_row(&h, cx, "src/deep");
    keys(&h, cx, "cmd-v");
    let message = h
        .window
        .update(cx, |wb, _, _| wb.status_message())
        .unwrap()
        .expect("an error is shown");
    assert_eq!(
        message,
        "File to paste is an ancestor of the destination folder"
    );
    assert!(!ws.join("src/deep/src").exists());
}

/// After pasting a single file it is selected and opened (pinned, focus stays in the tree),
/// for a cut as for a copy; a pasted folder is only selected.
#[gpui::test]
fn a_pasted_file_is_selected_and_opened(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    click_row(&h, cx, "b.txt");
    keys(&h, cx, "cmd-c");
    click_row(&h, cx, "docs");
    keys(&h, cx, "cmd-v");
    assert_eq!(selected(&h, cx, &ws).as_deref(), Some("docs/b.txt"));
    assert!(documents(&h, cx, &ws).iter().any(|d| d.0 == "docs/b.txt"));
    assert!(h.context_true(cx, "explorerViewletFocus"), "focus stays");
    // A cut file opens at its new place too.
    click_row(&h, cx, "A.txt");
    keys(&h, cx, "cmd-x");
    click_row(&h, cx, "src");
    keys(&h, cx, "cmd-v");
    assert!(documents(&h, cx, &ws).iter().any(|d| d.0 == "src/A.txt"),);
    // A folder is only selected.
    let before = documents(&h, cx, &ws).len();
    click_row(&h, cx, "docs");
    keys(&h, cx, "cmd-c");
    click_row(&h, cx, "src");
    keys(&h, cx, "cmd-v");
    assert_eq!(selected(&h, cx, &ws).as_deref(), Some("src/docs"));
    assert_eq!(documents(&h, cx, &ws).len(), before);
}

/// `explorerResourceReadonly` follows the folder's real permissions, so Paste is off in
/// one that cannot be written (and Cut off on a read-only entry).
#[cfg(unix)]
#[gpui::test]
fn paste_is_off_in_a_read_only_folder(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt;
    let h = setup(cx);
    let ws = workspace(&h, cx);
    click_row(&h, cx, "b.txt");
    keys(&h, cx, "cmd-c");
    click_row(&h, cx, "docs");
    assert!(!h.context_true(cx, "explorerResourceReadonly"));
    std::fs::set_permissions(ws.join("docs"), std::fs::Permissions::from_mode(0o555)).unwrap();
    click_row(&h, cx, "src");
    click_row(&h, cx, "docs");
    assert!(h.context_true(cx, "explorerResourceReadonly"));
    std::fs::set_permissions(ws.join("docs"), std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Cut a file, delete it, paste: nothing happens and no error is shown.
#[gpui::test]
fn pasting_a_cut_file_that_was_deleted_does_nothing(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    click_row(&h, cx, "b.txt");
    keys(&h, cx, "cmd-x");
    std::fs::remove_file(ws.join("b.txt")).unwrap();
    click_row(&h, cx, "src");
    keys(&h, cx, "cmd-v");
    assert!(!cx.has_pending_prompt());
    assert!(!ws.join("src/b.txt").exists());
}

/// Cutting a file and pasting it into its own folder changes nothing.
#[gpui::test]
fn pasting_a_cut_file_into_its_own_folder_changes_nothing(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    click_row(&h, cx, "src");
    keys(&h, cx, "right");
    click_row(&h, cx, "src/main.rs");
    keys(&h, cx, "cmd-x");
    click_row(&h, cx, "src");
    keys(&h, cx, "cmd-v");
    assert!(!cx.has_pending_prompt());
    assert_eq!(
        std::fs::read_to_string(ws.join("src/main.rs")).unwrap(),
        "src/main.rs"
    );
}

/// Open to the Side on a file that cannot be read leaves no empty group behind.
#[gpui::test]
fn open_to_the_side_of_a_vanished_file_leaves_no_empty_group(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    click_row(&h, cx, "b.txt");
    std::fs::remove_file(ws.join("b.txt")).unwrap();
    keys(&h, cx, "ctrl-enter");
    cx.run_until_parked();
    let groups = h.window.update(cx, |wb, _, _| wb.groups.len()).unwrap();
    assert_eq!(groups, 1);
}

/// The file gets its tab in the side group the moment the command runs (the text arrives
/// later), so the group is never empty, not even for an instant, whether the command made it
/// or it was there already; a load that fails closes the tab and, as for any editor, the
/// group (`closeEmptyGroups`). That is why `explorer_open_to_side` needs no check for a group
/// left empty by a failed open: none can be.
#[gpui::test]
fn open_to_the_side_never_leaves_a_group_empty(cx: &mut TestAppContext) {
    fn tabs_per_group(wb: &nv_shell::Workbench) -> Vec<usize> {
        wb.groups.groups().iter().map(|g| g.tabs().len()).collect()
    }
    for existing in [false, true] {
        let h = setup(cx);
        let ws = workspace(&h, cx);
        let gone = ws.join("A.txt");
        std::fs::remove_file(&gone).unwrap(); // still in the tree
        if existing {
            // An empty group right of the active one (Cmd+2), then back to the first.
            keys(&h, cx, "cmd-2");
            keys(&h, cx, "cmd-1");
            let groups = h.window.update(cx, |wb, _, _| tabs_per_group(wb)).unwrap();
            assert_eq!(groups, [0, 0]);
        }
        h.window
            .update(cx, |wb, window, cx| {
                wb.explorer_open_to_side(Some(gone.clone()), window, cx);
                assert_eq!(tabs_per_group(wb), [0, 1], "existing: {existing}");
            })
            .unwrap();
        cx.run_until_parked();
        let groups = h.window.update(cx, |wb, _, _| tabs_per_group(wb)).unwrap();
        assert_eq!(groups, [0], "the failed load closed its tab and group");
    }
}

/// Pasting into a folder that cannot be written (the command run anyway) fails with the
/// system's message and leaves nothing behind, for a copy and for a cut.
#[cfg(unix)]
#[gpui::test]
fn pasting_into_a_read_only_folder_fails_and_leaves_nothing(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt;
    let h = setup(cx);
    let ws = workspace(&h, cx);
    click_row(&h, cx, "b.txt");
    keys(&h, cx, "cmd-c");
    click_row(&h, cx, "docs");
    std::fs::set_permissions(ws.join("docs"), std::fs::Permissions::from_mode(0o555)).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("filesExplorer.paste", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let message = h.window.update(cx, |wb, _, _| wb.status_message()).unwrap();
    assert!(message.is_some(), "the failure is shown");
    assert_eq!(std::fs::read_dir(ws.join("docs")).unwrap().count(), 1);
    // A cut: the file stays where it was.
    click_row(&h, cx, "A.txt");
    keys(&h, cx, "cmd-x");
    click_row(&h, cx, "docs");
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("filesExplorer.paste", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    std::fs::set_permissions(ws.join("docs"), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(ws.join("A.txt").is_file());
    assert_eq!(std::fs::read_dir(ws.join("docs")).unwrap().count(), 1);
}

/// `explorerResourceReadonly` is what this user can do, not the owner bit: a folder another
/// user owns (`/usr`: root, 0755, owner bit set) is read-only for them, a 0555 one is, and a
/// writable one is not.
#[cfg(unix)]
#[test]
fn read_only_means_the_user_cannot_write_it() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } == 0 {
        return; // root can write anywhere
    }
    let usr = std::path::Path::new("/usr");
    assert_ne!(
        std::fs::metadata(usr).unwrap().permissions().mode() & 0o200,
        0,
        "the probe needs a folder whose owner bit is set"
    );
    assert!(nv_shell::explorer::is_read_only(usr));
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path().join("d");
    std::fs::create_dir(&d).unwrap();
    assert!(!nv_shell::explorer::is_read_only(&d));
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o555)).unwrap();
    assert!(nv_shell::explorer::is_read_only(&d));
    // The owner's class decides for the owner: group write does not help them.
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o070)).unwrap();
    assert!(nv_shell::explorer::is_read_only(&d));
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).unwrap();
    // A name that is not there is not called read-only: the operation will say what is wrong.
    assert!(!nv_shell::explorer::is_read_only(&d.join("gone")));
}

/// The context keys are rebuilt on every keystroke; the selection is stat'ed once, and again
/// after the folder changed on disk.
#[cfg(unix)]
#[gpui::test]
fn the_read_only_check_is_cached_per_selection_until_the_disk_changes(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt;
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.click(cx, "explorer-row-0"); // docs/
    let lookups = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.read_only_lookups())
            .unwrap()
    };
    let before = lookups(cx);
    for _ in 0..5 {
        assert!(!h.context_true(cx, "explorerResourceReadonly"));
    }
    assert_eq!(
        lookups(cx) - before,
        1,
        "one lookup for five context builds"
    );
    // The disk changes: the watcher's batch invalidates the answer.
    std::fs::set_permissions(ws.join("docs"), std::fs::Permissions::from_mode(0o555)).unwrap();
    let changed = vec![ws.join("docs")];
    h.window
        .update(cx, |wb, window, cx| {
            wb.on_disk_changes(&changed, false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let readonly = h.context_true(cx, "explorerResourceReadonly");
    std::fs::set_permissions(ws.join("docs"), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(readonly, "the cached answer outlived a change on disk");
}

/// Selecting the entry again asks the disk again, even for the same path: the answer is for
/// the selection, and a permission changed under it is seen at the next click.
#[cfg(unix)]
#[gpui::test]
fn the_read_only_check_is_asked_again_when_the_selection_changes(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt;
    let h = setup(cx);
    let ws = workspace(&h, cx);
    let lookups = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.read_only_lookups())
            .unwrap()
    };
    h.click(cx, "explorer-row-0"); // docs/
    assert!(!h.context_true(cx, "explorerResourceReadonly"));
    let first = lookups(cx);
    // The same path, selected again (the cache holds exactly this entry).
    std::fs::set_permissions(ws.join("docs"), std::fs::Permissions::from_mode(0o555)).unwrap();
    h.click(cx, "explorer-row-0");
    let readonly = h.context_true(cx, "explorerResourceReadonly");
    std::fs::set_permissions(ws.join("docs"), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(lookups(cx) > first, "the new selection was looked up");
    assert!(readonly, "and it saw the permission change");
}

/// The paste's `preserve_focus` does not outlive the paste: the tree keeps the focus for the
/// pasted file only, and the next editor to open takes it. (Every open reaches
/// `focus_active_editor` at once, which consumes the flag; the reset in `open_pasted` is for
/// an open that ever stops short, so no failing-first test can exist for it.)
#[gpui::test]
fn a_paste_leaves_no_focus_flag_behind(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    click_row(&h, cx, "b.txt");
    keys(&h, cx, "cmd-c");
    click_row(&h, cx, "docs");
    keys(&h, cx, "cmd-v");
    assert!(documents(&h, cx, &ws).iter().any(|d| d.0 == "docs/b.txt"));
    assert!(
        h.context_true(cx, "explorerViewletFocus"),
        "the tree kept the focus"
    );
    assert!(
        !h.window
            .update(cx, |wb, _, _| wb.preserve_focus_pending())
            .unwrap()
    );
    // The next file to open takes the focus.
    h.open(cx, &ws.join("A.txt"));
    assert!(h.context_true(cx, "editorTextFocus"));
}
