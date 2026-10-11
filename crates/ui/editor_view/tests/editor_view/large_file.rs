//! A large file in the view: the notice event and the display features that stay off.
use gpui::{AppContext, Entity, Focusable, TestAppContext, VisualTestContext};
use nv_editor::{Editor, EditorOptions};
use nv_editor_view::{EditorEvent, EditorStyle, EditorView};
use nv_syntax::LanguageRegistry;
use nv_text::Buffer;
use nv_theme::Theme;
use std::{cell::Cell, rc::Rc};

fn big_text() -> String {
    format!("fn a() {{\n    x;\n}}\n{}", "aaaa\n".repeat(300_000))
}

fn editor_of(text: &str, optimizations: bool) -> Editor {
    Editor::new(
        Buffer::new(text),
        LanguageRegistry::builtin().by_id("rust"),
        EditorOptions {
            large_file_optimizations: optimizations,
            ..EditorOptions::default()
        },
    )
}

fn open(cx: &mut TestAppContext, editor: Editor) -> (Entity<EditorView>, &mut VisualTestContext) {
    let (view, cx) = cx.add_window_view(move |window, cx| {
        EditorView::new(
            editor,
            EditorStyle::from_theme(&Theme::dark_2026()),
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

fn count_notices(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> Rc<Cell<u32>> {
    let seen = Rc::new(Cell::new(0));
    let counter = seen.clone();
    let sub = cx.update(|_, cx| {
        cx.subscribe(view, move |_, ev: &EditorEvent, _| {
            if *ev == EditorEvent::LargeFileNotice {
                counter.set(counter.get() + 1);
            }
        })
    });
    std::mem::forget(sub);
    seen
}

#[gpui::test]
fn a_large_editor_emits_the_notice_once_when_it_is_attached(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, editor_of("fn a() {}\n", true));
    let seen = count_notices(&view, cx);
    let small = editor_of("fn b() {}\n", true);
    view.update(cx, |v, cx| v.set_editor(small, cx));
    // Built with the setting off, a big text is not large either.
    let off = editor_of(&big_text(), false);
    view.update(cx, |v, cx| v.set_editor(off, cx));
    cx.run_until_parked();
    assert_eq!(seen.get(), 0);
    let large = editor_of(&big_text(), true);
    view.update(cx, |v, cx| v.set_editor(large, cx));
    cx.run_until_parked();
    assert_eq!(seen.get(), 1);
    // Another model, then a large one again: it fires on every model change.
    let large = editor_of(&big_text(), true);
    view.update(cx, |v, cx| v.set_editor(editor_of("x\n", true), cx));
    view.update(cx, |v, cx| v.set_editor(large, cx));
    assert_eq!(seen.get(), 2);
}

#[gpui::test]
fn a_view_created_on_a_large_editor_tells_its_late_subscriber(cx: &mut TestAppContext) {
    let (_root, cx) = open(cx, editor_of("x\n", true));
    let editor = editor_of(&big_text(), true);
    let seen = Rc::new(Cell::new(0));
    let counter = seen.clone();
    // Created and subscribed to in one update, as the shell does.
    let (view, sub) = cx.update(|window, cx| {
        let view = cx.new(|cx| {
            EditorView::new(
                editor,
                EditorStyle::from_theme(&Theme::dark_2026()),
                window,
                cx,
            )
        });
        let sub = cx.subscribe(&view, move |_, ev: &EditorEvent, _| {
            if *ev == EditorEvent::LargeFileNotice {
                counter.set(counter.get() + 1);
            }
        });
        (view, sub)
    });
    assert_eq!(seen.get(), 0);
    cx.run_until_parked();
    assert_eq!(seen.get(), 1);
    drop((view, sub));
}

fn frame(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

#[gpui::test]
fn a_large_editor_paints_no_fold_chevrons_wrapped_rows_or_sticky_lines(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, editor_of(&big_text(), true));
    frame(cx);
    // At the top the small Rust head has a region the chevron would sit on.
    let (folds, rows) = view.read_with(cx, |v, _| {
        let plan = v.last_plan().expect("a frame was painted");
        (plan.fold_marks.len(), plan.rows.len())
    });
    assert_eq!(folds, 0);
    assert!(rows > 0);
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| ed.set_scroll_row(200_000.0));
    });
    frame(cx);
    let (sticky, total, buffer_rows) = view.read_with(cx, |v, _| {
        let plan = v.last_plan().expect("a frame was painted");
        (
            plan.sticky.is_some(),
            v.editor().display_row_count(),
            v.editor().line_count(),
        )
    });
    assert!(!sticky);
    assert_eq!(total, buffer_rows);
}

#[gpui::test]
fn the_same_text_with_the_setting_off_paints_the_fold_chevron(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, editor_of(&big_text(), false));
    frame(cx);
    let folds = view.read_with(cx, |v, _| v.last_plan().map_or(0, |p| p.fold_marks.len()));
    assert!(folds > 0);
}
