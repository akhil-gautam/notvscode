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
    cx.simulate_keystrokes(h.any, "cmd-k cmd-i");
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
