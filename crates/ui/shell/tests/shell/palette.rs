//! The command palette: quick access with `>` (VS Code's `CommandsQuickAccessProvider`).
// Highlight ranges are compared as lists; a one-range list is not a range.
#![allow(clippy::single_range_in_vec_init)]
use gpui::{AnyWindowHandle, Focusable, TestAppContext, WindowHandle};
use nv_shell::Workbench;

fn in_quick_open(cx: &mut TestAppContext, window: WindowHandle<Workbench>) -> bool {
    window
        .update(cx, |wb, _, cx| wb.context(cx).is_true("inQuickOpen"))
        .unwrap()
}

/// (row labels, active row, keybinding of the active row, list scroll offset in points)
type PaletteState = (Vec<String>, Option<usize>, Option<String>, usize);

fn palette_state(cx: &mut TestAppContext, window: WindowHandle<Workbench>) -> Option<PaletteState> {
    window
        .update(cx, |wb, _, cx| {
            wb.quick.as_ref().map(|q| {
                let p = q.picker.read(cx);
                let active = p.active();
                (
                    p.items().iter().map(|i| i.label.clone()).collect(),
                    active,
                    active.and_then(|a| p.items()[a].keybinding.clone()),
                    -f32::from(p.scroll_handle().0.borrow().base_handle.offset().y) as usize,
                )
            })
        })
        .unwrap()
}

fn query(cx: &mut TestAppContext, window: WindowHandle<Workbench>) -> String {
    window
        .update(cx, |wb, _, cx| {
            wb.quick.as_ref().unwrap().picker.read(cx).query(cx)
        })
        .unwrap()
}

#[gpui::test]
fn palette_opens_with_the_command_prefix_filters_and_runs(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    let window = cx.add_window(Workbench::new);
    let any: AnyWindowHandle = window.into();

    cx.simulate_keystrokes(any, "cmd-shift-p");
    assert!(in_quick_open(cx, window));
    assert_eq!(query(cx, window), ">");

    cx.simulate_input(any, "toggle panel vis");
    let (labels, ..) = palette_state(cx, window).unwrap();
    assert_eq!(labels, ["View: Toggle Panel Visibility"]);

    cx.simulate_keystrokes(any, "enter");
    assert!(!in_quick_open(cx, window));
    assert!(window.update(cx, |wb, _, _| wb.quick.is_none()).unwrap());
    assert!(window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
}

#[gpui::test]
fn f1_also_opens_and_escape_closes(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    let window = cx.add_window(Workbench::new);
    let any: AnyWindowHandle = window.into();
    cx.simulate_keystrokes(any, "f1");
    assert!(in_quick_open(cx, window));
    cx.simulate_keystrokes(any, "escape");
    assert!(!in_quick_open(cx, window));
}

#[gpui::test]
fn no_matches_shows_the_message_row_and_enter_is_a_noop(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    let window = cx.add_window(Workbench::new);
    let any: AnyWindowHandle = window.into();
    cx.simulate_keystrokes(any, "cmd-shift-p");
    cx.simulate_input(any, "zzzzqqqq");
    assert_eq!(
        palette_state(cx, window).unwrap().0,
        ["No matching commands"]
    );
    cx.simulate_keystrokes(any, "enter");
    assert!(
        in_quick_open(cx, window),
        "enter with no matches keeps the palette open"
    );
    cx.simulate_keystrokes(any, "down up");
    cx.simulate_keystrokes(any, "escape");
    assert!(!in_quick_open(cx, window));
}

#[gpui::test]
fn unicode_query_does_not_panic(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    let window = cx.add_window(Workbench::new);
    let any: AnyWindowHandle = window.into();
    cx.simulate_keystrokes(any, "cmd-shift-p");
    cx.simulate_input(any, "日本語🎉");
    assert!(in_quick_open(cx, window));
}

#[gpui::test]
fn arrow_keys_move_selection_and_wrap(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    let window = cx.add_window(Workbench::new);
    let any: AnyWindowHandle = window.into();
    cx.simulate_keystrokes(any, "cmd-shift-p");
    let rows = palette_state(cx, window).unwrap().0.len();
    assert_eq!(palette_state(cx, window).unwrap().1, Some(0));
    cx.simulate_keystrokes(any, "down");
    assert_eq!(palette_state(cx, window).unwrap().1, Some(1));
    cx.simulate_keystrokes(any, "up up");
    assert_eq!(palette_state(cx, window).unwrap().1, Some(rows - 1));
}

use crate::support;

#[gpui::test]
fn clicking_a_row_runs_its_command(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    cx.simulate_input(h.any, "toggle panel vis");
    h.click(cx, "palette-row-0");
    assert!(!in_quick_open(cx, h.window));
    assert!(h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
}

#[gpui::test]
fn moving_focus_out_of_the_palette_closes_it(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let p = h.file("a.txt", "a");
    h.open(cx, &p);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    assert!(in_quick_open(cx, h.window));
    h.window
        .update(cx, |wb, window, cx| {
            let handle = wb.active_view().unwrap().read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!in_quick_open(cx, h.window));
    assert!(h.window.update(cx, |wb, _, _| wb.quick.is_none()).unwrap());
}

#[gpui::test]
fn plumbing_commands_are_hidden_and_keybindings_use_glyphs(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    // VS Code gives Close Quick Open and Accept Selected Quick Open Item no palette entry
    // (its Select Next / Select Previous are listed, uncategorised).
    cx.simulate_input(h.any, "Close Quick Open");
    assert_eq!(
        palette_state(cx, h.window).unwrap().0,
        ["No matching commands"]
    );
    cx.simulate_keystrokes(h.any, "escape");
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    cx.simulate_input(h.any, "Show All Commands");
    let (labels, _, keybinding, _) = palette_state(cx, h.window).unwrap();
    assert_eq!(labels, ["Show All Commands"]);
    assert_eq!(keybinding.as_deref(), Some("⇧⌘P"));
}

#[gpui::test]
fn key_caps_show_the_binding_whose_when_holds(cx: &mut TestAppContext) {
    // VS Code `lookupKeybinding`: Close Window shows ⇧⌘W while an editor is open (its cmd+w
    // needs `!editorIsOpen`), ⌘W when none is.
    let h = support::setup(cx);
    let caps = |cx: &mut TestAppContext| {
        cx.simulate_keystrokes(h.any, "cmd-shift-p");
        cx.simulate_input(h.any, "Close Window");
        let caps = palette_state(cx, h.window).unwrap().2;
        cx.simulate_keystrokes(h.any, "escape");
        caps
    };
    assert_eq!(caps(cx).as_deref(), Some("⌘W"));
    let p = h.file("a.txt", "a");
    h.open(cx, &p);
    assert_eq!(caps(cx).as_deref(), Some("⇧⌘W"));
}

#[gpui::test]
fn a_new_query_scrolls_back_to_the_top(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    for _ in 0..30 {
        cx.simulate_keystrokes(h.any, "down");
    }
    h.bounds(cx, "title-bar"); // draw a frame so the list applies its scroll
    assert!(palette_state(cx, h.window).unwrap().3 > 0, "scrolled down");
    cx.simulate_input(h.any, "e");
    h.bounds(cx, "title-bar");
    assert_eq!(palette_state(cx, h.window).unwrap().3, 0);
}

#[gpui::test]
fn commonly_used_commands_come_first_then_recently_used(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    let separators = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                let p = wb.quick.as_ref().unwrap().picker.read(cx);
                p.items()
                    .iter()
                    .filter_map(|i| Some((i.separator.clone()?, i.label.clone())))
                    .collect::<Vec<_>>()
            })
            .unwrap()
    };
    let first = separators(cx);
    assert_eq!(first[0].0, "commonly used");
    // The commonly used commands are sorted by label, like VS Code's.
    assert_eq!(first[0].1, "File: Open File...");
    assert_eq!(first[1].0, "other commands");
    cx.simulate_input(h.any, "toggle panel vis");
    cx.simulate_keystrokes(h.any, "enter");
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    let second = separators(cx);
    assert_eq!(
        second[0],
        (
            "recently used".to_string(),
            "View: Toggle Panel Visibility".to_string()
        )
    );
    assert_eq!(second[1].0, "commonly used");
}

#[gpui::test]
fn deleting_the_prefix_switches_to_files(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    cx.simulate_keystrokes(h.any, "backspace");
    assert_eq!(query(cx, h.window), "");
    assert_eq!(
        palette_state(cx, h.window).unwrap().0,
        ["No matching results"]
    );
}

#[gpui::test]
fn typing_the_prefix_again_goes_back_to_the_commands(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    cx.simulate_input(h.any, " toggle panel vis ");
    assert_eq!(
        palette_state(cx, h.window).unwrap().0,
        ["View: Toggle Panel Visibility"]
    );
    cx.simulate_keystrokes(h.any, "cmd-a backspace");
    assert_eq!(query(cx, h.window), "");
    cx.simulate_input(h.any, ">");
    assert!(palette_state(cx, h.window).unwrap().0.len() > 10);
}

#[gpui::test]
fn go_to_file_opens_quick_open_without_a_prefix(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-p");
    assert!(in_quick_open(cx, h.window));
    assert_eq!(query(cx, h.window), "");
}

#[gpui::test]
fn group_labels_sit_in_the_row_and_rows_touch(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    cx.simulate_input(h.any, "toggle panel vis");
    cx.simulate_keystrokes(h.any, "enter");
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    let group = h.bounds(cx, "palette-row-0-group").unwrap();
    let (row0, row1) = (
        h.bounds(cx, "palette-row-0").unwrap(),
        h.bounds(cx, "palette-row-1").unwrap(),
    );
    assert!(group.right() <= row0.right() && group.left() > row0.left());
    // The first row has no line above its group; later groups do, inside the row.
    assert_eq!(row1.top(), row0.bottom());
}

#[gpui::test]
fn matches_are_highlighted_and_keybindings_drawn_as_caps(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    // "Show All Commands" (no category in VS Code); "show all" alone now also finds the
    // Show All Editors commands.
    cx.simulate_input(h.any, "show all comm");
    let (label, highlights) = h
        .window
        .update(cx, |wb, _, cx| {
            let first = &wb.quick.as_ref().unwrap().picker.read(cx).items()[0];
            (first.label.clone(), first.label_highlights.clone())
        })
        .unwrap();
    assert_eq!(label, "Show All Commands");
    assert_eq!(highlights, vec![0..13; 1]);
    // ⇧ ⌘ P: three 18pt caps.
    let keys = h.bounds(cx, "palette-row-0-keys").unwrap();
    assert_eq!(keys.size.height.as_f32(), 18.0);
    let row = h.bounds(cx, "palette-row-0").unwrap();
    // Entry padding 4 on the right.
    assert_eq!((row.right() - keys.right()).as_f32(), 4.0);
}

#[gpui::test]
fn the_palette_covers_the_command_center_like_vs_code(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    let b = h.bounds(cx, "command-palette").unwrap();
    let width = h
        .window
        .update(cx, |_, window, _| window.viewport_size().width.as_f32())
        .unwrap();
    let (left, css_width) = nv_palette::widget_frame(width);
    assert_eq!(b.top().as_f32(), 6.0);
    assert_eq!(b.left().as_f32(), left);
    assert_eq!(b.size.width.as_f32(), css_width + 2.0);
    // Rows start 1 (border) + 6 (list padding) in, and are 22pt tall.
    let row = h.bounds(cx, "palette-row-0").unwrap();
    assert_eq!((row.left() - b.left()).as_f32(), 7.0);
    assert_eq!(row.size.height.as_f32(), 22.0);
}

#[gpui::test]
fn moving_down_scrolls_only_as_far_as_the_row(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    let height = h
        .window
        .update(cx, |_, window, _| window.viewport_size().height.as_f32())
        .unwrap();
    let list = nv_palette::list_max_height(height);
    let full_rows = (list / 22.0).floor() as usize;
    for _ in 0..full_rows {
        cx.simulate_keystrokes(h.any, "down");
        h.bounds(cx, "title-bar");
    }
    // Row `full_rows` is the first one below the list: it scrolls to the bottom edge.
    let expected = ((full_rows + 1) as f32 * 22.0 - list) as usize;
    assert_eq!(palette_state(cx, h.window).unwrap().3, expected);
}

#[gpui::test]
fn deactivating_the_window_closes_the_palette(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    assert!(in_quick_open(cx, h.window));
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.deactivate_window();
    vcx.run_until_parked();
    assert!(!in_quick_open(cx, h.window));
}

#[gpui::test]
fn escape_gives_focus_back_to_what_had_it(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let p = h.file("a.txt", "a");
    h.open(cx, &p);
    h.window
        .update(cx, |wb, window, cx| wb.focus_explorer(window, cx))
        .unwrap();
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    assert!(in_quick_open(cx, h.window));
    cx.simulate_keystrokes(h.any, "escape");
    assert!(!in_quick_open(cx, h.window));
    let explorer = h
        .window
        .update(cx, |wb, window, _| wb.explorer_focus.is_focused(window))
        .unwrap();
    assert!(
        explorer,
        "the explorer had the focus before, not the editor"
    );
}

#[gpui::test]
fn clicking_away_does_not_steal_focus_from_the_click_target(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let p = h.file("a.txt", "a");
    h.open(cx, &p);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    assert!(in_quick_open(cx, h.window));
    h.window
        .update(cx, |wb, window, cx| {
            // What a click on the explorer does: focus moves there, the picker blurs.
            window.focus(&wb.explorer_focus, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!in_quick_open(cx, h.window));
    let explorer = h
        .window
        .update(cx, |wb, window, _| wb.explorer_focus.is_focused(window))
        .unwrap();
    assert!(explorer, "the click target keeps the focus");
}

#[gpui::test]
fn escape_gives_focus_back_to_the_panel(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let p = h.file("a.txt", "a");
    h.open(cx, &p);
    cx.simulate_keystrokes(h.any, "cmd-j");
    cx.run_until_parked();
    let focused = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, window, cx| {
                wb.panel_focus.contains_focused(window, cx)
            })
            .unwrap()
    };
    // The Terminal view (the default) puts the focus in its terminal, inside the panel.
    assert!(focused(cx), "the panel has the focus after it opens");
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    assert!(in_quick_open(cx, h.window));
    cx.simulate_keystrokes(h.any, "escape");
    assert!(!in_quick_open(cx, h.window));
    assert!(focused(cx), "back in the panel, not the editor");
}

/// The labels the palette lists for `text`.
fn labels_for(cx: &mut TestAppContext, h: &support::Harness, text: &str) -> Vec<String> {
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    cx.simulate_input(h.any, text);
    let (labels, ..) = palette_state(cx, h.window).unwrap();
    cx.simulate_keystrokes(h.any, "escape");
    labels
}

/// VS Code registers the peek, marker and message keys without a palette entry, and the
/// References view's Clear and Refresh only while the view has a result.
#[gpui::test]
fn plumbing_commands_are_not_in_the_palette(cx: &mut TestAppContext) {
    let h = support::fake::setup(cx, &[]);
    for text in [
        "go to next reference",
        "go to previous reference",
        "reveal reference",
        "leave editor message",
        "references: clear",
        "references: refresh",
    ] {
        let labels = labels_for(cx, &h, text);
        assert!(
            labels.iter().all(|l| !l.contains("Reference")
                && !l.contains("Message")
                && !l.ends_with("Clear")
                && !l.ends_with("Refresh")),
            "{text:?} lists {labels:?}"
        );
    }
    let close: Vec<String> = labels_for(cx, &h, "close")
        .into_iter()
        .filter(|l| l == "Close")
        .collect();
    assert!(close.is_empty(), "a bare Close is listed");
}

/// The navigation commands VS Code disables until a provider exists are not listed (nor run)
/// before the server has answered `initialize`.
#[gpui::test]
fn navigation_commands_wait_for_their_provider(cx: &mut TestAppContext) {
    let h = support::fake::setup(cx, &["--init-delay", "6000"]);
    let p = h.file("a.rs", "nothing here\n");
    h.open(cx, &p);
    let gated = [
        "Go to Definition",
        "Peek Definition",
        "Go to Implementations",
        "Peek Implementations",
        "Go to References",
        "Peek References",
    ];
    for text in ["go to", "peek"] {
        let labels = labels_for(cx, &h, text);
        assert!(
            labels.iter().all(|l| !gated.contains(&l.as_str())),
            "{text:?} lists {labels:?} while the server starts"
        );
    }
    // Running one anyway says nothing: the command is disabled.
    h.window
        .update(cx, |wb, window, cx| {
            wb.goto_location(nv_shell::definition::GotoKind::Definition, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let message = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_view()
                .unwrap()
                .read(cx)
                .message()
                .map(str::to_string)
        })
        .unwrap();
    assert_eq!(message, None);
    support::fake::ready(&h, cx);
    let labels = labels_for(cx, &h, "go to definition");
    assert!(
        labels.iter().any(|l| l == "Go to Definition"),
        "listed once the server can answer: {labels:?}"
    );
}
