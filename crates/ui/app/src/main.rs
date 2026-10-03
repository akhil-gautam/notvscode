use gpui::{App, AppContext, TitlebarOptions, WindowBounds, WindowOptions, point, px};
use nv_shell::{Workbench, window as nv_window};

fn main() {
    // The login shell's environment (language servers' `PATH`) is read while the app starts.
    nv_lsp::shell_env::start_capture();
    // RUST_LOG when set, else info (keymap load reports, skipped keybindings).
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();
    // `--disable-workspace-trust` turns Workspace Trust off for the session; it is not a path.
    let mut args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let trust_disabled = args.iter().any(|a| a == "--disable-workspace-trust");
    args.retain(|a| a != "--disable-workspace-trust");
    gpui_platform::application().run(move |cx: &mut App| {
        nv_shell::init(cx);
        if trust_disabled {
            nv_shell::trust::disable_workspace_trust(cx);
        }
        nv_shell::settings::enable_file_watching(cx);
        cx.set_global(nv_shell::chat::AgentHostGlobal::installed());
        nv_shell::terminal_panel::enable_pty(cx);
        nv_shell::keyboard::use_system_layout(cx);
        nv_shell::lsp::enable_language_servers(cx);
        if let Some(path) = nv_shell::user_keybindings_path() {
            nv_shell::load_user_keybindings(cx, &path);
        }
        if let Some(path) = nv_settings::user_settings_path() {
            nv_shell::load_user_settings(cx, path);
        }
        if let Some(path) = nv_workspace::Storage::default_path() {
            nv_shell::load_storage(cx, path);
        }
        // VS Code's new-window size, centred on the primary display and, when it is the only
        // one, fitted into its visible frame; NOTVSCODE_WINDOW_BOUNDS (the parity capture) pins
        // it instead.
        let primary = cx.primary_display();
        let display = primary.as_ref().map(|d| d.bounds());
        let work_area = primary
            .filter(|_| cx.displays().len() == 1)
            .map(|d| d.visible_bounds());
        let spec = std::env::var(nv_window::BOUNDS_ENV).ok();
        let bounds =
            nv_window::initial_bounds(display, work_area, spec.as_deref()).unwrap_or_else(|err| {
                tracing::error!(%err, "ignoring window bounds");
                nv_window::initial_bounds(display, work_area, None).expect("default bounds")
            });
        // NOTVSCODE_BACKGROUND=1: open behind the user's apps without activating (captures).
        let background = std::env::var_os(nv_window::BACKGROUND_ENV).is_some_and(|v| v == "1");
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("notvscode".into()),
                        appears_transparent: true,
                        traffic_light_position: Some(point(
                            px(nv_shell::layout::TRAFFIC_LIGHT_X),
                            px(nv_shell::layout::TRAFFIC_LIGHT_Y),
                        )),
                    }),
                    app_owns_titlebar_drag: true,
                    focus: !background,
                    ..Default::default()
                },
                |window, cx| cx.new(|cx| Workbench::new(window, cx)),
            )
            .expect("open window");
        // `notvscode a b` opens every path like `code a b`: a folder becomes the workspace,
        // files open in tabs, and a missing one opens as a new file that the first save
        // creates.
        let paths: Vec<std::path::PathBuf> = args.into_iter().map(Into::into).collect();
        if !paths.is_empty() {
            window
                .update(cx, |wb, window, cx| {
                    // Files named without a folder decide the trust of the empty window.
                    if !paths.iter().any(|p| p.is_dir()) {
                        wb.set_startup_files(paths.clone(), window, cx);
                    }
                    wb.open_paths_or_folder(paths, true, window, cx)
                })
                .expect("window is open");
        }
        if !background {
            cx.activate(true);
        }
    });
}
