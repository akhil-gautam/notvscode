//! The window session: what is remembered between launches, how storage keeps it, and the
//! plan that turns it into the windows to open.
use nv_workspace::Storage;
use nv_workspace::session::{
    GroupSession, Launch, LayoutSession, Rect, RestoreSetting, SESSION_VERSION, SavedBounds,
    SelectionPos, SessionState, TabSession, ViewState, WindowMode, WindowPlan, WindowSession,
    plan_restore, restore_bounds,
};
use serde_json::json;
use std::path::{Path, PathBuf};

fn p(s: &str) -> PathBuf {
    PathBuf::from(s)
}

fn file(path: &str) -> TabSession {
    TabSession::File {
        path: p(path),
        preview: false,
        sticky: false,
        view: None,
    }
}

fn group(tabs: Vec<TabSession>, active: Option<usize>, share: f32) -> GroupSession {
    GroupSession {
        tabs,
        active,
        share,
    }
}

fn window(folder: Option<&str>, id: &str) -> WindowSession {
    WindowSession {
        folder: folder.map(p),
        backup_id: id.to_string(),
        groups: vec![group(vec![file("/keep/a.rs")], Some(0), 1.0)],
        ..WindowSession::default()
    }
}

fn everything_exists(_: &Path) -> bool {
    true
}

fn full_state() -> SessionState {
    let view = ViewState {
        selections: vec![SelectionPos {
            anchor_line: 6,
            anchor_col: 2,
            head_line: 6,
            head_col: 2,
        }],
        scroll_top: 120.0,
        scroll_col: 0,
        scroll_left: 0.0,
        folded: vec![(3, 9)],
    };
    let w = WindowSession {
        folder: Some(p("/work/proj")),
        bounds: Some(SavedBounds {
            x: 10.0,
            y: 20.0,
            width: 1200.0,
            height: 800.0,
        }),
        mode: WindowMode::Maximized,
        layout: LayoutSession {
            sidebar_visible: true,
            sidebar_view: "workbench.view.explorer".into(),
            sidebar_width: Some(300.0),
            panel_visible: false,
            panel_view: "terminal".into(),
            panel_height: None,
            panel_maximized: false,
            aux_visible: true,
            zen: None,
            ..LayoutSession::default()
        },
        grid: None,
        zoom_level: Some(2.0),
        groups: vec![
            group(
                vec![
                    TabSession::File {
                        path: p("/work/proj/a.rs"),
                        preview: true,
                        sticky: false,
                        view: Some(view),
                    },
                    TabSession::File {
                        path: p("/work/proj/b.rs"),
                        preview: false,
                        sticky: true,
                        view: None,
                    },
                    TabSession::Untitled {
                        number: 2,
                        preview: false,
                    },
                ],
                Some(1),
                0.4,
            ),
            group(
                vec![TabSession::Pane {
                    pane: "workspaceTrust".into(),
                }],
                Some(0),
                0.6,
            ),
        ],
        active_group: 1,
        backup_id: "abc-1".into(),
    };
    SessionState {
        version: SESSION_VERSION,
        windows: vec![w.clone()],
        last_active: Some(w),
    }
}

#[test]
fn session_round_trips_through_storage_json() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state").join("storage.json");
    let mut storage = Storage::default();
    storage.session = full_state();
    storage.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    for needle in [
        "\"session\"",
        "\"windows\"",
        "\"backupId\"",
        "\"lastActive\"",
    ] {
        assert!(text.contains(needle), "{needle} in {text}");
    }
    assert_eq!(Storage::load(&path).session, full_state());
}

#[test]
fn a_corrupt_session_is_dropped_and_recents_survive() {
    let load = |text: &str| -> Storage {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("storage.json");
        std::fs::write(&path, text).unwrap();
        Storage::load(&path)
    };
    for text in [
        r#"{"recentFolders":["/r"],"session":{"windows":"x"}}"#,
        r#"{"recentFolders":["/r"],"session":5}"#,
        r#"{"recentFolders":["/r"],"session":{"windows":[7,"a",null]}}"#,
    ] {
        let s = load(text);
        assert_eq!(s.recent_folders, [p("/r")], "{text}");
        assert!(s.session.windows.is_empty(), "{text}");
    }
    // A tab of an unknown kind costs that tab only.
    let s = load(
        &json!({
            "recentFolders": ["/r"],
            "session": {"windows": [{
                "folder": "/w",
                "groups": [{"tabs": [
                    {"kind": "hologram", "x": 1},
                    {"kind": "file", "path": "/w/a.rs", "preview": false, "sticky": false},
                    {"kind": "file"},
                    {"kind": "pane", "pane": "settings"}
                ], "active": 1, "share": 1.0}]
            }]}
        })
        .to_string(),
    );
    assert_eq!(s.recent_folders, [p("/r")]);
    let tabs = &s.session.windows[0].groups[0].tabs;
    assert_eq!(
        tabs,
        &[
            file("/w/a.rs"),
            TabSession::Pane {
                pane: "settings".into()
            }
        ]
    );
}

#[test]
fn restore_skips_missing_files_and_folders_and_keeps_the_rest() {
    let mut w = window(Some("/keep"), "1");
    w.groups = vec![
        group(
            vec![file("/keep/a.rs"), file("/keep/b.rs"), file("/keep/c.rs")],
            Some(0),
            0.5,
        ),
        group(
            vec![file("/keep/gone-1.rs"), file("/keep/gone-2.rs")],
            Some(1),
            0.25,
        ),
        group(vec![file("/keep/d.rs")], Some(0), 0.25),
    ];
    w.active_group = 1;
    let mut other = window(Some("/deleted"), "2");
    other.groups.clear();
    let empty = WindowSession {
        backup_id: "3".into(),
        groups: vec![group(
            vec![TabSession::Untitled {
                number: 1,
                preview: false,
            }],
            Some(0),
            1.0,
        )],
        ..WindowSession::default()
    };
    let mut s = SessionState {
        version: SESSION_VERSION,
        windows: vec![w, other, empty],
        last_active: Some(window(Some("/deleted"), "2")),
    };
    s.prune(&|path| {
        let name = path.file_name().unwrap().to_str().unwrap();
        !path.starts_with("/deleted") && name != "a.rs" && !name.starts_with("gone")
    });
    // The deleted folder's window goes; the empty window's session stays.
    assert_eq!(s.windows.len(), 2);
    assert!(s.last_active.is_none(), "its folder is gone too");
    let w = &s.windows[0];
    // `a.rs` is gone: the first tab is `b.rs`. The emptied group is dropped and the shares add up to 1.
    assert_eq!(w.groups.len(), 2);
    assert_eq!(w.groups[0].tabs, [file("/keep/b.rs"), file("/keep/c.rs")]);
    assert_eq!(w.groups[0].active, Some(0));
    assert_eq!(w.groups[1].tabs, [file("/keep/d.rs")]);
    let total: f32 = w.groups.iter().map(|g| g.share).sum();
    assert!((total - 1.0).abs() < 1e-5, "{total}");
    assert!((w.groups[0].share - 2.0 / 3.0).abs() < 1e-5);
    // The active group was the dropped one: the next group takes over.
    assert_eq!(w.active_group, 1);
    // The empty window's untitled tab is kept.
    assert_eq!(s.windows[1].groups[0].tabs.len(), 1);
}

fn ids(plans: &[WindowPlan]) -> Vec<String> {
    plans
        .iter()
        .map(|w| {
            w.session
                .as_ref()
                .map_or("-".into(), |s| s.backup_id.clone())
        })
        .collect()
}

fn state(windows: Vec<WindowSession>, last_active: Option<&str>) -> SessionState {
    let last = last_active.and_then(|id| windows.iter().find(|w| w.backup_id == id).cloned());
    SessionState {
        version: SESSION_VERSION,
        windows,
        last_active: last,
    }
}

fn saved() -> SessionState {
    state(
        vec![
            window(Some("/proj/one"), "one"),
            window(None, "empty"),
            window(Some("/proj/two"), "two"),
        ],
        Some("two"),
    )
}

fn plan(
    setting: RestoreSetting,
    session: &SessionState,
    folders: &[&str],
    files: &[&str],
) -> Vec<WindowPlan> {
    plan_restore(
        setting,
        session,
        &Launch {
            folders: folders.iter().map(|f| p(f)).collect(),
            files: files.iter().map(|f| p(f)).collect(),
        },
        true,
        &everything_exists,
    )
}

#[test]
fn plan_restore_table() {
    use RestoreSetting::{All, Folders, None as Nothing, One, Preserve};
    let s = saved();
    // No launch arguments.
    assert_eq!(ids(&plan(All, &s, &[], &[])), ["one", "empty", "two"]);
    assert_eq!(ids(&plan(Folders, &s, &[], &[])), ["one", "two"]);
    assert_eq!(ids(&plan(One, &s, &[], &[])), ["two"]);
    assert_eq!(ids(&plan(Preserve, &s, &[], &[])), ["one", "empty", "two"]);
    let none = plan(Nothing, &s, &[], &[]);
    assert_eq!(none.len(), 1);
    assert!(none[0].session.is_none() && none[0].open_folder.is_none());
    assert!(!none[0].restore_editors);
    // `one` without a recorded last window: the first.
    assert_eq!(
        ids(&plan(One, &state(s.windows.clone(), None), &[], &[])),
        ["one"]
    );
    // A launch folder: only that folder, with the saved editors of the same folder.
    let folder = plan(All, &s, &["/proj/two"], &[]);
    assert_eq!(ids(&folder), ["two"]);
    assert_eq!(folder[0].open_folder, Some(p("/proj/two")));
    assert!(folder[0].restore_editors);
    let fresh = plan(All, &s, &["/proj/new"], &[]);
    assert_eq!(ids(&fresh), ["-"]);
    assert_eq!(fresh[0].open_folder, Some(p("/proj/new")));
    // A launch file: the restored windows, the file in the last active one, whose editors
    // are replaced.
    let with_file = plan(All, &s, &[], &["/x/f.rs"]);
    assert_eq!(ids(&with_file), ["one", "empty", "two"]);
    assert!(with_file[0].open_files.is_empty() && with_file[0].restore_editors);
    assert_eq!(with_file[2].open_files, [p("/x/f.rs")]);
    assert!(!with_file[2].restore_editors);
    // Preserve: a launch folder already open is focused (no extra window) ...
    assert_eq!(
        ids(&plan(Preserve, &s, &["/proj/one"], &[])),
        ["one", "empty", "two"]
    );
    // ... a new one is an extra window ...
    let extra = plan(Preserve, &s, &["/proj/new"], &[]);
    assert_eq!(ids(&extra), ["one", "empty", "two", "-"]);
    assert_eq!(extra[3].open_folder, Some(p("/proj/new")));
    // ... and launch files go to the last active window, its editors kept.
    let kept = plan(Preserve, &s, &[], &["/x/f.rs"]);
    assert_eq!(kept[2].open_files, [p("/x/f.rs")]);
    assert!(kept[2].restore_editors);
    // `none` with files: an empty window with the files.
    let none_files = plan(Nothing, &s, &[], &["/x/f.rs"]);
    assert_eq!(none_files.len(), 1);
    assert_eq!(none_files[0].open_files, [p("/x/f.rs")]);
    // Nothing saved, or nothing left after pruning: one empty window.
    for session in [SessionState::default(), saved()] {
        let plans = plan_restore(All, &session, &Launch::default(), true, &|path: &Path| {
            !path.starts_with("/proj") && !path.starts_with("/keep")
        });
        assert_eq!(plans.len(), 1);
        assert!(plans[0].session.is_none() || plans[0].session.as_ref().unwrap().folder.is_none());
    }
}

#[test]
fn editors_are_not_restored_for_a_temp_folder_or_when_the_setting_is_false() {
    let temp = std::env::temp_dir().join("scratch-project");
    let temp = temp.to_str().unwrap();
    let s = state(
        vec![window(Some(temp), "t"), window(Some("/proj/one"), "p")],
        Some("p"),
    );
    let plans = plan(RestoreSetting::All, &s, &[], &[]);
    assert_eq!(ids(&plans), ["t", "p"]);
    assert!(!plans[0].restore_editors, "a transient folder");
    assert!(plans[1].restore_editors);
    let off = plan_restore(
        RestoreSetting::All,
        &s,
        &Launch::default(),
        false,
        &everything_exists,
    );
    assert!(off.iter().all(|w| !w.restore_editors));
    // Preserve restores them whatever is passed; `all` does not when files are passed to a folder.
    let folder_and_file = plan(RestoreSetting::All, &s, &["/proj/one"], &["/x/f.rs"]);
    assert!(!folder_and_file[0].restore_editors);
    assert_eq!(folder_and_file[0].open_files, [p("/x/f.rs")]);
}

#[test]
fn closing_the_last_window_keeps_it_as_last_active() {
    let mut s = state(vec![window(Some("/a"), "a"), window(Some("/b"), "b")], None);
    s.close_window(window(Some("/a"), "a"), true);
    assert_eq!(ids_of(&s), ["b"]);
    assert!(s.last_active.is_none());
    s.close_window(window(Some("/b"), "b"), false);
    assert!(s.windows.is_empty());
    assert_eq!(
        s.last_active.as_ref().map(|w| w.backup_id.as_str()),
        Some("b")
    );
}

fn ids_of(s: &SessionState) -> Vec<&str> {
    s.windows.iter().map(|w| w.backup_id.as_str()).collect()
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

#[test]
fn restore_bounds_moves_a_window_back_onto_a_connected_display() {
    let saved = |x, y, width, height| SavedBounds {
        x,
        y,
        width,
        height,
    };
    let one = [rect(0.0, 0.0, 1440.0, 900.0)];
    // Off to the right of the only display: back inside, with 128 points to hold on to at least.
    let r = restore_bounds(saved(5000.0, 100.0, 1000.0, 700.0), &one, 0);
    assert_eq!((r.w, r.h), (1000.0, 700.0));
    assert!(r.x + 128.0 <= 1440.0 && r.x >= 0.0, "{r:?}");
    assert_eq!(r.y, 100.0);
    // Above and left of it.
    let r = restore_bounds(saved(-300.0, -50.0, 800.0, 600.0), &one, 0);
    assert_eq!((r.x, r.y), (0.0, 0.0));
    // Larger than the display: shrunk to it.
    let r = restore_bounds(saved(0.0, 0.0, 3000.0, 2000.0), &one, 0);
    assert_eq!(r, rect(0.0, 0.0, 1440.0, 900.0));
    // Two displays: the window stays on the one holding its centre.
    let two = [
        rect(0.0, 0.0, 1440.0, 900.0),
        rect(1440.0, 0.0, 1920.0, 1080.0),
    ];
    let r = restore_bounds(saved(1300.0, 100.0, 800.0, 600.0), &two, 0);
    // (Its centre is at 1700, on the second display, which starts at 1440.)
    assert_eq!(r, rect(1440.0, 100.0, 800.0, 600.0));
    let r = restore_bounds(saved(1100.0, 100.0, 600.0, 600.0), &two, 1);
    assert_eq!(
        r,
        rect(1100.0, 100.0, 600.0, 600.0),
        "its centre is on the first display"
    );
    // A display that is gone: the nearest one holds it; none: the primary.
    let r = restore_bounds(saved(5000.0, 5000.0, 800.0, 600.0), &two, 0);
    assert!(r.x >= 1440.0 && r.x + 128.0 <= 3360.0, "{r:?}");
    assert_eq!(
        restore_bounds(saved(1.0, 2.0, 3.0, 4.0), &[], 0),
        rect(1.0, 2.0, 3.0, 4.0)
    );
}

#[test]
fn a_saved_session_of_a_newer_version_is_ignored_not_misread() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("storage.json");
    let mut newer = serde_json::to_value(full_state()).unwrap();
    newer["version"] = json!(99);
    std::fs::write(
        &path,
        json!({"recentFolders": ["/r"], "session": newer}).to_string(),
    )
    .unwrap();
    let s = Storage::load(&path);
    assert_eq!(s.recent_folders, [p("/r")]);
    assert_eq!(s.session, SessionState::default());
}

#[test]
fn any_json_loads_without_panicking() {
    let values = [
        json!(null),
        json!(1),
        json!("s"),
        json!([]),
        json!([1, {"a": 2}]),
        json!({}),
        json!({"windows": {"a": 1}}),
        json!({"windows": [{"groups": "x"}]}),
        json!({"windows": [{"groups": [1, null, {"tabs": 5}]}]}),
        json!({"windows": [{"groups": [{"tabs": [{"kind": 3}, [], {"kind": "file", "path": 4}]}]}]}),
        json!({"windows": [{"folder": 7, "bounds": "x", "mode": "sideways", "layout": [], "activeGroup": -1}]}),
        json!({"windows": [{"groups": [{"tabs": [], "active": 99, "share": "wide"}], "activeGroup": 99}]}),
        json!({"lastActive": 3, "version": "one"}),
    ];
    for value in values {
        let mut s = SessionState::from_value(&value);
        s.prune(&everything_exists);
        let _ = plan_restore(
            RestoreSetting::All,
            &s,
            &Launch::default(),
            true,
            &everything_exists,
        );
        let _ = serde_json::to_string(&s).unwrap();
    }
}

#[test]
fn the_setting_names_are_the_bundles() {
    for (name, setting) in [
        ("preserve", RestoreSetting::Preserve),
        ("all", RestoreSetting::All),
        ("folders", RestoreSetting::Folders),
        ("one", RestoreSetting::One),
        ("none", RestoreSetting::None),
    ] {
        assert_eq!(RestoreSetting::parse(name), Some(setting));
        assert_eq!(setting.to_string(), name);
    }
    assert_eq!(RestoreSetting::parse("everything"), None);
}

#[test]
fn the_last_closed_window_comes_back_when_none_are_listed() {
    use RestoreSetting::{All, Folders, None as Nothing, One, Preserve};
    // Closing the only window and quitting leaves it as `last_active` alone.
    let mut s = state(vec![window(Some("/proj/one"), "one")], None);
    s.close_window(window(Some("/proj/one"), "one"), false);
    assert!(s.windows.is_empty());
    for setting in [All, Folders, Preserve, One] {
        assert_eq!(ids(&plan(setting, &s, &[], &[])), ["one"], "{setting}");
    }
    assert_eq!(ids(&plan(Nothing, &s, &[], &[])), ["-"]);
    // An empty window is not a folder: `folders` has nothing to reopen.
    let mut empty = state(vec![window(None, "e")], None);
    empty.close_window(window(None, "e"), false);
    assert_eq!(ids(&plan(Folders, &empty, &[], &[])), ["-"]);
    assert_eq!(ids(&plan(All, &empty, &[], &[])), ["e"]);
    // A listed window wins: `last_active` is not opened twice.
    let listed = state(vec![window(Some("/proj/two"), "two")], Some("two"));
    assert_eq!(ids(&plan(All, &listed, &[], &[])), ["two"]);
    // Files on the command line go to it, replacing its editors.
    let with_files = plan(All, &s, &[], &["/proj/one/x.rs"]);
    assert_eq!(with_files.len(), 1);
    assert_eq!(with_files[0].open_files, [p("/proj/one/x.rs")]);
    assert!(!with_files[0].restore_editors);
    // Its folder gone: nothing to restore, one empty window.
    let gone = plan_restore(All, &s, &Launch::default(), true, &|path| {
        path != Path::new("/proj/one")
    });
    assert_eq!(ids(&gone), ["-"]);
}

// A damaged or hostile storage.json costs bounded work and cannot name a window badly.

fn read(value: serde_json::Value) -> SessionState {
    SessionState::from_value(&value)
}

fn json_window(id: serde_json::Value, folder: &str) -> serde_json::Value {
    serde_json::json!({ "folder": folder, "backupId": id, "groups": [
        { "tabs": [{ "kind": "file", "path": "/a/x.rs" }], "active": 0, "share": 1.0 }
    ]})
}

#[test]
fn a_backup_id_is_hex_and_dashes_unique_and_never_empty() {
    let s = read(serde_json::json!({ "version": 1, "windows": [
        json_window("1a2b-3c".into(), "/a"),
        json_window("1a2b-3c".into(), "/b"),
        json_window("../../etc".into(), "/c"),
        json_window("".into(), "/d"),
        json_window(serde_json::json!(7), "/e"),
        json_window("F".into(), "/f"),
        json_window("a".repeat(500).into(), "/g"),
    ]}));
    assert_eq!(s.windows.len(), 7);
    let ids: Vec<&str> = s.windows.iter().map(|w| w.backup_id.as_str()).collect();
    assert_eq!(ids[0], "1a2b-3c", "a good id is kept");
    for id in &ids {
        assert!(
            !id.is_empty()
                && id.len() <= 64
                && id
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase() || b == b'-'),
            "{id:?}"
        );
    }
    let mut unique = ids.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), ids.len(), "{ids:?}");
    // Closing one window no longer takes its namesake with it.
    let mut s = s;
    s.close_window(s.windows[1].clone(), true);
    assert_eq!(s.windows.len(), 6);
}

#[test]
fn counts_are_capped_on_read() {
    use nv_workspace::session::{MAX_GROUPS, MAX_SELECTIONS, MAX_TABS, MAX_WINDOWS};
    let tab = serde_json::json!({ "kind": "file", "path": "/a/x.rs" });
    let group = |tabs: usize| serde_json::json!({ "tabs": vec![tab.clone(); tabs], "share": 1.0 });
    let window =
        |groups: Vec<serde_json::Value>| serde_json::json!({ "folder": "/a", "groups": groups });
    // Windows.
    let s = read(serde_json::json!({ "windows": vec![window(vec![]); MAX_WINDOWS + 5] }));
    assert_eq!(s.windows.len(), MAX_WINDOWS);
    // Groups.
    let s = read(serde_json::json!({ "windows": [window(vec![group(1); MAX_GROUPS + 5])] }));
    assert_eq!(s.windows[0].groups.len(), MAX_GROUPS);
    // Tabs.
    let s = read(serde_json::json!({ "windows": [window(vec![group(MAX_TABS + 50)])] }));
    assert_eq!(s.windows[0].groups[0].tabs.len(), MAX_TABS);
    // Selections.
    let sel = serde_json::json!({ "anchorLine": 0, "anchorCol": 0, "headLine": 0, "headCol": 0 });
    let many = serde_json::json!({ "kind": "file", "path": "/a/x.rs",
        "view": { "selections": vec![sel; MAX_SELECTIONS + 50] } });
    let s = read(serde_json::json!({ "windows": [window(vec![
        serde_json::json!({ "tabs": [many], "share": 1.0 })
    ])] }));
    let TabSession::File { view, .. } = &s.windows[0].groups[0].tabs[0] else {
        panic!("a file");
    };
    assert_eq!(view.as_ref().unwrap().selections.len(), MAX_SELECTIONS);
}

#[test]
fn shares_that_cannot_be_normalised_become_equal() {
    let group = |share: f64| serde_json::json!({ "tabs": [{ "kind": "file", "path": "/a/x.rs" }], "share": share });
    // Finite shares whose sum overflows.
    let s = read(serde_json::json!({ "windows": [
        { "folder": "/a", "groups": [group(3.0e38), group(3.0e38)] }
    ]}));
    let shares: Vec<f32> = s.windows[0].groups.iter().map(|g| g.share).collect();
    assert_eq!(shares, [0.5, 0.5]);
    // Sane shares are scaled to sum to 1.
    let s = read(serde_json::json!({ "windows": [
        { "folder": "/a", "groups": [group(2.0), group(1.0), group(1.0)] }
    ]}));
    let shares: Vec<f32> = s.windows[0].groups.iter().map(|g| g.share).collect();
    assert_eq!(shares, [0.5, 0.25, 0.25]);
}

#[test]
fn a_window_total_of_tabs_is_capped_on_read() {
    // P7C-F2R-N3: 16 groups of 512 tabs each is not 8192 restored tabs.
    use nv_workspace::session::{MAX_GROUPS, MAX_TABS, MAX_WINDOW_TABS};
    let tab = serde_json::json!({ "kind": "file", "path": "/a/x.rs" });
    let group =
        serde_json::json!({ "tabs": vec![tab; MAX_TABS], "active": MAX_TABS - 1, "share": 1.0 });
    let s = read(serde_json::json!({ "windows": [
        { "folder": "/a", "groups": vec![group; MAX_GROUPS] }
    ]}));
    let w = &s.windows[0];
    let total: usize = w.groups.iter().map(|g| g.tabs.len()).sum();
    assert_eq!(total, MAX_WINDOW_TABS);
    for g in &w.groups {
        assert!(g.active.is_none_or(|a| a < g.tabs.len()), "active in range");
        assert!(!g.tabs.is_empty(), "no group is emptied by the cap");
    }
    assert!(w.active_group < w.groups.len());
    let sum: f32 = w.groups.iter().map(|g| g.share).sum();
    assert!((sum - 1.).abs() < 1e-4);
}

fn load_window(value: serde_json::Value) -> WindowSession {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("storage.json");
    let state = json!({"version": SESSION_VERSION, "windows": [value]});
    std::fs::write(&path, json!({"session": state}).to_string()).unwrap();
    Storage::load(&path).session.windows.remove(0)
}

fn nested_layout() -> nv_workspace::grid::Layout {
    serde_json::from_value(json!({
        "orientation": 0,
        "groups": [
            {"size": 600.0},
            {"size": 400.0, "groups": [{"size": 500.0}, {"size": 300.0}]}
        ]
    }))
    .unwrap()
}

/// `getLayout` of a `[A | B/C]` grid and the part sizes and positions come back as saved.
#[test]
fn the_grid_tree_and_the_part_layout_round_trip() {
    let mut w = window(Some("/proj"), "0123456789abcdef");
    w.groups = vec![
        group(vec![file("/keep/a.rs")], Some(0), 0.5),
        group(vec![file("/keep/b.rs")], Some(0), 0.25),
        group(vec![file("/keep/c.rs")], Some(0), 0.25),
    ];
    w.grid = Some(nested_layout());
    w.layout = LayoutSession {
        sidebar_view: "explorer".into(),
        sidebar_width: Some(280.0),
        aux_width: Some(310.0),
        panel_height: Some(200.0),
        panel_width: Some(420.0),
        panel_position: Some("right".into()),
        sidebar_position: Some("right".into()),
        centered: Some(true),
        panel_maximized: true,
        ..LayoutSession::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("storage.json");
    let mut storage = Storage::default();
    storage.session.version = SESSION_VERSION;
    storage.session.windows = vec![w.clone()];
    storage.save(&path).unwrap();
    assert_eq!(Storage::load(&path).session.windows[0], w);
}

/// A session file from before the grid and part sizes were saved loads with them absent.
#[test]
fn an_older_session_file_loads_without_the_new_fields() {
    let w = load_window(json!({
        "backupId": "0123456789abcdef",
        "layout": {"sidebarVisible": true, "sidebarView": "explorer", "sidebarWidth": null},
        "groups": [
            {"tabs": [{"kind": "file", "path": "/keep/a.rs"}], "share": 0.7},
            {"tabs": [{"kind": "file", "path": "/keep/b.rs"}], "share": 0.3}
        ]
    }));
    assert_eq!(w.grid, None);
    assert_eq!(w.layout.panel_position, None);
    assert_eq!(w.layout.centered, None);
    assert_eq!((w.layout.aux_width, w.layout.panel_width), (None, None));
    assert_eq!(w.groups.len(), 2);
    assert!((w.groups[0].share - 0.7).abs() < 1e-6);
}

/// A saved grid whose leaves are not the saved groups (or with a damaged size) is dropped.
#[test]
fn a_grid_that_does_not_match_the_groups_is_ignored() {
    let one_group = json!([{"tabs": [{"kind": "file", "path": "/keep/a.rs"}], "share": 1.0}]);
    let w = load_window(json!({
        "backupId": "0123456789abcdef", "groups": one_group.clone(),
        "grid": {"orientation": 0, "groups": [{}, {}]}
    }));
    assert_eq!(w.grid, None);
    let w = load_window(json!({
        "backupId": "0123456789abcdef", "groups": one_group,
        "grid": {"orientation": 0, "groups": [{"size": -5.0}]}
    }));
    assert_eq!(w.grid, None);
}
