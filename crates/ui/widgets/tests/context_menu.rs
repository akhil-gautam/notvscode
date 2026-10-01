//! The context menu widget: keyboard, pointer and dismissal, driven through gpui's test
//! platform.
use gpui::{
    AnyWindowHandle, Context, Entity, Focusable, Modifiers, MouseButton, Render, TestAppContext,
    VisualTestContext, Window, div, point, prelude::*, px,
};
use nv_widgets::context_menu::{
    ContextMenu, ContextMenuEvent, Entry, MOUSE_UP_ARM_DELAY, MenuStyle, Rect, SUBMENU_CLOSE_DELAY,
    SUBMENU_OPEN_DELAY,
};
use std::{cell::RefCell, rc::Rc, time::Duration};

thread_local! {
    /// A key bubbled past the menu to its host.
    static KEY_REACHED_HOST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

struct Host {
    menu: Entity<ContextMenu>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .on_key_down(|_, _, _| KEY_REACHED_HOST.with(|r| r.set(true)))
            .child(self.menu.clone())
    }
}

fn style() -> MenuStyle {
    MenuStyle {
        font_family: ".SystemUIFont".into(),
        background: gpui::black(),
        foreground: gpui::white(),
        selection_background: gpui::blue(),
        selection_foreground: gpui::white(),
        selection_border: Some(gpui::red()),
        separator: gpui::opaque_grey(0.5, 1.),
        border: gpui::opaque_grey(0.3, 1.),
        disabled_foreground: gpui::opaque_grey(0.5, 1.),
    }
}

fn entries() -> Vec<Entry> {
    vec![
        Entry::item("cut", "Cut").with_keybinding("⌘X"),
        Entry::item("copy", "Copy").with_keybinding("⌘C"),
        Entry::Separator,
        Entry::item("paste", "Paste").disabled(),
        Entry::item("palette", "Command Palette..."),
        Entry::submenu(
            "More",
            vec![Entry::item("one", "One"), Entry::item("two", "Two")],
        ),
    ]
}

type Events = Rc<RefCell<Vec<ContextMenuEvent>>>;

fn open(
    cx: &mut TestAppContext,
    anchor: Rect,
) -> (gpui::WindowHandle<Host>, Entity<ContextMenu>, Events) {
    open_with(cx, anchor, entries())
}

fn open_with(
    cx: &mut TestAppContext,
    anchor: Rect,
    entries: Vec<Entry>,
) -> (gpui::WindowHandle<Host>, Entity<ContextMenu>, Events) {
    let events: Events = Rc::default();
    let sink = events.clone();
    let window = cx.add_window(move |window, cx| {
        let menu = cx.new(|cx| ContextMenu::new(entries, anchor, style(), window, cx));
        cx.subscribe(&menu, move |_: &mut Host, _, ev: &ContextMenuEvent, _| {
            sink.borrow_mut().push(ev.clone())
        })
        .detach();
        window.focus(&menu.focus_handle(cx), cx);
        Host { menu }
    });
    window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    let menu = window.update(cx, |h, _, _| h.menu.clone()).unwrap();
    (window, menu, events)
}

fn any(window: gpui::WindowHandle<Host>) -> AnyWindowHandle {
    window.into()
}

fn bounds(
    cx: &mut TestAppContext,
    window: gpui::WindowHandle<Host>,
    selector: &'static str,
) -> Option<gpui::Bounds<gpui::Pixels>> {
    let mut vcx = VisualTestContext::from_window(any(window), cx);
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    vcx.debug_bounds(selector)
}

fn wait(cx: &mut TestAppContext, d: Duration) {
    cx.executor().advance_clock(d);
    cx.run_until_parked();
}

#[gpui::test]
fn the_menu_opens_below_and_to_the_right_of_the_pointer(cx: &mut TestAppContext) {
    let (window, _, _) = open(cx, Rect::new(100., 80., 2., 2.));
    let b = bounds(cx, window, "context-menu-0").expect("drawn");
    assert_eq!(f32::from(b.origin.x), 100.);
    assert_eq!(f32::from(b.origin.y), 82.);
}

#[gpui::test]
fn a_menu_opened_near_the_corner_stays_inside_the_window(cx: &mut TestAppContext) {
    let (window, _, _) = open(cx, Rect::new(0., 0., 2., 2.));
    let viewport = window.update(cx, |_, w, _| w.viewport_size()).unwrap();
    let (x, y) = (
        f32::from(viewport.width) - 6.,
        f32::from(viewport.height) - 6.,
    );
    window
        .update(cx, |h, window, cx| {
            let menu = cx.new(|cx| {
                ContextMenu::new(entries(), Rect::new(x, y, 2., 2.), style(), window, cx)
            });
            window.focus(&menu.focus_handle(cx), cx);
            h.menu = menu;
        })
        .unwrap();
    let b = bounds(cx, window, "context-menu-0").expect("drawn");
    assert!(f32::from(b.right()) <= f32::from(viewport.width));
    assert!(f32::from(b.bottom()) <= f32::from(viewport.height));
    assert!(f32::from(b.origin.x) >= 0. && f32::from(b.origin.y) >= 0.);
}

#[gpui::test]
fn down_skips_separators_and_disabled_items_and_enter_runs_the_item(cx: &mut TestAppContext) {
    let (window, menu, events) = open(cx, Rect::new(100., 80., 2., 2.));
    cx.simulate_keystrokes(any(window), "down down down");
    assert_eq!(
        menu.read_with(cx, |m, _| m.nav().focused(0)),
        Some(4),
        "Cut, Copy, then past the separator and disabled Paste"
    );
    cx.simulate_keystrokes(any(window), "enter");
    assert_eq!(
        *events.borrow(),
        vec![ContextMenuEvent::Activate("palette".into())]
    );
}

#[gpui::test]
fn home_end_and_up_move_the_focus(cx: &mut TestAppContext) {
    let (window, menu, _) = open(cx, Rect::new(100., 80., 2., 2.));
    let focused = |cx: &mut TestAppContext| menu.read_with(cx, |m, _| m.nav().focused(0));
    cx.simulate_keystrokes(any(window), "end");
    assert_eq!(focused(cx), Some(5));
    cx.simulate_keystrokes(any(window), "home");
    assert_eq!(focused(cx), Some(0));
    cx.simulate_keystrokes(any(window), "up");
    assert_eq!(focused(cx), Some(5), "up from the first wraps to the last");
}

#[gpui::test]
fn space_runs_the_item_too(cx: &mut TestAppContext) {
    let (window, _, events) = open(cx, Rect::new(100., 80., 2., 2.));
    cx.simulate_keystrokes(any(window), "down space");
    assert_eq!(
        *events.borrow(),
        vec![ContextMenuEvent::Activate("cut".into())]
    );
}

#[gpui::test]
fn typing_a_letter_does_nothing(cx: &mut TestAppContext) {
    // VS Code's context menus have no mnemonics, so a letter is not a jump.
    let (window, menu, events) = open(cx, Rect::new(100., 80., 2., 2.));
    cx.simulate_keystrokes(any(window), "c");
    assert_eq!(menu.read_with(cx, |m, _| m.nav().focused(0)), None);
    assert!(events.borrow().is_empty());
}

#[gpui::test]
fn right_opens_the_submenu_left_closes_it_and_escape_closes_only_the_submenu(
    cx: &mut TestAppContext,
) {
    let (window, menu, events) = open(cx, Rect::new(100., 80., 2., 2.));
    cx.simulate_keystrokes(any(window), "end right");
    assert_eq!(menu.read_with(cx, |m, _| m.nav().depth()), 2);
    assert!(bounds(cx, window, "context-menu-1").is_some());
    let sub = bounds(cx, window, "context-menu-1").unwrap();
    let parent = bounds(cx, window, "context-menu-0").unwrap();
    assert!(
        f32::from(sub.origin.x) >= f32::from(parent.right()) - 2.,
        "to the right of its parent"
    );
    cx.simulate_keystrokes(any(window), "down enter");
    assert_eq!(
        *events.borrow(),
        vec![ContextMenuEvent::Activate("two".into())]
    );

    let (window, menu, events) = open(cx, Rect::new(100., 80., 2., 2.));
    cx.simulate_keystrokes(any(window), "end right left");
    assert_eq!(
        menu.read_with(cx, |m, _| m.nav().depth()),
        1,
        "left closes it"
    );
    cx.simulate_keystrokes(any(window), "right escape");
    assert_eq!(menu.read_with(cx, |m, _| m.nav().depth()), 1);
    assert!(events.borrow().is_empty(), "escape closed the submenu only");
    cx.simulate_keystrokes(any(window), "escape");
    assert_eq!(*events.borrow(), vec![ContextMenuEvent::Dismiss]);
}

#[gpui::test]
fn a_click_outside_dismisses_and_a_left_click_is_swallowed(cx: &mut TestAppContext) {
    let (window, _, events) = open(cx, Rect::new(100., 80., 2., 2.));
    bounds(cx, window, "context-menu-0").expect("drawn");
    let mut vcx = VisualTestContext::from_window(any(window), cx);
    vcx.simulate_click(point(px(700.), px(500.)), Modifiers::none());
    assert_eq!(*events.borrow(), vec![ContextMenuEvent::Dismiss]);
}

#[gpui::test]
fn a_right_click_outside_dismisses_too(cx: &mut TestAppContext) {
    let (window, _, events) = open(cx, Rect::new(100., 80., 2., 2.));
    bounds(cx, window, "context-menu-0").expect("drawn");
    let mut vcx = VisualTestContext::from_window(any(window), cx);
    vcx.simulate_mouse_down(
        point(px(700.), px(500.)),
        MouseButton::Right,
        Modifiers::none(),
    );
    // The block takes the press and hands it to the host to replay below.
    assert!(matches!(
        events.borrow().as_slice(),
        [ContextMenuEvent::PressedOutside(press)]
            if press.position == point(px(700.), px(500.))
    ));
}

#[gpui::test]
fn a_press_inside_the_menu_does_not_dismiss(cx: &mut TestAppContext) {
    let (window, _, events) = open(cx, Rect::new(100., 80., 2., 2.));
    let b = bounds(cx, window, "context-menu-0").expect("drawn");
    let mut vcx = VisualTestContext::from_window(any(window), cx);
    vcx.simulate_mouse_down(
        point(b.origin.x + px(2.), b.origin.y + px(2.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    assert!(events.borrow().is_empty());
}

#[gpui::test]
fn clicking_an_item_runs_it_once_the_menu_takes_clicks(cx: &mut TestAppContext) {
    let (window, _, events) = open(cx, Rect::new(100., 80., 2., 2.));
    let item = bounds(cx, window, "context-menu-item-0-1").expect("Copy drawn");
    {
        let mut vcx = VisualTestContext::from_window(any(window), cx);
        vcx.simulate_click(item.center(), Modifiers::none());
    }
    assert!(
        events.borrow().is_empty(),
        "the release of the click that opened the menu must not run an item"
    );
    wait(cx, MOUSE_UP_ARM_DELAY + Duration::from_millis(1));
    let mut vcx = VisualTestContext::from_window(any(window), cx);
    vcx.simulate_click(item.center(), Modifiers::none());
    assert_eq!(
        *events.borrow(),
        vec![ContextMenuEvent::Activate("copy".into())]
    );
}

#[gpui::test]
fn a_disabled_item_cannot_be_clicked(cx: &mut TestAppContext) {
    let (window, _, events) = open(cx, Rect::new(100., 80., 2., 2.));
    wait(cx, MOUSE_UP_ARM_DELAY + Duration::from_millis(1));
    let item = bounds(cx, window, "context-menu-item-0-3").expect("Paste drawn");
    let mut vcx = VisualTestContext::from_window(any(window), cx);
    vcx.simulate_click(item.center(), Modifiers::none());
    assert!(events.borrow().is_empty());
}

#[gpui::test]
fn hovering_selects_an_item_and_a_submenu_opens_after_a_pause(cx: &mut TestAppContext) {
    let (window, menu, _) = open(cx, Rect::new(100., 80., 2., 2.));
    let more = bounds(cx, window, "context-menu-item-0-5").expect("More drawn");
    {
        let mut vcx = VisualTestContext::from_window(any(window), cx);
        vcx.simulate_mouse_move(
            point(more.center().x - px(5.), more.center().y),
            None,
            Modifiers::none(),
        );
        vcx.simulate_mouse_move(more.center(), None, Modifiers::none());
    }
    assert_eq!(menu.read_with(cx, |m, _| m.nav().focused(0)), Some(5));
    assert_eq!(menu.read_with(cx, |m, _| m.nav().depth()), 1, "not yet");
    wait(cx, SUBMENU_OPEN_DELAY + Duration::from_millis(1));
    assert_eq!(menu.read_with(cx, |m, _| m.nav().depth()), 2);
    assert_eq!(
        menu.read_with(cx, |m, _| m.nav().focused(1)),
        None,
        "opened by the pointer: nothing selected in it"
    );
}

#[gpui::test]
fn moving_to_another_item_closes_the_submenu_after_a_pause(cx: &mut TestAppContext) {
    let (window, menu, _) = open(cx, Rect::new(100., 80., 2., 2.));
    cx.simulate_keystrokes(any(window), "end right");
    assert_eq!(menu.read_with(cx, |m, _| m.nav().depth()), 2);
    let copy = bounds(cx, window, "context-menu-item-0-1").expect("Copy drawn");
    {
        let mut vcx = VisualTestContext::from_window(any(window), cx);
        vcx.simulate_mouse_move(
            point(copy.center().x - px(4.), copy.center().y),
            None,
            Modifiers::none(),
        );
        vcx.simulate_mouse_move(copy.center(), None, Modifiers::none());
    }
    assert_eq!(menu.read_with(cx, |m, _| m.nav().depth()), 2);
    wait(cx, SUBMENU_CLOSE_DELAY + Duration::from_millis(1));
    assert_eq!(menu.read_with(cx, |m, _| m.nav().depth()), 1);
}

#[gpui::test]
fn losing_the_focus_dismisses_the_menu(cx: &mut TestAppContext) {
    let (window, _, events) = open(cx, Rect::new(100., 80., 2., 2.));
    window.update(cx, |_, window, cx| window.blur(cx)).unwrap();
    cx.run_until_parked();
    assert_eq!(*events.borrow(), vec![ContextMenuEvent::Dismiss]);
}

#[gpui::test]
fn a_checked_item_shows_a_check_at_its_left_edge(cx: &mut TestAppContext) {
    let (window, _, _) = open(cx, Rect::new(100., 80., 2., 2.));
    window
        .update(cx, |h, window, cx| {
            let entries = vec![
                Entry::item("a", "Problems").checked(true),
                Entry::item("b", "Output").checked(false),
                Entry::item("c", "Terminal").checked(true).disabled(),
            ];
            let menu = cx.new(|cx| {
                ContextMenu::new(entries, Rect::new(100., 80., 2., 2.), style(), window, cx)
            });
            window.focus(&menu.focus_handle(cx), cx);
            h.menu = menu;
        })
        .unwrap();
    let item = bounds(cx, window, "context-menu-item-0-0").expect("drawn");
    let check = bounds(cx, window, "context-menu-check-0-0").expect("a checked item has a check");
    assert_eq!(check.origin.x, item.origin.x, "at the item's left edge");
    assert_eq!(check.size.height, item.size.height);
    assert!(bounds(cx, window, "context-menu-check-0-1").is_none());
    assert!(bounds(cx, window, "context-menu-check-0-2").is_some());
}

/// Replaces the open menu by one of `entries` styled with `border`.
fn reopen(
    cx: &mut TestAppContext,
    window: gpui::WindowHandle<Host>,
    border: Option<gpui::Hsla>,
) -> Entity<ContextMenu> {
    window
        .update(cx, |h, window, cx| {
            let mut style = style();
            style.selection_border = border;
            let menu = cx.new(|cx| {
                ContextMenu::new(entries(), Rect::new(100., 80., 2., 2.), style, window, cx)
            });
            window.focus(&menu.focus_handle(cx), cx);
            h.menu = menu.clone();
            menu
        })
        .unwrap()
}

#[gpui::test]
fn the_keyboard_outline_is_drawn_only_when_the_theme_has_a_selection_border(
    cx: &mut TestAppContext,
) {
    let (window, _, _) = open(cx, Rect::new(100., 80., 2., 2.));
    reopen(cx, window, None);
    cx.simulate_keystrokes(any(window), "down");
    assert!(bounds(cx, window, "context-menu-item-0-0").is_some());
    assert!(
        bounds(cx, window, "context-menu-outline-0-0").is_none(),
        "no menu.selectionBorder: no outline"
    );
    reopen(cx, window, Some(gpui::red()));
    cx.simulate_keystrokes(any(window), "down");
    assert!(bounds(cx, window, "context-menu-outline-0-0").is_some());
}

#[gpui::test]
fn the_pointer_leaving_the_menu_clears_the_hovered_item(cx: &mut TestAppContext) {
    let (window, menu, _) = open(cx, Rect::new(100., 80., 2., 2.));
    let copy = bounds(cx, window, "context-menu-item-0-1").expect("drawn");
    {
        let mut vcx = VisualTestContext::from_window(any(window), cx);
        vcx.simulate_mouse_move(
            point(copy.center().x - px(5.), copy.center().y),
            None,
            Modifiers::none(),
        );
        vcx.simulate_mouse_move(copy.center(), None, Modifiers::none());
    }
    assert_eq!(menu.read_with(cx, |m, _| m.nav().focused(0)), Some(1));
    {
        let mut vcx = VisualTestContext::from_window(any(window), cx);
        vcx.simulate_mouse_move(point(px(700.), px(500.)), None, Modifiers::none());
    }
    assert_eq!(menu.read_with(cx, |m, _| m.nav().focused(0)), None);
}

#[gpui::test]
fn a_block_covers_the_window_under_the_menu(cx: &mut TestAppContext) {
    let (window, _, _) = open(cx, Rect::new(100., 80., 2., 2.));
    let block = bounds(cx, window, "context-menu-block").expect("drawn");
    let viewport = window.update(cx, |_, w, _| w.viewport_size()).unwrap();
    assert_eq!(block.size, viewport);
    assert_eq!(block.origin, point(px(0.), px(0.)));
}

#[gpui::test]
fn resizing_the_window_dismisses_the_menu(cx: &mut TestAppContext) {
    let (window, _, events) = open(cx, Rect::new(100., 80., 2., 2.));
    let mut vcx = VisualTestContext::from_window(any(window), cx);
    let size = vcx.update(|window, _| window.viewport_size());
    vcx.simulate_resize(gpui::size(size.width - px(40.), size.height));
    vcx.run_until_parked();
    assert_eq!(*events.borrow(), vec![ContextMenuEvent::Dismiss]);
}

#[gpui::test]
fn a_key_that_does_nothing_in_the_menu_does_not_reach_what_is_under_it(cx: &mut TestAppContext) {
    // The host sees keys that bubble past the menu; a shortcut must not act under it.
    let (window, _, _) = open(cx, Rect::new(100., 80., 2., 2.));
    KEY_REACHED_HOST.with(|r| r.set(false));
    cx.simulate_keystrokes(any(window), "cmd-w");
    assert!(!KEY_REACHED_HOST.with(|r| r.get()));
}

/// The keys the menu uses itself, which the host's keybindings leave to it; every other key
/// (a shortcut) is the host's.
#[test]
fn the_menu_claims_its_navigation_keys_and_no_shortcuts() {
    use gpui::Keystroke;
    use nv_widgets::context_menu::handles_keystroke;
    for used in [
        "down",
        "up",
        "home",
        "end",
        "pageup",
        "pagedown",
        "enter",
        "space",
        "left",
        "right",
        "escape",
        "shift-down",
    ] {
        assert!(
            handles_keystroke(&Keystroke::parse(used).unwrap()),
            "{used}"
        );
    }
    for shortcut in [
        "cmd-w",
        "cmd-q",
        "cmd-b",
        "cmd-shift-p",
        "cmd-down",
        "alt-down",
        "cmd-enter",
        "ctrl-left",
        "a",
        "tab",
        "f1",
    ] {
        assert!(
            !handles_keystroke(&Keystroke::parse(shortcut).unwrap()),
            "{shortcut}"
        );
    }
}

/// A menu taller than the window scrolls: the arrow keys keep the focused item in view.
#[gpui::test]
fn keyboard_focus_scrolls_a_long_menu(cx: &mut TestAppContext) {
    let many = (0..60)
        .map(|i| Entry::item(format!("i{i}"), format!("Item {i}")))
        .collect();
    let (window, menu, _) = open_with(cx, Rect::new(10., 10., 2., 2.), many);
    for _ in 0..50 {
        cx.simulate_keystrokes(any(window), "down");
    }
    assert_eq!(menu.read_with(cx, |m, _| m.nav().focused(0)), Some(49));
    let panel = bounds(cx, window, "context-menu-0").expect("drawn");
    let item = bounds(cx, window, "context-menu-item-0-49").expect("drawn");
    assert!(
        item.top() >= panel.top() && item.bottom() <= panel.bottom(),
        "{item:?} is inside {panel:?}"
    );
    cx.simulate_keystrokes(any(window), "home");
    let first = bounds(cx, window, "context-menu-item-0-0").expect("drawn");
    let panel = bounds(cx, window, "context-menu-0").expect("drawn");
    assert!(first.top() >= panel.top(), "Home scrolls back up");
}
