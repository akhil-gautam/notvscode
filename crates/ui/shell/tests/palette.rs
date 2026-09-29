use gpui::{AnyWindowHandle, TestAppContext};
use nv_shell::{ContextKeysGlobal, Workbench};

fn in_quick_open(cx: &mut TestAppContext) -> bool {
    cx.update(|cx| cx.global::<ContextKeysGlobal>().0.is_true("inQuickOpen"))
}

#[gpui::test]
fn palette_opens_filters_and_runs_command(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    let window = cx.add_window(Workbench::new);
    let any: AnyWindowHandle = window.into();

    cx.simulate_keystrokes(any, "cmd-shift-p");
    assert!(in_quick_open(cx));
    assert!(window.update(cx, |wb, _, _| wb.palette.is_some()).unwrap());

    cx.simulate_input(any, "toggle panel");
    let count = window
        .update(cx, |wb, _, cx| {
            wb.palette.as_ref().unwrap().read(cx).visible_count()
        })
        .unwrap();
    assert_eq!(count, 1);

    cx.simulate_keystrokes(any, "enter");
    assert!(!in_quick_open(cx));
    assert!(window.update(cx, |wb, _, _| wb.palette.is_none()).unwrap());
    assert!(window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
}

#[gpui::test]
fn f1_also_opens_and_escape_closes(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    let window = cx.add_window(Workbench::new);
    let any: AnyWindowHandle = window.into();
    cx.simulate_keystrokes(any, "f1");
    assert!(in_quick_open(cx));
    cx.simulate_keystrokes(any, "escape");
    assert!(!in_quick_open(cx));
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
        in_quick_open(cx),
        "enter with no matches keeps the palette open"
    );
    cx.simulate_keystrokes(any, "down up");
    cx.simulate_keystrokes(any, "escape");
    assert!(!in_quick_open(cx));
}

#[gpui::test]
fn unicode_query_does_not_panic(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    let window = cx.add_window(Workbench::new);
    let any: AnyWindowHandle = window.into();
    cx.simulate_keystrokes(any, "cmd-shift-p");
    cx.simulate_input(any, "日本語🎉");
    assert!(in_quick_open(cx));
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
