//! `git clone` against local bare repositories (`file://` URLs and paths) only: the folder
//! it makes, the progress lines it streams, and the error of a non-empty target.
mod support;

use nv_process::CancelToken;
use nv_scm::{
    ScmError,
    clone::{CloneOptions, clone, progress_of},
};
use support::origin_and_repo;

fn options(url: String, parent: &std::path::Path) -> CloneOptions {
    CloneOptions {
        url,
        parent: parent.to_path_buf(),
        ..CloneOptions::default()
    }
}

#[test]
fn cloning_a_local_bare_repo_creates_the_folder_and_reports_progress() {
    let (bare, _repo) = origin_and_repo();
    let parent = tempfile::tempdir().unwrap();
    // A parent that does not exist yet is created.
    let parent_dir = parent.path().join("made").join("here");
    let url = format!("file://{}", bare.path().display());
    let mut lines = Vec::new();
    let mut percent = 0;
    let dir = clone(
        &options(url, &parent_dir),
        &mut nv_scm::Progress {
            cancel: CancelToken::new(),
            on_line: &mut |l| {
                lines.push(l.to_string());
                percent = progress_of(l, percent);
            },
        },
    )
    .unwrap();
    let name = bare.path().file_name().unwrap().to_str().unwrap();
    assert_eq!(
        dir,
        parent_dir.join(name),
        "the folder is named after the URL"
    );
    assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "one\n");
    // `--progress` makes git print its phases even though stderr is a pipe.
    assert!(
        lines.iter().any(|l| l.contains("Receiving objects")),
        "{lines:?}"
    );
    // No deltas in a three-commit pack: the last phase git prints is "Receiving objects".
    assert_eq!(percent, 60, "{lines:?}");
}

#[test]
fn a_second_clone_of_the_same_url_gets_a_numbered_folder() {
    let (bare, _repo) = origin_and_repo();
    let parent = tempfile::tempdir().unwrap();
    let url = bare.path().display().to_string();
    let run = || {
        clone(
            &options(url.clone(), parent.path()),
            &mut nv_scm::Progress {
                cancel: CancelToken::new(),
                on_line: &mut |_| {},
            },
        )
        .unwrap()
    };
    let first = run();
    let second = run();
    assert_ne!(first, second);
    assert_eq!(
        second.file_name().unwrap().to_str().unwrap(),
        format!("{}-1", first.file_name().unwrap().to_str().unwrap())
    );
}

#[test]
fn recursive_and_branch_reach_git() {
    let (bare, repo) = origin_and_repo();
    repo.git(&["checkout", "-q", "-b", "dev"]);
    repo.write("d.txt", "dev\n");
    repo.commit_all("dev work");
    repo.git(&["push", "-q", "origin", "dev"]);
    let parent = tempfile::tempdir().unwrap();
    let mut o = options(bare.path().display().to_string(), parent.path());
    o.reference = Some("dev".into());
    o.recursive = true;
    o.target_name = Some("checkout".into());
    let dir = clone(
        &o,
        &mut nv_scm::Progress {
            cancel: CancelToken::new(),
            on_line: &mut |_| {},
        },
    )
    .unwrap();
    assert_eq!(dir, parent.path().join("checkout"));
    assert!(dir.join("d.txt").exists(), "the dev branch is checked out");
}

#[test]
fn cloning_into_a_non_empty_existing_directory_fails_with_git_message() {
    let (bare, _repo) = origin_and_repo();
    let parent = tempfile::tempdir().unwrap();
    std::fs::create_dir(parent.path().join("x")).unwrap();
    std::fs::write(parent.path().join("x").join("keep.txt"), "mine").unwrap();
    let mut o = options(bare.path().display().to_string(), parent.path());
    o.target_name = Some("x".into());
    let err = clone(
        &o,
        &mut nv_scm::Progress {
            cancel: CancelToken::new(),
            on_line: &mut |_| {},
        },
    )
    .unwrap_err();
    let ScmError::Git { stderr, .. } = &err else {
        panic!("{err:?}")
    };
    assert!(
        stderr.contains("already exists and is not an empty directory"),
        "{stderr}"
    );
    assert!(
        !stderr.starts_with("Cloning"),
        "git's `Cloning into` line is dropped: {stderr}"
    );
    assert_eq!(
        std::fs::read_to_string(parent.path().join("x").join("keep.txt")).unwrap(),
        "mine",
        "nothing of the user's was touched"
    );
}

#[test]
fn a_missing_repository_fails_with_gits_words() {
    support::isolate();
    let parent = tempfile::tempdir().unwrap();
    let o = options(
        parent.path().join("nope.git").display().to_string(),
        parent.path(),
    );
    let err = clone(
        &o,
        &mut nv_scm::Progress {
            cancel: CancelToken::new(),
            on_line: &mut |_| {},
        },
    )
    .unwrap_err();
    assert!(matches!(err, ScmError::Git { .. }), "{err:?}");
}

#[test]
fn a_token_cancelled_before_the_start_returns_cancelled() {
    let (bare, _repo) = origin_and_repo();
    let parent = tempfile::tempdir().unwrap();
    let cancel = CancelToken::new();
    cancel.cancel();
    let err = clone(
        &options(bare.path().display().to_string(), parent.path()),
        &mut nv_scm::Progress {
            cancel,
            on_line: &mut |_| {},
        },
    )
    .unwrap_err();
    assert!(matches!(err, ScmError::Cancelled { .. }), "{err:?}");
}
