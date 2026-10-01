//! Breadcrumbs: the path relative to the folder, the file, then the symbols around the
//! cursor, following the cursor (an edit's outline after a pause); the last one stays in
//! view in a narrow editor; each opens VS Code's breadcrumb picker.
mod support;

use gpui::{Bounds, Focusable, TestAppContext, point, px, size};
use nv_shell::{
    breadcrumb_picker::{PickerIcon, SymbolTree, picker_frame},
    breadcrumbs::{Crumb, CrumbKind, SYMBOLS_DEBOUNCE, path_segments},
};
use nv_syntax::SymbolKind;
use std::path::Path;
use support::{Harness, setup};

fn crumbs(h: &Harness, cx: &mut TestAppContext) -> Vec<(String, CrumbKind)> {
    h.window
        .update(cx, |wb, _, _| wb.group_crumbs(0))
        .unwrap()
        .into_iter()
        .map(|Crumb { label, kind }| (label, kind))
        .collect()
}

fn move_to(h: &Harness, cx: &mut TestAppContext, offset: usize) {
    h.window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap();
            v.update(cx, |v, cx| {
                v.update_editor(cx, |e| e.select_and_reveal(offset..offset))
            });
        })
        .unwrap();
    cx.run_until_parked();
}

const RUST: &str = "mod a {\n    fn inner() {\n        let x = 1;\n    }\n}\nfn after() {}\n";

/// `ws/src/main.rs` (holding [`RUST`]) next to `lib.rs` and a `util` folder, opened in
/// the folder `ws`.
fn workspace(h: &Harness, cx: &mut TestAppContext) -> std::path::PathBuf {
    let ws = h.dir.join("ws");
    std::fs::create_dir_all(ws.join("src/util")).unwrap();
    std::fs::write(ws.join("src/main.rs"), RUST).unwrap();
    std::fs::write(ws.join("src/lib.rs"), "").unwrap();
    std::fs::write(ws.join("src/util/x.rs"), "").unwrap();
    let dir = ws.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
    h.open(cx, &ws.join("src/main.rs"));
    ws
}

/// The picker's rows: (depth, label, selected).
fn picker_rows(h: &Harness, cx: &mut TestAppContext) -> Option<Vec<(usize, String, bool)>> {
    h.window
        .update(cx, |wb, _, _| {
            wb.breadcrumb_picker.as_ref().map(|p| {
                p.rows()
                    .into_iter()
                    .map(|r| (r.depth, r.label, r.selected))
                    .collect()
            })
        })
        .unwrap()
}

#[test]
fn the_path_is_relative_to_the_folder_or_whole_outside_it() {
    let root = Path::new("/w/proj");
    assert_eq!(
        path_segments(Path::new("/w/proj/src/main.rs"), Some(root)),
        ["src", "main.rs"]
    );
    assert_eq!(
        path_segments(Path::new("/tmp/x/notes.md"), Some(root)),
        ["tmp", "x", "notes.md"]
    );
    assert_eq!(path_segments(Path::new("/a.txt"), None), ["a.txt"]);
}

#[gpui::test]
fn symbols_follow_the_cursor(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    let bar = h.bounds(cx, "breadcrumbs").expect("drawn");
    assert_eq!(bar.size.height, px(22.));
    let module = CrumbKind::Symbol(SymbolKind::Module);
    let function = CrumbKind::Symbol(SymbolKind::Function);
    let s = |l: &str| l.to_string();
    assert_eq!(
        crumbs(&h, cx),
        [
            (s("src"), CrumbKind::Folder),
            (s("main.rs"), CrumbKind::File),
            (s("a"), module.clone()),
        ]
    );
    for i in ["breadcrumb-0-0", "breadcrumb-0-1", "breadcrumb-0-2"] {
        h.bounds(cx, i).expect("each crumb is drawn");
    }
    // Left to right, the last one 8px from its end.
    let (a, b) = (
        h.bounds(cx, "breadcrumb-0-0").unwrap(),
        h.bounds(cx, "breadcrumb-0-1").unwrap(),
    );
    assert!(a.right() <= b.left());
    assert!(h.bounds(cx, "breadcrumb-0-3").is_none());
    move_to(&h, cx, RUST.find("let x").unwrap());
    assert_eq!(
        crumbs(&h, cx)[2..],
        [(s("a"), module), (s("inner"), function.clone())]
    );
    h.bounds(cx, "breadcrumb-0-3")
        .expect("the function inside the module");
    move_to(&h, cx, RUST.find("after").unwrap());
    assert_eq!(crumbs(&h, cx)[2..], [(s("after"), function)]);
    assert!(h.bounds(cx, "breadcrumb-0-3").is_none());
}

#[gpui::test]
fn an_edit_updates_the_symbols_after_a_pause(cx: &mut TestAppContext) {
    // VS Code builds the outline again 350ms after the text stops changing; until then the
    // breadcrumbs use the last one.
    let h = setup(cx);
    workspace(&h, cx);
    move_to(&h, cx, RUST.len());
    assert_eq!(crumbs(&h, cx).len(), 2, "no symbol at the end");
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_input("fn typed() {}");
    vcx.run_until_parked();
    move_to(&h, cx, RUST.len() + 4);
    assert_eq!(crumbs(&h, cx).len(), 2, "the old outline while typing");
    cx.executor().advance_clock(SYMBOLS_DEBOUNCE);
    cx.run_until_parked();
    assert_eq!(
        crumbs(&h, cx)[2..],
        [("typed".to_string(), CrumbKind::Symbol(SymbolKind::Function))]
    );
}

/// A deep file whose crumbs overflow a 700px window, its cursor in its function.
fn narrow_deep_file(h: &Harness, cx: &mut TestAppContext) {
    let ws = h.dir.join("ws");
    let deep = ws.join("first_folder/second_folder/third_folder/fourth_folder");
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(deep.join("a_long_file_name.rs"), "fn the_function() {}\n").unwrap();
    let dir = ws.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
    gpui::VisualTestContext::from_window(h.any, cx).simulate_resize(size(px(700.), px(600.)));
    h.open(cx, &deep.join("a_long_file_name.rs"));
    move_to(h, cx, 5);
}

#[gpui::test]
fn a_narrow_editor_keeps_the_last_crumb_in_view(cx: &mut TestAppContext) {
    // VS Code's breadcrumbs scroll to reveal their last item; the path is clipped first.
    let h = setup(cx);
    narrow_deep_file(&h, cx);
    let bar = h.bounds(cx, "breadcrumbs").unwrap();
    let first = h.bounds(cx, "breadcrumb-0-0").unwrap();
    let last = h.bounds(cx, "breadcrumb-0-5").expect("the function");
    assert!(last.right() <= bar.right() + px(0.5), "{last:?} in {bar:?}");
    assert!(last.left() >= bar.left());
    assert!(
        first.left() < bar.left(),
        "the path scrolled off: {first:?}"
    );
}

#[gpui::test]
fn the_crumbs_keep_a_user_scroll_until_they_change(cx: &mut TestAppContext) {
    // VS Code reveals the last item in `setItems`, not in `layout`: a scroll the user made
    // survives repaints and resizes, and new items reveal the last one again.
    let h = setup(cx);
    narrow_deep_file(&h, cx);
    // Between the function's braces: the same crumbs.
    move_to(&h, cx, 19);
    let bar = h.bounds(cx, "breadcrumbs").unwrap();
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_event(gpui::ScrollWheelEvent {
        position: bar.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(2000.), px(0.))),
        ..Default::default()
    });
    vcx.run_until_parked();
    let start = |h: &Harness, cx: &mut TestAppContext| {
        h.bounds(cx, "breadcrumb-0-0").unwrap().left() - h.bounds(cx, "breadcrumbs").unwrap().left()
    };
    let scrolled = start(&h, cx);
    assert!(scrolled >= px(0.), "scrolled to the start: {scrolled:?}");
    gpui::VisualTestContext::from_window(h.any, cx).simulate_resize(size(px(720.), px(600.)));
    assert_eq!(start(&h, cx), scrolled, "a resize keeps it");
    // Same crumbs: an edit inside the function.
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_input(" ");
    vcx.run_until_parked();
    cx.executor().advance_clock(SYMBOLS_DEBOUNCE);
    cx.run_until_parked();
    assert_eq!(crumbs(&h, cx).len(), 6);
    assert_eq!(start(&h, cx), scrolled, "a repaint keeps it");
    // Other crumbs: the end of the file is outside the function.
    move_to(&h, cx, 23);
    assert_eq!(crumbs(&h, cx).len(), 5);
    assert!(start(&h, cx) < px(0.), "the last crumb is revealed again");
}

#[test]
fn the_picker_sits_under_the_item_like_vs_code() {
    let window = size(px(1200.), px(800.));
    let item = Bounds::new(point(px(300.), px(80.)), size(px(60.), px(22.)));
    let f = picker_frame(item, Some(320.), window);
    // width = max(240, (1200 - 8) / 4.17); 8px under the item; at most 300px tall.
    assert_eq!(f.width, (1192. / 4.17f32).max(240.));
    assert_eq!((f.x, f.y, f.max_height), (300., 110., 300.));
    assert_eq!(f.arrow_offset, 20., "the arrow points at the click");
    assert_eq!(f.tree_height(3), 66.);
    assert_eq!(f.tree_height(100), 300. - 16., "the arrow's room");
    // From the keyboard the arrow is 30% into the item.
    assert_eq!(picker_frame(item, None, window).arrow_offset, 18.);
    // Near the right edge it moves left to fit, and the arrow follows the click.
    let right = Bounds::new(point(px(1100.), px(80.)), size(px(80.), px(22.)));
    let f = picker_frame(right, Some(1150.), window);
    assert!((f.x + f.width - 1192.).abs() < 1e-3);
    assert_eq!(f.arrow_offset, 1150. - f.x);
    // Near the bottom it is shorter.
    let low = Bounds::new(point(px(300.), px(700.)), size(px(60.), px(22.)));
    assert_eq!(
        picker_frame(low, None, window).max_height,
        800. - 730. - 30.
    );
}

#[test]
fn the_symbol_tree_opens_on_the_picked_symbol() {
    use nv_syntax::{LanguageRegistry, SyntaxState, document_symbols};
    let language = LanguageRegistry::builtin().by_id("rust").unwrap();
    let mut state = SyntaxState::new(language, &nv_text::Rope::from_str(RUST));
    let symbols = document_symbols(&mut state);
    let names = |t: &SymbolTree| -> Vec<(usize, String)> {
        t.rows().into_iter().map(|r| (r.depth, r.name)).collect()
    };
    let mut t = SymbolTree::new(symbols.clone(), vec![0, 0]);
    let s = |d, n: &str| (d, n.to_string());
    assert_eq!(names(&t), [s(0, "a"), s(1, "inner"), s(0, "after")]);
    assert_eq!(t.selected(), Some(&[0, 0][..]));
    t.key_down();
    assert_eq!(t.selected(), Some(&[1][..]));
    t.key_down();
    assert_eq!(t.selected(), Some(&[1][..]), "stops at the end");
    t.key_home();
    t.key_left();
    assert_eq!(names(&t), [s(0, "a"), s(0, "after")], "collapsed");
    t.key_right();
    assert_eq!(names(&t).len(), 3, "expanded");
    t.key_right();
    assert_eq!(t.selected(), Some(&[0, 0][..]), "into the first child");
    t.key_left();
    assert_eq!(t.selected(), Some(&[0][..]), "back to the parent");
    let top = SymbolTree::new(symbols, vec![1]);
    assert_eq!(
        names(&top),
        [s(0, "a"), s(0, "after")],
        "collapsed by default"
    );
}

#[gpui::test]
fn a_file_crumb_lists_its_folder_and_opens_a_sibling(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.click(cx, "breadcrumb-0-1");
    let s = |d, n: &str, sel| (d, n.to_string(), sel);
    // Folders first, then files by name; the file is selected.
    assert_eq!(
        picker_rows(&h, cx).expect("open"),
        [
            s(0, "util", false),
            s(0, "lib.rs", false),
            s(0, "main.rs", true)
        ]
    );
    let item = h.bounds(cx, "breadcrumb-0-1").unwrap();
    let tree = h.bounds(cx, "breadcrumb-picker-tree").expect("drawn");
    assert_eq!(tree.top(), item.bottom() + px(8.), "under the arrow");
    assert_eq!(tree.left(), item.left());
    let row = h.bounds(cx, "breadcrumb-picker-row-1").unwrap();
    assert_eq!(row.size.height, px(22.));
    let icons = h
        .window
        .update(cx, |wb, _, _| {
            wb.breadcrumb_picker.as_ref().unwrap().rows()[..2]
                .iter()
                .map(|r| r.icon.clone())
                .collect::<Vec<_>>()
        })
        .unwrap();
    assert_eq!(
        icons,
        [PickerIcon::Folder, PickerIcon::File(ws.join("src/lib.rs"))]
    );
    // A click on its crumb again closes it.
    h.click(cx, "breadcrumb-0-1");
    assert!(picker_rows(&h, cx).is_none());
    h.click(cx, "breadcrumb-0-1");
    assert!(picker_rows(&h, cx).is_some());
    h.click(cx, "breadcrumb-picker-row-1");
    assert!(picker_rows(&h, cx).is_none(), "a pick closes it");
    let (path, focused) = h
        .window
        .update(cx, |wb, window, cx| {
            let d = wb.active_document().unwrap();
            let v = wb.active_view().unwrap();
            (d.path.clone(), v.focus_handle(cx).is_focused(window))
        })
        .unwrap();
    assert_eq!(path, Some(ws.join("src/lib.rs")));
    assert!(focused, "the editor has the focus");
    // The folder crumb lists the open folder's top level.
    h.click(cx, "breadcrumb-0-0");
    assert_eq!(picker_rows(&h, cx).unwrap(), [s(0, "src", true)]);
    // Keys: expand the folder, go down into it, Escape closes.
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_keystrokes("right");
    vcx.run_until_parked();
    vcx.simulate_keystrokes("down");
    vcx.run_until_parked();
    assert_eq!(
        picker_rows(&h, cx).unwrap()[..2],
        [s(0, "src", false), s(1, "util", true)]
    );
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(picker_rows(&h, cx).is_none());
    // A press outside closes it too.
    h.click(cx, "breadcrumb-0-0");
    assert!(picker_rows(&h, cx).is_some());
    h.click(cx, "breadcrumbs");
    assert!(picker_rows(&h, cx).is_none());
}

#[gpui::test]
fn a_symbol_crumb_reveals_the_picked_symbol(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    move_to(&h, cx, RUST.find("let x").unwrap());
    h.click(cx, "breadcrumb-0-3");
    let s = |d, n: &str, sel| (d, n.to_string(), sel);
    assert_eq!(
        picker_rows(&h, cx).expect("open"),
        [s(0, "a", false), s(1, "inner", true), s(0, "after", false)]
    );
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_keystrokes("down");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(picker_rows(&h, cx).is_none());
    let head = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_view()
                .unwrap()
                .read(cx)
                .editor()
                .selections()
                .primary()
                .head
        })
        .unwrap();
    assert_eq!(head, RUST.find("after").unwrap(), "at the symbol's name");
    // The module crumb opens on the module, collapsed.
    h.click(cx, "breadcrumb-0-2");
    assert_eq!(
        picker_rows(&h, cx).unwrap(),
        [s(0, "a", false), s(0, "after", true)]
    );
}

#[gpui::test]
fn a_press_on_the_open_crumb_dragged_away_does_not_swallow_the_next_click(cx: &mut TestAppContext) {
    // The press on its own crumb closes the picker and its click is ignored once; a press
    // released elsewhere has no click, so the next click opens the picker as usual.
    let h = setup(cx);
    workspace(&h, cx);
    h.click(cx, "breadcrumb-0-1");
    assert!(picker_rows(&h, cx).is_some());
    let crumb = h.bounds(cx, "breadcrumb-0-1").unwrap().center();
    let away = h.bounds(cx, "breadcrumbs").unwrap().center() + point(px(0.), px(200.));
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_down(crumb, gpui::MouseButton::Left, gpui::Modifiers::none());
    vcx.run_until_parked();
    assert!(picker_rows(&h, cx).is_none(), "the press closes it");
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_up(away, gpui::MouseButton::Left, gpui::Modifiers::none());
    vcx.run_until_parked();
    h.click(cx, "breadcrumb-0-1");
    assert!(picker_rows(&h, cx).is_some(), "the next click opens it");
    // A press on the open crumb released on it only closes it.
    h.click(cx, "breadcrumb-0-1");
    assert!(picker_rows(&h, cx).is_none());
}

#[gpui::test]
fn during_the_pause_the_picker_selects_the_clicked_crumbs_symbol(cx: &mut TestAppContext) {
    // Until the outline is built again the crumbs show the last one; the picker lists that
    // outline (VS Code's breadcrumbs and picker share the outline model) and selects the
    // clicked crumb's symbol, not whatever the new text has at the cursor.
    let h = setup(cx);
    workspace(&h, cx);
    move_to(&h, cx, RUST.find("let x").unwrap());
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_input("}fn z(){");
    vcx.run_until_parked();
    let s = |l: &str| l.to_string();
    let function = CrumbKind::Symbol(SymbolKind::Function);
    assert_eq!(
        crumbs(&h, cx)[3],
        (s("inner"), function),
        "the last outline"
    );
    h.click(cx, "breadcrumb-0-3");
    let rows = picker_rows(&h, cx).expect("open");
    let selected: Vec<_> = rows.iter().filter(|r| r.2).map(|r| r.1.clone()).collect();
    assert_eq!(selected, ["inner"], "{rows:?}");
}
