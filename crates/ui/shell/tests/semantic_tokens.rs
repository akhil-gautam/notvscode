//! Semantic tokens over the fake server: a ready server colors the document, an edit asks
//! for a delta once typing pauses, and `editor.semanticHighlighting.enabled: false` turns
//! them off (and `true` back on).
mod support;

use gpui::TestAppContext;
use nv_editor_view::SemanticPaint;
use std::{ops::Range, time::Duration};
use support::Harness;
use support::fake::{ready, server_log, setup, until};

fn tokens(h: &Harness, cx: &mut TestAppContext) -> Vec<(Range<usize>, SemanticPaint)> {
    h.window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap().read(cx);
            v.editor()
                .semantic_tokens()
                .iter()
                .map(|t| (t.range.clone(), v.semantic_palette()[t.style as usize]))
                .collect()
        })
        .unwrap()
}

fn ranges(h: &Harness, cx: &mut TestAppContext) -> Vec<Range<usize>> {
    tokens(h, cx).into_iter().map(|(r, _)| r).collect()
}

fn requests(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    server_log(h, cx)
        .into_iter()
        .filter(|l| l.starts_with("textDocument/semanticTokens"))
        .collect()
}

fn user_settings(h: &Harness, cx: &mut TestAppContext, json: &str) {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, json).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
}

#[gpui::test]
fn a_ready_server_colors_the_document_by_the_theme(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn main() {}\nlet x = 1;\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the tokens", |cx| !tokens(&h, cx).is_empty());
    assert_eq!(ranges(&h, cx), [0..2, 3..7, 13..16, 17..18]);
    let theme = nv_theme::Theme::dark_2026();
    let function = theme.semantic_style("function", &["declaration"], "rust");
    let (_, paint) = tokens(&h, cx)[1];
    assert_eq!(
        paint.color,
        function.foreground.map(nv_editor_view::style::hsla)
    );
    assert!(paint.color.is_some());
    assert_eq!(requests(&h, cx), ["textDocument/semanticTokens/full null"]);
}

#[gpui::test]
fn an_edit_asks_for_a_delta_once_typing_pauses(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn main() {}\nlet x = 1;\n");
    h.open(cx, &p);
    ready(&h, cx);
    until(cx, "the tokens", |cx| !tokens(&h, cx).is_empty());
    // Typing in front moves the tokens at once, and asks nothing yet.
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    ed.apply_edits(&[nv_text::TextEdit {
                        range: 13..13,
                        new_text: "fn go() {}\n".into(),
                    }])
                    .unwrap()
                })
            });
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(ranges(&h, cx), [0..2, 3..7, 24..27, 28..29]);
    cx.executor().advance_clock(Duration::from_millis(299));
    cx.run_until_parked();
    assert_eq!(requests(&h, cx).len(), 1);
    cx.executor().advance_clock(Duration::from_millis(1));
    until(cx, "the new tokens", |cx| ranges(&h, cx).len() == 6);
    assert_eq!(ranges(&h, cx), [0..2, 3..7, 13..15, 16..18, 24..27, 28..29]);
    let log = requests(&h, cx);
    assert_eq!(log.len(), 2);
    assert!(
        log[1].starts_with("textDocument/semanticTokens/full/delta \""),
        "{log:?}"
    );
}

#[gpui::test]
fn the_setting_turns_them_off_and_on(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    user_settings(&h, cx, r#"{"editor.semanticHighlighting.enabled": false}"#);
    let p = h.file("a.rs", "fn main() {}\n");
    h.open(cx, &p);
    ready(&h, cx);
    cx.run_until_parked();
    assert!(tokens(&h, cx).is_empty());
    assert!(requests(&h, cx).is_empty());
    user_settings(&h, cx, r#"{"editor.semanticHighlighting.enabled": true}"#);
    until(cx, "the tokens", |cx| !tokens(&h, cx).is_empty());
    user_settings(&h, cx, r#"{"editor.semanticHighlighting.enabled": false}"#);
    assert!(tokens(&h, cx).is_empty());
}
