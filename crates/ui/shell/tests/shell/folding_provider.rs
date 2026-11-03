//! Folding ranges from the language server over the fake server: asked for on open and after
//! a debounced edit, merged into the editor's regions, asked for again on a server refresh,
//! and left out when folding is off or the server has no provider.
use crate::support;

use gpui::TestAppContext;
use serde_json::json;
use std::time::Duration;
use support::Harness;
use support::fake::{ready, server_log, server_runs, setup, until};

/// Flat blocks: indentation finds nothing in these, only the server does.
const FLAT: &str = "fn f() {\nx\ny\n}\n";

fn wait(cx: &mut TestAppContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
}

fn requests(h: &Harness, cx: &mut TestAppContext) -> usize {
    server_log(h, cx)
        .iter()
        .filter(|l| *l == "foldingRange")
        .count()
}

fn regions(h: &Harness, cx: &mut TestAppContext) -> Vec<(u32, u32)> {
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap().read(cx);
            view.editor()
                .folding()
                .regions()
                .iter()
                .map(|r| (r.start, r.end))
                .collect()
        })
        .unwrap()
}

fn append(h: &Harness, cx: &mut TestAppContext, text: &str) {
    let text = text.to_string();
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    let len = ed.rope().len_bytes();
                    ed.apply_edits(&[nv_text::TextEdit {
                        range: len..len,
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
fn folding_ranges_reach_the_provider_after_open_and_after_a_debounced_edit(
    cx: &mut TestAppContext,
) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", FLAT);
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the first reply", |cx| regions(&h, cx) == vec![(0, 2)]);
    assert_eq!(requests(&h, cx), 1);
    // An edit is not asked about at once: the regions stay as they were until the reply.
    append(&h, cx, "fn g() {\na\nb\n}\n");
    assert_eq!(requests(&h, cx), 1);
    assert_eq!(regions(&h, cx), vec![(0, 2)]);
    wait(cx, 150);
    assert_eq!(requests(&h, cx), 1);
    wait(cx, 400);
    until(cx, "the second reply", |cx| {
        regions(&h, cx) == vec![(0, 2), (4, 6)]
    });
    assert_eq!(requests(&h, cx), 2);
}

#[gpui::test]
fn a_server_refresh_asks_again(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", FLAT);
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the first reply", |cx| requests(&h, cx) == 1);
    server_runs(&h, cx, "fake.refreshFoldingRanges", json!([]));
    // The refresh comes from the server's thread, in real time: one clock step taken before
    // it arrived would never pass its debounce. Step the clock until the request is seen.
    until(cx, "a second request", |cx| {
        wait(cx, 100);
        requests(&h, cx) == 2
    });
}

#[gpui::test]
fn no_provider_means_indentation_and_no_request(cx: &mut TestAppContext) {
    let h = setup(cx, &["--no-folding-provider"]);
    let p = h.file("a.rs", &format!("{FLAT}fn h() {{\n    a\n    b\n}}\n"));
    h.open(cx, &p);
    ready(&h, cx);
    wait(cx, 400);
    assert_eq!(requests(&h, cx), 0);
    assert_eq!(regions(&h, cx), vec![(4, 6)]);
}

#[gpui::test]
fn folding_off_asks_for_nothing(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, r#"{"editor.folding": false}"#).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
    let p = h.file("a.rs", FLAT);
    h.open(cx, &p);
    ready(&h, cx);
    wait(cx, 400);
    assert_eq!(requests(&h, cx), 0);
    assert!(regions(&h, cx).is_empty());
}
