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
