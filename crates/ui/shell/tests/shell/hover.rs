//! The hover over the fake server: resting the pointer on a word shows its problems and
//! the server's hover after `editor.hover.delay`; it is placed above the line when it fits;
//! it stays while the pointer is on the word or the hover and goes after
//! `editor.hover.hidingDelay` otherwise; keys and edits hide it; cmd+k cmd+i shows it at
//! the cursor.
use crate::support;

use gpui::{Modifiers, Pixels, Point, TestAppContext, VisualTestContext, point, px};
use nv_editor_view::WidgetPlacement;
use std::time::Duration;
use support::Harness;
use support::fake::{counts, ready, server_log, setup, until};

const HOVER: &str = "editor.contrib.resizableContentHoverWidget";

/// Draw a frame, so the editor has a layout to hit-test.
fn draw(h: &Harness, cx: &mut TestAppContext) {
    let _ = h.bounds(cx, "hover-widget");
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

fn mouse_to(h: &Harness, cx: &mut TestAppContext, at: Point<Pixels>) {
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_move(at, None, Modifiers::none());
    vcx.run_until_parked();
}

fn hover_at(h: &Harness, cx: &mut TestAppContext, offset: usize) {
    let at = point_of(h, cx, offset);
    mouse_to(h, cx, at);
}

fn text(h: &Harness, cx: &mut TestAppContext) -> Option<Vec<String>> {
    h.window
        .update(cx, |wb, _, cx| wb.hover_widget().map(|w| w.read(cx).text()))
        .unwrap()
}

fn placement(h: &Harness, cx: &mut TestAppContext) -> Option<WidgetPlacement> {
    draw(h, cx);
    draw(h, cx);
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view()
                .unwrap()
                .read(cx)
                .content_widget_placement(HOVER)
        })
        .unwrap()
}

fn wait(cx: &mut TestAppContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
}

fn shown(h: &Harness, cx: &mut TestAppContext) {
    until(cx, "the hover", |cx| text(h, cx).is_some());
}

#[gpui::test]
fn resting_on_a_word_shows_the_servers_hover_after_the_delay(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn apple() {}\napple();\n");
    h.open(cx, &p);
    ready(&h, cx);
    hover_at(&h, cx, 16);
    wait(cx, 299);
    assert_eq!(text(&h, cx), None, "not before editor.hover.delay");
    wait(cx, 1);
    shown(&h, cx);
    assert_eq!(
        text(&h, cx).unwrap(),
        vec!["fn apple() {}".to_string(), "Defined in a.rs".to_string()]
    );
    assert!(
        server_log(&h, cx)
            .iter()
            .any(|l| l.starts_with("textDocument/hover"))
    );
    // Moving within the word keeps it without asking again.
    hover_at(&h, cx, 18);
    wait(cx, 1000);
    assert!(text(&h, cx).is_some());
}

#[gpui::test]
fn problems_come_before_the_servers_hover(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn error() {}\nerror;\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "diagnostics", |cx| counts(&h, cx).total() == 2);
    hover_at(&h, cx, 16);
    wait(cx, 300);
    shown(&h, cx);
    assert_eq!(
        text(&h, cx).unwrap(),
        vec![
            "found error fake(error)".to_string(),
            "fn error() {}".to_string(),
            "Defined in a.rs".to_string()
        ]
    );
}

#[gpui::test]
fn it_goes_above_the_line_when_it_fits_and_below_when_not(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let mut text_ = String::from("fn apple() {}\n");
    for _ in 0..20 {
        text_.push_str("x\n");
    }
    text_.push_str("apple\n");
    let p = h.file("a.rs", &text_);
    h.open(cx, &p);
    ready(&h, cx);
    // The first line has no room above.
    hover_at(&h, cx, 4);
    wait(cx, 300);
    shown(&h, cx);
    let first = placement(&h, cx).expect("placed");
    assert!(!first.above);
    let line = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().read(cx).line_box(4).unwrap()
        })
        .unwrap();
    assert_eq!(first.top, line.bottom);
    // Further down it goes above, its bottom on the line's top.
    let last = text_.len() - "apple\n".len() + 1;
    hover_at(&h, cx, last);
    wait(cx, 300);
    until(cx, "the second hover", |cx| {
        placement(&h, cx).is_some_and(|p| p.above)
    });
    let p2 = placement(&h, cx).unwrap();
    let line = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().read(cx).line_box(last).unwrap()
        })
        .unwrap();
    assert!((p2.top + p2.height - line.top).abs() < 0.5);
    assert!(p2.width <= 750.0 && p2.height > 0.0);
}

#[gpui::test]
fn leaving_hides_after_the_hiding_delay_unless_the_pointer_reaches_it(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn apple() {}\n\n\n\n\n\n\n\n\napple;\n");
    h.open(cx, &p);
    ready(&h, cx);
    hover_at(&h, cx, 23);
    wait(cx, 300);
    shown(&h, cx);
    // Off the word, onto the hover within the hiding delay: it stays.
    let over = h.bounds(cx, "hover-widget").expect("drawn").center();
    let empty = point_of(&h, cx, 15);
    mouse_to(&h, cx, empty);
    wait(cx, 100);
    mouse_to(&h, cx, over);
    wait(cx, 1000);
    assert!(text(&h, cx).is_some(), "sticky");
    // Off it for good: gone after 300ms.
    mouse_to(&h, cx, empty);
    wait(cx, 299);
    assert!(text(&h, cx).is_some());
    wait(cx, 1);
    assert_eq!(text(&h, cx), None);
}

#[gpui::test]
fn keys_and_edits_hide_it_and_cmd_k_cmd_i_shows_it_at_the_cursor(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn apple() {}\napple;\n");
    h.open(cx, &p);
    ready(&h, cx);
    hover_at(&h, cx, 16);
    wait(cx, 300);
    shown(&h, cx);
    cx.simulate_keystrokes(h.any, "right");
    cx.run_until_parked();
    assert_eq!(text(&h, cx), None, "a key hides it");
    // At the cursor, in `apple`.
    cx.simulate_keystrokes(h.any, "right right right");
    h.window
        .update(cx, |wb, window, cx| {
            let v = wb.active_view().unwrap();
            v.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(4)))
                })
            });
            wb.show_hover(window, cx);
        })
        .unwrap();
    shown(&h, cx);
    assert_eq!(text(&h, cx).unwrap()[0], "fn apple() {}");
    cx.simulate_input(h.any, "x");
    cx.run_until_parked();
    assert_eq!(text(&h, cx), None, "typing hides it");
}

#[gpui::test]
fn hover_enabled_off_shows_nothing(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn apple() {}\napple;\n");
    h.open(cx, &p);
    ready(&h, cx);
    h.window
        .update(cx, |wb, _, _| {
            wb.settings
                .set_user(Some(r#"{ "editor.hover.enabled": "off" }"#))
                .unwrap()
        })
        .unwrap();
    hover_at(&h, cx, 16);
    wait(cx, 1000);
    assert_eq!(text(&h, cx), None);
    assert!(
        !server_log(&h, cx)
            .iter()
            .any(|l| l.starts_with("textDocument/hover"))
    );
}

#[test]
fn fenced_code_is_highlighted_by_its_language() {
    use nv_lsp::markdown::parse;
    use nv_shell::markdown_view::{MarkdownStyle, Node, build};
    let red = gpui::Hsla::red();
    let style = MarkdownStyle {
        ui_font: "UI".into(),
        code_font: "Mono".into(),
        font_size: 12.0,
        line_height: 18.0,
        foreground: gpui::Hsla::white(),
        link: gpui::Hsla::blue(),
        code_background: gpui::Hsla::black(),
        tokens: vec![
            nv_editor_view::TokenPaint {
                color: Some(red),
                bold: false,
                italic: false,
                underline: false,
            };
            nv_syntax::HIGHLIGHT_NAMES.len()
        ],
    };
    let languages = nv_syntax::LanguageRegistry::builtin();
    let colors = |md: &str| match &build(&parse(md), &style, &languages)[0] {
        Node::Code { text, runs } => {
            assert_eq!(runs.iter().map(|r| r.len).sum::<usize>(), text.len());
            runs.iter().map(|r| r.color).collect::<Vec<_>>()
        }
        other => panic!("not code: {other:?}"),
    };
    let rust = colors("```rust\nfn main() {}\n```");
    assert!(rust.contains(&red) && rust.contains(&gpui::Hsla::white()));
    assert_eq!(
        colors("```nope\nfn main() {}\n```"),
        vec![gpui::Hsla::white()]
    );
}

#[test]
fn command_links_follow_the_trust_of_the_text() {
    use nv_lsp::markdown::parse;
    use nv_shell::markdown_view::{LinkTrust, MarkdownStyle, Node, build, build_trusted};
    let style = MarkdownStyle {
        ui_font: "UI".into(),
        code_font: "Mono".into(),
        font_size: 12.0,
        line_height: 18.0,
        foreground: gpui::Hsla::white(),
        link: gpui::Hsla::blue(),
        code_background: gpui::Hsla::black(),
        tokens: Vec::new(),
    };
    let languages = nv_syntax::LanguageRegistry::builtin();
    let md = "[a](command:workbench.action.terminal.sendSequence?%7B%22text%22%3A%22x%22%7D) \
              [b](command:git.viewCommit?%5B%22abc%22%5D) [c](https://example.com)";
    let targets = |nodes: &[Node]| {
        nv_shell::markdown_view::links(nodes)
            .into_iter()
            .map(|(t, _)| t)
            .collect::<Vec<_>>()
    };
    // Untrusted text (an LSP hover, a documentation popup): only the web link is a link, and
    // no command target survives.
    let nodes = build(&parse(md), &style, &languages);
    assert_eq!(targets(&nodes), ["https://example.com"]);
    // The text of a link that is not live is still shown, as text.
    match &nodes[0] {
        Node::Text { text, .. } => assert!(text.starts_with("a b c"), "{text}"),
        other => panic!("not text: {other:?}"),
    }
    // A list of commands keeps the links; the click is what checks the id.
    let nodes = build_trusted(
        &parse(md),
        &style,
        &languages,
        LinkTrust::commands(&["git.viewCommit"]),
    );
    assert_eq!(targets(&nodes).len(), 3);
    // Full trust keeps them all.
    let nodes = build_trusted(&parse(md), &style, &languages, LinkTrust::All);
    assert_eq!(targets(&nodes).len(), 3);
}

#[gpui::test]
fn a_command_link_in_a_servers_hover_is_text_and_does_nothing(cx: &mut TestAppContext) {
    use nv_shell::markdown_view::LinkTrust;
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn linky() {}\nlinky();\n");
    h.open(cx, &p);
    ready(&h, cx);
    hover_at(&h, cx, 16);
    wait(cx, 300);
    shown(&h, cx);
    let rows = text(&h, cx).unwrap();
    assert_eq!(rows, vec!["go".to_string()], "the label is plain text");
    let links = h
        .window
        .update(cx, |wb, _, cx| wb.hover_widget().unwrap().read(cx).links())
        .unwrap();
    assert!(links.is_empty(), "no link to click: {links:?}");
    // Whatever reached the click handler under the hover's trust does nothing.
    let spy = "command:workbench.action.toggleSidebarVisibility";
    let visible = |h: &Harness, cx: &mut TestAppContext| {
        h.window.update(cx, |wb, _, _| wb.sidebar_visible).unwrap()
    };
    let click = |h: &Harness, cx: &mut TestAppContext, trust: &LinkTrust| {
        let mut vcx = VisualTestContext::from_window(h.any, cx);
        vcx.update(|window, cx| {
            nv_shell::markdown_view::click_link_for_test(spy, trust, window, cx)
        });
        vcx.run_until_parked();
    };
    let before = visible(&h, cx);
    click(&h, cx, &LinkTrust::None);
    assert_eq!(visible(&h, cx), before, "an untrusted command ran");
    assert!(
        !server_log(&h, cx)
            .iter()
            .any(|l| l.starts_with("workspace/executeCommand"))
    );
    // Control: the spy is a real command, and full trust runs it.
    click(&h, cx, &LinkTrust::All);
    assert_ne!(visible(&h, cx), before);
}

#[gpui::test]
fn the_empty_space_right_of_a_line_has_no_hover(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn apple() {}\napple\n");
    h.open(cx, &p);
    ready(&h, cx);
    // "apple" ends the second line (offsets 14..19).
    let end = point_of(&h, cx, 19);
    // Right at the end of the text still counts; 40px further out is the empty area.
    mouse_to(&h, cx, end);
    wait(cx, 300);
    shown(&h, cx);
    mouse_to(&h, cx, point(end.x + px(40.), end.y));
    wait(cx, 2000);
    assert_eq!(text(&h, cx), None, "the hover goes and does not come back");
    let before = server_log(&h, cx).len();
    mouse_to(&h, cx, point(end.x + px(60.), end.y));
    wait(cx, 2000);
    assert_eq!(text(&h, cx), None);
    assert_eq!(server_log(&h, cx).len(), before, "nothing was asked");
}

/// The pointer moving over the text and typing read the language's settings, built once
/// (final review B-5): not a rebuild of every typed key per pointer step or keystroke.
#[gpui::test]
fn pointer_steps_and_keystrokes_do_not_rebuild_the_settings(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let calls = "apple(); ".repeat(10);
    let p = h.file("a.rs", &format!("fn apple() {{}}\n{calls}\n"));
    h.open(cx, &p);
    ready(&h, cx);
    draw(&h, cx);
    let before = nv_settings::scoped_builds();
    for offset in 14..64 {
        hover_at(&h, cx, offset);
    }
    let steps = nv_settings::scoped_builds() - before;
    assert!(
        steps <= 1,
        "50 pointer steps built the settings {steps} times"
    );
    let before = nv_settings::scoped_builds();
    for _ in 0..10 {
        cx.simulate_input(h.any, "z");
        cx.run_until_parked();
    }
    let keys = nv_settings::scoped_builds() - before;
    assert!(keys <= 1, "10 keystrokes built the settings {keys} times");
}

#[gpui::test]
fn closing_a_document_drops_its_hover(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn apple() {}\napple();\n");
    h.open(cx, &p);
    ready(&h, cx);
    h.window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap();
            v.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(4)))
                })
            });
        })
        .unwrap();
    cx.run_until_parked();
    h.window
        .update(cx, |wb, window, cx| wb.show_hover(window, cx))
        .unwrap();
    shown(&h, cx);
    let id = h
        .window
        .update(cx, |wb, _, _| wb.active_document().unwrap().id)
        .unwrap();
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.hover_widget().is_some())
            .unwrap()
    );

    h.window
        .update(cx, |wb, _, _| wb.forget_document(id))
        .unwrap();
    cx.run_until_parked();
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.hover_widget().is_none())
            .unwrap(),
        "closed document's hover is dropped"
    );
}

#[gpui::test]
fn closing_one_split_drops_the_hovers_held_on_its_view(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn apple() {}\napple();\n");
    h.open(cx, &p);
    ready(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.run_until_parked();
    h.window
        .update(cx, |wb, window, cx| wb.focus_group(1, window, cx))
        .unwrap();
    h.window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap();
            v.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(4)))
                })
            });
        })
        .unwrap();
    cx.run_until_parked();
    let (group1_view, weak_view) = h
        .window
        .update(cx, |wb, _, _| {
            let v = wb.active_view().unwrap();
            (v.entity_id(), v.downgrade())
        })
        .unwrap();
    h.window
        .update(cx, |wb, window, cx| wb.show_hover(window, cx))
        .unwrap();
    shown(&h, cx);
    h.window
        .update(cx, |wb, _, _| {
            assert_eq!(wb.hovered_view_for_test(), Some(group1_view));
        })
        .unwrap();

    h.window
        .update(cx, |wb, window, cx| wb.close_group(1, window, cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(h.window.update(cx, |wb, _, _| wb.groups.len()).unwrap(), 1);
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.hover_widget().is_none())
            .unwrap(),
        "hover on a closed split's view is dropped"
    );
    assert!(
        weak_view.upgrade().is_none(),
        "hover no longer holds the view"
    );
}

fn close_active(h: &Harness, cx: &mut TestAppContext, id: u64) {
    h.window
        .update(cx, |_, window, cx| {
            nv_shell::globals::dispatch_command(
                "workbench.action.closeActiveEditor",
                &nv_shell::groups::target_args(0, id),
                window,
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn closing_during_the_hover_delay_releases_the_view_before_the_timer_fires(
    cx: &mut TestAppContext,
) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "alpha beta alpha\n");
    h.open(cx, &p);
    ready(&h, cx);
    hover_at(&h, cx, 0);
    let (id, weak) = h
        .window
        .update(cx, |wb, _, _| {
            let d = wb.active_document().unwrap();
            (d.id, d.primary_view().downgrade())
        })
        .unwrap();
    close_active(&h, cx, id);
    assert!(
        weak.upgrade().is_none(),
        "the hover delay task kept a closed EditorView alive"
    );
}

#[gpui::test]
fn closing_with_a_hover_request_in_flight_releases_the_view(cx: &mut TestAppContext) {
    let h = setup(cx, &["--never-answer", "textDocument/hover"]);
    let p = h.file("a.rs", "alpha beta alpha\n");
    h.open(cx, &p);
    ready(&h, cx);
    hover_at(&h, cx, 0);
    wait(cx, 300);
    until(cx, "the hover request", |cx| {
        server_log(&h, cx)
            .iter()
            .any(|l| l.contains("hover") && !l.contains("Provider"))
    });
    cx.run_until_parked();
    let (id, weak) = h
        .window
        .update(cx, |wb, _, _| {
            let d = wb.active_document().unwrap();
            (d.id, d.primary_view().downgrade())
        })
        .unwrap();
    close_active(&h, cx, id);
    assert!(
        weak.upgrade().is_none(),
        "the hover request task kept a closed EditorView alive"
    );
}
