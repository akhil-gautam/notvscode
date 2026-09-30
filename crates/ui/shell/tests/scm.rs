//! Source Control: finding the folder's repository, the welcome content without one, the
//! status bar's branch item and the activity bar badge. The repositories are real (`git`).
mod support;

use gpui::TestAppContext;
use nv_icons::Icon;
use nv_shell::{
    scm::{ScmStatus, badge_text},
    scm_view::{WelcomeLine, parse_welcome, welcome_command},
};
use std::path::Path;
use support::{Harness, setup};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// `dir` as a repository on `main` with a local identity and no hooks or signing.
fn init_repo(dir: &Path) {
    git(dir, &["init", "-q", "-b", "main"]);
    for (k, v) in [
        ("user.name", "Test"),
        ("user.email", "test@example.com"),
        ("commit.gpgsign", "false"),
        ("core.hooksPath", "/dev/null"),
    ] {
        git(dir, &["config", k, v]);
    }
}

fn commit_all(dir: &Path, message: &str) {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", message]);
}

fn open_folder(h: &Harness, cx: &mut TestAppContext, dir: &Path) {
    let dir = dir.to_path_buf();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
}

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
