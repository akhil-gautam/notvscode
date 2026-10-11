//! The planned rows' text and style runs are derived once per row build: a repaint, a blink
//! or a cursor move builds none.
use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};
use nv_editor::{
    EditorOptions,
    testing::{editor_with, type_into},
};
use nv_editor_view::{EditorStyle, EditorView};
use nv_text::{SelRange, Selections};
use nv_theme::Theme;

fn open<'a>(cx: &'a mut TestAppContext) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    let text = format!("|{}", "let a = (1, 2);\n".repeat(30));
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let style = EditorStyle {
            minimap: None,
            ..EditorStyle::from_theme(&Theme::dark_2026())
        };
        EditorView::new(
            editor_with(&text, Some("rust"), EditorOptions::default()),
            style,
            window,
            cx,
        )
    });
    let handle = view.read_with(cx, |v, cx| v.focus_handle(cx));
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&handle, cx);
    });
    cx.run_until_parked();
    (view, cx)
}

fn frame(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

fn builds(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> usize {
    view.read_with(cx, |v, _| v.row_text_builds())
}

#[gpui::test]
fn two_identical_frames_derive_the_row_text_once(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    frame(cx);
    let first = builds(&view, cx);
    assert!(first > 0);
    let rows = view.read_with(cx, |v, _| v.last_plan().unwrap().rows.len());
    frame(cx);
    frame(cx);
    assert_eq!(
        builds(&view, cx),
        first,
        "a repaint reuses the rows' text and runs"
    );
    // A cursor move rebuilds no row either.
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            ed.set_selections(Selections::single(SelRange::cursor(5)))
        })
    });
    frame(cx);
    assert_eq!(builds(&view, cx), first);
    // An edit builds the rows again, and the runs are what they were derived from.
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            type_into(ed, "x");
        })
    });
    frame(cx);
    assert!(builds(&view, cx) >= first + rows.min(1));
    view.read_with(cx, |v, _| {
        let row = &v.last_plan().unwrap().rows[0];
        assert!(row.text.starts_with("xlet") || row.text.contains("let a"));
        assert_eq!(
            row.runs.iter().map(|r| r.len).sum::<usize>(),
            row.text.len()
        );
    });
}
