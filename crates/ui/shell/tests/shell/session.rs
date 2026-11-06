//! A window's state between launches: what is captured from it, and how a new window restores
//! it (folder first, so trust is decided before anything the folder controls runs).
use crate::support;

use gpui::{Bounds, TestAppContext, WindowBounds, WindowHandle, point, px, size};
use nv_command::Args;
use nv_lsp::{HubConfig, Registry, SearchPath, ServerCommand, ServerSpec};
use nv_shell::{
    Workbench,
    lsp::LspConfig,
    session::{capture_window, save_all_windows},
    window::restored_bounds,
};
use nv_text::{Point, SelRange, Selections};
use nv_workspace::session::{
    GroupSession, LayoutSession, SavedBounds, SelectionPos, TabSession, ViewState, WindowMode,
    WindowSession,
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use support::{Harness, fake::fake_launcher, git};

fn run(h: &Harness, cx: &mut TestAppContext, command: &'static str) {
    h.window
        .update(cx, |_, window, cx| {
            nv_shell::globals::dispatch_command(command, &Args::none(), window, cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn capture(window: WindowHandle<Workbench>, cx: &mut TestAppContext) -> WindowSession {
    window
        .update(cx, |wb, window, cx| capture_window(wb, window, cx))
        .unwrap()
}

fn restore(
    window: WindowHandle<Workbench>,
    cx: &mut TestAppContext,
    session: WindowSession,
    restore_editors: bool,
) {
    window
        .update(cx, |wb, window, cx| {
            wb.restore_session(session, restore_editors, window, cx)
        })
        .unwrap();
}

fn new_window(cx: &mut TestAppContext) -> WindowHandle<Workbench> {
    let window = cx.add_window(Workbench::new);
    window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    window
}

/// Two hundred numbered lines.
fn long_text() -> String {
    (1..=200).map(|i| format!("line {i}\n")).collect()
}

/// The tab names of each group, `^` before a pinned one and `~` before a preview one.
fn shape(window: WindowHandle<Workbench>, cx: &mut TestAppContext) -> Vec<Vec<String>> {
    window
        .update(cx, |wb, _, _| {
            wb.groups
                .groups()
                .iter()
                .map(|g| {
                    g.tabs()
                        .iter()
                        .enumerate()
                        .filter_map(|(i, t)| {
                            let name = wb.doc(t.doc)?.file_name();
                            let mark = if g.is_sticky(i) {
                                "^"
                            } else if t.preview {
                                "~"
                            } else {
                                ""
                            };
                            Some(format!("{mark}{name}"))
                        })
                        .collect()
                })
                .collect()
        })
        .unwrap()
}

/// The active view's cursor (1-based line and column) and scroll row.
fn view(window: WindowHandle<Workbench>, cx: &mut TestAppContext) -> ((u32, u32), f32) {
    window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().expect("an active view");
            let v = v.read(cx);
            (v.editor().cursor_position(), v.scroll_position().0)
        })
        .unwrap()
}

fn tab(path: &Path) -> TabSession {
    TabSession::File {
        path: path.to_path_buf(),
        preview: false,
        sticky: false,
        view: None,
    }
}

fn one_group(tabs: Vec<TabSession>, active: usize) -> GroupSession {
    GroupSession {
        tabs,
        active: Some(active),
        share: 1.0,
    }
}

fn stored(cx: &mut TestAppContext) -> nv_workspace::session::SessionState {
    cx.update(|cx| {
        nv_shell::folder::storage(cx)
            .map(|s| s.session.clone())
            .unwrap_or_default()
    })
}

// A language server whose starts are recorded.

struct Starts {
    roots: Arc<Mutex<Vec<PathBuf>>>,
    dir: tempfile::TempDir,
}

impl Starts {
    fn roots(&self) -> Vec<PathBuf> {
        self.roots.lock().unwrap().clone()
    }
}

fn with_server(cx: &mut TestAppContext) -> (Harness, Starts) {
    let starts = Starts {
        roots: Arc::default(),
        dir: tempfile::tempdir().unwrap(),
    };
    let roots = starts.roots.clone();
    let config = LspConfig(HubConfig {
        registry: Registry {
            specs: vec![ServerSpec::new("Fake", &["rust"], &[("nv-fake-lsp", &[])])],
        },
        search: SearchPath::Verbatim,
        launcher: Arc::new(move |command: &ServerCommand, root: &Path| {
            roots.lock().unwrap().push(root.to_path_buf());
            fake_launcher(command, root)
        }),
    });
    let h = support::setup_with(cx, move |cx| cx.set_global(config));
    cx.executor().allow_parking();
    (h, starts)
}

fn settle(cx: &mut TestAppContext) {
    std::thread::sleep(Duration::from_millis(200));
    cx.run_until_parked();
}

// The round trip.

#[gpui::test]
fn a_relaunch_restores_folder_tabs_active_file_cursor_and_layout(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let a = h.file("a.txt", &long_text());
    let b = h.file("b.txt", &long_text());
    let c = h.file("c.txt", &long_text());
    git::open_folder(&h, cx, &h.dir.clone());
    for p in [&a, &b, &c] {
        h.open(cx, p);
    }
    // Split: the right group shows c. Back in the left one, a is pinned and b is active.
    run(&h, cx, "workbench.action.splitEditor");
    h.window
        .update(cx, |wb, window, cx| {
            wb.groups.focus_group(0);
            wb.groups.activate(0, 0);
            wb.sync_editor_state(window, cx);
        })
        .unwrap();
    run(&h, cx, "workbench.action.pinEditor");
    h.window
        .update(cx, |wb, window, cx| {
            wb.groups.activate(0, 1);
            wb.sync_editor_state(window, cx);
            // Line 7, column 3 and scrolled to row 120 in b.
            let v = wb.active_view().unwrap();
            v.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    let at = e.rope().point_to_offset(Point::new(6, 2));
                    e.set_selections(Selections::single(SelRange::cursor(at)));
                });
                v.set_scroll_position((120.0, 0.0), cx);
            });
            // Side bar and secondary side bar hidden, the panel up on Output.
            wb.hide_sidebar(window, cx);
            wb.set_aux_visible(false, window, cx);
            wb.panel_view = nv_shell::panel::PanelView::Output;
            wb.show_panel(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(view(h.window, cx), ((7, 3), 120.0));
    let session = capture(h.window, cx);
    assert_eq!(session.folder.as_deref(), Some(h.dir.as_path()));
    assert_eq!(session.groups.len(), 2);
    assert!(!session.layout.sidebar_visible && session.layout.panel_visible);

    // A new window restores it.
    let w2 = new_window(cx);
    restore(w2, cx, session, true);
    cx.run_until_parked();
    assert_eq!(
        shape(w2, cx),
        vec![
            vec!["^a.txt".to_string(), "b.txt".into(), "c.txt".into()],
            vec!["c.txt".into()]
        ]
    );
    let (folder, active_group, active_tabs, sizes, layout) = w2
        .update(cx, |wb, window, cx| {
            (
                wb.folder.clone(),
                wb.groups.active_index(),
                wb.groups
                    .groups()
                    .iter()
                    .map(|g| g.active_index())
                    .collect::<Vec<_>>(),
                wb.groups.sizes().to_vec(),
                capture_window(wb, window, cx).layout,
            )
        })
        .unwrap();
    assert_eq!(folder.as_deref(), Some(h.dir.as_path()));
    assert_eq!(active_group, 0);
    assert_eq!(active_tabs, vec![Some(1), Some(0)]);
    assert_eq!(sizes, vec![0.5, 0.5]);
    assert_eq!(view(w2, cx), ((7, 3), 120.0));
    assert!(!layout.sidebar_visible && !layout.aux_visible && layout.panel_visible);
    assert_eq!(layout.panel_view, "output");
    let (shown, panel) = w2
        .update(cx, |wb, _, _| (wb.sidebar_visible, wb.panel_view))
        .unwrap();
    assert!(!shown);
    assert_eq!(panel, nv_shell::panel::PanelView::Output);
}

#[gpui::test]
fn restore_decides_trust_before_it_opens_the_folder(cx: &mut TestAppContext) {
    let (h, starts) = with_server(cx);
    let outside = starts.dir.path().canonicalize().unwrap().join("u");
    std::fs::create_dir_all(outside.join(".vscode")).unwrap();
    std::fs::write(outside.join("main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(
        outside.join(".vscode").join("settings.json"),
        r#"{ "terminal.integrated.cwd": "/restored-cwd" }"#,
    )
    .unwrap();
    // The window has no folder, and nothing is trusted but the harness's directory: the
    // folder of the session is not.
    let session = WindowSession {
        folder: Some(outside.clone()),
        groups: vec![one_group(vec![tab(&outside.join("main.rs"))], 0)],
        ..WindowSession::default()
    };
    restore(h.window, cx, session, true);
    settle(cx);
    let (trusted, cwd, tabs) = h
        .window
        .update(cx, |wb, _, _| {
            (
                wb.is_workspace_trusted(),
                wb.settings.settings().terminal.cwd.clone(),
                wb.documents.len(),
            )
        })
        .unwrap();
    assert!(!trusted);
    assert_eq!(tabs, 1, "the tab restores");
    assert_ne!(
        cwd.as_deref(),
        Some("/restored-cwd"),
        "workspace settings applied"
    );
    assert!(
        starts.roots().is_empty(),
        "a server started: {:?}",
        starts.roots()
    );

    // A trusted folder restores with its server.
    let trusted_file = h.file("main.rs", "fn main() {}\n");
    let w2 = new_window(cx);
    let session = WindowSession {
        folder: Some(h.dir.clone()),
        groups: vec![one_group(vec![tab(&trusted_file)], 0)],
        ..WindowSession::default()
    };
    restore(w2, cx, session, true);
    support::fake::until(cx, "the trusted folder's server", |_| {
        starts.roots().contains(&h.dir)
    });
    assert_eq!(starts.roots(), std::slice::from_ref(&h.dir));
}

#[gpui::test]
fn restore_starts_no_server_inside_itself_and_roots_every_one_at_the_folder(
    cx: &mut TestAppContext,
) {
    let (h, starts) = with_server(cx);
    let file = h.file("main.rs", "fn main() {}\n");
    let session = WindowSession {
        folder: Some(h.dir.clone()),
        groups: vec![one_group(vec![tab(&file)], 0)],
        ..WindowSession::default()
    };
    let (folder, started) = h
        .window
        .update(cx, |wb, window, cx| {
            wb.restore_session(session, true, window, cx);
            (wb.folder.clone(), starts.roots())
        })
        .unwrap();
    assert_eq!(
        folder.as_deref(),
        Some(h.dir.as_path()),
        "the folder comes first"
    );
    assert!(started.is_empty(), "nothing started inside restore_session");
    support::fake::until(cx, "the server", |_| !starts.roots().is_empty());
    // Every server is rooted at the folder: none started for a window with no folder.
    assert!(
        starts.roots().iter().all(|r| r == &h.dir),
        "{:?}",
        starts.roots()
    );
}

#[gpui::test]
fn the_active_group_follows_its_group_when_others_are_not_made(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let (a, b) = (h.file("a.txt", "a\n"), h.file("b.txt", "b\n"));
    let untitled = GroupSession {
        tabs: vec![TabSession::Untitled {
            number: 1,
            preview: false,
        }],
        active: Some(0),
        share: 0.2,
    };
    let session = WindowSession {
        // The second saved group (a.txt) was the active one.
        active_group: 1,
        groups: vec![
            untitled,
            GroupSession {
                share: 0.4,
                ..one_group(vec![tab(&a)], 0)
            },
            GroupSession {
                share: 0.4,
                ..one_group(vec![tab(&b)], 0)
            },
        ],
        ..WindowSession::default()
    };
    restore(h.window, cx, session, true);
    cx.run_until_parked();
    assert_eq!(
        shape(h.window, cx),
        vec![vec!["a.txt".to_string()], vec!["b.txt".to_string()]]
    );
    let active = h
        .window
        .update(cx, |wb, _, _| wb.active_document().map(|d| d.file_name()))
        .unwrap();
    assert_eq!(active.as_deref(), Some("a.txt"));
}

#[gpui::test]
fn hostile_numbers_in_a_session_change_nothing_they_should_not(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let (a, b) = (h.file("a.txt", "a\n"), h.file("b.txt", "b\n"));
    let session = WindowSession {
        active_group: usize::MAX,
        groups: vec![
            GroupSession {
                active: Some(usize::MAX),
                share: f32::INFINITY,
                ..one_group(vec![with_view_state(&a, u32::MAX, u32::MAX, f32::NAN)], 0)
            },
            GroupSession {
                share: f32::NAN,
                ..one_group(vec![with_view_state(&b, 0, 0, f32::INFINITY)], 0)
            },
        ],
        ..WindowSession::default()
    };
    restore(h.window, cx, session, true);
    cx.run_until_parked();
    assert_eq!(shape(h.window, cx).len(), 2);
    let (sizes, active) = h
        .window
        .update(cx, |wb, _, _| {
            (wb.groups.sizes().to_vec(), wb.groups.active_index())
        })
        .unwrap();
    assert_eq!(active, 1, "the last group, not a panic");
    assert!((sizes.iter().sum::<f32>() - 1.0).abs() < 1e-4, "{sizes:?}");
    assert!(sizes.iter().all(|s| s.is_finite() && *s > 0.0), "{sizes:?}");
    let ((line, col), scroll) = view(h.window, cx);
    assert!(scroll.is_finite() && line >= 1 && col >= 1);
}

#[gpui::test]
fn missing_files_and_folders_are_skipped_without_losing_the_rest(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let keep = h.file("keep.txt", "keep\n");
    let gone = h.dir.join("gone.txt");
    let session = WindowSession {
        folder: Some(h.dir.join("no-such-folder")),
        groups: vec![
            one_group(vec![tab(&gone), tab(&keep)], 0),
            one_group(vec![tab(&gone)], 0),
        ],
        ..WindowSession::default()
    };
    restore(h.window, cx, session, true);
    cx.run_until_parked();
    assert_eq!(shape(h.window, cx), vec![vec!["keep.txt".to_string()]]);
    let (folder, active) = h
        .window
        .update(cx, |wb, _, _| {
            (
                wb.folder.clone(),
                wb.active_document().map(|d| d.file_name()),
            )
        })
        .unwrap();
    assert_eq!(folder, None);
    assert_eq!(
        active.as_deref(),
        Some("keep.txt"),
        "the active tab moved to a survivor"
    );

    // A folder that is there restores even when its file is not.
    let w2 = new_window(cx);
    restore(
        w2,
        cx,
        WindowSession {
            folder: Some(h.dir.clone()),
            groups: vec![one_group(vec![tab(&gone)], 0)],
            ..WindowSession::default()
        },
        true,
    );
    cx.run_until_parked();
    let folder = w2.update(cx, |wb, _, _| wb.folder.clone()).unwrap();
    assert_eq!(folder.as_deref(), Some(h.dir.as_path()));
    assert!(shape(w2, cx).iter().all(Vec::is_empty));
}

fn with_view_state(path: &Path, row: u32, col: u32, scroll: f32) -> TabSession {
    TabSession::File {
        path: path.to_path_buf(),
        preview: false,
        sticky: false,
        view: Some(ViewState {
            selections: vec![SelectionPos {
                anchor_line: row,
                anchor_col: col,
                head_line: row,
                head_col: col,
            }],
            scroll_top: scroll,
            scroll_col: 0,
            scroll_left: 0.0,
            folded: Vec::new(),
        }),
    }
}

#[gpui::test]
fn view_state_is_applied_after_the_file_loads(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let file = h.file("a.txt", &long_text());
    let session = WindowSession {
        groups: vec![one_group(vec![with_view_state(&file, 6, 2, 40.0)], 0)],
        ..WindowSession::default()
    };
    let loading = h
        .window
        .update(cx, |wb, window, cx| {
            wb.restore_session(session, true, window, cx);
            wb.active_document().is_some_and(|d| d.loading)
        })
        .unwrap();
    assert!(loading, "the text is still being read");
    cx.run_until_parked();
    assert_eq!(view(h.window, cx), ((7, 3), 40.0));
}

#[gpui::test]
fn restore_view_state_false_skips_it(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let settings = state.path().join("settings.json");
    std::fs::write(
        &settings,
        r#"{ "workbench.editor.restoreViewState": false }"#,
    )
    .unwrap();
    let h = support::setup_with(cx, move |cx| nv_shell::load_user_settings(cx, settings));
    let file = h.file("a.txt", &long_text());
    let session = WindowSession {
        groups: vec![one_group(vec![with_view_state(&file, 6, 2, 40.0)], 0)],
        ..WindowSession::default()
    };
    restore(h.window, cx, session, true);
    cx.run_until_parked();
    assert_eq!(view(h.window, cx), ((1, 1), 0.0));
}

#[gpui::test]
fn untitled_tabs_are_not_recreated_empty(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let file = h.file("a.txt", "a\n");
    let session = WindowSession {
        groups: vec![one_group(
            vec![
                TabSession::Untitled {
                    number: 1,
                    preview: false,
                },
                tab(&file),
            ],
            0,
        )],
        ..WindowSession::default()
    };
    restore(h.window, cx, session, true);
    cx.run_until_parked();
    assert_eq!(shape(h.window, cx), vec![vec!["a.txt".to_string()]]);
    let untitled = h
        .window
        .update(cx, |wb, _, _| {
            wb.documents.iter().any(|d| d.untitled.is_some())
        })
        .unwrap();
    assert!(!untitled);

    // And a window's own untitled editor is not written.
    run(&h, cx, "workbench.action.files.newUntitledFile");
    let session = capture(h.window, cx);
    assert!(
        session
            .groups
            .iter()
            .flat_map(|g| &g.tabs)
            .all(|t| matches!(t, TabSession::File { .. })),
        "{session:?}"
    );
}

#[gpui::test]
fn a_dirty_flag_is_not_stored_but_the_path_is(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let file = h.file("a.txt", "on disk\n");
    h.open(cx, &file);
    support::fake::set_text(&h, cx, "unsaved edit\n");
    assert!(h.edited(cx));
    let session = capture(h.window, cx);
    let json = serde_json::to_string(&session).unwrap();
    assert!(json.contains("a.txt"), "{json}");
    assert!(!json.to_lowercase().contains("dirty"), "{json}");
    assert!(!json.contains("unsaved edit"), "{json}");

    // It restores clean, from disk.
    let w2 = new_window(cx);
    restore(w2, cx, session, true);
    cx.run_until_parked();
    let (text, dirty) = w2
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap();
            (v.read(cx).editor().text(), wb.has_dirty(cx))
        })
        .unwrap();
    assert_eq!(text, "on disk\n");
    assert!(!dirty);
}

#[gpui::test]
fn restoring_without_editors_restores_only_the_folder_and_layout(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let file = h.file("a.txt", "a\n");
    let session = WindowSession {
        folder: Some(h.dir.clone()),
        layout: LayoutSession {
            sidebar_visible: false,
            sidebar_view: "explorer".into(),
            panel_view: "terminal".into(),
            aux_visible: true,
            ..LayoutSession::default()
        },
        groups: vec![one_group(vec![tab(&file)], 0)],
        ..WindowSession::default()
    };
    restore(h.window, cx, session, false);
    cx.run_until_parked();
    let (folder, sidebar, tabs) = h
        .window
        .update(cx, |wb, _, _| {
            (wb.folder.clone(), wb.sidebar_visible, wb.documents.len())
        })
        .unwrap();
    assert_eq!(folder.as_deref(), Some(h.dir.as_path()));
    assert!(!sidebar);
    assert_eq!(tabs, 0);
}

// Saving.

#[gpui::test]
fn the_session_is_saved_five_seconds_after_a_change_and_on_close(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let file = h.file("a.txt", "a\n");
    git::open_folder(&h, cx, &h.dir.clone());
    // The folder is written at once (M4); the tab opened after it waits for the delay.
    let tabs = |cx: &mut TestAppContext| {
        stored(cx)
            .windows
            .first()
            .map(|w| w.groups.iter().map(|g| g.tabs.len()).sum::<usize>())
    };
    assert_eq!(tabs(cx), Some(0));
    h.open(cx, &file);
    cx.executor().advance_clock(Duration::from_millis(4900));
    cx.run_until_parked();
    assert_eq!(tabs(cx), Some(0), "not before the delay");
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    let session = stored(cx);
    assert_eq!(session.windows.len(), 1);
    let w = &session.windows[0];
    assert_eq!(w.folder.as_deref(), Some(h.dir.as_path()));
    assert_eq!(w.groups.len(), 1);
    assert!(matches!(&w.groups[0].tabs[0], TabSession::File { path, .. } if path == &file));
    assert!(!w.backup_id.is_empty());

    // Closing the last window keeps it as the one `window.restoreWindows: one` reopens, at
    // once.
    h.window
        .update(cx, |wb, window, cx| wb.close_window(window, cx))
        .unwrap();
    cx.run_until_parked();
    let session = stored(cx);
    assert!(session.windows.is_empty());
    let last = session
        .last_active
        .expect("the closed window is remembered");
    assert_eq!(last.folder.as_deref(), Some(h.dir.as_path()));
    assert_eq!(last.backup_id, w.backup_id);
}

/// M4: a folder change is written at once, not after the 5 s delay: a crash right after Open
/// Folder or Close Folder restores the folder the window had then.
#[gpui::test]
fn a_folder_change_is_saved_at_once(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let (a, b) = (h.dir.join("a"), h.dir.join("b"));
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    git::open_folder(&h, cx, &a);
    cx.executor().advance_clock(Duration::from_secs(6));
    cx.run_until_parked();
    let folder = |cx: &mut TestAppContext| {
        let session = stored(cx);
        assert!(session.windows.len() <= 1, "{session:?}");
        session.windows.first().and_then(|w| w.folder.clone())
    };
    assert_eq!(folder(cx).as_deref(), Some(a.as_path()));
    git::open_folder(&h, cx, &b);
    assert_eq!(
        folder(cx).as_deref(),
        Some(b.as_path()),
        "the switch, at once"
    );
    h.window
        .update(cx, |wb, window, cx| wb.close_folder(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(folder(cx), None, "Close Folder, at once");
}

#[gpui::test]
fn a_window_with_no_folder_no_tabs_and_the_default_layout_writes_no_session(
    cx: &mut TestAppContext,
) {
    let h = support::setup(cx);
    h.window
        .update(cx, |wb, window, cx| wb.sync_editor_state(window, cx))
        .unwrap();
    cx.executor().advance_clock(Duration::from_secs(6));
    cx.run_until_parked();
    assert!(stored(cx).is_empty());
    h.window
        .update(cx, |wb, window, cx| wb.close_window(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(stored(cx).is_empty());
}

#[gpui::test]
fn closing_an_empty_window_last_leaves_nothing_to_reopen(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    git::open_folder(&h, cx, &h.dir.clone());
    h.window
        .update(cx, |wb, window, cx| wb.close_window(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(
        stored(cx).last_active.is_some(),
        "the project window is the last one"
    );
    // A new empty window opens and is the last one to close: that is what comes back.
    let empty = new_window(cx);
    empty
        .update(cx, |wb, window, cx| wb.close_window(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(stored(cx).is_empty(), "{:?}", stored(cx));
}

/// P7C-F2R-N1: quit with only an empty window left forgets the project window that closed
/// before it, as closing the empty window last does.
#[gpui::test]
fn quitting_with_only_an_empty_window_left_reopens_an_empty_window(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let path = state.path().join("storage.json");
    let storage = path.clone();
    let h = support::setup_with(cx, move |cx| {
        nv_shell::load_storage(cx, storage);
    });
    git::open_folder(&h, cx, &h.dir.clone());
    h.window
        .update(cx, |wb, window, cx| wb.close_window(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(
        stored(cx).last_active.is_some(),
        "the project window closed last"
    );
    let _empty = new_window(cx);
    cx.update(save_all_windows);
    let on_disk = nv_workspace::Storage::load(&path);
    assert!(
        on_disk.session.last_active.is_none(),
        "{:?}",
        on_disk.session
    );
    assert!(on_disk.session.windows.is_empty());
}

#[gpui::test]
fn a_changed_window_replaces_its_own_entry_only(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let w2 = new_window(cx);
    let (a, b) = (h.file("a.txt", "a\n"), h.file("b.txt", "b\n"));
    h.open(cx, &a);
    w2.update(cx, |wb, window, cx| wb.open_path(b.clone(), window, cx))
        .unwrap();
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(6));
    cx.run_until_parked();
    assert_eq!(stored(cx).windows.len(), 2);
    h.open(cx, &b);
    cx.executor().advance_clock(Duration::from_secs(6));
    cx.run_until_parked();
    let session = stored(cx);
    assert_eq!(session.windows.len(), 2, "no duplicate entry");
    // Closing one of two removes it and leaves the other.
    w2.update(cx, |wb, window, cx| wb.close_window(window, cx))
        .unwrap();
    cx.run_until_parked();
    let session = stored(cx);
    assert_eq!(session.windows.len(), 1);
    assert!(session.last_active.is_none());
}

#[gpui::test]
fn quitting_saves_every_window_with_the_focused_one_last_active(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let path = state.path().join("storage.json");
    let storage = path.clone();
    let h = support::setup_with(cx, move |cx| {
        nv_shell::load_storage(cx, storage);
    });
    let w2 = new_window(cx);
    let (a, b) = (h.file("a.txt", "a\n"), h.file("b.txt", "b\n"));
    h.open(cx, &a);
    w2.update(cx, |wb, window, cx| wb.open_path(b.clone(), window, cx))
        .unwrap();
    cx.run_until_parked();
    // w2 is the focused window.
    w2.update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    cx.update(save_all_windows);
    // On disk at once, with no waiting.
    let on_disk = nv_workspace::Storage::load(&path);
    assert_eq!(on_disk.session.windows.len(), 2);
    let ids: Vec<String> = [h.window, w2]
        .iter()
        .map(|w| capture(*w, cx).backup_id)
        .collect();
    assert_eq!(on_disk.session.last_active.unwrap().backup_id, ids[1]);
}

#[gpui::test]
fn quit_saves_before_it_asks_about_unsaved_changes(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let file = h.file("a.txt", "a\n");
    git::open_folder(&h, cx, &h.dir.clone());
    h.open(cx, &file);
    support::fake::set_text(&h, cx, "edited\n");
    cx.update(nv_shell::documents::quit);
    cx.run_until_parked();
    // The question is up; the answer may cancel the quit, and the session is already kept.
    let session = stored(cx);
    assert_eq!(session.windows.len(), 1, "{session:?}");
    assert_eq!(session.windows[0].folder.as_deref(), Some(h.dir.as_path()));
}

// Bounds.

fn display(x: f32, y: f32, w: f32, h: f32) -> Bounds<gpui::Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
}

#[test]
fn restore_fullscreen_false_opens_normal_bounds() {
    let saved = SavedBounds {
        x: 100.0,
        y: 80.0,
        width: 900.0,
        height: 600.0,
    };
    let displays = [display(0.0, 0.0, 1440.0, 900.0)];
    let normal = display(100.0, 80.0, 900.0, 600.0);
    assert_eq!(
        restored_bounds(saved, WindowMode::Fullscreen, false, &displays, 0),
        WindowBounds::Windowed(normal)
    );
    assert_eq!(
        restored_bounds(saved, WindowMode::Fullscreen, true, &displays, 0),
        WindowBounds::Fullscreen(normal)
    );
    assert_eq!(
        restored_bounds(saved, WindowMode::Maximized, false, &displays, 0),
        WindowBounds::Maximized(normal)
    );
    assert_eq!(
        restored_bounds(saved, WindowMode::Normal, false, &displays, 0),
        WindowBounds::Windowed(normal)
    );
}

#[test]
fn restored_bounds_are_clamped_to_a_connected_display() {
    // The window was on a second display that is gone.
    let saved = SavedBounds {
        x: 2600.0,
        y: 100.0,
        width: 1000.0,
        height: 700.0,
    };
    let displays = [display(0.0, 0.0, 1440.0, 900.0)];
    let WindowBounds::Windowed(b) = restored_bounds(saved, WindowMode::Normal, false, &displays, 0)
    else {
        panic!("windowed");
    };
    assert!(f32::from(b.origin.x) + 128.0 <= 1440.0, "{b:?}");
    assert_eq!(f32::from(b.size.width), 1000.0);
    // Larger than the display: it shrinks to it.
    let big = SavedBounds {
        x: 0.0,
        y: 0.0,
        width: 5000.0,
        height: 4000.0,
    };
    let WindowBounds::Windowed(b) = restored_bounds(big, WindowMode::Normal, false, &displays, 0)
    else {
        panic!("windowed");
    };
    assert_eq!(
        (f32::from(b.size.width), f32::from(b.size.height)),
        (1440.0, 900.0)
    );
    // No display at all: as saved.
    let WindowBounds::Windowed(b) = restored_bounds(saved, WindowMode::Normal, false, &[], 0)
    else {
        panic!("windowed");
    };
    assert_eq!(f32::from(b.origin.x), 2600.0);
}

// Damage.

#[gpui::test]
fn a_corrupt_session_opens_an_empty_window(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let path = state.path().join("storage.json");
    std::fs::write(
        &path,
        r#"{ "recentFolders": ["/kept"], "session": { "version": 1, "windows": 17, "lastActive": "x" } }"#,
    )
    .unwrap();
    let storage = path.clone();
    let h = support::setup_with(cx, move |cx| nv_shell::load_storage(cx, storage));
    let session = stored(cx);
    assert!(session.is_empty());
    let recent = cx.update(|cx| {
        nv_shell::folder::storage(cx)
            .map(|s| s.recent_folders.clone())
            .unwrap_or_default()
    });
    assert_eq!(
        recent,
        vec![PathBuf::from("/kept")],
        "the rest of storage survives"
    );
    // What the plan makes of it is one empty window, which restores to an empty window.
    let plans = nv_workspace::session::plan_restore(
        nv_workspace::session::RestoreSetting::All,
        &session,
        &nv_workspace::session::Launch::default(),
        true,
        &|_| true,
    );
    assert_eq!(plans.len(), 1);
    let plan = plans.into_iter().next().unwrap();
    assert!(plan.session.is_none() && plan.open_folder.is_none());
    restore(
        h.window,
        cx,
        plan.session.unwrap_or_default(),
        plan.restore_editors,
    );
    cx.run_until_parked();
    let (folder, docs) = h
        .window
        .update(cx, |wb, _, _| (wb.folder.clone(), wb.documents.len()))
        .unwrap();
    assert_eq!((folder, docs), (None, 0));
}

fn grid_json(window: WindowHandle<Workbench>, cx: &mut TestAppContext) -> serde_json::Value {
    window
        .update(cx, |wb, _, _| {
            serde_json::to_value(wb.groups.get_layout()).unwrap()
        })
        .unwrap()
}

/// 7C-T9b: the editor grid's tree comes back (Split Down is rows, `[A | B/C]` keeps C inside
/// B's column), not one column per group.
#[gpui::test]
fn a_two_dimensional_grid_survives_a_relaunch(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let a = h.file("a.txt", "a\n");
    let b = h.file("b.txt", "b\n");
    let c = h.file("c.txt", "c\n");
    for p in [&a, &b, &c] {
        h.open(cx, p);
    }
    run(&h, cx, "workbench.action.splitEditorRight");
    run(&h, cx, "workbench.action.splitEditorDown");
    let before = grid_json(h.window, cx);
    assert_eq!(before["orientation"], 0);
    assert!(before["groups"][1]["groups"].is_array(), "{before}");
    let session = capture(h.window, cx);
    assert!(session.grid.is_some());
    assert_eq!(session.groups.len(), 3);

    let w2 = new_window(cx);
    restore(w2, cx, session, true);
    cx.run_until_parked();
    let after = grid_json(w2, cx);
    assert_eq!(after["orientation"], 0);
    assert_eq!(after["groups"].as_array().unwrap().len(), 2, "{after}");
    assert_eq!(
        after["groups"][1]["groups"].as_array().map(Vec::len),
        Some(2),
        "C stays inside B's column: {after}"
    );
}

/// A group with no saveable tab does not cost the window its grid: the tree is saved for the
/// groups that are saved.
#[gpui::test]
fn an_empty_group_does_not_drop_the_saved_grid(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let a = h.file("a.txt", "a\n");
    h.open(cx, &a);
    run(&h, cx, "workbench.action.splitEditorRight");
    run(&h, cx, "workbench.action.splitEditorDown");
    // The new group keeps only an untitled editor, which a session does not save.
    run(&h, cx, "workbench.action.files.newUntitledFile");
    run(&h, cx, "workbench.action.closeOtherEditors");
    let live = h.window.update(cx, |wb, _, _| wb.groups.len()).unwrap();
    assert_eq!(live, 3);
    let session = capture(h.window, cx);
    assert_eq!(session.groups.len(), 2);
    let grid = session.grid.expect("the grid is kept");
    assert_eq!(nv_workspace::grid::leaf_count(&grid), 2);
}

/// Split Down alone is two rows after a restart (it used to come back as two columns).
#[gpui::test]
fn split_down_comes_back_as_rows(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let a = h.file("a.txt", "a\n");
    h.open(cx, &a);
    run(&h, cx, "workbench.action.splitEditorDown");
    assert_eq!(grid_json(h.window, cx)["orientation"], 1);
    let session = capture(h.window, cx);
    let w2 = new_window(cx);
    restore(w2, cx, session, true);
    cx.run_until_parked();
    assert_eq!(grid_json(w2, cx)["orientation"], 1);
}

/// 7C-T9b: sizes the user set, the panel's and side bar's positions and the centered flag are
/// saved and put back; a part nobody sized stays unsaved (it follows the window's defaults).
#[gpui::test]
fn part_sizes_positions_and_centering_survive_a_relaunch(cx: &mut TestAppContext) {
    use nv_shell::{
        layout::{PanelPosition, SideBarPosition},
        part_sizes::PartSizes,
    };
    let h = support::setup(cx);
    let a = h.file("a.txt", "a\n");
    h.open(cx, &a);
    h.window
        .update(cx, |wb, window, cx| {
            let mut sizes = wb.part_sizes();
            sizes = PartSizes {
                sidebar: 333.0,
                aux: 311.0,
                panel: 222.0,
                ..sizes
            };
            wb.set_part_sizes(sizes, cx);
            wb.set_panel_position(PanelPosition::Right, window, cx);
            wb.set_sidebar_position(SideBarPosition::Right, cx);
            wb.set_centered(true, window, cx);
        })
        .unwrap();
    let session = capture(h.window, cx);
    let l = &session.layout;
    assert_eq!(
        (l.sidebar_width, l.aux_width, l.panel_height),
        (Some(333.0), Some(311.0), Some(222.0))
    );
    assert_eq!(l.panel_position.as_deref(), Some("right"));
    // The side bar side is `workbench.sideBar.location`'s, never the session's.
    assert_eq!(l.sidebar_position, None);
    assert_eq!(l.centered, Some(true));

    let w2 = new_window(cx);
    restore(w2, cx, session, true);
    cx.run_until_parked();
    let (sizes, panel, side, centered) = w2
        .update(cx, |wb, _, _| {
            (
                wb.part_sizes(),
                wb.panel_position(),
                wb.sidebar_position(),
                wb.centered_flag(),
            )
        })
        .unwrap();
    assert_eq!(
        (sizes.sidebar, sizes.aux, sizes.panel),
        (333.0, 311.0, 222.0)
    );
    assert_eq!(panel, PanelPosition::Right);
    assert_eq!(
        side,
        SideBarPosition::Left,
        "the setting's side, not a saved one"
    );
    assert!(centered);
}

/// A session written with a side bar position does not override `workbench.sideBar.location`.
#[gpui::test]
fn a_saved_side_bar_position_does_not_override_the_setting(cx: &mut TestAppContext) {
    use nv_shell::layout::SideBarPosition;
    let h = support::setup(cx);
    let ws = WindowSession {
        layout: LayoutSession {
            sidebar_visible: true,
            sidebar_view: "explorer".into(),
            sidebar_position: Some("right".into()),
            ..LayoutSession::default()
        },
        ..WindowSession::default()
    };
    restore(h.window, cx, ws, true);
    cx.run_until_parked();
    let side = h
        .window
        .update(cx, |wb, _, _| wb.sidebar_position())
        .unwrap();
    assert_eq!(side, SideBarPosition::Left);
}

/// A session written before the sizes and positions were kept restores with none of them.
#[gpui::test]
fn an_old_layout_session_changes_no_size_or_position(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let w = h.window;
    let before = w
        .update(cx, |wb, _, _| {
            (
                wb.part_sizes(),
                wb.panel_position(),
                wb.sidebar_position(),
                wb.centered_flag(),
            )
        })
        .unwrap();
    let ws = WindowSession {
        layout: LayoutSession {
            sidebar_visible: true,
            sidebar_view: "explorer".into(),
            ..LayoutSession::default()
        },
        ..WindowSession::default()
    };
    restore(w, cx, ws, true);
    cx.run_until_parked();
    let after = w
        .update(cx, |wb, _, _| {
            (
                wb.part_sizes(),
                wb.panel_position(),
                wb.sidebar_position(),
                wb.centered_flag(),
            )
        })
        .unwrap();
    assert_eq!(before, after);
}

/// B-3: a session save that finds the app busy runs a frame later, and later changes are
/// saved again (a dropped save left `save_scheduled` set: nothing was saved after it).
#[gpui::test]
fn a_session_save_that_finds_the_app_busy_runs_and_later_changes_save_again(
    cx: &mut TestAppContext,
) {
    let h = support::setup(cx);
    let saves = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.session_saves_for_test())
            .unwrap()
    };
    h.window
        .update(cx, |wb, _, cx| wb.note_session_dirty(cx))
        .unwrap();
    crate::busy_app::elapse_while_busy(&h, cx, nv_shell::session::SAVE_DELAY);
    crate::busy_app::next_frame(cx);
    assert_eq!(saves(cx), 1, "the busy save ran once the app was free");
    h.window
        .update(cx, |wb, _, cx| wb.note_session_dirty(cx))
        .unwrap();
    cx.executor().advance_clock(nv_shell::session::SAVE_DELAY);
    cx.run_until_parked();
    assert_eq!(saves(cx), 2, "a later change is saved too");
}
