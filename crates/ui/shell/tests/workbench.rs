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
        // Only the three workbench commands are registered in Task 6; each has ≥1 default binding.
        assert!(
            km.keymap.len() >= 3 && km.keymap.len() < 20,
            "len = {}",
            km.keymap.len()
        );
        assert_eq!(
            km.keymap
                .bindings_for("workbench.action.toggleSidebarVisibility"),
            vec!["cmd+b"]
        );
    });
}
