//! The settings schema (`schema.json`, about 1 MB once parsed) is the Settings editor's: a
//! window that opens, renders and applies its settings never loads it. The table is
//! process-wide, so this is its own test binary (in the shared `shell` binary a concurrent
//! Settings editor test would load it).
#[path = "shell/support/mod.rs"]
mod support;

#[gpui::test]
fn opening_a_window_and_changing_settings_does_not_load_the_settings_schema(
    cx: &mut gpui::TestAppContext,
) {
    let h = support::setup(cx);
    let window = cx
        .update(|cx| {
            nv_shell::window::open_workbench_window(
                cx,
                nv_workspace::session::WindowPlan::default(),
                None,
            )
        })
        .expect("a window");
    cx.run_until_parked();
    for json in [r#"{ "window.autoDetectColorScheme": true }"#, "{}"] {
        window
            .update(cx, |wb, window, cx| {
                wb.settings.set_user(Some(json)).unwrap();
                wb.apply_settings(window, cx);
            })
            .unwrap();
        cx.run_until_parked();
    }
    h.window
        .update(cx, |_, window, _| window.refresh())
        .unwrap();
    cx.run_until_parked();
    assert!(
        !nv_settings::schema::is_loaded(),
        "the settings schema was loaded outside the Settings editor"
    );
}
