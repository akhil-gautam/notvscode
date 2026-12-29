//! CodeLens over the fake server: a zone above each line that has lenses, the lenses on
//! screen resolved after their own wait, a click on a title running its command, and
//! `editor.codeLens` deciding whether any of it shows.
use crate::support;

use gpui::TestAppContext;
use serde_json::json;
use std::time::Duration;
use support::Harness;
use support::fake::{ready, server_log, server_runs, set_text, setup, until};

fn user_settings(h: &Harness, cx: &mut TestAppContext, json: &str) {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, json).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
}

fn draw(h: &Harness, cx: &mut TestAppContext) {
    let _ = h.bounds(cx, "hover-widget");
}

fn wait(cx: &mut TestAppContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
}

/// [`until`] that moves the virtual clock 20 ms each poll, so a wait for a request or a reply
/// that sits behind the adaptive debounce (which follows real request times, with no upper
/// limit) is a deadline in virtual time, not a fixed wait that load can outrun.
fn until_stepping(cx: &mut TestAppContext, what: &str, f: impl Fn(&mut TestAppContext) -> bool) {
    let mut waited = 0;
    until(cx, what, |cx| {
        wait(cx, 20);
        waited += 20;
        assert!(
            waited < 60_000,
            "no progress in 60 s of virtual time: {what}"
        );
        f(cx)
    });
}

fn defs(n: usize) -> String {
    (0..n).map(|i| format!("fn f{i}()\n")).collect()
}

/// The text each lens zone shows, by the line it is above.
fn texts(h: &Harness, cx: &mut TestAppContext) -> Vec<(u32, String)> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().read(cx).lens_texts()
        })
        .unwrap()
}

fn zones(h: &Harness, cx: &mut TestAppContext) -> usize {
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().read(cx).lens_zone_count()
        })
        .unwrap()
}

fn log_with(h: &Harness, cx: &mut TestAppContext, prefix: &str) -> Vec<String> {
    server_log(h, cx)
        .into_iter()
        .filter(|l| l.starts_with(prefix))
        .collect()
}

fn requests(h: &Harness, cx: &mut TestAppContext) -> usize {
    log_with(h, cx, "codeLens")
        .iter()
        .filter(|l| *l == "codeLens")
        .count()
}

fn resolves(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    log_with(h, cx, "codeLens/resolve ")
        .into_iter()
        .map(|l| l["codeLens/resolve ".len()..].to_string())
        .collect()
}

fn errors(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, _| {
            wb.notifications()
                .items()
                .iter()
                .map(|n| n.raw_message().to_string())
                .collect()
        })
        .unwrap()
}

/// Resolved: every lens on screen has its text.
fn resolved(h: &Harness, cx: &mut TestAppContext) {
    draw(h, cx);
    // The scroll's own window (a report that came while it was open is heard when it ends),
    // then the resolve wait.
    wait(cx, 60);
    until_stepping(cx, "a resolve", |cx| !resolves(h, cx).is_empty());
    until(cx, "the resolved titles", |cx| {
        texts(h, cx).iter().any(|(_, t)| !t.is_empty())
    });
}

#[gpui::test]
fn a_lens_line_appears_above_the_code_line_and_resolves_when_visible(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", &defs(400));
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the zones", |cx| zones(&h, cx) == 400);
    // Nothing is resolved before the wait: the zones are empty.
    assert!(texts(&h, cx).iter().all(|(_, t)| t.is_empty()));
    assert!(resolves(&h, cx).is_empty());
    resolved(&h, cx);
    // Only the lines on screen were resolved, not the 400.
    let done = resolves(&h, cx);
    assert!(done.contains(&"f0".to_string()), "{done:?}");
    assert!(done.len() < 150, "{}", done.len());
    assert!(!done.contains(&"f399".to_string()));
    let shown = texts(&h, cx);
    assert_eq!(shown[0], (0, "1 references".to_string()));
    assert_eq!(shown[399], (399, String::new()));
    // The zone is above the first line: the lines below it moved down.
    let lh = h
        .window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap().read(cx);
            (v.editor().layout_row(0), v.effective_font(cx).1.as_f32())
        })
        .unwrap();
    assert!(lh.0 > 0.5 && lh.0 < 1.5, "{lh:?}");
}

#[gpui::test]
fn the_zone_height_follows_the_lens_font(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    user_settings(&h, cx, r#"{"editor.codeLensFontSize": 20}"#);
    let p = h.file("a.rs", "fn go()\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the zone", |cx| zones(&h, cx) == 1);
    draw(&h, cx);
    let (rows, expected) = h
        .window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap().read(cx);
            let (fs, lh) = v.effective_font(cx);
            let height = nv_lsp::code_lens::zone_height(20.0, lh.as_f32(), fs.as_f32());
            (v.editor().layout_row(0) * lh.as_f32(), height)
        })
        .unwrap();
    assert!((rows - expected).abs() < 0.01, "{rows} vs {expected}");
}

#[gpui::test]
fn clicking_a_title_runs_the_servers_command(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn go()\ngo(1)\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the zone", |cx| zones(&h, cx) == 1);
    resolved(&h, cx);
    assert_eq!(texts(&h, cx), vec![(0, "2 references".to_string())]);
    h.click(cx, "lens-cell-0-0");
    until(cx, "the command", |cx| {
        !log_with(&h, cx, "executeCommand fake.applyEdit").is_empty()
    });
    // The server asked for an edit, which the client applied.
    until(cx, "the server's edit", |cx| {
        h.text(cx).starts_with("// applied\n")
    });
}

#[gpui::test]
fn a_title_runs_a_command_the_server_registered(cx: &mut TestAppContext) {
    let h = setup(cx, &["--dynamic-commands"]);
    let p = h.file("a.rs", "fn go()\ngo(1)\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the zone", |cx| zones(&h, cx) == 1);
    resolved(&h, cx);
    h.click(cx, "lens-cell-0-0");
    until(cx, "the server's edit", |cx| {
        h.text(cx).starts_with("// applied\n")
    });
}

#[gpui::test]
fn a_reply_for_an_older_version_is_dropped(cx: &mut TestAppContext) {
    let h = setup(cx, &["--delay", "textDocument/codeLens", "400"]);
    let p = h.file("a.rs", "fn a()\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the request", |cx| {
        !log_with(&h, cx, "delayed textDocument/codeLens").is_empty()
    });
    set_text(&h, cx, "fn a()\nfn b()\n");
    // The late reply lands on text that is gone: no zone.
    until(cx, "the late reply", |cx| requests(&h, cx) >= 1);
    std::thread::sleep(Duration::from_millis(200));
    cx.run_until_parked();
    assert_eq!(zones(&h, cx), 0);
    // The edit asked again.
    until_stepping(cx, "the second reply", |cx| zones(&h, cx) == 2);
}

#[gpui::test]
fn the_zones_keep_their_height_while_reloading(cx: &mut TestAppContext) {
    let h = setup(cx, &["--delay", "textDocument/codeLens", "300"]);
    let p = h.file("a.rs", "fn a()\nfn b()\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the zones", |cx| zones(&h, cx) == 2);
    resolved(&h, cx);
    let before = texts(&h, cx);
    let layout = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                let v = wb.active_view().unwrap().read(cx);
                (v.editor().layout_row(1), v.lens_zone_lines())
            })
            .unwrap()
    };
    let rows = layout(&h, cx);
    let held = |h: &Harness, cx: &mut TestAppContext| {
        log_with(h, cx, "delayed textDocument/codeLens").len()
    };
    let base = held(&h, cx);
    // An edit that moves nothing the lenses are on: the reload is pending for a while.
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    let len = ed.rope().len_bytes();
                    ed.apply_edits(&[nv_text::TextEdit {
                        range: len..len,
                        new_text: "// x\n".into(),
                    }])
                    .unwrap()
                })
            });
        })
        .unwrap();
    cx.run_until_parked();
    until_stepping(cx, "the request, held by the server", |cx| {
        held(&h, cx) > base
    });
    // Out and not answered: the zones are as they were, with their text.
    assert_eq!(zones(&h, cx), 2);
    assert_eq!(layout(&h, cx), rows);
    assert_eq!(texts(&h, cx), before);
    // The answer keeps them too (the same lines).
    until(cx, "the answer", |cx| requests(&h, cx) > base);
    std::thread::sleep(Duration::from_millis(100));
    cx.run_until_parked();
    assert_eq!(zones(&h, cx), 2);
    assert_eq!(layout(&h, cx), rows);
    assert_eq!(
        texts(&h, cx),
        before,
        "the text stays while the lenses resolve"
    );
}

#[gpui::test]
fn editor_codelens_false_removes_the_zones(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    user_settings(&h, cx, r#"{"editor.codeLens": false}"#);
    let p = h.file("a.rs", "fn a()\nfn b()\n");
    h.open(cx, &p);
    ready(&h, cx);
    wait(cx, 700);
    assert_eq!(zones(&h, cx), 0);
    assert_eq!(requests(&h, cx), 0, "no request while it is off");
    // On: the zones come.
    user_settings(&h, cx, r#"{"editor.codeLens": true}"#);
    until(cx, "the zones", |cx| zones(&h, cx) == 2);
    // Off again: they go.
    user_settings(&h, cx, r#"{"editor.codeLens": false}"#);
    assert_eq!(zones(&h, cx), 0);
    let asked = requests(&h, cx);
    wait(cx, 700);
    assert_eq!(requests(&h, cx), asked);
}

#[gpui::test]
fn show_lenses_in_current_line_lists_the_cursor_lines_titles(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn go()\ngo(1)\nfn two()\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the zones", |cx| zones(&h, cx) == 2);
    resolved(&h, cx);
    // The cursor is on line 0.
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("codelens.showLensesInCurrentLine", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let (items, placeholder) = h
        .window
        .update(cx, |wb, _, cx| {
            let p = wb.quick.as_ref().unwrap().picker.read(cx);
            (
                p.items()
                    .iter()
                    .map(|i| i.label.clone())
                    .collect::<Vec<_>>(),
                p.placeholder(cx).to_string(),
            )
        })
        .unwrap();
    assert_eq!(items, ["2 references"]);
    assert_eq!(placeholder, "Select a command");
    // Picking runs it.
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    until(cx, "the command", |cx| {
        !log_with(&h, cx, "executeCommand fake.applyEdit").is_empty()
    });
}

#[gpui::test]
fn a_lens_picked_after_a_reload_is_found_again_by_its_title(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn go()\ngo(1)\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the zone", |cx| zones(&h, cx) == 1);
    resolved(&h, cx);
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("codelens.showLensesInCurrentLine", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let asked = requests(&h, cx);
    let resolved_before = resolves(&h, cx).len();
    // The lenses are loaded again while the picker is open.
    insert(&h, cx, 14, "// after\n");
    until_stepping(cx, "the new list", |cx| requests(&h, cx) > asked);
    until_stepping(cx, "the new lenses resolved", |cx| {
        resolves(&h, cx).len() > resolved_before
    });
    until(cx, "the resolved titles", |cx| {
        texts(&h, cx).iter().any(|(_, t)| !t.is_empty())
    });
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    until(cx, "the command", |cx| {
        !log_with(&h, cx, "executeCommand fake.applyEdit").is_empty()
    });
}

#[gpui::test]
fn show_lenses_in_current_line_opens_nothing_on_a_line_without_lenses(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn go()\ngo(1)\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the zone", |cx| zones(&h, cx) == 1);
    resolved(&h, cx);
    h.window
        .update(cx, |wb, window, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    let at = e.rope().line_to_byte(1);
                    e.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(at)))
                })
            });
            wb.run_command("codelens.showLensesInCurrentLine", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(h.window.update(cx, |wb, _, _| wb.quick.is_none()).unwrap());
}

#[gpui::test]
fn a_failing_command_shows_its_error(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn fail()\nfn bad()\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the zones", |cx| zones(&h, cx) == 2);
    resolved(&h, cx);
    until(cx, "both resolved", |cx| {
        texts(&h, cx).iter().all(|(_, t)| !t.is_empty())
    });
    // A command the server lists answers with an error: it is shown.
    h.click(cx, "lens-cell-0-0");
    until(cx, "the server's error", |cx| {
        errors(&h, cx).iter().any(|e| e.contains("unknown command"))
    });
    // A command nobody has: the command service's error.
    h.click(cx, "lens-cell-1-0");
    until(cx, "the missing command", |cx| {
        errors(&h, cx)
            .iter()
            .any(|e| e == "command 'no.such.command' not found")
    });
    assert_eq!(h.text(cx), "fn fail()\nfn bad()\n");
}

#[gpui::test]
fn a_command_without_an_id_is_text_and_none_says_no_commands(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn plain()\nfn empty()\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the zones", |cx| zones(&h, cx) == 2);
    resolved(&h, cx);
    until(cx, "both resolved", |cx| {
        texts(&h, cx).iter().all(|(_, t)| !t.is_empty())
    });
    assert_eq!(
        texts(&h, cx),
        vec![(0, "plain".to_string()), (1, "no commands".to_string())]
    );
    // Plain text is not a button: no cell takes the click.
    let before = server_log(&h, cx).len();
    h.click(cx, "lens-cell-0-0");
    cx.run_until_parked();
    assert_eq!(server_log(&h, cx).len(), before);
}

#[gpui::test]
fn the_context_key_follows_the_provider(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn a()\n");
    h.open(cx, &p);
    ready(&h, cx);
    assert!(h.context_true(cx, "editorHasCodeLensProvider"));
    let bare = setup(cx, &["--no-code-lens-provider"]);
    let p = bare.file("a.rs", "fn a()\n");
    bare.open(cx, &p);
    ready(&bare, cx);
    assert!(!bare.context_true(cx, "editorHasCodeLensProvider"));
    wait(cx, 700);
    assert_eq!(requests(&bare, cx), 0);
    assert_eq!(zones(&bare, cx), 0);
}

#[gpui::test]
fn a_refresh_notification_reloads(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn a()\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the zone", |cx| zones(&h, cx) == 1);
    draw(&h, cx);
    wait(cx, 700);
    let base = requests(&h, cx);
    server_runs(&h, cx, "fake.refreshCodeLenses", json!([]));
    until_stepping(cx, "another request", |cx| requests(&h, cx) > base);
}

fn zone_rows(h: &Harness, cx: &mut TestAppContext) -> Vec<u32> {
    let mut rows: Vec<u32> = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_view()
                .unwrap()
                .read(cx)
                .lens_zone_lines()
                .into_iter()
                .map(|(_, r)| r)
                .collect()
        })
        .unwrap();
    rows.sort();
    rows
}

fn insert(h: &Harness, cx: &mut TestAppContext, at: usize, text: &str) {
    let text = text.to_string();
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.apply_edits(&[nv_text::TextEdit {
                        range: at..at,
                        new_text: text,
                    }])
                    .unwrap()
                })
            });
        })
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn enter_at_the_end_of_the_line_above_a_lens_keeps_the_lens_on_its_line(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn a()\nfn b()\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the zones", |cx| zones(&h, cx) == 2);
    resolved(&h, cx);
    assert_eq!(zone_rows(&h, cx), [0, 1]);
    // Enter at the end of `fn a()`: `fn b()` is line 2 now, before any new reply.
    insert(&h, cx, 6, "\n");
    assert_eq!(zone_rows(&h, cx), [0, 2], "the lens went with its line");
    assert_eq!(texts(&h, cx).len(), 2);
}

/// The lens zones top to bottom, by id.
fn zone_ids(h: &Harness, cx: &mut TestAppContext) -> Vec<nv_editor::ZoneId> {
    h.window
        .update(cx, |wb, _, cx| {
            let mut z = wb.active_view().unwrap().read(cx).lens_zone_lines();
            z.sort_by_key(|&(_, row)| row);
            z.into_iter().map(|(id, _)| id).collect()
        })
        .unwrap()
}

fn delete_bytes(h: &Harness, cx: &mut TestAppContext, range: std::ops::Range<usize>) {
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.apply_edits(&[nv_text::TextEdit {
                        range,
                        new_text: String::new(),
                    }])
                    .unwrap()
                })
            });
        })
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn deleting_a_lensed_line_leaves_one_zone_above_the_next_line(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn a()\nfn b()\nfn c()\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the zones", |cx| zones(&h, cx) == 3);
    resolved(&h, cx);
    assert_eq!(zone_rows(&h, cx), [0, 1, 2]);
    let ids = zone_ids(&h, cx);
    // `fn b()` and its newline go before any new reply: its zone and `fn c()`'s would both sit
    // above `fn c()` (line 1 now); the bundle disposes b's, whose range collapsed, and keeps c's.
    delete_bytes(&h, cx, 7..14);
    assert_eq!(zone_rows(&h, cx), [0, 1], "one zone for the line");
    assert_eq!(zones(&h, cx), 2);
    assert_eq!(
        zone_ids(&h, cx),
        [ids[0], ids[2]],
        "c's zone stays, not b's"
    );
}

#[gpui::test]
fn a_lens_whose_line_lost_its_text_is_disposed_even_with_no_other_zone_on_its_line(
    cx: &mut TestAppContext,
) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn a()\nfn b()\nfn c()\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the zones", |cx| zones(&h, cx) == 3);
    resolved(&h, cx);
    let ids = zone_ids(&h, cx);
    // The text of `fn c()` goes and its newline stays: no other zone is above that line.
    delete_bytes(&h, cx, 14..20);
    assert_eq!(zone_rows(&h, cx), [0, 1]);
    assert_eq!(zone_ids(&h, cx), [ids[0], ids[1]]);
}

#[gpui::test]
fn joined_lines_keep_the_first_lens_zone_above_the_joined_line(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn a()\nfn b()\nfn c()\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the zones", |cx| zones(&h, cx) == 3);
    resolved(&h, cx);
    let ids = zone_ids(&h, cx);
    // a's newline goes: a's and b's lenses are valid and above one line; the first stays.
    delete_bytes(&h, cx, 6..7);
    assert_eq!(zone_rows(&h, cx), [0, 1]);
    assert_eq!(zone_ids(&h, cx), [ids[0], ids[2]]);
}

#[gpui::test]
fn a_busy_retry_ends_when_its_window_is_gone_though_the_workbench_lives(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let mut probe = None;
    // The update finds the app busy and waits for a timer.
    h.window
        .update(cx, |wb, _, cx| {
            probe = Some(wb.busy_update_probe_for_test(cx));
            cx.background_executor().run_until_parked();
        })
        .unwrap();
    let (ended, _workbench) = probe.unwrap();
    assert_eq!(ended.get(), None, "the update is waiting");
    h.window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    // A retry that polls a window that is gone never ends: the clock moves a frame at a time
    // for a bounded number of frames, and each frame runs a bounded number of tasks.
    for _ in 0..50 {
        cx.executor().advance_clock(Duration::from_millis(16));
        for _ in 0..500 {
            if !cx.executor().tick() {
                break;
            }
        }
        if ended.get().is_some() {
            break;
        }
    }
    assert_eq!(
        ended.get(),
        Some(false),
        "the retry did not end after 50 frames with its window gone"
    );
}

#[gpui::test]
fn a_busy_revert_style_update_ends_when_its_window_is_gone_though_the_workbench_lives(
    cx: &mut TestAppContext,
) {
    // `update_workbench` carries the revert, the scroll timer, loads and writes.
    let h = setup(cx, &[]);
    let mut probe = None;
    h.window
        .update(cx, |wb, window, cx| {
            probe = Some(wb.busy_update_workbench_probe_for_test(window, cx));
            cx.background_executor().run_until_parked();
        })
        .unwrap();
    let (ended, _workbench) = probe.unwrap();
    assert_eq!(ended.get(), None, "the update is waiting");
    h.window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    for _ in 0..50 {
        cx.executor().advance_clock(Duration::from_millis(16));
        for _ in 0..500 {
            if !cx.executor().tick() {
                break;
            }
        }
        if ended.get().is_some() {
            break;
        }
    }
    assert_eq!(
        ended.get(),
        Some(false),
        "the update did not end after 50 frames with its window gone"
    );
}

#[gpui::test]
fn a_lens_reply_that_lands_while_the_app_is_busy_is_applied_once_it_is_free(
    cx: &mut TestAppContext,
) {
    let h = setup(cx, &["--delay", "textDocument/codeLens", "400"]);
    let p = h.file("a.rs", "fn a()\nfn b()\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the zones", |cx| zones(&h, cx) == 2);
    let delayed = |cx: &mut TestAppContext| log_with(&h, cx, "delayed textDocument/codeLens").len();
    let before = delayed(cx);
    insert(&h, cx, 14, "fn c()\n");
    // The clock moves in steps until the request for the new text is at the server, which
    // holds its reply for 400 ms of real time.
    let mut waited = 0;
    until(cx, "the request for the new text", |cx| {
        wait(cx, 20);
        waited += 20;
        assert!(waited < 60_000, "no request");
        delayed(cx) > before
    });
    // The reply comes in while the app is borrowed: it must wait, not panic or be lost.
    h.window
        .update(cx, |_, _, cx| {
            std::thread::sleep(Duration::from_millis(800));
            cx.background_executor().run_until_parked();
        })
        .unwrap();
    assert_eq!(zones(&h, cx), 2, "nothing was applied while busy");
    let mut waited = 0;
    until(cx, "the zones after the busy reply", |cx| {
        wait(cx, 20);
        waited += 20;
        assert!(waited < 60_000, "no new lens");
        zones(&h, cx) == 3
    });
}

#[gpui::test]
fn a_resolve_reply_after_an_edit_does_not_move_a_zone(cx: &mut TestAppContext) {
    let h = setup(cx, &["--delay", "codeLens/resolve", "500"]);
    let p = h.file("a.rs", "fn a()\nfn b()\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the zones", |cx| zones(&h, cx) == 2);
    draw(&h, cx);
    wait(cx, 60);
    until_stepping(cx, "a resolve in flight", |cx| {
        !log_with(&h, cx, "delayed codeLens/resolve").is_empty()
    });
    // A line added at the top while the resolves are out: the zones move down with their lines.
    insert(&h, cx, 0, "\n");
    assert_eq!(zone_rows(&h, cx), [1, 2]);
    until(cx, "the server answered", |cx| !resolves(&h, cx).is_empty());
    std::thread::sleep(Duration::from_millis(900));
    cx.run_until_parked();
    assert_eq!(
        zone_rows(&h, cx),
        [1, 2],
        "the late reply did not redraw at the old lines"
    );
    assert_eq!(zones(&h, cx), 2);
}

/// Let `ms` of virtual time pass, and the server's replies come in, inside an update of the
/// window: the app is busy while the timers and replies are due (AppKit's nested run loops).
fn busy(h: &Harness, cx: &mut TestAppContext, ms: u64) {
    h.window
        .update(cx, |_, _, cx| {
            cx.background_executor()
                .advance_clock(Duration::from_millis(ms));
            std::thread::sleep(Duration::from_millis(300));
            cx.background_executor().run_until_parked();
        })
        .unwrap();
}

#[gpui::test]
fn the_timers_and_replies_that_find_the_app_busy_still_show_the_lenses(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn a()\nfn b()\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the zones", |cx| zones(&h, cx) == 2);
    resolved(&h, cx);
    // An edit: the reload and its reply come due while the app is busy.
    insert(&h, cx, 14, "fn c()\n");
    busy(&h, cx, 2_000);
    wait(cx, 100);
    let mut waited = 0;
    until(cx, "the zones after the busy edit", |cx| {
        wait(cx, 20);
        waited += 20;
        assert!(waited < 10_000, "no new lens");
        zones(&h, cx) == 3
    });
}

/// Typing inside a line never walks the lens zones (final review B-11): only an edit that
/// deletes text can join two lens lines or empty one, and a backspace that joins lines still
/// keeps one lens.
#[gpui::test]
fn typing_inside_a_line_does_not_walk_the_lens_zones(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", &defs(400));
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the zones", |cx| zones(&h, cx) == 400);
    let layouts = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.active_view()
                    .unwrap()
                    .read(cx)
                    .editor()
                    .zone_layouts_built()
            })
            .unwrap()
    };
    // At the end of line 1 (`fn f1()`).
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    let at = e.rope().line_range(1).end;
                    e.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(at)))
                })
            })
        })
        .unwrap();
    cx.run_until_parked();
    let before = layouts(cx);
    for _ in 0..10 {
        cx.simulate_input(h.any, "z");
        cx.run_until_parked();
    }
    assert_eq!(layouts(cx), before, "10 characters typed walk no zones");
    // Joining line 2 onto line 1 drops line 2's lens.
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    let at = e.rope().line_range(2).start;
                    e.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(at)))
                })
            })
        })
        .unwrap();
    cx.simulate_keystrokes(h.any, "backspace");
    cx.run_until_parked();
    assert_eq!(zones(&h, cx), 399, "the joined line keeps one lens");
}

#[gpui::test]
fn superseded_feature_debounce_timers_do_not_reach_the_app(cx: &mut TestAppContext) {
    let h = setup(cx, &["--no-diagnostics"]);
    user_settings(
        &h,
        cx,
        r#"{
            "editor.codeLens": true,
            "editor.inlayHints.enabled": "on",
            "editor.links": true,
            "editor.foldingStrategy": "auto"
        }"#,
    );
    let body: String = (0..120)
        .map(|i| format!("fn f{i}(a: u32) -> u32 {{ let v{i} = a; /* link:web */ v{i} }}\n"))
        .collect();
    let p = h.file("a.rs", &body);
    h.open(cx, &p);
    ready(&h, cx);
    draw(&h, cx);
    until_stepping(cx, "the initial feature requests", |cx| {
        requests(&h, cx) > 0
            && !log_with(&h, cx, "inlayHint ").is_empty()
            && h.window
                .update(cx, |wb, _, _| wb.inlay_hints_idle())
                .unwrap()
    });
    wait(cx, 2_500);
    draw(&h, cx);
    cx.run_until_parked();

    let before_counts = (
        requests(&h, cx),
        log_with(&h, cx, "inlayHint ").len(),
        log_with(&h, cx, "foldingRange").len(),
        log_with(&h, cx, "documentLink").len(),
    );
    let u0 = nv_widgets::busy::updates_run();
    for i in 0..20 {
        h.window
            .update(cx, |wb, _, cx| {
                let view = wb.active_view().unwrap();
                view.update(cx, |v, cx| {
                    v.update_editor(cx, |ed| {
                        let at = ed.rope().line_range(5 + i).end;
                        ed.apply_edits(&[nv_text::TextEdit {
                            range: at..at,
                            new_text: " z".into(),
                        }])
                        .unwrap();
                    });
                });
            })
            .unwrap();
        draw(&h, cx);
        wait(cx, 10);
    }
    cx.run_until_parked();
    let burst_updates = nv_widgets::busy::updates_run() - u0;

    until_stepping(cx, "debounced requests after typing stops", |cx| {
        requests(&h, cx) > before_counts.0
            && log_with(&h, cx, "inlayHint ").len() > before_counts.1
            && log_with(&h, cx, "foldingRange").len() > before_counts.2
            && log_with(&h, cx, "documentLink").len() > before_counts.3
            && h.window
                .update(cx, |wb, _, _| wb.inlay_hints_idle())
                .unwrap()
    });

    assert!(
        burst_updates <= 2,
        "superseded feature debounce timers reached the app during 20 rapid edits: {burst_updates} updates"
    );
}
