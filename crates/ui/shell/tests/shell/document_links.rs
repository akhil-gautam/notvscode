//! Document links over the fake server (`link:WORD` tokens): the link under the pointer with
//! cmd held is underlined and a cmd+click opens it; the hover says how; an unresolved link is
//! resolved on the click; bad and missing targets are warnings; `editor.links` and a changed
//! text decide whether a link is there at all.
use crate::support;

use gpui::{
    Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, TestAppContext,
    VisualTestContext, point, px,
};
use std::time::Duration;
use support::Harness;
use support::fake::{marked, ready, server_log, set_text, setup, until};

const CMD: fn() -> Modifiers = Modifiers::command;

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

/// Where `offset` is on screen: just right of its x, in the middle of its line.
fn point_of(h: &Harness, cx: &mut TestAppContext, offset: usize) -> Point<Pixels> {
    draw(h, cx);
    h.window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap();
            let v = v.read(cx);
            let origin = v.last_bounds().unwrap().origin;
            let l = v.line_box(offset).unwrap();
            origin + point(px(l.x + 2.0), px((l.top + l.bottom) / 2.0))
        })
        .unwrap()
}

fn move_to(h: &Harness, cx: &mut TestAppContext, at: Point<Pixels>, modifiers: Modifiers) {
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_move(at, None, modifiers);
    vcx.run_until_parked();
}

fn link(h: &Harness, cx: &mut TestAppContext) -> Option<std::ops::Range<usize>> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().and_then(|v| v.read(cx).link().cloned())
        })
        .unwrap()
}

fn cmd_click(h: &Harness, cx: &mut TestAppContext, at: Point<Pixels>) {
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_move(at, None, CMD());
    vcx.simulate_event(MouseDownEvent {
        position: at,
        modifiers: CMD(),
        button: MouseButton::Left,
        click_count: 1,
        first_mouse: false,
    });
    vcx.simulate_event(MouseUpEvent {
        position: at,
        modifiers: CMD(),
        button: MouseButton::Left,
        click_count: 1,
    });
    vcx.run_until_parked();
}

fn warnings(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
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

fn requests(h: &Harness, cx: &mut TestAppContext) -> usize {
    server_log(h, cx)
        .iter()
        .filter(|l| *l == "documentLink")
        .count()
}

fn hover_text(h: &Harness, cx: &mut TestAppContext) -> Option<Vec<String>> {
    h.window
        .update(cx, |wb, _, cx| wb.hover_widget().map(|w| w.read(cx).text()))
        .unwrap()
}

/// The pointer comes to `at` with cmd held (it was not held before: the editor reports a
/// link hover when the text under the pointer changes or cmd goes down).
fn cmd_to(h: &Harness, cx: &mut TestAppContext, at: Point<Pixels>) {
    move_to(h, cx, at, Modifiers::none());
    move_to(h, cx, at, CMD());
}

/// Wait until the links are in (the pointer over `offset` with cmd held finds one).
fn hover_link(h: &Harness, cx: &mut TestAppContext, offset: usize) -> Point<Pixels> {
    let at = point_of(h, cx, offset);
    until(cx, "the link", |cx| {
        cmd_to(h, cx, at);
        link(h, cx).is_some()
    });
    at
}

#[gpui::test]
fn cmd_hover_underlines_a_server_link_and_cmd_click_opens_the_file_at_the_line(
    cx: &mut TestAppContext,
) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "see link:file here\nline two\nthird line\n");
    h.open(cx, &p);
    ready(&h, cx);
    let at = hover_link(&h, cx, 6);
    assert_eq!(link(&h, cx), Some(4..13));
    // Letting cmd go takes the link away.
    move_to(&h, cx, at, Modifiers::none());
    assert_eq!(link(&h, cx), None);
    // cmd+click: the target is the document at line 3, column 2.
    cmd_click(&h, cx, at);
    until(cx, "the cursor at the target", |cx| {
        marked(&h, cx) == "see link:file here\nline two\nt|hird line\n"
    });
}

#[gpui::test]
fn the_hover_says_how_to_follow_a_link(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "link:file link:web\n");
    h.open(cx, &p);
    ready(&h, cx);
    // The server's tooltip replaces "Follow link".
    let on_file = hover_link(&h, cx, 3);
    wait(cx, 400);
    until(cx, "the hover", |cx| hover_text(&h, cx).is_some());
    assert_eq!(
        hover_text(&h, cx).unwrap(),
        vec!["Open the file (cmd + click)".to_string()]
    );
    // Another link, no tooltip: "Follow link".
    let on_web = point_of(&h, cx, 13);
    move_to(&h, cx, on_web, CMD());
    wait(cx, 400);
    wait(cx, 400);
    until(cx, "the other hover", |cx| {
        hover_text(&h, cx).is_some_and(|t| t == ["Follow link (cmd + click)"])
    });
    let _ = on_file;
}

#[gpui::test]
fn a_web_link_opens_outside(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "x link:web\n");
    h.open(cx, &p);
    ready(&h, cx);
    let at = hover_link(&h, cx, 4);
    cmd_click(&h, cx, at);
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/"));
}

#[gpui::test]
fn an_unresolved_link_is_resolved_on_click(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "x\nlink:lazy\n");
    h.open(cx, &p);
    ready(&h, cx);
    let at = hover_link(&h, cx, 4);
    assert!(
        !server_log(&h, cx)
            .iter()
            .any(|l| l.starts_with("documentLink/resolve")),
        "not before the click"
    );
    cmd_click(&h, cx, at);
    until(cx, "the resolve", |cx| {
        server_log(&h, cx).contains(&"documentLink/resolve lazy".to_string())
    });
    // The resolved target is `#L1`: the first line.
    until(cx, "the cursor at the target", |cx| {
        marked(&h, cx) == "|x\nlink:lazy\n"
    });
}

#[gpui::test]
fn a_link_with_no_target_even_after_resolve_warns(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "x link:gone\n");
    h.open(cx, &p);
    ready(&h, cx);
    let at = hover_link(&h, cx, 4);
    cmd_click(&h, cx, at);
    until(cx, "the warning", |cx| {
        warnings(&h, cx)
            .iter()
            .any(|w| w == "Failed to open this link because its target is missing.")
    });
}

#[gpui::test]
fn a_bad_target_shows_the_not_well_formed_error(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "x link:bad\n");
    h.open(cx, &p);
    ready(&h, cx);
    let at = hover_link(&h, cx, 4);
    cmd_click(&h, cx, at);
    until(cx, "the warning", |cx| {
        warnings(&h, cx)
            .iter()
            .any(|w| w == "Failed to open this link because it is not well-formed: not a uri")
    });
    // A warning, not an error.
    let severity = h
        .window
        .update(cx, |wb, _, _| {
            wb.notifications()
                .items()
                .iter()
                .find(|n| n.raw_message().contains("not well-formed"))
                .map(|n| n.severity())
        })
        .unwrap();
    assert_eq!(
        severity,
        Some(nv_workspace::notifications::Severity::Warning)
    );
}

#[gpui::test]
fn editor_links_false_disables_them(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    user_settings(&h, cx, r#"{"editor.links": false}"#);
    let p = h.file("a.rs", "x link:web\n");
    h.open(cx, &p);
    ready(&h, cx);
    wait(cx, 2000);
    assert_eq!(requests(&h, cx), 0, "no request while it is off");
    let at = point_of(&h, cx, 4);
    cmd_to(&h, cx, at);
    assert_eq!(link(&h, cx), None);
    // On: the links come.
    user_settings(&h, cx, r#"{"editor.links": true}"#);
    until(cx, "the request", |cx| requests(&h, cx) == 1);
    let _ = hover_link(&h, cx, 4);
    // Off again: gone.
    user_settings(&h, cx, r#"{"editor.links": false}"#);
    cmd_to(&h, cx, at);
    assert_eq!(link(&h, cx), None);
}

#[gpui::test]
fn a_reply_for_an_older_version_is_dropped(cx: &mut TestAppContext) {
    let h = setup(cx, &["--delay", "textDocument/documentLink", "400"]);
    let p = h.file("a.rs", "x link:web\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the request", |cx| {
        server_log(&h, cx)
            .iter()
            .any(|l| l.starts_with("delayed textDocument/documentLink"))
    });
    set_text(&h, cx, "yy link:web\n");
    until(cx, "the late reply", |cx| requests(&h, cx) >= 1);
    std::thread::sleep(Duration::from_millis(200));
    cx.run_until_parked();
    // The old reply was for text that is gone: no link, whatever the pointer is over.
    let at = point_of(&h, cx, 5);
    cmd_to(&h, cx, at);
    assert_eq!(link(&h, cx), None);
    // The edit asked again after its wait (1.5 s the first time).
    wait(cx, 1600);
    until(cx, "the second reply", |cx| {
        cmd_to(&h, cx, at);
        link(&h, cx).is_some()
    });
    assert_eq!(link(&h, cx), Some(3..11));
}

#[gpui::test]
fn typing_waits_before_asking_again(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "x link:web\n");
    h.open(cx, &p);
    ready(&h, cx);
    let _ = hover_link(&h, cx, 4);
    let base = requests(&h, cx);
    set_text(&h, cx, "yy link:web\n");
    cx.run_until_parked();
    wait(cx, 900);
    assert_eq!(requests(&h, cx), base, "not within the 1 s floor");
    wait(cx, 700);
    until(cx, "the request after the wait", |cx| {
        requests(&h, cx) == base + 1
    });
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
fn links_follow_edits_until_the_next_reply(cx: &mut TestAppContext) {
    let h = setup(cx, &["--delay", "textDocument/documentLink", "10"]);
    let p = h.file("a.rs", "link:web x link:file y\n");
    h.open(cx, &p);
    ready(&h, cx);
    let _ = hover_link(&h, cx, 1);
    let base = requests(&h, cx);
    // Text before the links pushes them along, with no new request yet.
    insert(&h, cx, 0, "yy ");
    let at = point_of(&h, cx, 4);
    cmd_to(&h, cx, at);
    assert_eq!(link(&h, cx), Some(3..11));
    let at = point_of(&h, cx, 16);
    cmd_to(&h, cx, at);
    assert_eq!(link(&h, cx), Some(14..23));
    // An edit inside a link takes that link away and leaves the other.
    insert(&h, cx, 6, "Q");
    let at = point_of(&h, cx, 4);
    cmd_to(&h, cx, at);
    assert_eq!(link(&h, cx), None);
    let at = point_of(&h, cx, 17);
    cmd_to(&h, cx, at);
    assert_eq!(link(&h, cx), Some(15..24));
    assert_eq!(requests(&h, cx), base, "still within the wait");
}

#[gpui::test]
fn a_command_link_the_server_runs_goes_to_it_with_all_its_arguments(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "x link:cmd\n");
    h.open(cx, &p);
    ready(&h, cx);
    let at = hover_link(&h, cx, 4);
    cmd_click(&h, cx, at);
    until(cx, "the command", |cx| {
        server_log(&h, cx).iter().any(|l| l == "args [1,\"a\"]")
    });
}

#[gpui::test]
fn each_link_is_found_by_its_position(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "link:web x link:file y link:bad\nz\n");
    h.open(cx, &p);
    ready(&h, cx);
    let _ = hover_link(&h, cx, 1);
    for (offset, range) in [(1, 0..8), (11, 11..20), (24, 23..31)] {
        let at = point_of(&h, cx, offset);
        cmd_to(&h, cx, at);
        assert_eq!(link(&h, cx), Some(range), "at {offset}");
    }
    // Between two links, and past the last one: none.
    for offset in [9, 21, 32] {
        let at = point_of(&h, cx, offset);
        cmd_to(&h, cx, at);
        assert_eq!(link(&h, cx), None, "at {offset}");
    }
}
