//! Which windows open at launch: the command line and the saved session, through
//! `window.restoreWindows`.
use notvscode_launch::{Env, session_enabled, windows_to_open};
use nv_workspace::{
    Storage,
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
