//! Which windows open at launch: the command line and the saved session, through
//! `window.restoreWindows`.
use notvscode_launch::{
    Env, one_window_per_folder, session_enabled, windows_to_open, with_empty_window_backups,
};
use nv_workspace::{
    Storage,
    backup::{BackupKey, BackupMeta, BackupStore, folder_dir},
    session::{GroupSession, RestoreSetting, SessionState, TabSession, WindowPlan, WindowSession},
};
use std::{ffi::OsString, path::PathBuf};

fn window(folder: &str, id: &str, file: &str) -> WindowSession {
    WindowSession {
        folder: Some(PathBuf::from(folder)),
        groups: vec![GroupSession {
            tabs: vec![TabSession::File {
                path: PathBuf::from(file),
                preview: false,
                sticky: false,
                view: None,
            }],
            active: Some(0),
            share: 1.0,
        }],
        backup_id: id.into(),
        ..WindowSession::default()
    }
}

/// Windows `a` and `b`, with `b` the last one active; nothing on disk is consulted.
fn storage() -> Storage {
    let a = window("/work/a", "a", "/work/a/x.rs");
    let b = window("/work/b", "b", "/work/b/y.rs");
    let mut storage = Storage::default();
    storage.session = SessionState {
        version: 1,
        windows: vec![a, b.clone()],
        last_active: Some(b),
    };
    storage
}

fn env(restore: RestoreSetting) -> Env {
    Env {
        restore,
        restore_editors: true,
        bounds: None,
        exists: |_| true,
        is_dir: |p| p.starts_with("/work") && p.extension().is_none(),
    }
}

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

fn folders(plans: &[WindowPlan]) -> Vec<Option<&str>> {
    plans
        .iter()
        .map(|p| p.open_folder.as_deref().and_then(|f| f.to_str()))
        .collect()
}

#[test]
fn no_args_with_all_restores_every_window() {
    let plans = windows_to_open(&[], &storage(), &env(RestoreSetting::All));
    assert_eq!(folders(&plans), vec![Some("/work/a"), Some("/work/b")]);
    assert!(
        plans
            .iter()
            .all(|p| p.session.is_some() && p.restore_editors)
    );
    assert!(plans.iter().all(|p| p.open_files.is_empty()));
}

#[test]
fn a_folder_arg_opens_only_that_folder() {
    let plans = windows_to_open(&args(&["/work/a"]), &storage(), &env(RestoreSetting::All));
    assert_eq!(folders(&plans), vec![Some("/work/a")]);
    // Its saved editors come back with it.
    let plan = &plans[0];
    assert_eq!(plan.session.as_ref().unwrap().backup_id, "a");
    assert!(plan.restore_editors);
    // A folder not seen before opens with nothing.
    let plans = windows_to_open(&args(&["/work/new"]), &storage(), &env(RestoreSetting::All));
    assert_eq!(folders(&plans), vec![Some("/work/new")]);
    assert!(plans[0].session.is_none());
}

#[test]
fn a_file_arg_replaces_the_last_windows_editors() {
    let plans = windows_to_open(
        &args(&["/work/b/z.rs"]),
        &storage(),
        &env(RestoreSetting::All),
    );
    assert_eq!(plans.len(), 2, "the other windows still come back");
    let (a, b) = (&plans[0], &plans[1]);
    assert!(a.open_files.is_empty() && a.restore_editors);
    assert_eq!(b.open_files, vec![PathBuf::from("/work/b/z.rs")]);
    assert!(!b.restore_editors, "the file replaces the window's tabs");
    assert_eq!(
        b.open_folder.as_deref(),
        Some(std::path::Path::new("/work/b"))
    );
}

#[test]
fn none_opens_one_empty_window() {
    let plans = windows_to_open(&[], &storage(), &env(RestoreSetting::None));
    assert_eq!(plans, vec![WindowPlan::default()]);
    // A file still opens in it.
    let plans = windows_to_open(
        &args(&["/work/q.rs"]),
        &storage(),
        &env(RestoreSetting::None),
    );
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].open_files, vec![PathBuf::from("/work/q.rs")]);
    assert!(plans[0].session.is_none());
}

#[test]
fn the_bounds_env_disables_restore_and_session_writes() {
    let mut e = env(RestoreSetting::All);
    assert!(session_enabled(&e));
    e.bounds = Some("0,0,800,600".into());
    assert!(!session_enabled(&e));
    let plans = windows_to_open(&[], &storage(), &e);
    assert_eq!(
        plans,
        vec![WindowPlan::default()],
        "one empty window, nothing restored"
    );
    // What was asked for on the command line still opens.
    let plans = windows_to_open(&args(&["/work/a"]), &storage(), &e);
    assert_eq!(folders(&plans), vec![Some("/work/a")]);
    assert!(plans[0].session.is_none());
}

#[test]
fn closing_the_last_window_and_quitting_reopens_it() {
    let mut s = storage();
    s.session.windows.clear();
    let plans = windows_to_open(&[], &s, &env(RestoreSetting::All));
    assert_eq!(folders(&plans), vec![Some("/work/b")]);
    assert!(plans[0].restore_editors);
}

#[test]
fn nothing_saved_opens_an_empty_window() {
    let plans = windows_to_open(&[], &Storage::default(), &env(RestoreSetting::All));
    assert_eq!(plans, vec![WindowPlan::default()]);
}

/// Unsaved text is only ever taken away by the user's own answer. Whatever a launch opens
/// (a folder from the command line, `window.restoreWindows` one, folders or none, a folder
/// that is gone), the backups of the windows it does not reopen are still on disk, and
/// reopening their folder finds them.
#[test]
fn no_launch_deletes_the_backups_of_windows_it_does_not_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let store = BackupStore::new(dir.path().join("Backups"));
    let key = BackupKey::File(PathBuf::from("/work/a/x.rs"));
    let meta = BackupMeta::default();
    let (a, b) = (
        folder_dir(&PathBuf::from("/work/a")),
        folder_dir(&PathBuf::from("/work/b")),
    );
    let gone = folder_dir(&PathBuf::from("/work/gone"));
    for w in [&a, &b, &gone, "1f2e-3", "4d5c-6"] {
        store.write(w, &key, &meta, "unsaved").unwrap();
    }
    for restore in [
        RestoreSetting::All,
        RestoreSetting::Folders,
        RestoreSetting::One,
        RestoreSetting::None,
        RestoreSetting::Preserve,
    ] {
        for launch in [args(&[]), args(&["/work/b"]), args(&["/work/q.rs"])] {
            let plans = windows_to_open(&launch, &storage(), &env(restore));
            // The startup sequence of `main`: housekeeping, then the empty windows.
            store.prune_empty();
            let plans = with_empty_window_backups(plans, store.empty_window_ids());
            for w in [&a, &b, &gone, "1f2e-3", "4d5c-6"] {
                assert!(
                    store.read(w, &key).is_some(),
                    "{restore:?} {launch:?}: {w} lost its backup"
                );
            }
            // The windows with backups and no folder are among the windows that open.
            for id in ["1f2e-3", "4d5c-6"] {
                assert!(
                    plans
                        .iter()
                        .any(|p| p.session.as_ref().is_some_and(|s| s.backup_id == id)),
                    "{restore:?} {launch:?}: {id} reopens"
                );
            }
        }
    }
}

#[test]
fn empty_window_backups_open_beside_the_windows_a_launch_restores() {
    let ids = || vec!["aa-1".to_string(), "bb-2".to_string()];
    let id_of = |p: &WindowPlan| p.session.as_ref().map(|s| s.backup_id.clone());
    // Nothing to restore: the blank window gives way to the ones with unsaved text.
    let plans = with_empty_window_backups(vec![WindowPlan::default()], ids());
    assert_eq!(
        plans.iter().map(id_of).collect::<Vec<_>>(),
        [Some("aa-1".into()), Some("bb-2".into())]
    );
    assert!(
        plans
            .iter()
            .all(|p| p.open_folder.is_none() && !p.restore_editors)
    );
    // A restored window is not opened twice, and the folder from the command line stays.
    let mut restored = window("/work/a", "aa-1", "/work/a/x.rs");
    restored.folder = None;
    let launched = WindowPlan {
        open_folder: Some(PathBuf::from("/work/b")),
        ..WindowPlan::default()
    };
    let plans = with_empty_window_backups(
        vec![
            WindowPlan {
                session: Some(restored),
                ..WindowPlan::default()
            },
            launched,
        ],
        ids(),
    );
    assert_eq!(plans.len(), 3, "{plans:?}");
    assert_eq!(
        plans
            .iter()
            .filter(|p| id_of(p).as_deref() == Some("aa-1"))
            .count(),
        1
    );
    // No backups: the plans are left alone.
    let plans = with_empty_window_backups(vec![WindowPlan::default()], Vec::new());
    assert_eq!(plans, vec![WindowPlan::default()]);
}

// R1-1: a folder opens in one window (MAIN 910900 `doOpenFolderOrWorkspace` skips a folder an
// open window shows; `doOpenFilesInExistingWindow` focuses that window and gives it the files).

#[test]
fn a_session_with_two_windows_on_one_folder_opens_one() {
    let mut storage = Storage::default();
    let first = window("/work/a", "a", "/work/a/x.rs");
    let second = window("/work/a", "a2", "/work/a/y.rs");
    let b = window("/work/b", "b", "/work/b/z.rs");
    storage.session = SessionState {
        version: 1,
        windows: vec![first, second, b.clone()],
        last_active: Some(b),
    };
    let plans = windows_to_open(&[], &storage, &env(RestoreSetting::All));
    assert_eq!(folders(&plans), vec![Some("/work/a"), Some("/work/b")]);
    assert_eq!(plans[0].session.as_ref().unwrap().backup_id, "a");
}

#[test]
fn a_second_plan_for_a_folder_gives_its_files_to_the_first() {
    let folder = PathBuf::from("/work/a");
    let plan = |files: &[&str]| WindowPlan {
        open_folder: Some(folder.clone()),
        open_files: files.iter().map(PathBuf::from).collect(),
        ..WindowPlan::default()
    };
    let plans = one_window_per_folder(vec![
        plan(&["/work/a/x.rs"]),
        WindowPlan::default(),
        plan(&["/work/a/x.rs", "/work/a/y.rs"]),
    ]);
    assert_eq!(plans.len(), 2, "the window with no folder stays");
    assert_eq!(
        plans[0].open_files,
        vec![PathBuf::from("/work/a/x.rs"), PathBuf::from("/work/a/y.rs")]
    );
}

// R2-3: the same folder by another name (a link, `/tmp` for `/private/tmp`) is one window.

#[cfg(unix)]
#[test]
fn a_folder_named_through_a_link_opens_one_window() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real");
    std::fs::create_dir_all(&real).unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let plan = |f: &PathBuf| WindowPlan {
        open_folder: Some(f.clone()),
        ..WindowPlan::default()
    };
    let plans = one_window_per_folder(vec![plan(&real), plan(&link)]);
    assert_eq!(plans.len(), 1, "two windows on one folder");
}
