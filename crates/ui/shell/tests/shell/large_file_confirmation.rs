//! `workbench.editorLargeFileConfirmation` (7E T23-06, R5): VS Code 1.143.0's large-file
//! confirmation placeholder, its exact text/size format/icon/actions, limit minimum and
//! default, and what happens on Open Anyway, Configure Limit, session restore, split and
//! Open to the Side.
#![allow(clippy::mutable_key_type)]
use crate::support;

use gpui::TestAppContext;
use nv_settings::Layer;
use nv_settings::editor_model::Scope;
use nv_shell::documents::DocId;
use nv_shell::large_file_confirmation as lfc;
use nv_shell::session::capture_window;
use nv_workspace::session::TabSession;
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

fn until(cx: &mut TestAppContext, what: &str, mut done: impl FnMut(&mut TestAppContext) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        cx.executor().advance_clock(Duration::from_millis(10));
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn settle(cx: &mut TestAppContext) {
    for _ in 0..6 {
        cx.executor().advance_clock(Duration::from_millis(16));
        cx.run_until_parked();
    }
}

fn set_limit(h: &support::Harness, cx: &mut TestAppContext, mb: f64) {
    let json = format!("{{ \"workbench.editorLargeFileConfirmation\": {mb} }}");
    h.window
        .update(cx, |wb, _, _| wb.settings.set_user(Some(&json)).unwrap())
        .unwrap();
}

fn prompt_size(h: &support::Harness, cx: &mut TestAppContext, id: DocId) -> Option<u64> {
    h.window
        .update(cx, |wb, _, _| {
            wb.doc(id)
                .and_then(|d| d.large_file_prompt.as_ref().map(|p| p.size))
        })
        .unwrap()
}

fn active_editor_text(h: &support::Harness, cx: &mut TestAppContext, id: DocId) -> String {
    h.window
        .update(cx, |wb, _, cx| {
            wb.doc(id)
                .map(|d| d.primary_view().read(cx).editor().text())
                .unwrap_or_default()
        })
        .unwrap()
}

fn doc_id(h: &support::Harness, cx: &mut TestAppContext) -> DocId {
    h.window
        .update(cx, |wb, _, _| wb.active_document().unwrap().id)
        .unwrap()
}

fn file_of_size(path: &std::path::Path, line: &str, size: usize) {
    let mut out = String::with_capacity(size + line.len());
    while out.len() < size {
        out.push_str(line);
    }
    out.truncate(size);
    std::fs::write(path, out.as_bytes()).unwrap();
}

#[test]
fn size_format_and_strings_are_vs_code_1_143_0() {
    assert_eq!(lfc::format_size(0), "0B");
    assert_eq!(lfc::format_size(1023), "1023B");
    assert_eq!(lfc::format_size(1024), "1.00KB");
    assert_eq!(lfc::format_size(1536), "1.50KB");
    assert_eq!(lfc::format_size(1024 * 1024), "1.00MB");
    assert_eq!(lfc::format_size(1024 * 1024 * 1024), "1.00GB");
    assert_eq!(lfc::format_size(1200 * 1024 * 1024), "1.17GB");
    assert_eq!(lfc::format_size(1024u64.pow(4)), "1.00TB");
    // Exact binary tie 1.125 MB: ECMAScript toFixed(2) picks the larger integer ("1.13").
    assert_eq!(lfc::format_size(1179648), "1.13MB");

    assert_eq!(
        lfc::confirmation_message(1024 * 1024 * 1024),
        "The file is not displayed in the text editor because it is very large (1.00GB)."
    );
    assert_eq!(
        lfc::MESSAGE_WITHOUT_SIZE,
        "The file is not displayed in the text editor because it is very large."
    );
    assert_eq!(lfc::OPEN_ANYWAY_LABEL, "Open Anyway");
    assert_eq!(lfc::CONFIGURE_LIMIT_LABEL, "Configure Limit");
    assert_eq!(
        lfc::OPEN_LARGE_FILE_ACTION,
        "workbench.action.openLargeFile"
    );
    assert_eq!(
        lfc::CONFIGURE_LIMIT_ACTION,
        "workbench.action.configureEditorLargeFileConfirmation"
    );
    assert_eq!(lfc::ERROR_EDITOR_PANE_ID, "workbench.editors.errorEditor");
    assert!(matches!(lfc::placeholder_icon(), nv_icons::Icon::Warning));
    assert_eq!(lfc::DEFAULT_CONFIRMATION_MB, 1024.0);
    assert_eq!(lfc::DEFAULT_CONFIRMATION_BYTES, 1073741824);
    assert_eq!(lfc::MINIMUM_CONFIRMATION_MB, 1.0);
    assert_eq!(lfc::placeholder_label("short label"), "short label");
}

#[test]
fn setting_is_implemented_with_1024_default_and_minimum_1() {
    let spec = nv_settings::schema::get(lfc::SETTING_KEY).expect("schema key");
    assert!(
        spec.implemented,
        "key in implemented.txt (no longer ignored)"
    );
    assert_eq!(spec.minimum, Some(1.0), "bundle minimum is 1 MB");
    assert_eq!(spec.default, serde_json::json!(1024));
    assert_eq!(spec.ty, nv_settings::schema::SettingType::Number);
    assert!(
        include_str!("../../../../core/settings/data/implemented.txt")
            .lines()
            .any(|l| l.trim() == lfc::SETTING_KEY)
    );

    let defaults = Layer::defaults().to_value();
    assert_eq!(
        defaults["tree"]["workbench"]["editorLargeFileConfirmation"],
        serde_json::json!(1024)
    );
    let store = nv_settings::SettingsStore::new();
    assert_eq!(lfc::limit_bytes(&store), 1024.0 * 1024.0 * 1024.0);
}

#[gpui::test]
fn default_1024mb_limit_gates_sparse_file_just_above_one_gib(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let path = h.dir.join("huge_sparse.bin");
    {
        let f = std::fs::File::create(&path).unwrap();
        f.set_len(lfc::DEFAULT_CONFIRMATION_BYTES + 1).unwrap();
    }
    h.open(cx, &path);
    let id = doc_id(&h, cx);
    assert_eq!(
        prompt_size(&h, cx, id),
        Some(lfc::DEFAULT_CONFIRMATION_BYTES + 1)
    );
    assert_eq!(
        active_editor_text(&h, cx, id),
        "",
        "no head or file text loaded"
    );
    assert!(h.bounds(cx, lfc::PROMPT_SELECTOR).is_some());
    assert!(h.bounds(cx, lfc::ICON_SELECTOR).is_some());
    assert!(h.bounds(cx, lfc::LABEL_SELECTOR).is_some());
    assert!(h.bounds(cx, lfc::OPEN_ANYWAY_SELECTOR).is_some());
    assert!(h.bounds(cx, lfc::CONFIGURE_LIMIT_SELECTOR).is_some());
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.server_for(id).is_none())
            .unwrap()
    );
}

#[gpui::test]
fn strictly_above_limit_triggers_and_exact_limit_does_not(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    set_limit(&h, cx, 1.0);
    let exact = h.dir.join("exact.txt");
    file_of_size(&exact, "abcdefghij\n", 1024 * 1024);
    // Make exact byte count exactly 1 MiB.
    std::fs::write(&exact, vec![b'a'; 1024 * 1024]).unwrap();
    h.open(cx, &exact);
    let id = doc_id(&h, cx);
    until(cx, "exact-limit file loads", |cx| {
        h.window
            .update(cx, |wb, _, _| wb.doc(id).is_some_and(|d| !d.loading))
            .unwrap()
    });
    assert_eq!(prompt_size(&h, cx, id), None);
    assert_eq!(active_editor_text(&h, cx, id).len(), 1024 * 1024);

    let over = h.dir.join("over.txt");
    std::fs::write(&over, vec![b'a'; 1024 * 1024 + 1]).unwrap();
    h.open(cx, &over);
    let id2 = doc_id(&h, cx);
    assert_eq!(prompt_size(&h, cx, id2), Some(1024 * 1024 + 1));
    assert_eq!(active_editor_text(&h, cx, id2), "");
}

#[gpui::test]
fn open_anyway_action_opens_file_completely_and_clears_placeholder(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    set_limit(&h, cx, 1.0);
    let path = h.dir.join("big.txt");
    // 24 MiB: over both the 1 MB injected limit and the 20 MiB stream threshold.
    let body = "hello open anyway line with text\n".repeat(24 * 1024 * 1024 / 34 + 100);
    std::fs::write(&path, &body).unwrap();
    let disk_before = std::fs::read(&path).unwrap();
    let full_text = nv_fs::load(&path).unwrap().rope.to_string();

    h.open(cx, &path);
    let id = doc_id(&h, cx);
    assert!(prompt_size(&h, cx, id).is_some());
    assert_eq!(active_editor_text(&h, cx, id), "");

    h.click(cx, lfc::OPEN_ANYWAY_SELECTOR);
    assert_eq!(
        prompt_size(&h, cx, id),
        None,
        "Open Anyway replaces placeholder at once"
    );
    until(cx, "Open Anyway finishes full load/stream", |cx| {
        h.window
            .update(cx, |wb, _, _| wb.doc(id).is_some_and(|d| !d.loading))
            .unwrap()
    });
    h.window
        .update(cx, |wb, _, cx| {
            let d = wb.doc(id).unwrap();
            assert_eq!(d.primary_view().read(cx).editor().text(), full_text);
            assert!(!d.primary_view().read(cx).editor().options.read_only);
            assert!(!d.is_dirty(cx));
        })
        .unwrap();
    assert_eq!(
        std::fs::read(&path).unwrap(),
        disk_before,
        "file on disk untouched"
    );
}

#[gpui::test]
fn configure_limit_action_opens_user_settings_at_key_without_opening_file(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    set_limit(&h, cx, 1.0);
    let path = h.dir.join("big.txt");
    file_of_size(&path, "some file content here\n", 4 * 1024 * 1024);

    h.open(cx, &path);
    let id = doc_id(&h, cx);
    assert!(prompt_size(&h, cx, id).is_some());

    h.click(cx, lfc::CONFIGURE_LIMIT_SELECTOR);
    until(cx, "Settings editor opened at query", |cx| {
        h.window
            .update(cx, |wb, _, cx| wb.settings_editor_state(cx))
            .unwrap()
            .is_some_and(|(_, q)| q == lfc::SETTING_KEY)
    });
    h.window
        .update(cx, |wb, _, cx| {
            assert_eq!(
                wb.settings_editor_state(cx),
                Some((Scope::User, lfc::SETTING_KEY.to_string()))
            );
        })
        .unwrap();
    assert!(prompt_size(&h, cx, id).is_some(), "placeholder remains");
    assert_eq!(active_editor_text(&h, cx, id), "", "file still not opened");
}

#[gpui::test]
fn placeholder_is_never_saved_or_edited_by_workspace_edit(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    set_limit(&h, cx, 1.0);
    let path = h.dir.join("big.txt");
    file_of_size(&path, "original disk text line\n", 4 * 1024 * 1024);
    let disk_before = std::fs::read(&path).unwrap();

    h.open(cx, &path);
    let id = doc_id(&h, cx);
    assert!(prompt_size(&h, cx, id).is_some());
    h.window
        .update(cx, |wb, window, cx| {
            wb.save_active(window, cx);
            wb.save_all(window, cx);
        })
        .unwrap();
    settle(cx);

    let mut map = HashMap::new();
    map.insert(
        nv_lsp::path_to_uri(&path),
        vec![nv_lsp::lsp::TextEdit::new(
            nv_lsp::lsp::Range::new(
                nv_lsp::lsp::Position::new(0, 0),
                nv_lsp::lsp::Position::new(0, 0),
            ),
            "INJECTED\n".to_string(),
        )],
    );
    let edit = nv_lsp::lsp::WorkspaceEdit {
        changes: Some(map),
        ..Default::default()
    };
    let outcome: Rc<RefCell<Option<Result<(), String>>>> = Rc::new(RefCell::new(None));
    let out_slot = outcome.clone();
    h.window
        .update(cx, |wb, window, cx| {
            wb.apply_workspace_edit(
                &edit,
                Box::new(move |_, res, _, _| *out_slot.borrow_mut() = Some(res)),
                window,
                cx,
            );
        })
        .unwrap();
    until(
        cx,
        "workspace edit refuses placeholder rather than waiting forever",
        |_| outcome.borrow().is_some(),
    );
    assert!(
        outcome.borrow().as_ref().unwrap().is_err(),
        "workspace edit refused"
    );
    assert_eq!(active_editor_text(&h, cx, id), "");
    assert_eq!(std::fs::read(&path).unwrap(), disk_before, "disk untouched");
}

#[gpui::test]
fn session_restore_shows_placeholder_again_even_after_open_anyway(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    set_limit(&h, cx, 1.0);
    let path = h.dir.join("big.txt");
    let body = "session restore line content here\n".repeat(4 * 1024 * 1024 / 33 + 50);
    std::fs::write(&path, &body).unwrap();

    h.open(cx, &path);
    let id = doc_id(&h, cx);
    assert!(prompt_size(&h, cx, id).is_some());

    // 1) A blocked placeholder saves as the file's tab and restores as the placeholder.
    let session1 = h
        .window
        .update(cx, |wb, window, cx| capture_window(wb, window, cx))
        .unwrap();
    let saved_as_file = session1
        .groups
        .iter()
        .flat_map(|g| &g.tabs)
        .any(|t| matches!(t, TabSession::File { path: p, .. } if p == &path));
    assert!(saved_as_file, "blocked tab saved as its file tab");

    // 2) After Open Anyway loads it, session save still persists a plain file tab (limits
    //    are runtime open options, never serialized in VS Code's FileEditorInput).
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_large_file_anyway(id, window, cx)
        })
        .unwrap();
    until(cx, "Open Anyway loaded full file", |cx| {
        h.window
            .update(cx, |wb, _, _| wb.doc(id).is_some_and(|d| !d.loading))
            .unwrap()
    });
    let session2 = h
        .window
        .update(cx, |wb, window, cx| capture_window(wb, window, cx))
        .unwrap();

    for (label, session) in [("blocked", session1), ("after Open Anyway", session2)] {
        let w2 = cx.add_window(nv_shell::Workbench::new);
        w2.update(cx, |_, window, _| window.activate_window())
            .unwrap();
        set_limit_on_window(w2, cx, 1.0);
        w2.update(cx, |wb, window, cx| {
            wb.restore_session(session, true, window, cx);
        })
        .unwrap();
        settle(cx);
        let blocked_shown = w2
            .update(cx, |wb, _, _| {
                wb.documents.iter().any(|d| {
                    d.path.as_deref() == Some(path.as_path()) && d.large_file_prompt.is_some()
                })
            })
            .unwrap();
        assert!(
            blocked_shown,
            "placeholder reappears on session restore ({label})"
        );
        let editor_empty = w2
            .update(cx, |wb, _, cx| {
                wb.documents
                    .iter()
                    .find(|d| d.path.as_deref() == Some(path.as_path()))
                    .map(|d| d.primary_view().read(cx).editor().text().is_empty())
            })
            .unwrap();
        assert_eq!(
            editor_empty,
            Some(true),
            "no file head shown on restore ({label})"
        );
        w2.update(cx, |_, window, _| window.remove_window())
            .unwrap();
    }
}

fn set_limit_on_window(
    w: gpui::WindowHandle<nv_shell::Workbench>,
    cx: &mut TestAppContext,
    mb: f64,
) {
    let json = format!("{{ \"workbench.editorLargeFileConfirmation\": {mb} }}");
    w.update(cx, |wb, _, _| wb.settings.set_user(Some(&json)).unwrap())
        .unwrap();
}

#[gpui::test]
fn split_and_open_to_the_side_keep_placeholder(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    set_limit(&h, cx, 1.0);
    let path = h.dir.join("big.txt");
    file_of_size(&path, "big file placeholder content\n", 4 * 1024 * 1024);
    let small = h.file("small.txt", "small text\n");
    h.open(cx, &small);

    h.open(cx, &path);
    let id = doc_id(&h, cx);
    assert!(prompt_size(&h, cx, id).is_some());
    assert!(h.bounds(cx, lfc::PROMPT_SELECTOR).is_some());

    // Open an already-open placeholder to the side: side group shows the placeholder too.
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_editor_to_side(0, id, window, cx)
        })
        .unwrap();
    settle(cx);
    h.window
        .update(cx, |wb, _, _| {
            assert!(wb.groups.groups().len() >= 2);
            assert!(
                wb.groups.groups()[1].contains(id),
                "side group shows the doc"
            );
            assert!(wb.doc(id).unwrap().large_file_prompt.is_some());
        })
        .unwrap();
    assert!(h.bounds(cx, lfc::PROMPT_SELECTOR).is_some());
    assert_eq!(
        active_editor_text(&h, cx, id),
        "",
        "split/side never loads head"
    );

    // Split Editor command also leaves the file behind its placeholder.
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.splitEditor", window, cx)
        })
        .unwrap();
    settle(cx);
    assert!(prompt_size(&h, cx, id).is_some());
    assert_eq!(active_editor_text(&h, cx, id), "");
    assert!(h.bounds(cx, lfc::PROMPT_SELECTOR).is_some());
}
