mod support;

use nv_scm::{
    GroupKind, Head, RepoState, Repository, Status,
    status::{StatusEntry, parse_status},
};
use std::path::Path;
use support::TestRepo;

fn entry(x: char, y: char, path: &str, rename: Option<&str>) -> StatusEntry {
    StatusEntry {
        x,
        y,
        path: path.into(),
        rename: rename.map(Into::into),
    }
}

#[test]
fn parses_porcelain_z_output() {
    let raw = b" M a.txt\0R  new.txt\0old.txt\0?? dir/u.txt\0?? nested/\0A  b";
    assert_eq!(
        parse_status(raw),
        vec![
            entry(' ', 'M', "a.txt", None),
            entry('R', ' ', "old.txt", Some("new.txt")),
            entry('?', '?', "dir/u.txt", None),
            entry('A', ' ', "b", None),
        ]
    );
    // A rename cut off before its original path is dropped.
    assert_eq!(parse_status(b"R  new.txt"), vec![]);
    assert_eq!(parse_status(b""), vec![]);
    assert_eq!(parse_status(b"\0\0x\0"), vec![]);
}

#[test]
fn entries_sort_into_groups() {
    let root = Path::new("/r");
    let entries = vec![
        entry('M', 'M', "both.txt", None),
        entry('?', '?', "new.txt", None),
        entry('U', 'U', "conflict.txt", None),
        entry('R', ' ', "old.txt", Some("renamed.txt")),
        entry(' ', 'D', "gone.txt", None),
    ];
    let s = RepoState::new(root, &entries, Head::default(), false);
    let names = |k: GroupKind| {
        s.group(k)
            .iter()
            .map(|r| (r.path.to_string_lossy().into_owned(), r.status))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(GroupKind::Merge),
        vec![("/r/conflict.txt".into(), Status::BothModified)]
    );
    assert_eq!(
        names(GroupKind::Index),
        vec![
            ("/r/both.txt".into(), Status::IndexModified),
            ("/r/renamed.txt".into(), Status::IndexRenamed),
        ]
    );
    assert_eq!(
        names(GroupKind::WorkingTree),
        vec![
            ("/r/both.txt".into(), Status::Modified),
            ("/r/new.txt".into(), Status::Untracked),
            ("/r/gone.txt".into(), Status::Deleted),
        ]
    );
    assert_eq!(
        s.index[1].original.as_deref(),
        Some(Path::new("/r/old.txt"))
    );
    assert_eq!(s.count(), 6);
}

#[test]
fn decorations_are_vs_codes() {
    assert_eq!(Status::Modified.letter(), "M");
    assert_eq!(Status::Untracked.letter(), "U");
    assert_eq!(Status::BothModified.letter(), "!");
    assert_eq!(Status::IndexAdded.text(), "Index Added");
    assert_eq!(
        Status::IndexModified.color_key(),
        "gitDecoration.stageModifiedResourceForeground"
    );
    assert!(Status::Deleted.strike_through());
    assert!(!Status::Modified.strike_through());
    assert_eq!(GroupKind::Index.label(), "Staged Changes");
    assert_eq!(GroupKind::WorkingTree.label(), "Changes");
}

#[test]
fn head_labels() {
    let mut s = RepoState {
        head: Head {
            name: Some("main".into()),
            commit: Some("0123456789abcdef".into()),
        },
        ..RepoState::default()
    };
    assert_eq!(s.head_label(), "main");
    s.working_tree = RepoState::new(
        Path::new("/r"),
        &[entry(' ', 'M', "a", None)],
        Head::default(),
        false,
    )
    .working_tree;
    assert_eq!(s.head_label(), "main*");
    s.index = s.working_tree.clone();
    s.merge_in_progress = true;
    assert_eq!(s.head_label(), "main*+!");
    s.head.name = None;
    assert_eq!(s.head_label(), "01234567*+!");
    assert_eq!(RepoState::default().head_label(), "");
}

#[test]
fn discovers_the_repository_from_a_subfolder() {
    let repo = TestRepo::new();
    let sub = repo.root.join("src/deep");
    std::fs::create_dir_all(&sub).unwrap();
    let found = Repository::discover(&sub).unwrap().expect("a repository");
    assert_eq!(found.root(), repo.root);
    assert!(found.is_parent_of(&sub));
    assert!(!found.is_parent_of(&repo.root));
    assert!(found.git_dir().ends_with(".git"));
    let plain = tempfile::tempdir().unwrap();
    assert_eq!(Repository::discover(plain.path()).unwrap(), None);
    assert_eq!(
        Repository::discover(&repo.root.join(".git")).unwrap(),
        None,
        "inside .git is not a working tree"
    );
}

#[test]
fn init_makes_a_repository_in_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    assert_eq!(Repository::discover(&root).unwrap(), None);
    let repo = Repository::init(&root).unwrap().expect("a repository");
    assert_eq!(repo.root(), root);
    assert!(!repo.is_parent_of(&root));
    assert_eq!(repo.state().unwrap().head.commit, None);
    // A folder that is gone is git's error, not a panic.
    let err = Repository::init(&root.join("missing")).unwrap_err();
    assert!(matches!(err, nv_scm::ScmError::Io(_)), "{err:?}");
}

#[test]
fn status_of_a_real_repository() {
    let repo = TestRepo::new();
    let r = Repository::discover(&repo.root).unwrap().unwrap();
    // Before the first commit the branch has no commit.
    let s = r.state().unwrap();
    assert_eq!(
        s.head,
        Head {
            name: Some("main".into()),
            commit: None
        }
    );
    repo.write("a.txt", "one\n");
    repo.write("b.txt", "two\n");
    repo.commit_all("first");
    repo.write("a.txt", "one!\n");
    repo.write("dir/naïve file.txt", "new\n");
    repo.git(&["rm", "-q", "b.txt"]);
    let s = r.state().unwrap();
    assert_eq!(s.head.name.as_deref(), Some("main"));
    assert_eq!(s.head.commit.as_ref().map(String::len), Some(40));
    assert_eq!(
        s.index
            .iter()
            .map(|x| (x.path.clone(), x.status))
            .collect::<Vec<_>>(),
        vec![(repo.root.join("b.txt"), Status::IndexDeleted)]
    );
    let mut working: Vec<_> = s
        .working_tree
        .iter()
        .map(|x| (x.path.clone(), x.status))
        .collect();
    working.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        working,
        vec![
            (repo.root.join("a.txt"), Status::Modified),
            (repo.root.join("dir/naïve file.txt"), Status::Untracked),
        ]
    );
    assert_eq!(s.head_label(), "main*+");
    // Detached.
    repo.git(&["checkout", "-q", "--detach"]);
    let s = r.state().unwrap();
    assert_eq!(s.head.name, None);
    assert_eq!(s.head_label().len(), 8 + 2);
}

#[test]
fn non_utf8_names_keep_their_bytes() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let name = OsStr::from_bytes(b"caf\xe9.txt");
    assert_eq!(
        parse_status(b"?? caf\xe9.txt\0R  n\xff\0o\xfe\0"),
        vec![
            StatusEntry {
                x: '?',
                y: '?',
                path: name.into(),
                rename: None,
            },
            StatusEntry {
                x: 'R',
                y: ' ',
                path: OsStr::from_bytes(b"o\xfe").into(),
                rename: Some(OsStr::from_bytes(b"n\xff").into()),
            },
        ]
    );
}
