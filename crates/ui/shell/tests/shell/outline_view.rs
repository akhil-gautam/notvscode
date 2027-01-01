//! The Outline view: symbols from the language server (the syntax outline until it answers),
//! built once per document version, with the view's state, filter and reveal behaviour.
use crate::support;
use gpui::TestAppContext;
use nv_shell::outline_view::{Source, strings};
use support::{Harness, fake};

const TEXT: &str = "struct Alpha\n    fn beta\nfn gamma\n";

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn names(h: &Harness, cx: &mut TestAppContext) -> Vec<(usize, String)> {
    h.window
        .update(cx, |wb, _, _| {
            wb.outline_rows()
                .into_iter()
                .map(|r| (r.depth, r.name))
                .collect()
        })
        .unwrap()
}

fn open_outline(cx: &mut TestAppContext) -> Harness {
    let h = fake::setup(cx, &[]);
    let a = h.file("a.rs", TEXT);
    h.open(cx, &a);
    fake::ready(&h, cx);
    run(&h, cx, "outline.focus");
    fake::until(cx, "server symbols", |cx| {
        h.window
            .update(cx, |wb, _, _| wb.outline_source() == Some(Source::Server))
            .unwrap()
    });
    h
}

fn d(depth: usize, name: &str) -> (usize, String) {
    (depth, name.to_string())
}

#[gpui::test]
fn the_outline_pane_starts_collapsed_and_opens_with_the_symbols(cx: &mut TestAppContext) {
    let h = fake::setup(cx, &[]);
    let a = h.file("a.rs", TEXT);
    h.open(cx, &a);
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.outline_rows().is_empty())
            .unwrap()
    );
    assert!(h.bounds(cx, "outline-header").is_some(), "the header shows");
    assert!(
        h.bounds(cx, "outline-body").is_none(),
        "no body while collapsed"
    );
    fake::ready(&h, cx);
    run(&h, cx, "outline.focus");
    assert!(h.bounds(cx, "outline-body").is_some());
    fake::until(cx, "the rows", |cx| {
        h.window
            .update(cx, |wb, _, _| !wb.outline_rows().is_empty())
            .unwrap()
    });
    assert_eq!(names(&h, cx), [d(0, "Alpha"), d(1, "beta"), d(0, "gamma")]);
}

#[gpui::test]
fn server_symbols_replace_the_syntax_outline(cx: &mut TestAppContext) {
    let h = open_outline(cx);
    assert_eq!(
        h.window.update(cx, |wb, _, _| wb.outline_source()).unwrap(),
        Some(Source::Server)
    );
    assert!(names(&h, cx).contains(&d(0, "gamma")));
}

#[gpui::test]
fn a_documentsymbol_provider_registered_at_run_time_feeds_the_outline(cx: &mut TestAppContext) {
    // No static `documentSymbolProvider`: the syntax outline stands until the server registers.
    let h = fake::setup(cx, &["--no-document-symbol-provider"]);
    let a = h.file("a.rs", TEXT);
    h.open(cx, &a);
    fake::ready(&h, cx);
    run(&h, cx, "outline.focus");
    let source = |h: &Harness, cx: &mut TestAppContext| {
        h.window.update(cx, |wb, _, _| wb.outline_source()).unwrap()
    };
    assert_eq!(source(&h, cx), Some(Source::Syntax));
    fake::server_runs(
        &h,
        cx,
        "fake.register",
        serde_json::json!(["s", "textDocument/documentSymbol", {"documentSelector": [{"language": "rust"}]}]),
    );
    fake::until(cx, "server symbols", |cx| {
        source(&h, cx) == Some(Source::Server)
    });
}

#[gpui::test]
fn a_parent_whose_problems_are_all_in_children_shows_the_bubble(cx: &mut TestAppContext) {
    let h = fake::setup(cx, &[]);
    let a = h.file("a.rs", "struct Alpha\n    fn beta error\nfn gamma\n");
    h.open(cx, &a);
    fake::ready(&h, cx);
    run(&h, cx, "outline.focus");
    let counts = |h: &Harness, cx: &mut TestAppContext| -> Vec<Option<u32>> {
        h.window
            .update(cx, |wb, _, _| {
                wb.outline_rows()
                    .into_iter()
                    .map(|r| r.problems.map(|p| p.count))
                    .collect()
            })
            .unwrap()
    };
    fake::until(cx, "the problem", |cx| {
        counts(&h, cx).iter().any(Option::is_some)
    });
    // The method claims its error; the struct holds none of its own: the bubble (0).
    assert_eq!(counts(&h, cx), [Some(0), Some(1), None]);
    assert_eq!(strings::problem_title(0), "Contains elements with problems");
    assert_eq!(strings::problem_title(1), "1 problem in this element");
    assert_eq!(strings::problem_title(3), "3 problems in this element");
}

/// Draw one frame.
fn frame(h: &Harness, cx: &mut TestAppContext) {
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

#[gpui::test]
fn the_syntax_symbols_are_copied_when_rebuilt_not_on_every_cursor_move(cx: &mut TestAppContext) {
    // No provider: the syntax outline is shown.
    let h = fake::setup(cx, &["--no-document-symbol-provider"]);
    let text: String = (0..30).map(|n| format!("fn f{n:02}() {{}}\n")).collect();
    let a = h.file("a.rs", &text);
    h.open(cx, &a);
    fake::ready(&h, cx);
    run(&h, cx, "outline.focus");
    let copies = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.outline_syntax_copies())
            .unwrap()
    };
    assert_eq!(
        h.window.update(cx, |wb, _, _| wb.outline_source()).unwrap(),
        Some(Source::Syntax)
    );
    let before = copies(&h, cx);
    assert!(before >= 1);
    for n in 0..6 {
        select_at(&h, cx, text.find(&format!("f{:02}", n * 4)).unwrap());
    }
    assert_eq!(copies(&h, cx), before, "cursor moves copy nothing");
}

#[gpui::test]
fn a_frame_reads_the_row_settings_once_not_per_row(cx: &mut TestAppContext) {
    let h = fake::setup(cx, &[]);
    let text: String = (0..30).map(|n| format!("fn f{n:02}\n")).collect();
    let a = h.file("a.rs", &text);
    h.open(cx, &a);
    fake::ready(&h, cx);
    run(&h, cx, "outline.focus");
    fake::until(cx, "30 rows", |cx| {
        h.window
            .update(cx, |wb, _, _| wb.outline_rows().len() == 30)
            .unwrap()
    });
    frame(&h, cx);
    let reads = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.outline_bool_reads())
            .unwrap()
    };
    let before = reads(&h, cx);
    frame(&h, cx);
    let per_frame = reads(&h, cx) - before;
    // Four settings per pass over the visible rows (the list measures, then lays out), not
    // four per row of the nine on screen.
    assert!(
        per_frame <= 12,
        "{per_frame} settings read for nine visible rows"
    );
}

#[gpui::test]
fn a_re_request_while_typing_does_not_flip_to_loading(cx: &mut TestAppContext) {
    let h = fake::setup(cx, &["--delay", "textDocument/documentSymbol", "300"]);
    let a = h.file("a.rs", "\n");
    h.open(cx, &a);
    fake::ready(&h, cx);
    run(&h, cx, "outline.focus");
    let message = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.outline_message())
            .unwrap()
    };
    fake::until(cx, "the answer", |cx| {
        message(&h, cx).is_some_and(|m| m.starts_with("No symbols found"))
    });
    let asked = h
        .window
        .update(cx, |wb, _, _| wb.outline_requests())
        .unwrap();
    run(&h, cx, "workbench.action.focusActiveEditorGroup");
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_input("x");
    vcx.run_until_parked();
    cx.executor()
        .advance_clock(nv_shell::breadcrumbs::SYMBOLS_DEBOUNCE);
    fake::until(cx, "the re-request", |cx| {
        h.window
            .update(cx, |wb, _, _| wb.outline_requests())
            .unwrap()
            > asked
    });
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(250));
    cx.run_until_parked();
    assert!(
        message(&h, cx).is_some_and(|m| m.starts_with("No symbols found")),
        "{:?}",
        message(&h, cx)
    );
}

#[gpui::test]
fn no_editor_says_so(cx: &mut TestAppContext) {
    let h = fake::setup(cx, &[]);
    run(&h, cx, "outline.focus");
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.outline_message())
            .unwrap()
            .as_deref(),
        Some("The active editor cannot provide outline information.")
    );
}

#[gpui::test]
fn the_rows_are_built_once_per_document_version(cx: &mut TestAppContext) {
    let h = open_outline(cx);
    let builds = h.window.update(cx, |wb, _, _| wb.outline_builds()).unwrap();
    let requests = h
        .window
        .update(cx, |wb, _, _| wb.outline_requests())
        .unwrap();
    for _ in 0..5 {
        h.window
            .update(cx, |wb, window, cx| {
                wb.outline_resync(cx);
                window.refresh()
            })
            .unwrap();
        cx.run_until_parked();
    }
    assert_eq!(
        h.window.update(cx, |wb, _, _| wb.outline_builds()).unwrap(),
        builds
    );
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.outline_requests())
            .unwrap(),
        requests
    );
    run(&h, cx, "workbench.action.focusActiveEditorGroup");
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_input("fn only\n");
    vcx.run_until_parked();
    // The pause after the typing asks the server again.
    cx.executor()
        .advance_clock(nv_shell::breadcrumbs::SYMBOLS_DEBOUNCE);
    fake::until(cx, "the new symbols", |cx| {
        names(&h, cx).contains(&d(0, "only"))
    });
    assert!(h.window.update(cx, |wb, _, _| wb.outline_builds()).unwrap() > builds);
}

#[gpui::test]
fn collapse_all_and_expand_all_follow_the_context_key(cx: &mut TestAppContext) {
    let h = open_outline(cx);
    assert!(!h.context_true(cx, "outlineAllCollapsed"));
    run(&h, cx, "outline.collapse");
    assert_eq!(names(&h, cx), [d(0, "Alpha"), d(0, "gamma")]);
    assert!(h.context_true(cx, "outlineAllCollapsed"));
    run(&h, cx, "outline.expand");
    assert_eq!(names(&h, cx).len(), 3);
    assert!(!h.context_true(cx, "outlineAllCollapsed"));
}

#[gpui::test]
fn sort_and_the_toggles_are_state_and_keys(cx: &mut TestAppContext) {
    let h = open_outline(cx);
    assert!(!h.context_true(cx, "outlineFollowsCursor"));
    assert!(h.context_true(cx, "outlineFiltersOnType"));
    run(&h, cx, "outline.followCursor");
    run(&h, cx, "outline.filterOnType");
    assert!(h.context_true(cx, "outlineFollowsCursor"));
    assert!(!h.context_true(cx, "outlineFiltersOnType"));
    run(&h, cx, "outline.sortByName");
    assert_eq!(
        h.context(cx).get("outlineSortMode"),
        Some(&nv_keymap::Value::Num(1.))
    );
    assert_eq!(names(&h, cx)[0], d(0, "Alpha"));
    run(&h, cx, "outline.sortByKind");
    assert_eq!(
        h.context(cx).get("outlineSortMode"),
        Some(&nv_keymap::Value::Num(2.))
    );
    run(&h, cx, "outline.sortByPosition");
    assert_eq!(
        h.context(cx).get("outlineSortMode"),
        Some(&nv_keymap::Value::Num(0.))
    );
}

#[gpui::test]
fn typing_filters_the_rows_and_escape_clears_it(cx: &mut TestAppContext) {
    let h = open_outline(cx);
    h.window
        .update(cx, |wb, window, cx| window.focus(&wb.outline_focus(), cx))
        .unwrap();
    cx.simulate_keystrokes(h.window.into(), "g a m");
    assert_eq!(names(&h, cx), [d(0, "gamma")]);
    cx.simulate_keystrokes(h.window.into(), "escape");
    assert_eq!(names(&h, cx).len(), 3);
}

fn selection(h: &Harness, cx: &mut TestAppContext) -> std::ops::Range<usize> {
    h.window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap();
            v.update(cx, |v, cx| {
                v.update_editor(cx, |e| e.selections().primary().range())
            })
        })
        .unwrap()
}

#[gpui::test]
fn a_click_moves_the_cursor_and_a_double_click_selects_the_symbol(cx: &mut TestAppContext) {
    let h = open_outline(cx);
    let start = TEXT.find("gamma").unwrap();
    // Row 2 is `gamma`, on the third line.
    h.assert_row_fills(
        cx,
        "outline-row-2",
        "outline-body",
        nv_shell::layout::LIST_ROW_INSET,
    );
    h.click(cx, "outline-label-2");
    assert_eq!(
        selection(&h, cx),
        0..0,
        "a single click waits to see a second"
    );
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    assert_eq!(
        selection(&h, cx),
        start..start,
        "the cursor goes to the name"
    );
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.outline_selected())
            .unwrap(),
        Some(vec![1])
    );
    // Double click on `Alpha`: the whole symbol.
    let at = h.bounds(cx, "outline-label-0").unwrap().center();
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    for n in [1, 2] {
        vcx.simulate_event(gpui::MouseDownEvent {
            position: at,
            modifiers: gpui::Modifiers::none(),
            button: gpui::MouseButton::Left,
            click_count: n,
            first_mouse: false,
        });
        vcx.simulate_event(gpui::MouseUpEvent {
            position: at,
            modifiers: gpui::Modifiers::none(),
            button: gpui::MouseButton::Left,
            click_count: n,
        });
    }
    vcx.run_until_parked();
    let sel = selection(&h, cx);
    assert_eq!(sel.start, 0);
    assert!(
        sel.end > "struct Alpha".len(),
        "the range spans the children: {sel:?}"
    );
}

fn select_at(h: &Harness, cx: &mut TestAppContext, at: usize) {
    h.window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap();
            v.update(cx, |v, cx| {
                v.update_editor(cx, |e| e.select_and_reveal(at..at))
            });
        })
        .unwrap();
    cx.run_until_parked();
    h.window
        .update(cx, |wb, window, cx| {
            wb.outline_resync(cx);
            window.refresh()
        })
        .unwrap();
    cx.run_until_parked();
    // Frames: the list applies a requested scroll when it paints.
    let _ = h.bounds(cx, "outline-body");
    let _ = h.bounds(cx, "outline-body");
}

#[gpui::test]
fn follow_cursor_opens_collapsed_ancestors_and_keeps_a_visible_row_where_it_is(
    cx: &mut TestAppContext,
) {
    let h = open_outline(cx);
    run(&h, cx, "outline.collapse");
    assert_eq!(names(&h, cx), [d(0, "Alpha"), d(0, "gamma")]);
    run(&h, cx, "outline.followCursor");
    select_at(&h, cx, TEXT.find("beta").unwrap());
    // The method is revealed: its parent opens and the method itself is selected.
    assert_eq!(names(&h, cx), [d(0, "Alpha"), d(1, "beta"), d(0, "gamma")]);
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.outline_selected())
            .unwrap(),
        Some(vec![0, 0])
    );
    // Folding the parent again with the cursor inside it is not undone by a sync.
    run(&h, cx, "outline.collapse");
    assert_eq!(names(&h, cx), [d(0, "Alpha"), d(0, "gamma")]);
}

#[gpui::test]
fn follow_cursor_does_not_recentre_a_row_that_is_in_view(cx: &mut TestAppContext) {
    let h = fake::setup(cx, &[]);
    let text: String = (0..80).map(|n| format!("fn f{n:02}\n")).collect();
    let a = h.file("a.rs", &text);
    h.open(cx, &a);
    fake::ready(&h, cx);
    run(&h, cx, "outline.focus");
    fake::until(cx, "server symbols", |cx| {
        h.window
            .update(cx, |wb, _, _| wb.outline_source() == Some(Source::Server))
            .unwrap()
    });
    cx.run_until_parked();
    run(&h, cx, "outline.followCursor");
    select_at(&h, cx, text.find("f03").unwrap());
    cx.run_until_parked();
    let top = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.outline_scroll_top())
            .unwrap()
    };
    assert_eq!(top(&h, cx), 0, "row 3 is in view");
    select_at(&h, cx, text.find("f07").unwrap());
    cx.run_until_parked();
    assert_eq!(top(&h, cx), 0, "row 7 is in view too: no centring");
    select_at(&h, cx, text.find("f70").unwrap());
    assert!(top(&h, cx) > 0, "row 70 is out of view: it scrolls");
}

#[gpui::test]
fn follow_cursor_selects_the_row_around_the_cursor(cx: &mut TestAppContext) {
    let h = open_outline(cx);
    run(&h, cx, "outline.followCursor");
    let at = TEXT.find("beta").unwrap();
    h.window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap();
            v.update(cx, |v, cx| {
                v.update_editor(cx, |e| e.select_and_reveal(at..at))
            });
        })
        .unwrap();
    cx.run_until_parked();
    h.window
        .update(cx, |wb, _, cx| wb.outline_resync(cx))
        .unwrap();
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.outline_selected())
            .unwrap(),
        Some(vec![0, 0])
    );
}

#[gpui::test]
fn only_the_last_ten_documents_keep_their_tree_state(cx: &mut TestAppContext) {
    let h = open_outline(cx);
    for n in 0..13 {
        let f = h.file(&format!("f{n}.rs"), TEXT);
        h.open(cx, &f);
        run(&h, cx, "outline.focus");
    }
    let kept = h
        .window
        .update(cx, |wb, _, _| wb.outline_remembered_docs())
        .unwrap();
    assert!(kept <= 10, "{kept} trees kept");
    assert!(kept > 1);
}

#[gpui::test]
fn a_document_remembers_what_was_folded_when_it_is_shown_again(cx: &mut TestAppContext) {
    let h = open_outline(cx);
    run(&h, cx, "outline.collapse");
    assert_eq!(names(&h, cx).len(), 2);
    let b = h.file("b.rs", TEXT);
    h.open(cx, &b);
    run(&h, cx, "outline.focus");
    fake::until(cx, "the other document's rows", |cx| {
        names(&h, cx).len() == 3
    });
    let a = h.dir.join("a.rs");
    h.open(cx, &a);
    fake::until(cx, "folded rows again", |cx| names(&h, cx).len() == 2);
}

/// B-3: a single click whose reveal finds the app busy still moves the cursor, a frame later.
#[gpui::test]
fn a_single_click_whose_reveal_finds_the_app_busy_still_moves_the_cursor(cx: &mut TestAppContext) {
    let h = open_outline(cx);
    let start = TEXT.find("gamma").unwrap();
    h.click(cx, "outline-label-2");
    crate::busy_app::elapse_while_busy(&h, cx, std::time::Duration::from_millis(200));
    crate::busy_app::next_frame(cx);
    assert_eq!(selection(&h, cx), start..start);
}

#[gpui::test]
fn the_outline_of_a_big_file_shows_once_its_first_parse_is_done(cx: &mut TestAppContext) {
    // Over the size that parses in place: it opens without a tree, and no edit follows.
    let h = fake::setup(cx, &["--no-document-symbol-provider"]);
    let body = "    let x = [1, 2, 3 + 4 * (5 - 6)];\n".repeat(50_000);
    let text = format!("fn big() {{\n{body}}}\n");
    assert!((nv_syntax::SYNC_PARSE_MAX_BYTES..nv_syntax::MAX_PARSE_BYTES).contains(&text.len()));
    let small = h.file("small.rs", "");
    h.open(cx, &small);
    fake::ready(&h, cx);
    run(&h, cx, "outline.focus");
    let a = h.file("a.rs", &text);
    h.open(cx, &a);
    frame(&h, cx);
    fake::until(cx, "the outline of the parsed file", |cx| {
        cx.executor()
            .advance_clock(nv_editor_view::SYNTAX_POLL_INTERVAL);
        cx.run_until_parked();
        !h.window
            .update(cx, |wb, _, _| wb.outline_rows().is_empty())
            .unwrap()
    });
}

#[gpui::test]
fn the_outline_follows_an_edit_with_breadcrumbs_off(cx: &mut TestAppContext) {
    let h = fake::setup(cx, &["--no-document-symbol-provider"]);
    let a = h.file("a.rs", "fn one() {}\n");
    h.open(cx, &a);
    fake::ready(&h, cx);
    run(&h, cx, "outline.focus");
    h.window
        .update(cx, |wb, window, cx| {
            wb.settings
                .set_user(Some(r#"{"breadcrumbs.enabled": false}"#))
                .unwrap();
            wb.apply_settings(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(h.bounds(cx, "breadcrumbs").is_none(), "breadcrumbs are off");
    run(&h, cx, "workbench.action.focusActiveEditorGroup");
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_input("fn two() {} ");
    vcx.run_until_parked();
    cx.executor()
        .advance_clock(nv_shell::breadcrumbs::SYMBOLS_DEBOUNCE);
    cx.run_until_parked();
    assert_eq!(names(&h, cx), [d(0, "two"), d(0, "one")]);
}

/// A reloaded file gets a new editor: its first outline is not taken for the last one's first.
#[gpui::test]
fn the_outline_follows_a_file_reloaded_from_disk(cx: &mut TestAppContext) {
    let h = fake::setup(cx, &["--no-document-symbol-provider"]);
    let a = h.file("a.rs", "fn one() {}\n");
    h.open(cx, &a);
    fake::ready(&h, cx);
    run(&h, cx, "outline.focus");
    assert_eq!(names(&h, cx), [d(0, "one")]);
    h.file("a.rs", "fn another() {}\nfn more() {}\n");
    h.window
        .update(cx, |wb, window, cx| {
            wb.check_documents_on_disk(None, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    frame(&h, cx);
    assert_eq!(names(&h, cx), [d(0, "another"), d(0, "more")]);
}
