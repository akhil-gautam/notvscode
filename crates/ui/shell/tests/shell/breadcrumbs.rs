//! Breadcrumbs: the path relative to the folder, the file, then the symbols around the
//! cursor, following the cursor (an edit's outline after a pause); the last one stays in
//! view in a narrow editor; each opens VS Code's breadcrumb picker, whose tree moves by
//! typing, finds with ⌥⌘F, and previews the symbols it moves to.
#![allow(clippy::single_range_in_vec_init)] // expected highlight lists
use crate::support;

use gpui::{Bounds, Focusable, TestAppContext, point, px, size};
use nv_shell::{
    breadcrumb_picker::{
        FindState, NodeId, PickerIcon, PickerTree, SymbolTree, picker_frame, picker_row_style,
        picker_shadow,
    },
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
    assert_eq!(f.tree_height(3, false), 66.);
    assert_eq!(f.tree_height(100, false), 300. - 16., "the arrow's room");
    assert_eq!(f.tree_height(3, true), 96., "the find widget's 30px");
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
    let find = FindState::default();
    let names = |t: &PickerTree| -> Vec<(usize, String)> {
        t.view(&find)
            .rows
            .into_iter()
            .map(|r| (r.depth, r.label))
            .collect()
    };
    let selected = |t: &PickerTree| -> Option<NodeId> {
        t.view(&find)
            .rows
            .into_iter()
            .find(|r| r.selected)
            .map(|r| r.id)
    };
    let at = |p: &[usize]| Some(NodeId::Symbol(p.to_vec()));
    let mut t = PickerTree::Symbols(SymbolTree::new(symbols.clone(), vec![0, 0]));
    let s = |d, n: &str| (d, n.to_string());
    assert_eq!(names(&t), [s(0, "a"), s(1, "inner"), s(0, "after")]);
    assert_eq!(selected(&t), at(&[0, 0]));
    t.navigate("down", &find);
    assert_eq!(selected(&t), at(&[1]));
    t.navigate("down", &find);
    assert_eq!(selected(&t), at(&[1]), "stops at the end");
    t.navigate("home", &find);
    t.navigate("left", &find);
    assert_eq!(names(&t), [s(0, "a"), s(0, "after")], "collapsed");
    t.navigate("right", &find);
    assert_eq!(names(&t).len(), 3, "expanded");
    t.navigate("right", &find);
    assert_eq!(selected(&t), at(&[0, 0]), "into the first child");
    t.navigate("left", &find);
    assert_eq!(selected(&t), at(&[0]), "back to the parent");
    let top = PickerTree::Symbols(SymbolTree::new(symbols, vec![1]));
    assert_eq!(
        names(&top),
        [s(0, "a"), s(0, "after")],
        "collapsed by default"
    );
}

#[test]
fn the_find_pattern_highlights_or_filters_and_focus_skips_non_matches() {
    // VS Code's tree find: fuzzy by default, collapsed nodes searched too; with Filter on
    // a parent of a match stays; while finding, the keys move between matches.
    use nv_syntax::{LanguageRegistry, SyntaxState, document_symbols};
    let text = "mod a {\n    fn inner() {}\n    fn other() {}\n}\nfn after() {}\nfn zed() {}\n";
    let language = LanguageRegistry::builtin().by_id("rust").unwrap();
    let mut state = SyntaxState::new(language, &nv_text::Rope::from_str(text));
    let mut t = PickerTree::Symbols(SymbolTree::new(document_symbols(&mut state), vec![0]));
    let mut find = FindState {
        pattern: "er".into(),
        ..FindState::default()
    };
    let view = t.view(&find);
    let rows: Vec<(String, bool, Vec<std::ops::Range<usize>>)> = view
        .rows
        .iter()
        .map(|r| (r.label.clone(), r.matched, r.highlights.clone()))
        .collect();
    assert_eq!(
        rows,
        [
            ("a".into(), false, vec![]),
            ("after".into(), true, vec![3..5]),
            ("zed".into(), false, vec![]),
        ]
    );
    assert_eq!((view.total, view.matched), (5, 3), "inner and other too");
    t.navigate("end", &find);
    assert_eq!(t.view(&find).selected(), Some(1), "the last match");
    t.navigate("up", &find);
    assert_eq!(t.view(&find).selected(), Some(1), "no match above");
    find.filter = true;
    let labels: Vec<String> = t.view(&find).rows.into_iter().map(|r| r.label).collect();
    assert_eq!(labels, ["a", "after"], "a holds matches");
    find.contiguous = true;
    find.pattern = "ft".into();
    assert_eq!(t.view(&find).matched, 1);
    find.pattern = "fe".into();
    assert!(t.view(&find).no_matches(), "not a substring");
    find.contiguous = false;
    assert_eq!(t.view(&find).matched, 1, "fuzzily: af(t)er");
}

#[test]
fn typing_moves_to_the_next_row_that_starts_with_the_chars() {
    // `TypeNavigationController`: a prefix, or one contiguous fuzzy run of two or more.
    use nv_syntax::{LanguageRegistry, SyntaxState, document_symbols};
    let text = "fn alpha() {}\nfn beta() {}\nfn abc() {}\nfn gamma_ab() {}\n";
    let language = LanguageRegistry::builtin().by_id("rust").unwrap();
    let mut state = SyntaxState::new(language, &nv_text::Rope::from_str(text));
    let mut t = PickerTree::Symbols(SymbolTree::new(document_symbols(&mut state), vec![0]));
    let find = FindState::default();
    let sel = |t: &PickerTree| t.view(&find).selected();
    t.type_navigate("a", true, &find);
    assert_eq!(sel(&t), Some(2), "the next one, not the selected alpha");
    t.type_navigate("ab", false, &find);
    assert_eq!(sel(&t), Some(2), "still typing: from the selected row");
    t.type_navigate("a", true, &find);
    assert_eq!(sel(&t), Some(0), "wraps");
    t.type_navigate("ma", true, &find);
    assert_eq!(sel(&t), Some(3), "a run inside gamma_ab");
    t.type_navigate("q", true, &find);
    assert_eq!(sel(&t), Some(3), "no match: it stays");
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

fn picker<R>(
    h: &Harness,
    cx: &mut TestAppContext,
    f: impl FnOnce(&nv_shell::breadcrumb_picker::BreadcrumbPicker) -> R,
) -> R {
    h.window
        .update(cx, |wb, _, _| {
            f(wb.breadcrumb_picker.as_ref().expect("open"))
        })
        .unwrap()
}

fn keys(h: &Harness, cx: &mut TestAppContext, k: &str) {
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_keystrokes(k);
    vcx.run_until_parked();
}

#[gpui::test]
fn typing_in_the_picker_moves_to_a_matching_row(cx: &mut TestAppContext) {
    // `workbench.list.typeNavigationMode: automatic`: the chars typed within 800ms make
    // one word.
    let h = setup(cx);
    workspace(&h, cx);
    h.click(cx, "breadcrumb-0-1");
    let selected = |h: &Harness, cx: &mut TestAppContext| {
        picker(h, cx, |p| {
            p.rows().into_iter().find(|r| r.selected).map(|r| r.label)
        })
    };
    assert_eq!(selected(&h, cx).as_deref(), Some("main.rs"));
    keys(&h, cx, "l");
    assert_eq!(selected(&h, cx).as_deref(), Some("lib.rs"));
    keys(&h, cx, "i");
    assert_eq!(selected(&h, cx).as_deref(), Some("lib.rs"), "the word li");
    cx.executor()
        .advance_clock(nv_shell::breadcrumb_picker::TYPE_NAVIGATION_TIMEOUT);
    cx.run_until_parked();
    keys(&h, cx, "u");
    assert_eq!(selected(&h, cx).as_deref(), Some("util"), "a new word");
    keys(&h, cx, "shift-m");
    assert_eq!(
        selected(&h, cx).as_deref(),
        Some("util"),
        "no row starts with um"
    );
    assert!(picker_rows(&h, cx).is_some(), "still open");
}

#[gpui::test]
fn the_find_widget_highlights_filters_and_closes_before_the_picker(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    h.click(cx, "breadcrumb-0-1");
    let tree = h.bounds(cx, "breadcrumb-picker-tree").unwrap();
    assert!(h.bounds(cx, "breadcrumb-picker-find").is_none());
    keys(&h, cx, "alt-cmd-f");
    // `.monaco-tree-type-filter` at the tree's top right, 10px in; the tree 30px taller.
    let find = h
        .bounds(cx, "breadcrumb-picker-find")
        .expect("list.find opens it");
    let grown = h.bounds(cx, "breadcrumb-picker-tree").unwrap();
    assert_eq!(grown.size.height, tree.size.height + px(30.));
    assert_eq!(find.right(), grown.right() - px(1. + 10.));
    assert_eq!(find.top(), grown.top() + px(1. + 2.));
    assert_eq!(find.size.height, px(1. + 3. + 23. + 3. + 1.));
    assert!(find.size.width <= px(208.));
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_input("li");
    vcx.run_until_parked();
    let (pattern, rows) = picker(&h, cx, |p| {
        let rows: Vec<_> = p
            .rows()
            .into_iter()
            .map(|r| (r.label, r.selected, r.highlights))
            .collect();
        (p.find().pattern.clone(), rows)
    });
    assert_eq!(pattern, "li");
    assert_eq!(
        rows,
        [
            ("util".to_string(), false, vec![]),
            ("lib.rs".to_string(), true, vec![0..2]),
            ("main.rs".to_string(), false, vec![]),
        ],
        "highlighted, and the first match from the selection is selected"
    );
    vcx.simulate_input("x");
    vcx.run_until_parked();
    assert!(picker(&h, cx, |p| p.view().no_matches()));
    keys(&h, cx, "backspace");
    h.click(cx, "breadcrumb-picker-find-filter");
    let labels = |h: &Harness, cx: &mut TestAppContext| {
        picker_rows(h, cx)
            .unwrap()
            .into_iter()
            .map(|r| r.1)
            .collect::<Vec<_>>()
    };
    assert_eq!(labels(&h, cx), ["lib.rs"], "Filter hides the rest");
    // Escape closes the find widget first; the pattern is gone, the tree has the focus.
    keys(&h, cx, "escape");
    assert!(h.bounds(cx, "breadcrumb-picker-find").is_none());
    assert_eq!(labels(&h, cx).len(), 3);
    let focused = h
        .window
        .update(cx, |wb, window, _| wb.picker_focus.is_focused(window))
        .unwrap();
    assert!(focused);
    // It opens again with its last pattern.
    keys(&h, cx, "f3");
    assert_eq!(picker(&h, cx, |p| p.find().pattern.clone()), "li");
    assert_eq!(labels(&h, cx), ["lib.rs"]);
    keys(&h, cx, "enter");
    keys(&h, cx, "enter");
    let path = h
        .window
        .update(cx, |wb, _, _| wb.active_document().unwrap().path.clone())
        .unwrap();
    assert!(
        picker_rows(&h, cx).is_none(),
        "Enter in the input, then on the row"
    );
    assert!(path.unwrap().ends_with("src/lib.rs"));
}

#[gpui::test]
fn moving_in_a_symbol_picker_previews_the_symbol_and_cancel_scrolls_back(cx: &mut TestAppContext) {
    // VS Code's outline `preview`: reveal in the centre if out of view, highlight the
    // lines; `restoreViewState` when the picker hides without a pick.
    let h = setup(cx);
    let ws = h.dir.join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    let gap = "\n".repeat(200);
    let text = format!("fn first() {{}}\n{gap}fn second() {{\n    let x = 1;\n}}\n");
    std::fs::write(ws.join("long.rs"), &text).unwrap();
    let dir = ws.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
    h.open(cx, &ws.join("long.rs"));
    move_to(&h, cx, 3);
    let state = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                let v = wb.active_view().unwrap().read(cx);
                (v.editor().scroll_row(), v.range_highlight())
            })
            .unwrap()
    };
    let (top, none) = state(&h, cx);
    assert_eq!((top, none), (0.0, None));
    h.click(cx, "breadcrumb-0-1");
    let first = 0..text.find('\n').unwrap();
    assert_eq!(
        state(&h, cx),
        (0.0, Some(first)),
        "the picked symbol previewed"
    );
    keys(&h, cx, "down");
    let second = text.find("fn second").unwrap()..text.len() - 1;
    let (row, highlight) = state(&h, cx);
    assert_eq!(highlight, Some(second.clone()));
    assert!(row > 150.0, "revealed: {row}");
    keys(&h, cx, "escape");
    assert_eq!(
        state(&h, cx),
        (0.0, None),
        "nothing picked: back where it was"
    );
    h.click(cx, "breadcrumb-0-1");
    keys(&h, cx, "down");
    keys(&h, cx, "enter");
    let (row, highlight) = state(&h, cx);
    assert!(
        row > 150.0 && highlight.is_none(),
        "picked: {row} {highlight:?}"
    );
}

#[gpui::test]
fn a_symbol_row_shows_its_detail_after_the_name(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = h.dir.join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(ws.join("p.json"), "{\n  \"name\": \"nv\",\n  \"n\": 1\n}\n").unwrap();
    let dir = ws.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
    h.open(cx, &ws.join("p.json"));
    move_to(&h, cx, 6);
    h.click(cx, "breadcrumb-0-1");
    let details = picker(&h, cx, |p| {
        p.rows()
            .into_iter()
            .map(|r| (r.label, r.detail))
            .collect::<Vec<_>>()
    });
    assert_eq!(
        details,
        [
            ("name".to_string(), Some("nv".to_string())),
            ("n".to_string(), Some("1".to_string()))
        ]
    );
    let name = h.bounds(cx, "breadcrumb-picker-label-0").unwrap();
    let row = h.bounds(cx, "breadcrumb-picker-row-0").unwrap();
    assert!(
        name.right() < row.right() - px(10.),
        "the detail follows: {name:?}"
    );
}

#[gpui::test]
fn the_picker_closes_when_the_focus_leaves_it_not_when_its_find_input_takes_it(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    workspace(&h, cx);
    h.click(cx, "breadcrumb-0-1");
    keys(&h, cx, "alt-cmd-f");
    assert!(h.bounds(cx, "breadcrumb-picker-find").is_some());
    keys(&h, cx, "down");
    keys(&h, cx, "alt-cmd-f");
    assert!(
        picker_rows(&h, cx).is_some(),
        "between the tree and its input"
    );
    h.window
        .update(cx, |wb, window, cx| wb.focus_active_editor(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(picker_rows(&h, cx).is_none());
}

#[gpui::test]
fn the_picker_stays_open_while_its_find_inputs_menu_is_up(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    h.click(cx, "breadcrumb-0-1");
    keys(&h, cx, "alt-cmd-f");
    let at = h
        .bounds(cx, "breadcrumb-picker-find-input")
        .unwrap()
        .center();
    {
        let vcx = &mut gpui::VisualTestContext::from_window(h.any, cx);
        vcx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
        vcx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
        vcx.run_until_parked();
    }
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.context_menu_open())
            .unwrap(),
        "the input menu opened"
    );
    assert!(
        picker_rows(&h, cx).is_some(),
        "the menu took the focus, the picker stays"
    );
    // Escape closes the menu and gives the focus back to the input: still open.
    keys(&h, cx, "escape");
    assert!(
        !h.window
            .update(cx, |wb, _, _| wb.context_menu_open())
            .unwrap()
    );
    assert!(
        picker_rows(&h, cx).is_some(),
        "the focus is back in the picker"
    );
    // With the menu gone the guard is off: the focus leaving closes the picker.
    h.window
        .update(cx, |wb, window, cx| wb.focus_active_editor(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(picker_rows(&h, cx).is_none());
}

/// A shortcut under the find input's menu that moves the focus away closes the picker as a
/// normal focus-out would (it was held back while the menu had the focus).
#[gpui::test]
fn a_focus_moving_shortcut_under_the_find_inputs_menu_closes_the_picker(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    h.click(cx, "breadcrumb-0-1");
    keys(&h, cx, "alt-cmd-f");
    let at = h
        .bounds(cx, "breadcrumb-picker-find-input")
        .unwrap()
        .center();
    {
        let vcx = &mut gpui::VisualTestContext::from_window(h.any, cx);
        vcx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
        vcx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
        vcx.run_until_parked();
    }
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.context_menu_open())
            .unwrap()
    );
    keys(&h, cx, "cmd-1"); // Focus the first editor group
    assert!(
        !h.window
            .update(cx, |wb, _, _| wb.context_menu_open())
            .unwrap()
    );
    assert!(picker_rows(&h, cx).is_none(), "the picker closed");
    assert!(
        h.window
            .update(cx, |wb, window, cx| {
                wb.active_view()
                    .is_some_and(|v| v.focus_handle(cx).is_focused(window))
            })
            .unwrap(),
        "the shortcut put the focus on the editor"
    );
}

#[test]
fn the_picker_draws_its_focused_row_as_the_list_focus_not_a_selection() {
    let rgba = |c: Option<nv_theme::Rgba>| c.map(nv_shell::theme_ext::hsla_of);
    let dark = nv_theme::Theme::dark_2026();
    let fg = rgba(dark.color("foreground")).unwrap();
    // The picker only sets the tree's focus (`setFocus`), so its row is `.focused`:
    // `list.focusBackground`, `list.focusForeground` and `list.focusOutline` while the
    // tree has the focus.
    let s = picker_row_style(&dark, true, true);
    assert_eq!(
        Some(s.background),
        rgba(dark.color("list.focusBackground")).map(Some)
    );
    // Dark Modern leaves `list.focusBackground` unset: the row is only outlined.
    let modern = nv_theme::Theme::dark_modern();
    assert!(modern.color("list.activeSelectionBackground").is_some());
    assert_eq!(picker_row_style(&modern, true, true).background, None);
    assert_eq!(Some(s.foreground), rgba(dark.color("list.focusForeground")));
    assert_eq!(s.outline, rgba(dark.color("list.focusOutline")));
    assert_eq!(
        Some(s.highlight),
        rgba(dark.color("list.focusHighlightForeground"))
    );
    assert_eq!(s.detail_opacity, 1.);
    // Its find input has the focus: `list.inactiveFocusBackground` (unset), no outline.
    let s = picker_row_style(&dark, true, false);
    assert_eq!((s.background, s.foreground, s.outline), (None, fg, None));
    assert_eq!(
        Some(s.highlight),
        rgba(dark.color("list.highlightForeground"))
    );
    assert_eq!(s.detail_opacity, 1.);
    // Other rows: `.label-description{opacity:.7}`, `.vs ...{opacity:.95}`.
    let s = picker_row_style(&dark, false, true);
    assert_eq!(
        (s.background, s.outline, s.detail_opacity),
        (None, None, 0.7)
    );
    let light = nv_theme::Theme::light_2026();
    assert_eq!(picker_row_style(&light, false, true).detail_opacity, 0.95);
    // `var(--vscode-shadow-lg)`: `0 0 12px rgba(0, 0, 0, .14)`.
    let shadow = picker_shadow();
    assert_eq!(
        (
            shadow.offset,
            shadow.blur_radius,
            shadow.spread_radius,
            shadow.color.a
        ),
        (point(px(0.), px(0.)), px(12.), px(0.), 0.14)
    );
}

#[gpui::test]
fn the_picker_rows_span_the_tree(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    h.click(cx, "breadcrumb-0-1");
    let tree = h.bounds(cx, "breadcrumb-picker-tree").unwrap();
    let row = h.bounds(cx, "breadcrumb-picker-row-0").unwrap();
    // Only pane bodies inset their rows (`.modern-ui .monaco-pane-view .pane-body
    // .monaco-list-row{left:4px;right:4px}`): the picker's span its 1px border.
    assert_eq!(
        (row.left(), row.right()),
        (tree.left() + px(1.), tree.right() - px(1.))
    );
}

#[test]
fn picker_matches_are_recoloured_not_bold() {
    // `.monaco-list .monaco-list-row .monaco-highlighted-label .highlight{color:...}`; the
    // only bold rule is `.highlighting-tree`'s, which the picker's trees never carry.
    let dark = nv_theme::Theme::dark_2026();
    for (focused, tree_focused) in [(true, true), (true, false), (false, true)] {
        let s = picker_row_style(&dark, focused, tree_focused);
        let hl = s.highlight_style();
        assert_eq!((hl.color, hl.font_weight), (Some(s.highlight), None));
    }
}

#[gpui::test]
fn the_tree_container_is_content_box_and_the_find_widget_up_to_208(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    h.click(cx, "breadcrumb-0-1");
    keys(&h, cx, "alt-cmd-f");
    let picker = h.bounds(cx, "breadcrumb-picker").unwrap();
    let tree = h.bounds(cx, "breadcrumb-picker-tree").unwrap();
    // `_treeContainer.style.width = width` with a 1px border: 2px wider than the picker.
    assert_eq!(tree.size.width, picker.size.width + px(2.));
    // `.monaco-tree-type-filter{max-width:200px;padding:3px;border:1px}`, content-box.
    let find = h.bounds(cx, "breadcrumb-picker-find").unwrap();
    assert_eq!(find.size.width, px(208.));
}

#[gpui::test]
fn the_find_toggles_sit_2px_into_the_input(cx: &mut TestAppContext) {
    // `.monaco-tree-type-filter-input .monaco-findInput>.controls{top:2px}`, `right:2px`.
    let h = setup(cx);
    workspace(&h, cx);
    h.click(cx, "breadcrumb-0-1");
    keys(&h, cx, "alt-cmd-f");
    let input = h.bounds(cx, "breadcrumb-picker-find-input").unwrap();
    let filter = h.bounds(cx, "breadcrumb-picker-find-filter").unwrap();
    let fuzzy = h.bounds(cx, "breadcrumb-picker-find-fuzzy").unwrap();
    assert_eq!(filter.top(), input.top() + px(2.));
    assert_eq!(fuzzy.top(), input.top() + px(2.));
    assert_eq!(fuzzy.right(), input.right() - px(2.));
    assert_eq!(fuzzy.left(), filter.right() + px(2.));
}

#[gpui::test]
fn the_find_strip_scrolls_with_the_rows(cx: &mut TestAppContext) {
    // `AbstractFindController.open` sets the tree's `paddingTop` to 30: room at the top of
    // its rows, scrolled away with them.
    let h = setup(cx);
    let ws = h.dir.join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    for i in 0..30 {
        std::fs::write(ws.join(format!("f{i:02}.txt")), "").unwrap();
    }
    let dir = ws.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
    h.open(cx, &ws.join("f00.txt"));
    h.click(cx, "breadcrumb-0-0");
    keys(&h, cx, "alt-cmd-f");
    let tree = h.bounds(cx, "breadcrumb-picker-tree").unwrap();
    let row = h.bounds(cx, "breadcrumb-picker-row-0").unwrap();
    assert_eq!(row.top(), tree.top() + px(1. + 2. + 30.));
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_event(gpui::ScrollWheelEvent {
        position: row.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-30.))),
        ..Default::default()
    });
    vcx.run_until_parked();
    let row = h
        .bounds(cx, "breadcrumb-picker-row-0")
        .expect("the first row scrolled into the strip, beside the find widget");
    assert_eq!(row.top(), tree.top() + px(1. + 2.));
}

#[gpui::test]
fn with_filter_on_a_hidden_focus_falls_back_to_the_first_row(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.click(cx, "breadcrumb-0-1");
    keys(&h, cx, "alt-cmd-f");
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_input("li");
    vcx.run_until_parked();
    // One match: the keys reach every row, so the focus leaves it for main.rs.
    keys(&h, cx, "down");
    keys(&h, cx, "down");
    let selected = |h: &Harness, cx: &mut TestAppContext| {
        picker_rows(h, cx)
            .unwrap()
            .into_iter()
            .filter(|r| r.2)
            .map(|r| r.1)
            .collect::<Vec<_>>()
    };
    assert_eq!(selected(&h, cx), ["main.rs"]);
    h.click(cx, "breadcrumb-picker-find-filter");
    assert_eq!(
        picker_rows(&h, cx).unwrap(),
        [(0, "lib.rs".to_string(), true)],
        "main.rs is hidden; the focus moves to the first row shown"
    );
    keys(&h, cx, "enter");
    let path = h
        .window
        .update(cx, |wb, _, _| wb.active_document().unwrap().path.clone())
        .unwrap();
    assert_eq!(path, Some(ws.join("src/lib.rs")));
}

#[gpui::test]
fn a_keystroke_computes_the_picker_view_once(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    h.click(cx, "breadcrumb-0-1");
    let before = picker(&h, cx, |p| p.view_builds());
    keys(&h, cx, "up");
    h.bounds(cx, "breadcrumb-picker");
    assert_eq!(picker(&h, cx, |p| p.view_builds()) - before, 1);
    let before = picker(&h, cx, |p| p.view_builds());
    h.bounds(cx, "breadcrumb-picker");
    assert_eq!(
        picker(&h, cx, |p| p.view_builds()),
        before,
        "a repaint reuses it"
    );
}

fn user_settings(cx: &mut TestAppContext, h: &Harness, json: &str) -> std::path::PathBuf {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, json).unwrap();
    let p = path.clone();
    cx.update(|cx| nv_shell::load_user_settings(cx, p));
    cx.run_until_parked();
    path
}

fn run_cmd(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |_, window, cx| {
            nv_shell::dispatch_command(id, &nv_command::Args::none(), window, cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn enabled_setting(h: &Harness, cx: &mut TestAppContext) -> Option<bool> {
    h.window
        .update(cx, |wb, _, _| {
            wb.settings
                .value("breadcrumbs.enabled")
                .and_then(|v| v.as_bool())
        })
        .unwrap()
}

#[gpui::test]
fn c11_toggle_controls_setting_bar_space_and_menu_check_marks(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, "{}\n");
    let p = h.file("a.rs", "fn main() {\n    let a = 1;\n}\n");
    h.open(cx, &p);

    let bar0 = h.bounds(cx, "breadcrumbs").expect("bar drawn by default");
    assert!(bar0.size.height.as_f32() > 0.0);
    let text0 = h.bounds(cx, "editor-text").expect("editor body drawn");
    cx.update(nv_shell::menus::refresh_dynamic);
    let entry0 = support::menus::find(cx, "View > Appearance", "Breadcrumbs");
    assert!(
        !entry0.disabled,
        "breadcrumbs.toggle registered and enabled"
    );
    assert!(entry0.checked, "checked by default");

    run_cmd(&h, cx, "breadcrumbs.toggle");
    assert_eq!(enabled_setting(&h, cx), Some(false), "toggled off");
    assert!(h.bounds(cx, "breadcrumbs").is_none(), "bar not drawn");
    let text1 = h.bounds(cx, "editor-text").expect("editor body drawn");
    let reclaimed = text1.size.height.as_f32() - text0.size.height.as_f32();
    assert!(
        reclaimed > 15.0 && (text1.origin.y.as_f32() - text0.origin.y.as_f32()).abs() > 15.0,
        "editor takes the bar's space: y {} -> {}, h {} -> {}",
        text0.origin.y.as_f32(),
        text1.origin.y.as_f32(),
        text0.size.height.as_f32(),
        text1.size.height.as_f32()
    );
    cx.update(nv_shell::menus::refresh_dynamic);
    assert!(
        !support::menus::find(cx, "View > Appearance", "Breadcrumbs").checked,
        "menu check follows breadcrumbs.enabled"
    );

    run_cmd(&h, cx, "breadcrumbs.toggle");
    assert_eq!(enabled_setting(&h, cx), Some(true));
    assert!(h.bounds(cx, "breadcrumbs").is_some(), "bar back");
    let text2 = h.bounds(cx, "editor-text").expect("editor body drawn");
    assert_eq!(text2, text0, "editor layout returns to the original");
    cx.update(nv_shell::menus::refresh_dynamic);
    assert!(support::menus::find(cx, "View > Appearance", "Breadcrumbs").checked);
}

#[gpui::test]
fn c11_hiding_while_bar_focused_returns_focus_to_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = user_settings(cx, &h, "{}\n");
    let p = h.file("a.rs", "fn main() {\n    let a = 1;\n}\n");
    h.open(cx, &p);

    h.click(cx, "breadcrumb-0-0");
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.breadcrumb_picker.is_some())
            .unwrap(),
        "picker opened from the bar"
    );
    assert!(
        h.window
            .update(cx, |wb, window, cx| wb
                .picker_focus
                .contains_focused(window, cx))
            .unwrap(),
        "focus is in the breadcrumb bar's picker"
    );

    run_cmd(&h, cx, "breadcrumbs.toggle");
    assert!(h.bounds(cx, "breadcrumbs").is_none());
    assert!(
        h.window
            .update(cx, |wb, window, cx| {
                let picker_gone = wb.breadcrumb_picker.is_none();
                let editor_focused = wb
                    .active_view()
                    .is_some_and(|v| v.focus_handle(cx).is_focused(window));
                picker_gone && editor_focused
            })
            .unwrap(),
        "hiding from the command gives focus back to the editor"
    );

    // Turning the setting off directly (not through the command) behaves the same.
    run_cmd(&h, cx, "breadcrumbs.toggle");
    assert!(h.bounds(cx, "breadcrumbs").is_some());
    h.click(cx, "breadcrumb-0-0");
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.breadcrumb_picker.is_some())
            .unwrap()
    );
    std::fs::write(&path, r#"{ "breadcrumbs.enabled": false }"#).unwrap();
    let p = path.clone();
    cx.update(|cx| nv_shell::load_user_settings(cx, p));
    cx.run_until_parked();
    assert!(
        h.bounds(cx, "breadcrumbs").is_none(),
        "setting hides the bar"
    );
    assert!(
        h.window
            .update(cx, |wb, window, cx| {
                wb.breadcrumb_picker.is_none()
                    && wb
                        .active_view()
                        .is_some_and(|v| v.focus_handle(cx).is_focused(window))
            })
            .unwrap(),
        "setting change while bar focused returns focus to editor"
    );
}

#[gpui::test]
fn c11_toggle_to_on_keybinding_and_when_clause(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, r#"{ "breadcrumbs.enabled": false }"#);
    let p = h.file("a.rs", "fn main() {\n    let a = 1;\n}\n");
    h.open(cx, &p);

    assert!(h.bounds(cx, "breadcrumbs").is_none(), "starts off");
    assert_eq!(
        h.context(cx).get("config.breadcrumbs.enabled"),
        Some(&nv_keymap::Value::Bool(false)),
        "config.breadcrumbs.enabled is in window context keys"
    );
    assert!(
        cx.update(|cx| {
            let reg = &cx.global::<nv_shell::Commands>().0;
            reg.contains("breadcrumbs.toggle") && reg.contains("breadcrumbs.toggleToOn")
        }),
        "both commands registered"
    );

    cx.simulate_keystrokes(h.any, "shift-cmd-.");
    cx.run_until_parked();
    assert_eq!(
        enabled_setting(&h, cx),
        Some(true),
        "shift-cmd-. turns it on"
    );
    assert!(
        h.bounds(cx, "breadcrumbs").is_some(),
        "bar drawn after toggleToOn"
    );
    assert_eq!(
        h.context(cx).get("config.breadcrumbs.enabled"),
        Some(&nv_keymap::Value::Bool(true))
    );

    // After VS Code's 50 ms, focus+select of the last crumb (its picker opens).
    let _ = h.bounds(cx, "breadcrumbs");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(50));
    cx.run_until_parked();
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.breadcrumb_picker.is_some())
            .unwrap(),
        "toggleToOn focuses and selects the last breadcrumb"
    );

    // With breadcrumbs enabled its `when` is false: pressing the key does not toggle it off.
    run_cmd(&h, cx, "editor.action.selectEditor");
    cx.simulate_keystrokes(h.any, "shift-cmd-.");
    cx.run_until_parked();
    assert_eq!(
        enabled_setting(&h, cx),
        Some(true),
        "when clause blocks it when on"
    );
}

#[gpui::test]
fn only_an_editor_of_a_file_has_breadcrumbs(cx: &mut TestAppContext) {
    // 1.143.0 hides them unless the file service has a provider for the editor's scheme
    // (`BreadcrumbsWidget.update`): not for `untitled:`, nor for the Welcome page.
    let h = setup(cx);
    workspace(&h, cx);
    assert!(h.bounds(cx, "breadcrumbs").is_some());
    h.window
        .update(cx, |wb, window, cx| wb.new_untitled(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(h.bounds(cx, "breadcrumbs").is_none(), "untitled");
}
