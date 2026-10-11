//! The problem navigator (F8, alt+F8) over the fake server's diagnostics.
use crate::support;

use gpui::TestAppContext;
use nv_shell::marker_widget::MarkerContent;
use support::Harness;
use support::fake::{counts, marked, set_text, setup, until};

fn widget(h: &Harness, cx: &mut TestAppContext) -> Option<(MarkerContent, bool)> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.marker_widget()
                .map(|w| (w.read(cx).content().clone(), w.read(cx).is_stale()))
        })
        .unwrap()
}

fn title(h: &Harness, cx: &mut TestAppContext) -> String {
    let (c, _) = widget(h, cx).expect("the navigator is open");
    format!("{} {} | {}", c.file_name, c.meta, c.message)
}

fn keys(h: &Harness, cx: &mut TestAppContext, keys: &str) {
    cx.simulate_keystrokes(h.any, keys);
    cx.run_until_parked();
}

#[gpui::test]
fn alt_f8_walks_the_file_by_severity_and_escape_closes(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "warning x error\ninfo\n");
    h.open(cx, &p);
    until(cx, "diagnostics", |cx| counts(&h, cx).total() == 3);
    keys(&h, cx, "alt-f8");
    // Errors come first; the cursor goes to the problem.
    assert_eq!(title(&h, cx), "a.rs 1 of 3 problems | found error");
    assert_eq!(marked(&h, cx), "warning x |error\ninfo\n");
    assert!(h.context_true(cx, "markersNavigationVisible"));
    let (content, _) = widget(&h, cx).unwrap();
    assert_eq!(
        (content.source.as_deref(), content.code.as_deref()),
        (Some("fake"), Some("error"))
    );
    // The zone is 3 + 1 lines of 18px; the widget fills it.
    let zone = h.bounds(cx, "marker-widget").expect("the widget is drawn");
    assert_eq!(zone.size.height, gpui::px(72.));
    keys(&h, cx, "alt-f8");
    assert_eq!(title(&h, cx), "a.rs 2 of 3 problems | found warning");
    keys(&h, cx, "alt-f8");
    assert_eq!(title(&h, cx), "a.rs 3 of 3 problems | found info");
    keys(&h, cx, "alt-f8");
    assert_eq!(title(&h, cx), "a.rs 1 of 3 problems | found error");
    keys(&h, cx, "shift-alt-f8");
    assert_eq!(title(&h, cx), "a.rs 3 of 3 problems | found info");
    keys(&h, cx, "escape");
    assert!(widget(&h, cx).is_none());
    assert!(!h.context_true(cx, "markersNavigationVisible"));
    assert!(h.bounds(cx, "marker-widget").is_none());
}

#[gpui::test]
fn f8_goes_on_to_the_next_file_with_problems(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "error\n");
    let b = h.file("b.rs", "ok\nwarning\n");
    h.open(cx, &b);
    h.open(cx, &a);
    until(cx, "both files' diagnostics", |cx| {
        counts(&h, cx).total() == 2
    });
    keys(&h, cx, "f8");
    assert_eq!(title(&h, cx), "a.rs 1 of 2 problems | found error");
    keys(&h, cx, "f8");
    until(cx, "b.rs to show its problem", |cx| {
        widget(&h, cx).is_some_and(|(c, _)| c.file_name == "b.rs")
    });
    assert_eq!(title(&h, cx), "b.rs 2 of 2 problems | found warning");
    // The file opens with the problem selected; the navigator then starts at the
    // selection's end, which is inside the problem (VS Code does the same).
    assert_eq!(marked(&h, cx), "ok\nwarning|\n");
    // Round the list again, back to a.rs.
    keys(&h, cx, "f8");
    until(cx, "a.rs again", |cx| {
        widget(&h, cx).is_some_and(|(c, _)| c.file_name == "a.rs")
    });
    assert_eq!(title(&h, cx), "a.rs 1 of 2 problems | found error");
}

#[gpui::test]
fn the_hop_to_another_file_leaves_a_preview_tab_a_preview(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "error\n");
    let b = h.file("b.rs", "ok\nwarning\n");
    // b.rs opens as a preview (a single click in the Explorer), a.rs pinned.
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_path_with(b, nv_workspace::OpenMode::Preview, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    h.open(cx, &a);
    until(cx, "both files' diagnostics", |cx| {
        counts(&h, cx).total() == 2
    });
    keys(&h, cx, "f8");
    keys(&h, cx, "f8");
    until(cx, "b.rs to show its problem", |cx| {
        widget(&h, cx).is_some_and(|(c, _)| c.file_name == "b.rs")
    });
    // VS Code opens the problem's file with `pinned: false`.
    let tab = h
        .window
        .update(cx, |wb, _, _| {
            let group = wb.groups.active_group();
            let tab = &group.tabs()[group.active_index().unwrap()];
            (wb.doc(tab.doc).unwrap().file_name(), tab.preview)
        })
        .unwrap();
    assert_eq!(tab, ("b.rs".to_string(), true));
}

#[gpui::test]
fn a_fixed_problem_fades_and_the_title_buttons_navigate_and_close(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "error warning\n");
    h.open(cx, &p);
    until(cx, "diagnostics", |cx| counts(&h, cx).total() == 2);
    keys(&h, cx, "alt-f8");
    assert_eq!(title(&h, cx), "a.rs 1 of 2 problems | found error");
    h.click(cx, "marker-next");
    assert_eq!(title(&h, cx), "a.rs 2 of 2 problems | found warning");
    h.click(cx, "marker-previous");
    assert_eq!(title(&h, cx), "a.rs 1 of 2 problems | found error");
    set_text(&h, cx, "fixed warning\n");
    until(cx, "the error to go", |cx| counts(&h, cx).errors == 0);
    until(cx, "the widget to fade", |cx| {
        widget(&h, cx).is_some_and(|(_, stale)| stale)
    });
    h.click(cx, "marker-close");
    assert!(widget(&h, cx).is_none());
}

#[gpui::test]
fn without_problems_f8_does_nothing(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fine\n");
    h.open(cx, &p);
    support::fake::ready(&h, cx);
    keys(&h, cx, "f8");
    assert!(widget(&h, cx).is_none());
    assert_eq!(marked(&h, cx), "|fine\n");
}

#[gpui::test]
fn the_widget_follows_its_problem_when_lines_are_inserted_above(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "warning x error\ninfo\n");
    h.open(cx, &p);
    until(cx, "diagnostics", |cx| counts(&h, cx).total() == 3);
    keys(&h, cx, "alt-f8");
    assert_eq!(title(&h, cx), "a.rs 1 of 3 problems | found error");
    // Two lines and some text before the problem push it down and to the right.
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    ed.apply_edits(&[nv_text::TextEdit {
                        range: 0..0,
                        new_text: "a\nb\n".into(),
                    }])
                    .unwrap()
                })
            })
        })
        .unwrap();
    // The fake server republishes; the problem is at its new place.
    let moved =
        |cx: &mut TestAppContext| widget(&h, cx).is_some_and(|(c, _)| c.meta.contains("1 of 3"));
    until(cx, "the server's new diagnostics", |cx| {
        h.window
            .update(cx, |wb, _, _| {
                wb.diagnostics()
                    .and_then(|d| d.markers(&p).first().map(|m| m.range.start.line))
            })
            .unwrap()
            == Some(2)
    });
    cx.run_until_parked();
    let (content, stale) = widget(&h, cx).expect("still open");
    assert!(!stale, "the problem is still there");
    assert!(moved(cx));
    assert_eq!(content.message, "found error");
}

#[gpui::test]
fn deleting_the_problems_line_keeps_the_navigator_working(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "ok\nerror\nwarning\n");
    h.open(cx, &p);
    until(cx, "diagnostics", |cx| counts(&h, cx).total() == 2);
    keys(&h, cx, "alt-f8");
    assert_eq!(title(&h, cx), "a.rs 1 of 2 problems | found error");
    // The line with the problem goes; the widget's place (a decoration, as in VS Code)
    // collapses onto the next line.
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    ed.apply_edits(&[nv_text::TextEdit {
                        range: 3..9,
                        new_text: String::new(),
                    }])
                    .unwrap()
                })
            });
        })
        .unwrap();
    until(cx, "the error to go", |cx| counts(&h, cx).errors == 0);
    cx.run_until_parked();
    assert!(widget(&h, cx).is_some(), "the widget is not lost");
    keys(&h, cx, "alt-f8");
    assert_eq!(title(&h, cx), "a.rs 1 of 1 problem | found warning");
}

/// The session stores the editor its zone is in: closing the navigator after the focus went
/// to another split removes the zone from that editor, not from the active split's.
#[gpui::test]
fn closing_the_navigator_removes_the_zone_from_the_split_it_is_in(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "warning x error\ninfo\n");
    h.open(cx, &p);
    until(cx, "diagnostics", |cx| counts(&h, cx).total() == 3);
    keys(&h, cx, "alt-f8");
    assert!(h.bounds(cx, "marker-widget").is_some());
    keys(&h, cx, "cmd-\\");
    h.window
        .update(cx, |wb, _, cx| wb.close_marker_widget(cx))
        .unwrap();
    cx.run_until_parked();
    let zones = h
        .window
        .update(cx, |wb, _, cx| {
            wb.documents
                .iter()
                .flat_map(|d| d.views().map(|(_, v)| v.clone()).collect::<Vec<_>>())
                .map(|v| v.read(cx).editor().zones().len())
                .sum::<usize>()
        })
        .unwrap();
    assert_eq!(zones, 0, "no editor keeps the closed navigator's zone");
}

/// F8 in one split and then in another moves the navigator: the first split keeps no zone.
#[gpui::test]
fn the_navigator_moving_to_another_split_leaves_no_zone_behind(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "warning x error\ninfo\n");
    h.open(cx, &p);
    until(cx, "diagnostics", |cx| counts(&h, cx).total() == 3);
    keys(&h, cx, "alt-f8");
    keys(&h, cx, "cmd-\\");
    keys(&h, cx, "alt-f8");
    let zones = h
        .window
        .update(cx, |wb, _, cx| {
            wb.documents
                .iter()
                .flat_map(|d| d.views().map(|(_, v)| v.clone()).collect::<Vec<_>>())
                .map(|v| v.read(cx).editor().zones().len())
                .sum::<usize>()
        })
        .unwrap();
    assert_eq!(zones, 1, "one navigator, one zone");
}
