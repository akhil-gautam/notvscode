use gpui::{AnyWindowHandle, Focusable, TestAppContext, WindowHandle};
use nv_shell::Workbench;

fn in_quick_open(cx: &mut TestAppContext, window: WindowHandle<Workbench>) -> bool {
    window
        .update(cx, |wb, _, cx| wb.context(cx).is_true("inQuickOpen"))
        .unwrap()
}

#[gpui::test]
fn palette_opens_filters_and_runs_command(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    let window = cx.add_window(Workbench::new);
    let any: AnyWindowHandle = window.into();

    cx.simulate_keystrokes(any, "cmd-shift-p");
    assert!(in_quick_open(cx, window));
    assert!(window.update(cx, |wb, _, _| wb.palette.is_some()).unwrap());

    cx.simulate_input(any, "toggle panel");
    let count = window
        .update(cx, |wb, _, cx| {
            wb.palette.as_ref().unwrap().read(cx).visible_count()
        })
        .unwrap();
    assert_eq!(count, 1);

    cx.simulate_keystrokes(any, "enter");
    assert!(!in_quick_open(cx, window));
    assert!(window.update(cx, |wb, _, _| wb.palette.is_none()).unwrap());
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
fn no_matches_enter_is_noop_and_escape_closes(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    let window = cx.add_window(Workbench::new);
    let any: AnyWindowHandle = window.into();
    cx.simulate_keystrokes(any, "cmd-shift-p");
    cx.simulate_input(any, "zzzzqqqq");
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
    let first = window
        .update(cx, |wb, _, cx| {
            wb.palette
                .as_ref()
                .unwrap()
                .read(cx)
                .selected_item()
                .unwrap()
                .id
        })
        .unwrap();
    cx.simulate_keystrokes(any, "down");
    let second = window
        .update(cx, |wb, _, cx| {
            wb.palette
                .as_ref()
                .unwrap()
                .read(cx)
                .selected_item()
                .unwrap()
                .id
        })
        .unwrap();
    assert_ne!(first, second);
    cx.simulate_keystrokes(any, "up");
    let back = window
        .update(cx, |wb, _, cx| {
            wb.palette
                .as_ref()
                .unwrap()
                .read(cx)
                .selected_item()
                .unwrap()
                .id
        })
        .unwrap();
    assert_eq!(first, back);
}

mod support;

/// (visible rows, selected row's keybinding label, list scroll offset in points)
fn palette_state(
    cx: &mut TestAppContext,
    window: WindowHandle<Workbench>,
) -> Option<(usize, Option<String>, usize)> {
    window
        .update(cx, |wb, _, cx| {
            wb.palette.as_ref().map(|p| {
                let p = p.read(cx);
                (
                    p.visible_count(),
                    p.selected_item().and_then(|i| i.keybinding.clone()),
                    -f32::from(p.scroll_handle().0.borrow().base_handle.offset().y) as usize,
                )
            })
        })
        .unwrap()
}

#[gpui::test]
fn clicking_a_row_runs_its_command(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    cx.simulate_input(h.any, "toggle panel");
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
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.palette.is_none())
            .unwrap()
    );
}

#[gpui::test]
fn plumbing_commands_are_hidden_and_keybindings_use_glyphs(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    cx.simulate_input(h.any, "Select Next in Quick Open");
    assert_eq!(palette_state(cx, h.window).unwrap().0, 0);
    cx.simulate_keystrokes(h.any, "escape");
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    cx.simulate_input(h.any, "Show All Commands");
    let (count, keybinding, _) = palette_state(cx, h.window).unwrap();
    assert_eq!(count, 1);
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
        let caps = palette_state(cx, h.window).unwrap().1;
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
    for _ in 0..20 {
        cx.simulate_keystrokes(h.any, "down");
    }
    h.bounds(cx, "title-bar"); // draw a frame so the list applies its scroll
    assert!(palette_state(cx, h.window).unwrap().2 > 0, "scrolled down");
    cx.simulate_input(h.any, "e");
    h.bounds(cx, "title-bar");
    assert_eq!(palette_state(cx, h.window).unwrap().2, 0);
}

fn palette<R>(
    cx: &mut TestAppContext,
    window: WindowHandle<Workbench>,
    f: impl FnOnce(&nv_palette::CommandPalette, &gpui::App) -> R,
) -> R {
    window
        .update(cx, |wb, _, cx| {
            f(wb.palette.as_ref().expect("open").read(cx), cx)
        })
        .unwrap()
}

#[gpui::test]
fn show_all_commands_types_the_prefix_and_deleting_it_switches_to_files(cx: &mut TestAppContext) {
    use nv_palette::PaletteMode;
    let h = support::setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    assert_eq!(palette(cx, h.window, |p, cx| p.value(cx)), ">");
    assert_eq!(
        palette(cx, h.window, |p, _| p.mode()),
        PaletteMode::Commands
    );
    assert!(palette(cx, h.window, |p, _| p.visible_count()) > 10);
    cx.simulate_input(h.any, " toggle panel ");
    assert_eq!(
        palette(cx, h.window, |p, cx| p.filter_text(cx)),
        "toggle panel"
    );
    cx.simulate_keystrokes(h.any, "cmd-a backspace");
    assert_eq!(palette(cx, h.window, |p, _| p.mode()), PaletteMode::Files);
    assert_eq!(palette(cx, h.window, |p, _| p.visible_count()), 0);
    // Typing `>` goes back to the commands.
    cx.simulate_input(h.any, ">");
    assert_eq!(
        palette(cx, h.window, |p, _| p.mode()),
        PaletteMode::Commands
    );
    assert!(palette(cx, h.window, |p, _| p.visible_count()) > 10);
}

#[gpui::test]
fn go_to_file_opens_quick_open_without_a_prefix(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-p");
    assert!(in_quick_open(cx, h.window));
    assert_eq!(palette(cx, h.window, |p, cx| p.value(cx)), "");
    assert_eq!(
        palette(cx, h.window, |p, _| p.mode()),
        nv_palette::PaletteMode::Files
    );
}

#[gpui::test]
fn a_command_run_from_the_palette_is_recently_used(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    cx.simulate_input(h.any, "toggle panel");
    cx.simulate_keystrokes(h.any, "enter");
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    let (first, group) = palette(cx, h.window, |p, _| {
        let (item, _, group) = p.row(0).unwrap();
        (item.id, group)
    });
    assert_eq!(first, "workbench.action.togglePanel");
    assert_eq!(group, Some("recently used"));
    assert_eq!(
        palette(cx, h.window, |p, _| p.row(1).unwrap().2),
        Some("other commands")
    );
    assert!(h.bounds(cx, "palette-row-0-group").is_some());
    // The first row has no line above its group; later groups do.
    let (row0, row1) = (
        h.bounds(cx, "palette-row-0").unwrap(),
        h.bounds(cx, "palette-row-1").unwrap(),
    );
    assert_eq!(row1.top(), row0.bottom());
}

#[gpui::test]
fn matches_are_highlighted_and_keybindings_drawn_as_caps(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    cx.simulate_input(h.any, "show all");
    let highlights = palette(cx, h.window, |p, _| p.row(0).unwrap().1.highlights.clone());
    // "Help: Show All Commands".
    assert_eq!(highlights, vec![6..14; 1]);
    // ⇧ ⌘ P: three 18pt caps, 4pt apart.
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
    assert_eq!(palette_state(cx, h.window).unwrap().2, expected);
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
