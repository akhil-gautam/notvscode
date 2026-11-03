//! Source Control: finding the folder's repository, the welcome content without one, the
//! status bar's branch item and the activity bar badge. The repositories are real (`git`).
use crate::support;

use gpui::TestAppContext;
use nv_icons::Icon;
use nv_scm::{GroupKind, Status};
use nv_shell::{
    scm::{ScmStatus, badge_text},
    scm_view::{ScmRow, WelcomeLine, parse_welcome, welcome_command},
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

fn status(h: &Harness, cx: &mut TestAppContext) -> ScmStatus {
    h.window
        .update(cx, |wb, _, _| wb.scm.status.clone())
        .unwrap()
}

fn branch(h: &Harness, cx: &mut TestAppContext) -> Option<(Icon, String)> {
    h.window.update(cx, |wb, _, _| wb.scm_branch()).unwrap()
}

fn badge(h: &Harness, cx: &mut TestAppContext) -> usize {
    h.window.update(cx, |wb, _, _| wb.scm_badge()).unwrap()
}

#[test]
fn welcome_lines_are_buttons_or_paragraphs() {
    assert_eq!(
        parse_welcome(
            "Intro text.\n[Open Folder](command:vscode.openFolder)\nRead [our docs](https://x.y)."
        ),
        vec![
            WelcomeLine::Text {
                text: "Intro text.".into(),
                links: vec![]
            },
            WelcomeLine::Button {
                label: "Open Folder".into(),
                target: "command:vscode.openFolder".into()
            },
            WelcomeLine::Text {
                text: "Read our docs.".into(),
                links: vec![(5..13, "https://x.y".into())]
            },
        ]
    );
    // An unclosed link is text.
    assert_eq!(
        parse_welcome("a [b](c"),
        vec![WelcomeLine::Text {
            text: "a [b](c".into(),
            links: vec![]
        }]
    );
    assert_eq!(
        welcome_command("command:git.init?%5Btrue%5D"),
        Some("git.init")
    );
    assert_eq!(
        welcome_command("command:vscode.openFolder"),
        Some("workbench.action.files.openFolder")
    );
    assert_eq!(welcome_command("https://aka.ms/vscode-scm"), None);
}

#[test]
fn badges_count_in_thousands() {
    assert_eq!(badge_text(7), "7");
    assert_eq!(badge_text(999), "999");
    assert_eq!(badge_text(1000), "1K");
    assert_eq!(badge_text(1500), "1K+");
    assert_eq!(badge_text(12000), "12K");
}

#[gpui::test]
fn ctrl_shift_g_shows_the_welcome_without_a_repository(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
    assert_eq!(status(&h, cx), ScmStatus::NoFolder);
    h.bounds(cx, "scm-welcome").expect("the welcome is drawn");
    // VS Code's text: Open Folder, Clone Repository (`git.cloneRecursive`), then the docs line.
    h.bounds(cx, "scm-welcome-button-1").expect("Open Folder");
    h.bounds(cx, "scm-welcome-button-2")
        .expect("Clone Repository");
    h.bounds(cx, "scm-welcome-text-3")
        .expect("the docs line follows");
    assert!(branch(&h, cx).is_none());
    // A folder that is not a repository offers to make one.
    open_folder(&h, cx, &h.dir);
    assert_eq!(status(&h, cx), ScmStatus::NoRepository);
    h.click(cx, "scm-welcome-button-1");
    cx.run_until_parked();
    let ScmStatus::Open { repo, .. } = status(&h, cx) else {
        panic!("Initialize Repository opened no repository");
    };
    assert_eq!(repo.root(), h.dir);
    assert!(h.dir.join(".git").is_dir());
    // Before the first commit the item shows the unborn branch.
    let (icon, label) = branch(&h, cx).expect("the branch item shows");
    assert_eq!(icon, Icon::GitBranch);
    assert_eq!(
        label,
        git(&h.dir, &["symbolic-ref", "--short", "HEAD"]).trim()
    );
    h.bounds(cx, "status-branch")
        .expect("drawn in the status bar");
}

#[gpui::test]
fn the_branch_item_and_badge_follow_the_status(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_all(&h.dir, "first");
    open_folder(&h, cx, &h.dir);
    assert_eq!(branch(&h, cx), Some((Icon::GitBranch, "main".into())));
    assert_eq!(badge(&h, cx), 0);
    assert!(h.bounds(cx, "activity-badge").is_none());
    h.file("a.txt", "two\n");
    h.file("new.txt", "new\n");
    run(&h, cx, "git.refresh");
    assert_eq!(
        branch(&h, cx),
        Some((Icon::GitBranchChanges, "main*".into()))
    );
    assert_eq!(badge(&h, cx), 2);
    h.bounds(cx, "activity-badge").expect("the badge shows");
    // The tooltip adds the badge's description (`computeTitle`).
    let title = h
        .window
        .update(cx, |wb, _, cx| {
            wb.activity_title(Icon::SourceControl, "Source Control", cx)
        })
        .unwrap();
    assert!(title.ends_with(") - 2 pending changes"), "{title}");
    git(&h.dir, &["add", "new.txt"]);
    run(&h, cx, "git.refresh");
    assert_eq!(
        branch(&h, cx),
        Some((Icon::GitBranchStagedChanges, "main*+".into()))
    );
    // Detached HEAD shows the short commit.
    git(&h.dir, &["stash", "-q"]);
    git(&h.dir, &["checkout", "-q", "--detach"]);
    run(&h, cx, "git.refresh");
    let head = git(&h.dir, &["rev-parse", "HEAD"]);
    assert_eq!(
        branch(&h, cx),
        Some((Icon::GitCommit, head[..8].to_string()))
    );
}

#[gpui::test]
fn a_repository_above_the_folder_opens_when_asked(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    let sub = h.dir.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(sub.join("f.txt"), "x\n").unwrap();
    open_folder(&h, cx, &sub);
    assert!(matches!(status(&h, cx), ScmStatus::ParentRepository(_)));
    assert!(branch(&h, cx).is_none());
    run(&h, cx, "workbench.view.scm");
    h.click(cx, "scm-welcome-button-1");
    cx.run_until_parked();
    let ScmStatus::Open { repo, state } = status(&h, cx) else {
        panic!("Open Repository opened nothing");
    };
    assert_eq!(repo.root(), h.dir);
    assert_eq!(state.working_tree.len(), 1);
}

#[gpui::test]
fn a_repository_that_goes_away_is_dropped(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    open_folder(&h, cx, &h.dir);
    assert!(matches!(status(&h, cx), ScmStatus::Open { .. }));
    std::fs::remove_dir_all(h.dir.join(".git")).unwrap();
    run(&h, cx, "git.refresh");
    assert_eq!(status(&h, cx), ScmStatus::NoRepository);
    assert!(branch(&h, cx).is_none());
}

#[gpui::test]
fn only_the_last_folder_opened_counts(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    let plain = tempfile::tempdir().unwrap();
    let plain_path = plain.path().canonicalize().unwrap();
    let (a, b) = (h.dir.clone(), plain_path.clone());
    // Git is read only in a trusted folder.
    let trusted = plain_path.clone();
    cx.update(|cx| {
        nv_shell::folder::update_storage(cx, move |s| {
            s.workspace_trust.set_paths_trust(&[trusted], true)
        })
    });
    // Both discoveries are in flight; the first one's result is stale when it lands.
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_folder(a, window, cx);
            wb.open_folder(b, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(status(&h, cx), ScmStatus::NoRepository);
    run(&h, cx, "workbench.action.closeFolder");
    assert_eq!(status(&h, cx), ScmStatus::NoFolder);
}

fn rows(h: &Harness, cx: &mut TestAppContext) -> Vec<(ScmRow, Option<(String, Status)>)> {
    h.window
        .update(cx, |wb, _, _| {
            let state = wb.scm.state().cloned().unwrap_or_default();
            wb.scm_rows()
                .into_iter()
                .map(|row| {
                    let file = match row {
                        ScmRow::Resource(kind, i) => state.group(kind).get(i).map(|r| {
                            let rel = r.path.strip_prefix(&h.dir).unwrap();
                            (rel.display().to_string(), r.status)
                        }),
                        ScmRow::Group(_) => None,
                    };
                    (row, file)
                })
                .collect()
        })
        .unwrap()
}

#[gpui::test]
fn the_changes_view_lists_groups_and_files(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed_repo(&h, cx);
    use GroupKind::*;
    assert_eq!(
        rows(&h, cx),
        vec![
            (ScmRow::Group(Index), None),
            (
                ScmRow::Resource(Index, 0),
                Some(("c.txt".into(), Status::IndexAdded))
            ),
            (ScmRow::Group(WorkingTree), None),
            (
                ScmRow::Resource(WorkingTree, 0),
                Some(("a.txt".into(), Status::Modified))
            ),
            (
                ScmRow::Resource(WorkingTree, 1),
                Some(("b.txt".into(), Status::Deleted))
            ),
            (
                ScmRow::Resource(WorkingTree, 2),
                Some(("d/e.txt".into(), Status::Untracked))
            ),
        ]
    );
    for selector in [
        "scm-header",
        "scm-input",
        "scm-commit-button",
        "scm-count-index",
        "scm-count-workingTree",
        "scm-letter-1",
    ] {
        h.bounds(cx, selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"));
    }
    // Ctrl+Shift+G focuses the commit input, whose scoped key is set.
    assert!(h.context_true(cx, "scmRepository"));
    let placeholder = h
        .window
        .update(cx, |wb, _, cx| wb.scm_placeholder(cx))
        .unwrap();
    assert_eq!(placeholder, "Message (\u{2318}Enter to commit on \"main\")");
    // Rows are 22px and the input row 34px.
    let input = h.bounds(cx, "scm-input").unwrap();
    assert_eq!(f32::from(input.size.height), 26.);
    let row = h.bounds(cx, "scm-row-0").unwrap();
    assert_eq!(f32::from(row.size.height), 22.);
}

#[gpui::test]
fn groups_collapse_and_rows_open_their_changes(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed_repo(&h, cx);
    h.click(cx, "scm-row-0");
    assert_eq!(rows(&h, cx)[1].0, ScmRow::Group(GroupKind::WorkingTree));
    h.click(cx, "scm-row-0");
    assert_eq!(rows(&h, cx).len(), 6);
    // A single click previews the change and keeps focus in the list.
    h.click(cx, "scm-row-3");
    let (tabs, preview) = h
        .window
        .update(cx, |wb, _, cx| {
            let doc = wb.active_document().map(|d| d.file_name());
            (wb.documents.len(), doc.zip(Some(wb.context(cx))))
        })
        .unwrap();
    assert_eq!(tabs, 1);
    let (title, ctx) = preview.unwrap();
    assert_eq!(title, "a.txt (Working Tree)");
    assert!(!ctx.is_true("editorTextFocus"), "the list keeps focus");
    assert!(!ctx.is_true("scmRepository"));
    // A deleted file's change replaces the preview.
    h.click(cx, "scm-row-4");
    assert_eq!(h.tabs(cx), 1);
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb
                .scm
                .view
                .as_ref()
                .unwrap()
                .selected
                .clone())
            .unwrap(),
        Some((GroupKind::WorkingTree, h.dir.join("b.txt")))
    );
}

#[gpui::test]
fn a_clean_repository_shows_an_empty_changes_group(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_all(&h.dir, "first");
    git(&h.dir, &["checkout", "-q", "--detach"]);
    open_folder(&h, cx, &h.dir);
    run(&h, cx, "workbench.view.scm");
    assert_eq!(
        rows(&h, cx),
        vec![(ScmRow::Group(GroupKind::WorkingTree), None)]
    );
    let head = git(&h.dir, &["rev-parse", "HEAD"]);
    let placeholder = h
        .window
        .update(cx, |wb, _, cx| wb.scm_placeholder(cx))
        .unwrap();
    assert_eq!(
        placeholder,
        format!("Message (\u{2318}Enter to commit on \"{}\")", &head[..8])
    );
}

#[gpui::test]
fn a_repository_made_later_is_found(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_folder(&h, cx, &h.dir);
    assert_eq!(status(&h, cx), ScmStatus::NoRepository);
    // `git init` in the terminal: the watcher reports the new .git folder.
    init_repo(&h.dir);
    let changed = vec![h.dir.join("a.txt")];
    h.window
        .update(cx, |wb, window, cx| {
            wb.on_disk_changes(&changed, false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        status(&h, cx),
        ScmStatus::NoRepository,
        "a change outside .git does not look again"
    );
    let changed = vec![h.dir.join(".git").join("HEAD")];
    h.window
        .update(cx, |wb, window, cx| {
            wb.on_disk_changes(&changed, false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(
        matches!(status(&h, cx), ScmStatus::Open { .. }),
        "{:?}",
        status(&h, cx)
    );
    assert!(branch(&h, cx).is_some());
    // And, from scratch, on window focus (git.refresh runs the same path).
    std::fs::remove_dir_all(h.dir.join(".git")).unwrap();
    run(&h, cx, "git.refresh");
    assert_eq!(status(&h, cx), ScmStatus::NoRepository);
    init_repo(&h.dir);
    run(&h, cx, "git.refresh");
    assert!(matches!(status(&h, cx), ScmStatus::Open { .. }));
}

#[gpui::test]
fn a_failing_status_keeps_the_repository(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    commit_all(&h.dir, "first");
    // A different size: once the index is rewritten, git trusts its cached stat (whole
    // seconds) for a same-size edit made in the same second.
    h.file("a.txt", "second\n");
    open_folder(&h, cx, &h.dir);
    assert_eq!(badge(&h, cx), 1);
    // One `git status` fails (a corrupt index): the repository and its last status stay.
    let index = std::fs::read(h.dir.join(".git/index")).unwrap();
    std::fs::write(h.dir.join(".git/index"), b"garbage").unwrap();
    run(&h, cx, "git.refresh");
    let ScmStatus::Open { repo, .. } = status(&h, cx) else {
        panic!("the repository was dropped: {:?}", status(&h, cx));
    };
    assert_eq!(repo.root(), h.dir);
    assert_eq!(badge(&h, cx), 1, "the last status is kept");
    let message = h.status_message(cx).unwrap_or_default();
    assert!(message.starts_with("Git: "), "{message}");
    assert!(branch(&h, cx).is_some());
    // Once git can read it again, the status follows.
    std::fs::write(h.dir.join(".git/index"), index).unwrap();
    h.file("b.txt", "new\n");
    run(&h, cx, "git.refresh");
    assert_eq!(badge(&h, cx), 2);
}
