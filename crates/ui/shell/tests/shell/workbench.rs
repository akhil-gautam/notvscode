use gpui::{AnyWindowHandle, TestAppContext};
use nv_shell::Workbench;

#[gpui::test]
fn cmd_b_toggles_sidebar_via_keymap(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    let window = cx.add_window(Workbench::new);
    let any: AnyWindowHandle = window.into();

    let visible = window.update(cx, |wb, _, _| wb.sidebar_visible).unwrap();
    assert!(visible, "sidebar starts visible");

    cx.simulate_keystrokes(any, "cmd-b");
    let visible = window.update(cx, |wb, _, _| wb.sidebar_visible).unwrap();
    assert!(!visible, "cmd-b hides the sidebar");

    cx.simulate_keystrokes(any, "cmd-b");
    assert!(window.update(cx, |wb, _, _| wb.sidebar_visible).unwrap());
}

#[gpui::test]
fn cmd_j_toggles_panel(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    let window = cx.add_window(Workbench::new);
    let any: AnyWindowHandle = window.into();
    assert!(!window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
    cx.simulate_keystrokes(any, "cmd-j");
    assert!(window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
}

#[gpui::test]
fn unbound_key_does_not_change_state(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    let window = cx.add_window(Workbench::new);
    let any: AnyWindowHandle = window.into();
    cx.simulate_keystrokes(any, "ctrl-alt-cmd-shift-9");
    assert!(window.update(cx, |wb, _, _| wb.sidebar_visible).unwrap());
    assert!(!window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
}

#[gpui::test]
fn keymap_reports_loaded_bindings_only_for_registered_commands(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    cx.update(|cx| {
        let km = cx.global::<nv_shell::KeymapGlobal>();
        // Only the registered commands' bindings load: 560 after 7E chunks 1 and 2, far fewer
        // than the default keymap's 2000+. The ceiling leaves room for a few more commands,
        // not for loading bindings of unregistered ones.
        // The keymap also keeps default bindings of unimplemented terminal commands (they
        // shadow global ones while the terminal has the focus), so the count is of the
        // bindings loaded for registered commands, as the load reports it.
        let registered = cx.global::<nv_shell::Commands>();
        let mut fresh = nv_keymap::Keymap::new();
        let report = fresh.load_layer(
            nv_keymap::Layer::Default,
            nv_keymap::Keymap::default_macos_json(),
            &|id| registered.0.contains(id),
        );
        assert!(
            report.loaded >= 60 && report.loaded < 600,
            "loaded = {}",
            report.loaded
        );
        assert_eq!(
            km.keymap
                .bindings_for("workbench.action.files.openFileFolder"),
            vec!["cmd+o"]
        );
        assert_eq!(
            km.keymap.bindings_for("workbench.action.files.save"),
            vec!["cmd+s"]
        );
        assert_eq!(
            km.keymap
                .bindings_for("workbench.action.toggleSidebarVisibility"),
            vec!["cmd+b"]
        );
    });
}

// ---- chords, stale chords, fall-through, multi-window ----

use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

/// The default keymap only keeps bindings for registered commands, so chord tests add a layer.
fn add_chord_layer(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let report = cx.global_mut::<nv_shell::KeymapGlobal>().keymap.load_layer(
            nv_keymap::Layer::User,
            r#"[{ "key": "cmd+k cmd+j", "command": "workbench.action.togglePanel" }]"#,
            &|_| true,
        );
        assert_eq!(report.loaded, 1);
    });
}

fn pending(cx: &mut TestAppContext) -> Vec<String> {
    cx.update(|cx| {
        cx.global::<nv_shell::KeymapGlobal>()
            .pending
            .iter()
            .map(ToString::to_string)
            .collect()
    })
}

fn observe_keystrokes(cx: &mut TestAppContext) -> Rc<Cell<usize>> {
    let seen = Rc::new(Cell::new(0));
    let counter = seen.clone();
    cx.update(|cx| {
        cx.observe_keystrokes(move |_, _, _| counter.set(counter.get() + 1))
            .detach();
    });
    seen
}

#[gpui::test]
fn chord_prefix_sets_pending_then_completes(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    add_chord_layer(cx);
    let window = cx.add_window(Workbench::new);
    let any: AnyWindowHandle = window.into();

    cx.simulate_keystrokes(any, "cmd-k");
    assert_eq!(pending(cx), vec!["cmd+k"]);
    assert!(!window.update(cx, |wb, _, _| wb.panel_visible).unwrap());

    cx.simulate_keystrokes(any, "cmd-j");
    assert!(pending(cx).is_empty());
    assert!(window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
}

#[gpui::test]
fn unknown_second_key_of_chord_is_swallowed(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    add_chord_layer(cx);
    let window = cx.add_window(Workbench::new);
    let any: AnyWindowHandle = window.into();
    let seen = observe_keystrokes(cx);

    cx.simulate_keystrokes(any, "cmd-k");
    assert_eq!(pending(cx).len(), 1);
    cx.simulate_keystrokes(any, "x");
    assert!(pending(cx).is_empty(), "pending cleared");
    assert_eq!(seen.get(), 0, "neither cmd-k nor x reached observers");
    assert!(!window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
}

#[gpui::test]
fn stale_chord_resets_and_normal_binding_fires(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    add_chord_layer(cx);
    let window = cx.add_window(Workbench::new);
    let any: AnyWindowHandle = window.into();

    cx.update(|cx| {
        let km = cx.global_mut::<nv_shell::KeymapGlobal>();
        km.pending = nv_keymap::parse_key_sequence("cmd+k").unwrap();
        km.pending_since = Some(Instant::now() - Duration::from_millis(5100));
    });
    cx.simulate_keystrokes(any, "cmd-b");
    assert!(pending(cx).is_empty());
    assert!(
        !window.update(cx, |wb, _, _| wb.sidebar_visible).unwrap(),
        "cmd-b fired despite the stale cmd-k prefix"
    );
}

#[gpui::test]
fn unbound_keys_fall_through_and_bound_keys_do_not(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    let window = cx.add_window(Workbench::new);
    let any: AnyWindowHandle = window.into();
    let seen = observe_keystrokes(cx);

    cx.simulate_keystrokes(any, "f9");
    assert_eq!(seen.get(), 1, "unbound key propagates to observers");

    cx.simulate_keystrokes(any, "cmd-b");
    assert_eq!(seen.get(), 1, "matched key stops propagation");
    assert!(!window.update(cx, |wb, _, _| wb.sidebar_visible).unwrap());
}

#[gpui::test]
fn commands_follow_the_window_that_received_the_key(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    let first = cx.add_window(Workbench::new);
    let second = cx.add_window(Workbench::new);
    let sidebar = |cx: &mut TestAppContext, w: gpui::WindowHandle<Workbench>| {
        w.update(cx, |wb, _, _| wb.sidebar_visible).unwrap()
    };

    cx.simulate_keystrokes(second.into(), "cmd-b");
    assert!(sidebar(cx, first), "first window untouched");
    assert!(!sidebar(cx, second), "second window toggled");

    cx.simulate_keystrokes(first.into(), "cmd-b");
    assert!(!sidebar(cx, first), "first window toggled by its own key");
    assert!(!sidebar(cx, second), "second window unchanged");
}

#[test]
fn chord_timeout_is_five_seconds() {
    assert_eq!(nv_shell::keys::CHORD_TIMEOUT, Duration::from_millis(5000));
}

#[gpui::test]
fn pending_chord_expires_after_five_seconds(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    add_chord_layer(cx);
    let window = cx.add_window(Workbench::new);
    let any: AnyWindowHandle = window.into();

    cx.simulate_keystrokes(any, "cmd-k");
    assert_eq!(pending(cx), vec!["cmd+k"]);
    cx.executor().advance_clock(Duration::from_millis(4900));
    cx.run_until_parked();
    assert_eq!(pending(cx), vec!["cmd+k"], "still pending before 5 s");
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert!(
        pending(cx).is_empty(),
        "cleared after 5 s without a keystroke"
    );
}

#[gpui::test]
fn a_chord_expiry_that_finds_the_app_busy_clears_right_after(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    add_chord_layer(cx);
    let window = cx.add_window(Workbench::new);
    let any: AnyWindowHandle = window.into();

    cx.simulate_keystrokes(any, "cmd-k");
    // The expiry fires while the app is borrowed (as in an AppKit nested run loop).
    cx.update(|cx| {
        cx.background_executor()
            .advance_clock(Duration::from_millis(5100));
        cx.background_executor().run_until_parked();
    });
    assert_eq!(pending(cx), vec!["cmd+k"], "the expiry could not run yet");
    cx.executor().advance_clock(Duration::from_millis(50));
    cx.run_until_parked();
    assert!(pending(cx).is_empty(), "cleared once the app is free");
}

#[gpui::test]
fn earlier_chord_timer_does_not_clear_a_newer_chord(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    add_chord_layer(cx);
    let window = cx.add_window(Workbench::new);
    let any: AnyWindowHandle = window.into();

    cx.simulate_keystrokes(any, "cmd-k");
    cx.executor().advance_clock(Duration::from_millis(3000));
    cx.simulate_keystrokes(any, "x"); // swallowed; ends the first chord
    assert!(pending(cx).is_empty());
    cx.simulate_keystrokes(any, "cmd-k");
    cx.executor().advance_clock(Duration::from_millis(2100)); // first timer fires
    cx.run_until_parked();
    assert_eq!(
        pending(cx),
        vec!["cmd+k"],
        "newer chord survives the old timer"
    );
    cx.executor().advance_clock(Duration::from_millis(3000));
    cx.run_until_parked();
    assert!(pending(cx).is_empty());
}

#[gpui::test]
fn window_deactivation_clears_pending_chord(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    add_chord_layer(cx);
    let window = cx.add_window(Workbench::new);
    let any: AnyWindowHandle = window.into();
    // The test platform does not activate new windows.
    window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    assert!(window.update(cx, |_, w, _| w.is_window_active()).unwrap());

    cx.simulate_keystrokes(any, "cmd-k");
    assert_eq!(pending(cx), vec!["cmd+k"]);
    gpui::VisualTestContext::from_window(any, cx).deactivate_window();
    assert!(pending(cx).is_empty(), "focus loss leaves chord mode");
}
