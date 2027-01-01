//! Shell wiring of streaming open (7E interface I2, AM14, audit T23-04 and R5): first window
//! at once, read-only `loading` document that is never saved, backed up or sent to a language
//! server half way, view state preserved, clean lifecycle and whole-file fallbacks.
#![allow(clippy::mutable_key_type)]
use crate::support;

use gpui::TestAppContext;
use nv_editor_view::EditorEvent;
use nv_fs::ReadOptions;
use nv_lsp::lsp::{Position, Range, TextEdit, WorkspaceEdit};
use nv_text::{SelRange, Selections};
use nv_workspace::OpenMode;
use nv_workspace::backup::{BackupKey, BackupStore};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};
use support::{Harness, fake};

fn filler(line: &str, target: usize) -> String {
    let mut s = String::with_capacity(target + line.len());
    while s.len() < target {
        s.push_str(line);
    }
    s
}

fn write_big(h: &Harness, name: &str, content: &[u8]) -> PathBuf {
    let p = h.dir.join(name);
    std::fs::write(&p, content).unwrap();
    p
}

fn settings(h: &Harness, cx: &mut TestAppContext, json: &str) {
    h.window
        .update(cx, |wb, _, _| wb.settings.set_user(Some(json)).unwrap())
        .unwrap();
}

fn doc_id(h: &Harness, cx: &mut TestAppContext) -> u64 {
    h.window
        .update(cx, |wb, _, _| wb.active_document().unwrap().id)
        .unwrap()
}

fn text_of(h: &Harness, cx: &mut TestAppContext, id: u64) -> String {
    h.window
        .update(cx, |wb, _, cx| {
            wb.doc(id)
                .map(|d| d.primary_view().read(cx).editor().text())
                .unwrap_or_default()
        })
        .unwrap()
}

fn is_loading(h: &Harness, cx: &mut TestAppContext, id: u64) -> bool {
    h.window
        .update(cx, |wb, _, _| wb.doc(id).is_none_or(|d| d.loading))
        .unwrap()
}

fn is_streaming(h: &Harness, cx: &mut TestAppContext, id: u64) -> bool {
    h.window
        .update(cx, |wb, _, _| wb.is_streaming_for_test(id))
        .unwrap()
}

/// Waits until the reader is paused and the UI has applied every batch the reader sent.
/// Returns the number of tail batches applied so far.
fn settle(cx: &mut TestAppContext) {
    for _ in 0..8 {
        cx.executor().advance_clock(Duration::from_millis(16));
        cx.run_until_parked();
    }
}

fn until(cx: &mut TestAppContext, what: &str, done: impl Fn(&mut TestAppContext) -> bool) {
    // Only a hang takes this long: on a busy machine a large file takes tens of seconds.
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        cx.executor().advance_clock(Duration::from_millis(8));
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn wait_held(h: &Harness, cx: &mut TestAppContext, id: u64) {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        cx.executor().advance_clock(Duration::from_millis(8));
        cx.run_until_parked();
        let state = h
            .window
            .update(cx, |wb, _, _| {
                let pause = wb.stream_pause_handle_for_test(id);
                (
                    pause.as_ref().is_some_and(|p| p.is_paused()),
                    wb.stream_idle_for_test(id),
                    wb.stream_batches_for_test(id),
                    wb.doc(id).map(|d| d.loading),
                )
            })
            .unwrap();
        if let (true, true, Some(_), Some(true)) = state {
            return;
        }
        let extra = h
            .window
            .update(cx, |wb, _, cx| {
                let d = wb.doc(id);
                (
                    d.map(|d| d.meta.encoding),
                    d.map(|d| d.meta.len_bytes),
                    d.map(|d| d.primary_view().read(cx).editor().rope().len_bytes()),
                    d.map(|d| d.meta.replacements),
                )
            })
            .unwrap();
        assert!(
            Instant::now() < deadline,
            "timed out waiting held: {state:?} extra={extra:?}"
        );
        std::thread::sleep(Duration::from_millis(3));
    }
}

fn wait_loaded(h: &Harness, cx: &mut TestAppContext, id: u64) {
    until(cx, "streamed document finished loading", |cx| {
        h.window
            .update(cx, |wb, _, _| {
                wb.doc(id)
                    .is_some_and(|d| !d.loading && !wb.is_streaming_for_test(id))
            })
            .unwrap()
    });
}

fn resume(h: &Harness, cx: &mut TestAppContext, id: u64) {
    h.window
        .update(cx, |wb, _, _| {
            if let Some(p) = wb.stream_pause_handle_for_test(id) {
                p.resume();
            }
        })
        .unwrap();
}

#[test]
fn stream_threshold_equals_editor_large_file_size() {
    assert_eq!(
        nv_fs::stream::STREAM_THRESHOLD,
        nv_editor::large_file::LARGE_FILE_SIZE_THRESHOLD as u64
    );
}

#[gpui::test]
fn large_file_shows_first_window_before_full_load(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let body = filler("fn line_of_text() { let value = 42; }\n", 28 * 1024 * 1024);
    let path = write_big(&h, "big.rs", body.as_bytes());
    let full_text = nv_fs::load(&path).unwrap().rope.to_string();

    h.window
        .update(cx, |wb, window, cx| {
            wb.arm_stream_pause_for_test(0);
            wb.open_path_with(path.clone(), OpenMode::Pinned, window, cx);
        })
        .unwrap();
    let id = doc_id(&h, cx);
    wait_held(&h, cx, id);

    let (partial, loading, read_only, large, alt_version) = h
        .window
        .update(cx, |wb, _, cx| {
            let d = wb.doc(id).unwrap();
            let ed = d.primary_view().read(cx).editor();
            (
                ed.text(),
                d.loading,
                ed.options.read_only,
                ed.is_large_file(),
                ed.alternative_version(),
            )
        })
        .unwrap();
    assert!(!partial.is_empty(), "first window shown");
    assert!(partial.ends_with('\n'), "head cut after line break");
    assert!(partial.len() < body.len(), "not the whole file yet");
    assert!(body.starts_with(&partial));
    assert!(loading, "stays marked loading while stream unfinished");
    assert!(read_only, "read-only during stream");
    assert!(large, "large-file decided from file size before head shows");

    // Resume and let the tail finish.
    h.window
        .update(cx, |wb, _, _| {
            if let Some(p) = wb.stream_pause_handle_for_test(id) {
                p.resume();
            }
        })
        .unwrap();
    wait_loaded(&h, cx, id);
    let (final_text, final_large, final_ro, final_alt, dirty) = h
        .window
        .update(cx, |wb, _, cx| {
            let d = wb.doc(id).unwrap();
            let ed = d.primary_view().read(cx).editor();
            (
                ed.text(),
                ed.is_large_file(),
                ed.options.read_only,
                ed.alternative_version(),
                d.is_dirty(cx),
            )
        })
        .unwrap();
    assert_eq!(final_text, full_text);
    assert!(final_large, "large_file does not flip off");
    assert!(!final_ro);
    assert_eq!(
        final_alt, alt_version,
        "stream batches never enter undo history"
    );
    assert!(!dirty);
}

#[gpui::test]
fn large_file_decided_once_and_no_notice_mid_load(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let body = filler(
        "ordinary text line for large file checks\n",
        26 * 1024 * 1024,
    );
    let path = write_big(&h, "flags.txt", body.as_bytes());
    h.window
        .update(cx, |wb, window, cx| {
            wb.arm_stream_pause_for_test(2);
            wb.open_path_with(path, OpenMode::Pinned, window, cx);
        })
        .unwrap();
    let id = doc_id(&h, cx);
    wait_held(&h, cx, id);

    let notices = |cx: &mut TestAppContext| -> usize {
        h.window
            .update(cx, |wb, _, _| {
                wb.notifications()
                    .items()
                    .iter()
                    .filter(|n| n.text().contains("tokenization, wrapping, folding"))
                    .count()
            })
            .unwrap()
    };
    assert_eq!(
        notices(cx),
        0,
        "no large-file notice while load is in flight"
    );

    // Batches arriving keep the flag stable and keep loading read-only.
    for _ in 0..3 {
        std::thread::sleep(Duration::from_millis(10));
        settle(cx);
    }
    h.window
        .update(cx, |wb, _, cx| {
            let d = wb.doc(id).unwrap();
            assert!(d.loading);
            assert!(d.primary_view().read(cx).editor().is_large_file());
            assert_eq!(notices_count(wb), 0);
        })
        .unwrap();

    resume(&h, cx, id);
    wait_loaded(&h, cx, id);
    assert_eq!(notices(cx), 1, "one large-file notice once loaded, at most");

    fn notices_count(wb: &nv_shell::Workbench) -> usize {
        wb.notifications()
            .items()
            .iter()
            .filter(|n| n.text().contains("tokenization, wrapping, folding"))
            .count()
    }
}

/// Fake server running (started by a small seed file) plus hot-exit backups installed.
fn setup_server_and_backups(cx: &mut TestAppContext) -> (Harness, tempfile::TempDir, PathBuf, u64) {
    let backup_tmp = tempfile::tempdir().unwrap();
    let root = backup_tmp.path().join("Backups");
    let for_cb = root.clone();
    let h = support::setup_with(cx, move |cx| {
        cx.set_global(fake::fake_config(&[]));
        nv_shell::hot_exit::install_backups(cx, for_cb, true);
    });
    cx.executor().allow_parking();
    let seed = h.file("seed.rs", "fn seed() {}\n");
    h.open(cx, &seed);
    fake::ready(&h, cx);
    let seed_id = doc_id(&h, cx);
    (h, backup_tmp, root, seed_id)
}

fn server_log_of(h: &Harness, cx: &mut TestAppContext, doc: u64) -> Vec<String> {
    h.window
        .update(cx, |wb, _, _| {
            wb.server_for(doc)
                .map(|s| s.server.log())
                .unwrap_or_default()
        })
        .unwrap()
}

fn server_open_uris(h: &Harness, cx: &mut TestAppContext, doc: u64) -> Vec<String> {
    let req = h
        .window
        .update(cx, |wb, _, _| {
            wb.server_for(doc).map(|s| {
                s.server.request_within::<fake::OpenDocuments>(
                    serde_json::json!({}),
                    Duration::from_secs(10),
                )
            })
        })
        .unwrap();
    let Some(req) = req else { return Vec::new() };
    futures::executor::block_on(req).unwrap_or_default()
}

fn backup_files(root: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else {
                    out.push(p);
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(root, &mut out);
    out
}

#[gpui::test]
fn half_loaded_stream_is_never_written_saved_backed_up_formatted_or_sent_to_lsp(
    cx: &mut TestAppContext,
) {
    let (h, _keep, backup_root, seed_id) = setup_server_and_backups(cx);
    // 32 MiB: above 20 MiB stream threshold, below the 50 MiB LSP sync cap.
    let body = filler(
        "fn stream_line() { let needle_marker = 1; }\n",
        32 * 1024 * 1024,
    );
    let path = write_big(&h, "big.rs", body.as_bytes());
    let disk_before = std::fs::read(&path).unwrap();
    let full_loaded = nv_fs::load(&path).unwrap();
    let full_text = full_loaded.rope.to_string();

    h.window
        .update(cx, |wb, window, cx| {
            wb.arm_stream_pause_for_test(3);
            wb.open_path_with(path.clone(), OpenMode::Pinned, window, cx);
        })
        .unwrap();
    let id = doc_id(&h, cx);
    wait_held(&h, cx, id);

    let partial = text_of(&h, cx, id);
    assert!(partial.len() >= 1024 * 1024 && partial.len() < full_text.len());
    assert!(
        full_text.starts_with(&partial),
        "head + batches prefix of full text"
    );
    assert!(is_loading(&h, cx, id));
    assert!(is_streaming(&h, cx, id));

    // The server running for the folder knows nothing of the streaming document yet.
    let big_uri = nv_lsp::path_to_uri(&path).to_string();
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.server_for(id).is_none())
            .unwrap()
    );
    let open_before = server_open_uris(&h, cx, seed_id);
    assert!(
        !open_before.iter().any(|u| u.contains("big.rs")),
        "didOpen must not be sent for a half-loaded stream: {open_before:?}"
    );
    let log_at_hold = server_log_of(&h, cx, seed_id);

    // Editor edits and find/replace in editor are refused by read-only.
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.doc(id).unwrap().primary_view().clone();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    let _ = ed.input_text(None, "SHOULD NOT LAND");
                    ed.set_find_search("needle_marker");
                    assert_eq!(ed.find_state().search, "needle_marker");
                });
            });
        })
        .unwrap();
    assert_eq!(text_of(&h, cx, id), partial);

    // Explicit Save, Save All, format, and adversarial Changed/Blurred events with auto save.
    settings(
        &h,
        cx,
        r#"{ "files.autoSave": "afterDelay", "files.autoSaveDelay": 10, "editor.formatOnSave": true }"#,
    );
    h.window
        .update(cx, |wb, window, cx| {
            wb.save_active(window, cx);
            wb.save_all(window, cx);
            wb.format_document(window, cx);
            let view = wb.doc(id).unwrap().primary_view().clone();
            view.update(cx, |_, cx| {
                cx.emit(EditorEvent::Blurred);
                cx.emit(EditorEvent::Changed);
            });
        })
        .unwrap();
    settle(cx);
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx);
    std::thread::sleep(Duration::from_millis(50));
    settle(cx);

    // Hot exit / shutdown confirmation must not back up a half file.
    let went_ahead = Rc::new(std::cell::Cell::new(false));
    let go = went_ahead.clone();
    h.window
        .update(cx, |wb, window, cx| {
            wb.confirm_shutdown(
                nv_shell::hot_exit::ShutdownReason::Quit,
                window,
                cx,
                move |_, _, _| go.set(true),
            );
        })
        .unwrap();
    until(cx, "shutdown check done", |_| went_ahead.get());
    settle(cx);

    assert_eq!(
        std::fs::read(&path).unwrap(),
        disk_before,
        "disk bytes unchanged"
    );
    assert!(
        backup_files(&backup_root).is_empty(),
        "no backup files written"
    );
    let window_backup_id = h.window.update(cx, |wb, _, _| wb.backup_id()).unwrap();
    let listed = BackupStore::new(backup_root.clone()).list(&window_backup_id);
    assert!(
        !listed
            .iter()
            .any(|k| matches!(k, BackupKey::File(p) if p == &path)),
        "no backup key for big file: {listed:?}"
    );
    h.window
        .update(cx, |wb, _, cx| {
            let d = wb.doc(id).unwrap();
            assert!(!d.backup_timer_for_test(), "no backup timer pending");
            assert!(!d.is_dirty(cx), "streaming document is never dirty");
        })
        .unwrap();

    assert_eq!(
        text_of(&h, cx, id),
        partial,
        "editor text still the held prefix"
    );
    let log_after_ops = server_log_of(&h, cx, seed_id);
    let new_entries: Vec<_> = log_after_ops[log_at_hold.len().min(log_after_ops.len())..].to_vec();
    assert!(
        !new_entries
            .iter()
            .any(|e| e.contains(&big_uri) || e.contains("big.rs")),
        "server heard nothing about the streaming file during stream: {new_entries:?}"
    );
    assert!(
        !log_after_ops
            .iter()
            .any(|e| e.starts_with("textDocument/formatting")),
        "format did not run on half-loaded document"
    );
    assert_eq!(text_of(&h, cx, id), partial);
}

#[gpui::test]
fn workspace_edit_waits_for_stream_instead_of_editing_half_text(cx: &mut TestAppContext) {
    let (h, _keep, _root, _seed_id) = setup_server_and_backups(cx);
    let body = filler("fn original_first_line() {}\n", 32 * 1024 * 1024);
    let path = write_big(&h, "big.rs", body.as_bytes());
    let disk_before = std::fs::read(&path).unwrap();
    let full_text = nv_fs::load(&path).unwrap().rope.to_string();

    h.window
        .update(cx, |wb, window, cx| {
            wb.arm_stream_pause_for_test(2);
            wb.open_path_with(path.clone(), OpenMode::Pinned, window, cx);
        })
        .unwrap();
    let id = doc_id(&h, cx);
    wait_held(&h, cx, id);
    let partial = text_of(&h, cx, id);

    let mut map = HashMap::new();
    map.insert(
        nv_lsp::path_to_uri(&path),
        vec![TextEdit::new(
            Range::new(Position::new(0, 0), Position::new(0, 3)),
            "REPLACED".to_string(),
        )],
    );
    let edit = WorkspaceEdit {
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
    settle(cx);
    std::thread::sleep(Duration::from_millis(60));
    settle(cx);

    assert!(outcome.borrow().is_none(), "workspace edit waits for load");
    assert_eq!(text_of(&h, cx, id), partial, "half text untouched by edit");
    assert_eq!(std::fs::read(&path).unwrap(), disk_before, "disk untouched");

    resume(&h, cx, id);
    until(cx, "workspace edit finishes after full load", |_| {
        outcome.borrow().is_some()
    });
    assert_eq!(outcome.borrow().as_ref().unwrap(), &Ok(()));
    wait_loaded(&h, cx, id);
    let final_text = text_of(&h, cx, id);
    assert_eq!(final_text, format!("REPLACED{}", &full_text[3..]));
    assert!(final_text.len() > full_text.len() / 2);
}

#[gpui::test]
fn scroll_selection_and_find_survive_batches(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let mut body = filler("a plain line without the search word\n", 25 * 1024 * 1024);
    body.push_str("needle_target at the very end\n");
    body.push_str(&filler("more tail lines after match\n", 2 * 1024 * 1024));
    let path = write_big(&h, "find.txt", body.as_bytes());
    let full_text = nv_fs::load(&path).unwrap().rope.to_string();

    h.window
        .update(cx, |wb, window, cx| {
            wb.arm_stream_pause_for_test(2);
            wb.open_path_with(path, OpenMode::Pinned, window, cx);
        })
        .unwrap();
    let id = doc_id(&h, cx);
    wait_held(&h, cx, id);

    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.doc(id).unwrap().primary_view().clone();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    ed.set_find_search("needle_target");
                    ed.set_selections(Selections::single(SelRange::new(2000, 2005)));
                    ed.set_scroll_row(12.0);
                });
            });
        })
        .unwrap();

    // Also let a few more batches arrive while selection is set (in case not yet resumed:
    // here resume delivers the rest and must keep the state).
    resume(&h, cx, id);
    wait_loaded(&h, cx, id);

    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.doc(id).unwrap().primary_view().clone();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    let r = ed.selections().primary().range();
                    assert_eq!((r.start, r.end), (2000, 2005), "selection kept");
                    assert!(
                        (ed.scroll_row() - 12.0).abs() < 0.01,
                        "scroll row kept: {}",
                        ed.scroll_row()
                    );
                    assert_eq!(ed.find_state().search, "needle_target", "find query kept");
                    let matches = ed.find_matches();
                    assert!(
                        matches.iter().any(|m| m.start > 24 * 1024 * 1024),
                        "find matches late in file"
                    );
                });
            });
        })
        .unwrap();
    assert_eq!(text_of(&h, cx, id), full_text);
}

#[gpui::test]
fn dominant_line_ending_not_heads_reloads_to_whole_file_eol(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let mut body = filler("head lf line only\n", 3 * 1024 * 1024);
    body.push_str(&filler(
        "tail crlf line with enough text here\r\n",
        28 * 1024 * 1024,
    ));
    let path = write_big(&h, "crlf_dominant.txt", body.as_bytes());
    let full = nv_fs::load(&path).unwrap();
    assert_eq!(full.meta.line_ending, nv_text::LineEnding::CrLf);

    h.open(cx, &path);
    let id = doc_id(&h, cx);
    wait_loaded(&h, cx, id);

    let (text, meta, buf_eol) = h
        .window
        .update(cx, |wb, _, cx| {
            let d = wb.doc(id).unwrap();
            let ed = d.primary_view().read(cx).editor();
            (ed.text(), d.meta.clone(), ed.line_ending())
        })
        .unwrap();
    assert_eq!(meta, full.meta);
    assert_eq!(meta.line_ending, nv_text::LineEnding::CrLf);
    assert_eq!(buf_eol, nv_text::LineEnding::CrLf);
    assert_eq!(text, full.rope.to_string());
}

#[gpui::test]
fn dominant_lf_matching_head_needs_no_reload_and_matches_load(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let mut body = filler("head line one two three\n", 3 * 1024 * 1024);
    body.push_str(&"crlf part\r\n".repeat(300_000));
    let path = write_big(&h, "lf_dominant.txt", body.as_bytes());
    let full = nv_fs::load(&path).unwrap();

    h.open(cx, &path);
    let id = doc_id(&h, cx);
    wait_loaded(&h, cx, id);
    h.window
        .update(cx, |wb, _, cx| {
            let d = wb.doc(id).unwrap();
            assert_eq!(d.meta, full.meta);
            assert_eq!(
                d.primary_view().read(cx).editor().text(),
                full.rope.to_string()
            );
        })
        .unwrap();
}

#[gpui::test]
fn failed_stream_late_invalid_utf8_falls_back_to_full_lossy_load(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let mut bytes = filler("valid ascii line before bad byte\n", 26 * 1024 * 1024).into_bytes();
    bytes.extend_from_slice(b"\xff\xfe bad byte here\n");
    bytes.extend_from_slice(&filler("valid line after bad bytes\n", 4 * 1024 * 1024).into_bytes());
    let path = write_big(&h, "late_bad.txt", &bytes);
    let full = nv_fs::load(&path).unwrap();
    assert!(full.meta.replacements > 0);

    h.open(cx, &path);
    let id = doc_id(&h, cx);
    wait_loaded(&h, cx, id);
    let (text, meta, ro) = h
        .window
        .update(cx, |wb, _, cx| {
            let d = wb.doc(id).unwrap();
            (
                d.primary_view().read(cx).editor().text(),
                d.meta.clone(),
                d.primary_view().read(cx).editor().options.read_only,
            )
        })
        .unwrap();
    assert_eq!(meta, full.meta);
    assert_eq!(text, full.rope.to_string());
    assert_eq!(text.len(), full.rope.to_string().len(), "never a half file");
    assert!(ro, "read_only follows full load meta");
}

#[gpui::test]
fn external_change_and_truncation_during_stream_reload_from_disk(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let body = filler(
        "original stream line content for external change\n",
        30 * 1024 * 1024,
    );
    let path = write_big(&h, "external.txt", body.as_bytes());
    h.window
        .update(cx, |wb, window, cx| {
            wb.arm_stream_pause_for_test(1);
            wb.open_path_with(path.clone(), OpenMode::Pinned, window, cx);
        })
        .unwrap();
    let id = doc_id(&h, cx);
    wait_held(&h, cx, id);

    let replacement = "external replacement content\n".repeat(5000);
    std::fs::write(&path, &replacement).unwrap();
    resume(&h, cx, id);
    wait_loaded(&h, cx, id);
    assert_eq!(text_of(&h, cx, id), replacement);

    // Truncation mid-stream.
    let path2 = write_big(&h, "trunc.txt", body.as_bytes());
    h.window
        .update(cx, |wb, window, cx| {
            wb.arm_stream_pause_for_test(1);
            wb.open_path_with(path2.clone(), OpenMode::Pinned, window, cx);
        })
        .unwrap();
    let id2 = doc_id(&h, cx);
    wait_held(&h, cx, id2);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path2)
        .unwrap()
        .set_len(16384)
        .unwrap();
    resume(&h, cx, id2);
    wait_loaded(&h, cx, id2);
    let expected = nv_fs::load(&path2).unwrap().rope.to_string();
    assert_eq!(text_of(&h, cx, id2), expected);
    assert!(expected.len() < 20_000);
}

/// Two names of one file, the second opened while the first still streams: one tab, as when
/// the first has finished loading.
#[gpui::test]
fn the_same_file_under_another_name_joins_the_streaming_tab(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let body = filler("one file with two names\n", 24 * 1024 * 1024);
    let path = write_big(&h, "real.txt", body.as_bytes());
    let alias = h.dir.join("alias.txt");
    std::os::unix::fs::symlink(&path, &alias).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.arm_stream_pause_for_test(0);
            wb.open_path_with(path, OpenMode::Pinned, window, cx);
        })
        .unwrap();
    let id = doc_id(&h, cx);
    wait_held(&h, cx, id);
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_path_with(alias, OpenMode::Pinned, window, cx);
        })
        .unwrap();
    let second = doc_id(&h, cx);
    if second != id {
        until(cx, "the second name to join the first tab", |cx| {
            h.window
                .update(cx, |wb, _, _| wb.doc(second).is_none())
                .unwrap()
        });
    }
    assert_eq!(doc_id(&h, cx), id);
    resume(&h, cx, id);
    wait_loaded(&h, cx, id);
    assert!(text_of(&h, cx, id) == body);
}

#[gpui::test]
fn closing_tab_mid_stream_cancels_promptly_and_cleanly(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let body = filler(
        "line to be cancelled when closing the tab\n",
        40 * 1024 * 1024,
    );
    let path = write_big(&h, "closeme.txt", body.as_bytes());
    h.window
        .update(cx, |wb, window, cx| {
            wb.arm_stream_pause_for_test(0);
            wb.open_path_with(path, OpenMode::Pinned, window, cx);
        })
        .unwrap();
    let id = doc_id(&h, cx);
    wait_held(&h, cx, id);
    assert!(is_streaming(&h, cx, id));

    let t0 = Instant::now();
    h.window
        .update(cx, |wb, window, cx| {
            let gi = wb.groups.active_index();
            wb.close(gi, id, window, cx);
        })
        .unwrap();
    assert!(
        t0.elapsed() < Duration::from_secs(1),
        "close blocked: {:?}",
        t0.elapsed()
    );
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.doc(id).is_none())
            .unwrap()
    );
    settle(cx);
    std::thread::sleep(Duration::from_millis(50));
    settle(cx);
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.doc(id).is_none())
            .unwrap()
    );
}

#[gpui::test]
fn revert_during_stream_cancels_and_loads_whole_file(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let body = filler(
        "line for revert while streaming with full body text\n",
        28 * 1024 * 1024,
    );
    let path = write_big(&h, "revert.txt", body.as_bytes());
    let full_text = nv_fs::load(&path).unwrap().rope.to_string();
    h.window
        .update(cx, |wb, window, cx| {
            wb.arm_stream_pause_for_test(1);
            wb.open_path_with(path, OpenMode::Pinned, window, cx);
        })
        .unwrap();
    let id = doc_id(&h, cx);
    wait_held(&h, cx, id);

    h.window
        .update(cx, |wb, window, cx| {
            wb.revert_document_for_test(id, window, cx);
        })
        .unwrap();
    assert!(
        !is_streaming(&h, cx, id),
        "revert cancels the stream at once"
    );
    assert!(
        is_loading(&h, cx, id),
        "still loading until reload completes"
    );
    wait_loaded(&h, cx, id);
    assert_eq!(text_of(&h, cx, id), full_text);
}

#[gpui::test]
fn reopen_with_encoding_during_stream_cancels_and_reads_in_new_encoding(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let mut bytes = filler("ascii head line that streams as utf8\n", 20 * 1024 * 1024).into_bytes();
    for _ in 0..700_000 {
        bytes.extend_from_slice(b"caf\xe9 line\r\n");
    }
    let path = write_big(&h, "latin.rs", &bytes);
    let opts = ReadOptions {
        explicit: Some("windows1252"),
        ..ReadOptions::default()
    };
    let expected = nv_fs::load_with(&path, &opts, &mut |_| {}).unwrap();

    h.window
        .update(cx, |wb, window, cx| {
            wb.arm_stream_pause_for_test(2);
            wb.open_path_with(path, OpenMode::Pinned, window, cx);
        })
        .unwrap();
    let id = doc_id(&h, cx);
    wait_held(&h, cx, id);

    h.window
        .update(cx, |wb, window, cx| {
            wb.reopen_with_encoding(id, "windows1252", window, cx);
        })
        .unwrap();
    assert!(
        !is_streaming(&h, cx, id),
        "reopen with encoding cancels stream"
    );
    wait_loaded(&h, cx, id);
    h.window
        .update(cx, |wb, _, cx| {
            let d = wb.doc(id).unwrap();
            assert_eq!(d.meta.encoding, "windows1252");
            assert_eq!(d.meta, expected.meta);
            assert_eq!(
                d.primary_view().read(cx).editor().text(),
                expected.rope.to_string()
            );
        })
        .unwrap();
}

#[gpui::test]
fn rename_during_stream_cancels_and_loads_document_at_new_path(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let a = write_big(
        &h,
        "a_stream.txt",
        filler("content originally in a\n", 30 * 1024 * 1024).as_bytes(),
    );
    let b = h.dir.join("b_stream.txt");
    h.window
        .update(cx, |wb, window, cx| {
            wb.arm_stream_pause_for_test(1);
            wb.open_path_with(a.clone(), OpenMode::Pinned, window, cx);
        })
        .unwrap();
    let id = doc_id(&h, cx);
    wait_held(&h, cx, id);

    let a_key = std::fs::canonicalize(&a).unwrap();
    let before = h
        .window
        .update(cx, |wb, _, _| wb.begin_move_for_test(&a, &a_key))
        .unwrap();
    std::fs::rename(&a, &b).unwrap();
    let b_new = filler("new content written at b after rename\n", 24 * 1024 * 1024);
    std::fs::write(&b, &b_new).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.repoint_documents_for_test(&a, &a_key, &b, &before, window, cx);
        })
        .unwrap();

    assert!(!is_streaming(&h, cx, id), "old stream cancelled on rename");
    h.window
        .update(cx, |wb, _, _| {
            assert_eq!(wb.doc(id).unwrap().path.as_deref(), Some(b.as_path()));
        })
        .unwrap();
    wait_loaded(&h, cx, id);
    assert_eq!(text_of(&h, cx, id), b_new);
    assert_eq!(std::fs::read_to_string(&b).unwrap(), b_new);
}

#[gpui::test]
fn find_and_replace_treats_stream_as_loading_and_never_writes_half_file(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let ws = h.dir.join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    let body = filler("line with needleword in every line\n", 26 * 1024 * 1024);
    let path = ws.join("data.txt");
    std::fs::write(&path, &body).unwrap();
    let full_before = body.clone();

    h.window
        .update(cx, |wb, window, cx| {
            wb.open_folder(ws.clone(), window, cx);
        })
        .unwrap();
    settle(cx);
    h.window
        .update(cx, |wb, window, cx| {
            wb.arm_stream_pause_for_test(2);
            wb.open_path_with(path.clone(), OpenMode::Pinned, window, cx);
        })
        .unwrap();
    let id = doc_id(&h, cx);
    wait_held(&h, cx, id);
    let partial = text_of(&h, cx, id);

    // Search from disk and run Replace All while the stream is held half way.
    h.window
        .update(cx, |wb, window, cx| {
            wb.show_search(window, cx);
            if let Some(s) = wb.search.as_mut() {
                let q = s.query.clone();
                q.update(cx, |i, cx| i.set_text("needleword", cx));
                s.replace_visible = true;
                let r = s.replace.clone();
                r.update(cx, |i, cx| i.set_text("foundtoken", cx));
            }
            wb.run_search(cx);
        })
        .unwrap();
    until(cx, "search results found", |cx| {
        h.window
            .update(cx, |wb, _, _| {
                wb.search
                    .as_ref()
                    .is_some_and(|s| !s.searching && s.summary.is_some_and(|sm| sm.files > 0))
            })
            .unwrap()
    });
    h.window
        .update(cx, |wb, window, cx| wb.replace_all_in_search(window, cx))
        .unwrap();
    settle(cx);
    if cx.pending_prompt().is_some() {
        cx.simulate_prompt_answer("Replace");
    }
    // Disk is rewritten from the full file on disk (same length, never the half editor text).
    let expected_len = full_before.len();
    let dl = Instant::now() + Duration::from_secs(15);
    let disk_changed = loop {
        settle(cx);
        let disk_text = std::fs::read_to_string(&path).unwrap_or_default();
        if disk_text.matches("foundtoken").count() > 0 {
            assert_eq!(
                disk_text.len(),
                expected_len,
                "disk full length, never half"
            );
            break disk_text;
        }
        assert!(Instant::now() < dl, "replace on disk did not run");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(
        disk_changed.ends_with(&full_before[full_before.len() - 4096..]),
        "disk retains full file tail, not a half file"
    );
    assert_eq!(
        text_of(&h, cx, id),
        partial,
        "loading editor's own buffer not replaced by disk replace"
    );

    resume(&h, cx, id);
    until(cx, "streamed doc converges to full replaced text", |cx| {
        text_of(&h, cx, id) == disk_changed
    });
    assert!(!is_loading(&h, cx, id));
}
