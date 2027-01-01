//! Inlay hints over the fake server: the hints of the lines on screen (with a viewport more
//! either side, split at collapsed regions, then 30 lines more around each range) are asked
//! for once the server is
//! ready, again when the editor scrolls or is edited, and when the server asks for a refresh;
//! a reply for text that has changed is dropped; the hints move with edits until replaced;
//! `editor.inlayHints.*` and Ctrl+Alt decide what shows; cmd+click and a double click on a
//! hint act on it.
use crate::support;

use gpui::{
    Modifiers, MouseButton, MouseDownEvent, Pixels, Point, TestAppContext, VisualTestContext,
    point, px,
};
use nv_editor::InjectOwner;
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

/// Draw a frame, so the editor has a layout (and reports the lines it shows).
fn draw(h: &Harness, cx: &mut TestAppContext) {
    let _ = h.bounds(cx, "hover-widget");
}

/// The text and offset of each hint decoration, in order.
fn hints(h: &Harness, cx: &mut TestAppContext) -> Vec<(usize, String)> {
    h.window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap().read(cx);
            v.editor()
                .injections()
                .filter(|(o, _)| *o == InjectOwner::INLAY_HINTS)
                .map(|(_, i)| (i.offset, i.text.to_string()))
                .collect()
        })
        .unwrap()
}

fn labels(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    hints(h, cx).into_iter().map(|(_, t)| t).collect()
}

/// The `inlayHint` requests the server logged, as `SL:SC-EL:EC`.
fn requests(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    server_log(h, cx)
        .into_iter()
        .filter_map(|l| l.strip_prefix("inlayHint ").map(str::to_string))
        .filter(|l| !l.starts_with("/resolve"))
        .collect()
}

fn resolves(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    server_log(h, cx)
        .into_iter()
        .filter_map(|l| l.strip_prefix("inlayHint/resolve ").map(str::to_string))
        .collect()
}

fn lines_of(range: &str) -> (u32, u32) {
    let (a, b) = range.split_once('-').unwrap();
    let line = |s: &str| s.split(':').next().unwrap().parse().unwrap();
    (line(a), line(b))
}

fn wait(cx: &mut TestAppContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
}

fn lets(n: usize) -> String {
    (0..n).map(|i| format!("let a{i} = 1;\n")).collect()
}

#[gpui::test]
fn hints_appear_for_the_visible_range_only(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", &lets(400));
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the hints", |cx| !hints(&h, cx).is_empty());
    draw(&h, cx);
    wait(cx, 700);
    until(cx, "the first range", |cx| !requests(&h, cx).is_empty());
    // Only the first screen, a viewport below it and 30 lines more (`_getHintsRanges` over
    // `getVisibleRangesPlusViewportAboveBelow`): far fewer lines than the file has.
    let log = requests(&h, cx);
    let (start, end) = lines_of(log.last().unwrap());
    assert_eq!(start, 0);
    let (lines, rows) = view_lines(&h, cx);
    assert_eq!(end, lines.end - 1 + rows.max(20) + 30, "{log:?}");
    assert!(end < 300, "{log:?}");
    // One hint per `let`, labelled as the server answered: `: ` and `Num` parts.
    let shown = hints(&h, cx);
    assert!(shown.len() >= 2 * (end as usize - 5), "{}", shown.len());
    assert_eq!(&shown[0], &(6, ": ".replace(' ', "\u{a0}")));
    assert_eq!(&shown[1], &(6, "Num".to_string()));
    // Nothing for the lines beyond.
    let last = shown.last().unwrap().0;
    let line = h.text(cx)[..last].matches('\n').count() as u32;
    assert!(line <= end, "{line} > {end}");
}

/// Let the request the laid-out viewport may cause (heard once, when the layout differs from
/// the first hearing's) go out and be answered, whether or not there is one: the clock moves
/// until no request is out and no wait is running. Panics at the deadline.
fn settle_requests(h: &Harness, cx: &mut TestAppContext) {
    let mut idle = 0;
    let mut steps = 0;
    until(cx, "no request out", |cx| {
        wait(cx, 5);
        steps += 1;
        assert!(steps < 2_000, "requests never settled");
        let now = h
            .window
            .update(cx, |wb, _, _| wb.inlay_hints_idle())
            .unwrap();
        // Idle for a few polls in a row: nothing is about to be scheduled either.
        idle = if now { idle + 1 } else { 0 };
        idle >= 5
    });
}

#[gpui::test]
fn scrolling_requests_the_new_range(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", &lets(600));
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the first hints", |cx| !hints(&h, cx).is_empty());
    draw(&h, cx);
    wait(cx, 700);
    settle_requests(&h, cx);
    let before = requests(&h, cx).len();
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.set_scroll_position((400.0, 0.0), cx);
            });
        })
        .unwrap();
    draw(&h, cx);
    // Not before the wait.
    assert_eq!(requests(&h, cx).len(), before);
    wait(cx, 700);
    until(cx, "a request for the new lines", |cx| {
        requests(&h, cx).len() > before
    });
    // The screen from line 400, a viewport above and below it, and 30 lines more each way.
    let (start, end) = lines_of(requests(&h, cx).last().unwrap());
    let (lines, rows) = view_lines(&h, cx);
    assert_eq!(lines.start, 400);
    assert_eq!(start, 400 - rows.max(20) - 30, "{start}");
    assert_eq!(end, lines.end - 1 + rows.max(20) + 30, "{end}");
    until(cx, "hints for them", |cx| {
        hints(&h, cx).iter().any(|(o, _)| *o > 400 * 13)
    });
    // The hints of the first screen are still there: the reply replaced only its own range.
    assert!(hints(&h, cx).iter().any(|(o, _)| *o < 13 * 20));
}

#[gpui::test]
fn a_thirty_frame_scroll_is_heard_twice_at_most(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", &lets(600));
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the first hints", |cx| !hints(&h, cx).is_empty());
    draw(&h, cx);
    wait(cx, 700);
    settle_requests(&h, cx);
    let reports = |h: &Harness, cx: &mut TestAppContext| {
        h.window.update(cx, |wb, _, _| wb.scroll_reports()).unwrap()
    };
    let (events, handled) = reports(&h, cx);
    // A smooth scroll at 60 fps: 30 frames 16 ms apart (480 ms, ten coalescing windows), each
    // a few lines further down.
    for frame in 1..=30 {
        h.window
            .update(cx, |wb, _, cx| {
                wb.active_view().unwrap().update(cx, |v, cx| {
                    v.set_scroll_position((frame as f32 * 6.0, 0.0), cx);
                });
            })
            .unwrap();
        draw(&h, cx);
        wait(cx, 16);
    }
    let (reported, _) = reports(&h, cx);
    assert!(reported - events >= 25, "every frame reports: {reported}");
    // Still scrolling: at most the first frame was heard.
    let (_, during) = reports(&h, cx);
    assert!(
        during - handled <= 1,
        "heard while scrolling: {}",
        during - handled
    );
    wait(cx, 100);
    let (_, heard) = reports(&h, cx);
    assert!(
        heard - handled <= 2,
        "heard at the start and at the end: {}",
        heard - handled
    );
    // The request follows the end of the scroll by the hints' own wait.
    wait(cx, 700);
    until(cx, "a request for the last lines", |cx| {
        requests(&h, cx).last().is_some_and(|r| lines_of(r).1 > 180)
    });
}

#[gpui::test]
fn a_reply_for_an_older_version_is_dropped(cx: &mut TestAppContext) {
    let h = setup(cx, &["--delay", "textDocument/inlayHint", "400"]);
    let p = h.file("a.rs", "let a = 1;\n");
    h.open(cx, &p);
    ready(&h, cx);
    // The server holds the request for 400 ms; the edit comes while it is out.
    until(cx, "the request", |cx| {
        server_log(&h, cx)
            .iter()
            .any(|l| l.starts_with("delayed textDocument/inlayHint"))
    });
    set_text(&h, cx, "let a = 1;\nlet b = 2;\n");
    // The late reply lands on text that is gone: nothing is painted.
    until(cx, "the late reply", |cx| !requests(&h, cx).is_empty());
    std::thread::sleep(Duration::from_millis(200));
    cx.run_until_parked();
    assert!(hints(&h, cx).is_empty(), "{:?}", hints(&h, cx));
    // The edit asked again.
    wait(cx, 700);
    until(cx, "the second reply", |cx| !hints(&h, cx).is_empty());
    assert_eq!(labels(&h, cx).len(), 4);
}

#[gpui::test]
fn typing_waits_before_asking_again(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let a = 1;\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the hints", |cx| !hints(&h, cx).is_empty());
    draw(&h, cx);
    wait(cx, 700);
    settle_requests(&h, cx);
    let base = requests(&h, cx).len();
    set_text(&h, cx, "let a = 1;\nlet b = 2;\n");
    cx.run_until_parked();
    wait(cx, 20);
    assert_eq!(requests(&h, cx).len(), base, "not within the 25 ms floor");
    // After the wait (25 to 625 ms): one request.
    wait(cx, 610);
    until(cx, "the request after the wait", |cx| {
        requests(&h, cx).len() == base + 1
    });
    until(cx, "the hints of both lines", |cx| {
        labels(&h, cx).len() == 4
    });
    // The wait alone does not bring a second one...
    wait(cx, 100);
    assert_eq!(requests(&h, cx).len(), base + 1);
    // ...but the one forced `max(wait, 800 ms)` after the edit does.
    wait(cx, 100);
    until(cx, "the forced request", |cx| {
        requests(&h, cx).len() == base + 2
    });
}

#[gpui::test]
fn a_refresh_notification_reloads(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let a = 1;\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the hints", |cx| !hints(&h, cx).is_empty());
    draw(&h, cx);
    wait(cx, 700);
    let base = requests(&h, cx).len();
    server_runs(&h, cx, "fake.refreshInlayHints", json!([]));
    cx.run_until_parked();
    // At the normal wait, not at once.
    assert_eq!(requests(&h, cx).len(), base);
    wait(cx, 700);
    until(cx, "the reload", |cx| requests(&h, cx).len() > base);
}

#[gpui::test]
fn off_removes_every_hint_and_stops_requests(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let a = 1;\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the hints", |cx| !hints(&h, cx).is_empty());
    user_settings(&h, cx, r#"{"editor.inlayHints.enabled": "off"}"#);
    assert!(hints(&h, cx).is_empty());
    let base = requests(&h, cx).len();
    set_text(&h, cx, "let a = 1;\nlet b = 2;\n");
    wait(cx, 1000);
    assert_eq!(requests(&h, cx).len(), base);
    assert!(hints(&h, cx).is_empty());
    // A boolean is read as on and off.
    user_settings(&h, cx, r#"{"editor.inlayHints.enabled": true}"#);
    until(cx, "the hints again", |cx| !hints(&h, cx).is_empty());
}

fn press(h: &Harness, cx: &mut TestAppContext, modifiers: Modifiers) {
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_modifiers_change(modifiers);
    vcx.run_until_parked();
}

#[gpui::test]
fn ctrl_alt_toggles_visibility_for_the_unless_pressed_modes(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    user_settings(
        &h,
        cx,
        r#"{"editor.inlayHints.enabled": "onUnlessPressed"}"#,
    );
    let p = h.file("a.rs", "let a = 1;\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the hints", |cx| !hints(&h, cx).is_empty());
    let held = Modifiers {
        control: true,
        alt: true,
        ..Modifiers::default()
    };
    press(&h, cx, held);
    assert!(hints(&h, cx).is_empty(), "hidden while Ctrl+Alt is held");
    // Shift cancels it: the hints are back.
    press(
        &h,
        cx,
        Modifiers {
            shift: true,
            ..held
        },
    );
    assert!(!hints(&h, cx).is_empty());
    press(&h, cx, held);
    assert!(hints(&h, cx).is_empty());
    press(&h, cx, Modifiers::default());
    until(cx, "the hints back", |cx| !hints(&h, cx).is_empty());
    // The other mode is the reverse.
    user_settings(
        &h,
        cx,
        r#"{"editor.inlayHints.enabled": "offUnlessPressed"}"#,
    );
    until(cx, "the hints gone", |cx| hints(&h, cx).is_empty());
    press(&h, cx, held);
    until(cx, "the hints while held", |cx| !hints(&h, cx).is_empty());
    press(&h, cx, Modifiers::default());
    assert!(hints(&h, cx).is_empty());
}

#[gpui::test]
fn a_key_that_does_not_change_the_mode_redraws_nothing(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let a = 1;\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the hints", |cx| !hints(&h, cx).is_empty());
    // The laid-out viewport is heard once after the first request: let that request finish.
    wait(cx, 700);
    settle_requests(&h, cx);
    let generation = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.active_view()
                    .unwrap()
                    .read(cx)
                    .editor()
                    .injection_generation()
            })
            .unwrap()
    };
    let before = generation(&h, cx);
    let base = requests(&h, cx).len();
    // `on` ignores Ctrl+Alt: no decoration is touched and nothing is asked.
    press(
        &h,
        cx,
        Modifiers {
            control: true,
            alt: true,
            ..Modifiers::default()
        },
    );
    press(&h, cx, Modifiers::default());
    wait(cx, 700);
    assert_eq!(generation(&h, cx), before);
    assert_eq!(requests(&h, cx).len(), base);
}

#[gpui::test]
fn hints_move_with_edits_until_replaced(cx: &mut TestAppContext) {
    let h = setup(cx, &["--delay", "textDocument/inlayHint", "300"]);
    let p = h.file("a.rs", "let a = 1;\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the hints", |cx| !hints(&h, cx).is_empty());
    assert_eq!(hints(&h, cx)[0].0, 5);
    // Text in front: the hint keeps its place relative to its word at once, before any reply.
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    ed.apply_edits(&[nv_text::TextEdit {
                        range: 0..0,
                        new_text: "// c\n".into(),
                    }])
                    .unwrap()
                })
            });
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(hints(&h, cx)[0].0, 10);
}

#[gpui::test]
fn a_server_without_the_provider_gets_no_requests(cx: &mut TestAppContext) {
    let h = setup(cx, &["--no-inlay-hint-provider"]);
    let p = h.file("a.rs", "let a = 1;\n");
    h.open(cx, &p);
    ready(&h, cx);
    wait(cx, 1000);
    assert!(requests(&h, cx).is_empty());
    assert!(hints(&h, cx).is_empty());
    assert!(!h.context_true(cx, "editorHasInlayHintsProvider"));
    // A registration makes it one.
    server_runs(
        &h,
        cx,
        "fake.register",
        json!(["i", "textDocument/inlayHint", {"documentSelector": [{"language": "rust"}]}]),
    );
    until(cx, "the key", |cx| {
        h.context_true(cx, "editorHasInlayHintsProvider")
    });
    until(cx, "the hints", |cx| !hints(&h, cx).is_empty());
    assert!(!requests(&h, cx).is_empty());
}

#[gpui::test]
fn the_context_key_editor_has_inlay_hints_provider_is_set(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let a = 1;\n");
    h.open(cx, &p);
    ready(&h, cx);
    assert!(h.context_true(cx, "editorHasInlayHintsProvider"));
    let bare = setup(cx, &["--bare"]);
    let p = bare.file("a.rs", "let a = 1;\n");
    bare.open(cx, &p);
    ready(&bare, cx);
    assert!(!bare.context_true(cx, "editorHasInlayHintsProvider"));
}

/// Where the hint part `index` (0 is `: `, 1 is `Num`) of a hint after `name_end` (the end of a
/// word) is on screen: the pointer in the middle of it. `rest` is the offset of the first
/// character after the hint's line text that follows the word (a character on the line).
fn point_of_part(
    h: &Harness,
    cx: &mut TestAppContext,
    name_start: usize,
    rest: usize,
    index: usize,
) -> Point<Pixels> {
    draw(h, cx);
    h.window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap().read(cx);
            let origin = v.last_bounds().unwrap().origin;
            let (a, b) = (v.line_box(name_start).unwrap(), v.line_box(rest).unwrap());
            let (top, bottom) = (a.top, a.bottom);
            // The word is one char; `rest` is the char after `<name> = `: columns 4 and 11
            // (`let x: Num = 1;` when the hint is in), so one column is (b - a) / 7.
            let w = (b.x - a.x) / 7.0;
            let columns = [2.0, 4.5];
            origin + point(px(a.x + columns[index] * w), px((top + bottom) / 2.0))
        })
        .unwrap()
}

fn click(
    h: &Harness,
    cx: &mut TestAppContext,
    at: Point<Pixels>,
    modifiers: Modifiers,
    count: usize,
) {
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_event(MouseDownEvent {
        position: at,
        modifiers,
        button: MouseButton::Left,
        click_count: count,
        first_mouse: false,
    });
    vcx.run_until_parked();
}

fn cursor(h: &Harness, cx: &mut TestAppContext) -> (usize, usize) {
    h.window
        .update(cx, |wb, _, cx| {
            let s = wb
                .active_view()
                .unwrap()
                .read(cx)
                .editor()
                .selections()
                .primary();
            (s.anchor, s.head)
        })
        .unwrap()
}

const CMD: Modifiers = Modifiers {
    control: false,
    alt: false,
    shift: false,
    platform: true,
    function: false,
};

#[gpui::test]
fn cmd_click_on_a_location_part_opens_it_after_resolve(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "struct Num\nlet x = 1;\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the hints", |cx| !hints(&h, cx).is_empty());
    draw(&h, cx);
    wait(cx, 700);
    assert!(
        resolves(&h, cx).is_empty(),
        "not asked before the pointer is on a hint"
    );
    // The `Num` part is the second of the hint after `x` (offset 15).
    let at = point_of_part(&h, cx, 15, 17, 1);
    click(&h, cx, at, CMD, 1);
    until(cx, "the location", |cx| cursor(&h, cx) == (7, 7));
    assert_eq!(resolves(&h, cx), [": Num"]);
}

#[gpui::test]
fn double_click_applies_text_edits_as_one_undo_step(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let x = 1;\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the hints", |cx| !hints(&h, cx).is_empty());
    draw(&h, cx);
    let at = point_of_part(&h, cx, 4, 6, 1);
    // One click only places the cursor.
    click(&h, cx, at, Modifiers::default(), 1);
    assert_eq!(h.text(cx), "let x = 1;\n");
    click(&h, cx, at, Modifiers::default(), 2);
    until(cx, "the edit", |cx| h.text(cx) == "let x: Num = 1;\n");
    // One undo takes the whole insert back.
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.update(|window, cx| {
        nv_shell::globals::dispatch_command("undo", &nv_command::Args::none(), window, cx)
    });
    vcx.run_until_parked();
    assert_eq!(h.text(cx), "let x = 1;\n");
}

#[gpui::test]
fn cmd_click_on_a_command_part_runs_the_servers_command(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let x = 1;\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the hints", |cx| !hints(&h, cx).is_empty());
    draw(&h, cx);
    // No definition of `Num` here, so the resolved part has `fake.applyEdit`, which the
    // server lists among its commands; it asks the client to insert a line.
    let at = point_of_part(&h, cx, 4, 6, 1);
    click(&h, cx, at, CMD, 1);
    until(cx, "the server's edit", |cx| {
        h.text(cx).starts_with("// applied\n")
    });
}

#[gpui::test]
fn a_command_the_server_registered_runs_too(cx: &mut TestAppContext) {
    let h = setup(cx, &["--dynamic-commands"]);
    let p = h.file("a.rs", "let x = 1;\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the hints", |cx| !hints(&h, cx).is_empty());
    draw(&h, cx);
    let at = point_of_part(&h, cx, 4, 6, 1);
    click(&h, cx, at, CMD, 1);
    until(cx, "the server's edit", |cx| {
        h.text(cx).starts_with("// applied\n")
    });
}

#[gpui::test]
fn a_command_nobody_has_shows_an_error(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let bad = 1;\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the hints", |cx| !hints(&h, cx).is_empty());
    draw(&h, cx);
    let at = point_of_part(&h, cx, 6, 8, 1);
    click(&h, cx, at, CMD, 1);
    until(cx, "the error", |cx| {
        h.window
            .update(cx, |wb, _, _| {
                wb.notifications()
                    .items()
                    .iter()
                    .any(|n| n.raw_message() == "command 'no.such.command' not found")
            })
            .unwrap()
    });
    assert_eq!(h.text(cx), "let bad = 1;\n");
}

#[gpui::test]
fn a_plain_click_on_a_hint_places_the_cursor(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "struct Num\nlet x = 1;\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the hints", |cx| !hints(&h, cx).is_empty());
    draw(&h, cx);
    let before = cursor(&h, cx);
    let at = point_of_part(&h, cx, 15, 17, 1);
    click(&h, cx, at, Modifiers::default(), 1);
    // Not taken as a link: the press went to the text, and the location was not opened.
    assert_ne!(cursor(&h, cx), before);
    assert_ne!(cursor(&h, cx), (7, 7));
}

fn hover_text(h: &Harness, cx: &mut TestAppContext) -> Option<Vec<String>> {
    h.window
        .update(cx, |wb, _, cx| wb.hover_widget().map(|w| w.read(cx).text()))
        .unwrap()
}

#[gpui::test]
fn resting_on_a_hint_shows_its_tooltips_in_the_bundles_order(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "struct Num\nlet x = 1;\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the hints", |cx| !hints(&h, cx).is_empty());
    // The laid-out viewport is heard once after the first request: let that request finish.
    wait(cx, 700);
    settle_requests(&h, cx);
    let at = point_of_part(&h, cx, 15, 17, 1);
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_move(at, None, Modifiers::none());
    vcx.run_until_parked();
    drop(vcx);
    wait(cx, 299);
    assert_eq!(hover_text(&h, cx), None, "not before editor.hover.delay");
    wait(cx, 1);
    until(cx, "the tooltip", |cx| hover_text(&h, cx).is_some());
    // The hint's tooltip, the part's, the hover of what it points at (streamed in from the
    // server), what cmd+click does, and the double click.
    assert_eq!(
        hover_text(&h, cx).unwrap(),
        [
            "resolved x",
            "Num type",
            "struct Num",
            "Defined in a.rs",
            "Go to Definition (cmd + click)",
            "Double-click to insert"
        ]
    );
    assert_eq!(resolves(&h, cx), [": Num"]);
}

#[gpui::test]
fn the_maximum_length_truncates_a_line_of_hints(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    user_settings(&h, cx, r#"{"editor.inlayHints.maximumLength": 8}"#);
    let p = h.file("a.rs", "let a = 1; let b = 2; let c = 3;\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the hints", |cx| !hints(&h, cx).is_empty());
    // 5 + 2 + 3 = 10 is 2 over: the last part of the second hint is cut, the third is skipped.
    assert_eq!(labels(&h, cx), [":\u{a0}", "Num", ":\u{a0}", "N\u{2026}"]);
    user_settings(&h, cx, r#"{"editor.inlayHints.maximumLength": 0}"#);
    until(cx, "all of them", |cx| labels(&h, cx).len() == 6);
}

#[gpui::test]
fn padding_adds_spacers_for_hints_that_ask_for_them(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let a = f(1);\n");
    h.open(cx, &p);
    ready(&h, cx);
    // The parameter hint `arg:` has `paddingRight`: a three-per-em space follows it.
    until(cx, "the hints", |cx| labels(&h, cx).len() == 4);
    assert_eq!(labels(&h, cx), [":\u{a0}", "Num", "arg:", "\u{2004}"]);
}

fn edit(h: &Harness, cx: &mut TestAppContext, range: std::ops::Range<usize>, text: &str) {
    let text = text.to_string();
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.apply_edits(&[nv_text::TextEdit {
                        range,
                        new_text: text,
                    }])
                    .unwrap()
                })
            });
        })
        .unwrap();
    cx.run_until_parked();
}

fn cursor_to(h: &Harness, cx: &mut TestAppContext, at: usize) {
    use nv_text::{SelRange, Selections};
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_selections(Selections::from_ranges(vec![SelRange::cursor(at)], 0))
                })
            });
        })
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn refreshes_while_a_request_is_due_do_not_push_it_back(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let a = 1;\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the hints", |cx| !hints(&h, cx).is_empty());
    draw(&h, cx);
    wait(cx, 700);
    // No request out and none due: what the layout caused is over.
    settle_requests(&h, cx);
    let base = requests(&h, cx).len();
    // A server in the middle of indexing refreshes every 10 ms, for three times the wait. The
    // first refresh makes a request due after the wait; the rest must not move it.
    let wait_ms = h
        .window
        .update(cx, |wb, _, _| wb.inlay_hints_wait())
        .unwrap()
        .as_millis() as u64;
    for _ in 0..(3 * wait_ms / 10).max(10) {
        server_runs(&h, cx, "fake.refreshInlayHints", json!([]));
        cx.run_until_parked();
        wait(cx, 10);
    }
    // The clock does not move now: the request went out inside the storm. A refresh that
    // pushed it back would have it due only after the last refresh plus the wait.
    until(cx, "a request during the storm", |cx| {
        requests(&h, cx).len() > base
    });
}

#[gpui::test]
fn an_edit_while_a_request_is_out_always_ends_in_a_request_for_the_new_text(
    cx: &mut TestAppContext,
) {
    // Every reply takes 300 ms of real time, so the wait before the next request (the average
    // of the last request times) is not short either.
    let h = setup(cx, &["--delay", "textDocument/inlayHint", "300"]);
    let p = h.file("a.rs", "let a(1)\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the request", |cx| {
        server_log(&h, cx)
            .iter()
            .any(|l| l.starts_with("delayed textDocument/inlayHint"))
    });
    // `let ` goes while that request is out: `a(1)` is a call, its hint is `arg:`. The old
    // reply is for text that is gone and must not stand in the way of the one the edit asks for.
    edit(&h, cx, 0..4, "");
    // The clock moves about as fast as the server's real time (5 ms a turn), so a reply is not
    // overtaken by the request the edit forces 800 ms after it.
    let mut waited = 0;
    until(cx, "the call's hint", |cx| {
        wait(cx, 5);
        waited += 5;
        assert!(waited <= 5_000, "no request for the new text in 5 s");
        labels(&h, cx).contains(&"arg:".to_string())
    });
}

#[gpui::test]
fn hints_left_of_the_cursor_keep_their_width_for_a_reply_just_after_an_edit(
    cx: &mut TestAppContext,
) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let a(1)\n");
    h.open(cx, &p);
    ready(&h, cx);
    // `let a`: the hint `: Num` (5 wide) after `a`.
    until(cx, "the hints", |cx| {
        labels(&h, cx).contains(&"Num".to_string())
    });
    draw(&h, cx);
    wait(cx, 700);
    cursor_to(&h, cx, 8);
    // Deleting `let ` turns it into a call: the hint becomes `arg:` (4 wide), asked for
    // within the window of the edit, so it keeps the 5 the old one had.
    edit(&h, cx, 0..4, "");
    wait(cx, 100);
    // The wait before the request is the average of the server's real times: under load it is
    // longer than the 100 ms above, so the clock keeps moving while this waits, about as fast
    // as the real time the server takes (the reply must still come within the edit's window).
    until(cx, "the call's hint", |cx| {
        wait(cx, 5);
        labels(&h, cx).contains(&"arg:".to_string())
    });
    let shown = labels(&h, cx);
    assert!(
        shown.contains(&"\u{200a}".to_string()),
        "one thin space fills out to the old width: {shown:?}"
    );
}

#[gpui::test]
fn hints_hidden_by_ctrl_alt_still_follow_edits(cx: &mut TestAppContext) {
    // The reply to the edit comes late: what shows when the keys are let go is the stored
    // hints, at their moved offsets.
    let h = setup(cx, &["--delay", "textDocument/inlayHint", "1200"]);
    user_settings(
        &h,
        cx,
        r#"{"editor.inlayHints.enabled": "onUnlessPressed"}"#,
    );
    let p = h.file("a.rs", "let a = 1;\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the hints", |cx| !hints(&h, cx).is_empty());
    let before = hints(&h, cx);
    let held = Modifiers {
        control: true,
        alt: true,
        ..Modifiers::default()
    };
    press(&h, cx, held);
    assert!(hints(&h, cx).is_empty());
    edit(&h, cx, 0..0, "// c\n");
    press(&h, cx, Modifiers::default());
    let after = hints(&h, cx);
    assert_eq!(after.len(), before.len(), "{after:?}");
    for ((o, t), (n, u)) in before.iter().zip(&after) {
        assert_eq!((o + 5, t), (*n, u), "{before:?} {after:?}");
    }
}

#[gpui::test]
fn a_command_part_shows_the_execute_command_row_and_no_target_hover(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    // No definition of `Num`: the part has a command instead of a location.
    let p = h.file("a.rs", "let x = 1;\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the hints", |cx| !hints(&h, cx).is_empty());
    let at = point_of_part(&h, cx, 4, 6, 1);
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_move(at, None, Modifiers::none());
    vcx.run_until_parked();
    drop(vcx);
    wait(cx, 300);
    until(cx, "the tooltip", |cx| hover_text(&h, cx).is_some());
    let rows = hover_text(&h, cx).unwrap();
    assert!(
        rows.contains(&"Execute Command (cmd + click)".to_string()),
        "{rows:?}"
    );
    assert!(!rows.iter().any(|r| r.contains("Defined in")), "{rows:?}");
}

#[gpui::test]
fn a_tooltip_waits_for_a_slow_server_to_resolve_the_hint(cx: &mut TestAppContext) {
    // The reply comes long after the hover delay.
    let h = setup(cx, &["--delay", "inlayHint/resolve", "400"]);
    let p = h.file("a.rs", "let x = 1;\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the hints", |cx| !hints(&h, cx).is_empty());
    wait(cx, 700);
    settle_requests(&h, cx);
    let at = point_of_part(&h, cx, 4, 6, 1);
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_move(at, None, Modifiers::none());
    vcx.run_until_parked();
    drop(vcx);
    wait(cx, 300);
    assert_eq!(hover_text(&h, cx), None, "nothing half empty meanwhile");
    until(cx, "the tooltip", |cx| hover_text(&h, cx).is_some());
    let rows = hover_text(&h, cx).unwrap();
    assert!(
        rows.contains(&"Execute Command (cmd + click)".to_string()),
        "{rows:?}"
    );
    assert_eq!(resolves(&h, cx), [": Num"], "asked once");
}

#[gpui::test]
fn an_inlay_reply_that_lands_while_the_app_is_busy_is_applied_once_it_is_free(
    cx: &mut TestAppContext,
) {
    let h = setup(cx, &["--delay", "textDocument/inlayHint", "400"]);
    let p = h.file("a.rs", "let a = 1;\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the hints", |cx| !hints(&h, cx).is_empty());
    draw(&h, cx);
    wait(cx, 700);
    settle_requests(&h, cx);
    let delayed = |cx: &mut TestAppContext| {
        server_log(&h, cx)
            .iter()
            .filter(|l| l.starts_with("delayed textDocument/inlayHint"))
            .count()
    };
    let before = delayed(cx);
    set_text(&h, cx, "let a = 1;\nlet b = 2;\n");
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
    assert_eq!(labels(&h, cx).len(), 2, "nothing was applied while busy");
    let mut waited = 0;
    until(cx, "the hints of both lines", |cx| {
        wait(cx, 20);
        waited += 20;
        assert!(waited < 60_000, "no new hints");
        labels(&h, cx).len() == 4
    });
}

#[gpui::test]
fn the_timers_and_replies_that_find_the_app_busy_still_show_the_hints(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "let a = 1;\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the hints", |cx| !hints(&h, cx).is_empty());
    draw(&h, cx);
    wait(cx, 700);
    settle_requests(&h, cx);
    // An edit: the request after the wait, and its reply, come due while the app is busy.
    set_text(&h, cx, "let a = 1;\nlet b = 2;\n");
    h.window
        .update(cx, |_, _, cx| {
            cx.background_executor()
                .advance_clock(Duration::from_millis(2_000));
            std::thread::sleep(Duration::from_millis(300));
            cx.background_executor().run_until_parked();
        })
        .unwrap();
    wait(cx, 100);
    let mut waited = 0;
    until(cx, "the hints of both lines", |cx| {
        wait(cx, 20);
        waited += 20;
        assert!(waited < 10_000, "no new hints");
        labels(&h, cx).len() == 4
    });
}

/// A hint inside a problem's range: its hover lists the problem first, then the hint's
/// tooltips (the hint anchor `supportsMarkerHover`, WB 2904051; the marker participant
/// computes for it, WB 3538668).
#[gpui::test]
fn resting_on_a_hint_in_a_problem_shows_the_problem_first(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "struct Num\nlet warning = 1;\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the hints", |cx| !hints(&h, cx).is_empty());
    until(cx, "the problem", |cx| {
        support::fake::counts(&h, cx).total() == 1
    });
    wait(cx, 700);
    settle_requests(&h, cx);
    // `warning` is columns 4 to 10 and `=` column 17 with the hint `: Num` in: "Num" is
    // columns 13 to 15.
    draw(&h, cx);
    let at = h
        .window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap().read(cx);
            let origin = v.last_bounds().unwrap().origin;
            let (a, b) = (v.line_box(15).unwrap(), v.line_box(23).unwrap());
            let w = (b.x - a.x) / 13.0;
            origin + point(px(a.x + 9.5 * w), px((a.top + a.bottom) / 2.0))
        })
        .unwrap();
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_move(at, None, Modifiers::none());
    vcx.run_until_parked();
    drop(vcx);
    wait(cx, 300);
    until(cx, "the tooltip", |cx| hover_text(&h, cx).is_some());
    let rows = hover_text(&h, cx).unwrap();
    assert_eq!(
        rows[..3],
        [
            "found warning fake(warning)",
            "resolved warning",
            "Num type"
        ],
        "{rows:?}"
    );
}

/// The view's display rows and lines, and the viewport's height in rows.
fn view_lines(h: &Harness, cx: &mut TestAppContext) -> (std::ops::Range<u32>, u32) {
    h.window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap().read(cx);
            (v.visible_lines(), v.editor().viewport_rows())
        })
        .unwrap()
}

/// The hints are asked for a viewport above and below the lines on screen, then 30 lines
/// more (`getVisibleRangesPlusViewportAboveBelow`, WB 1752589; `_getHintsRanges`,
/// WB 2898752): a page down finds its hints there.
#[gpui::test]
fn the_request_reaches_a_viewport_below_the_screen(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", &lets(2_000));
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the first hints", |cx| !hints(&h, cx).is_empty());
    draw(&h, cx);
    wait(cx, 700);
    settle_requests(&h, cx);
    let (lines, rows) = view_lines(&h, cx);
    let (start, end) = lines_of(requests(&h, cx).last().unwrap());
    assert_eq!(start, 0);
    // The last line on screen is `lines.end - 1`; a viewport (at least 20 rows) and 30 more.
    assert_eq!(
        end,
        lines.end - 1 + rows.max(20) + 30,
        "{lines:?}, {rows} rows"
    );
}

/// The inside of a large collapsed region on screen is not asked for: the ranges split at
/// it, so its hints neither cost a request nor count against the 1,500 kept. The 30 lines
/// added around each range still reach 30 lines into it from each side, as in the bundle.
#[gpui::test]
fn a_collapsed_region_is_not_requested(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    user_settings(&h, cx, r#"{"editor.foldingStrategy": "indentation"}"#);
    // Line 49 opens a block of 1,450 indented lines (50 to 1,499).
    let mut text = lets(49);
    text.push_str("fn big() {\n");
    for i in 0..1_450 {
        text.push_str(&format!("    let b{i} = 1;\n"));
    }
    text.push_str("}\n");
    text.push_str(&lets(500));
    let p = h.file("a.rs", &text);
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the first hints", |cx| !hints(&h, cx).is_empty());
    draw(&h, cx);
    wait(cx, 700);
    settle_requests(&h, cx);
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    let ix = e.folding().region_at_line(49).expect("the block folds");
                    e.fold_set_collapsed(&[ix], true);
                });
                v.set_scroll_position((30.0, 0.0), cx);
            })
        })
        .unwrap();
    let before = requests(&h, cx).len();
    draw(&h, cx);
    wait(cx, 700);
    until(cx, "a request for the folded screen", |cx| {
        requests(&h, cx).len() > before
    });
    settle_requests(&h, cx);
    let (lines, _) = view_lines(&h, cx);
    assert!(lines.contains(&49) && lines.end > 1_510, "{lines:?}");
    let asked: Vec<(u32, u32)> = requests(&h, cx)[before..]
        .iter()
        .map(|r| lines_of(r))
        .collect();
    assert!(
        asked.iter().all(|&(a, b)| !(a..=b).contains(&800)),
        "nothing inside the fold: {asked:?}"
    );
    // Both sides of it are.
    assert!(asked.iter().any(|&(a, b)| a <= 49 && 49 <= b), "{asked:?}");
    assert!(
        asked.iter().any(|&(a, b)| a <= 1_501 && 1_501 <= b),
        "{asked:?}"
    );
}
