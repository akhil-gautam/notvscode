use gpui::{App, AppContext, TitlebarOptions, WindowBounds, WindowOptions, point, px};
use nv_shell::{Workbench, window as nv_window};

fn main() {
    // RUST_LOG when set, else info (keymap load reports, skipped keybindings).
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();
    gpui_platform::application().run(|cx: &mut App| {
        nv_shell::init(cx);
        nv_shell::keyboard::use_system_layout(cx);
        if let Some(path) = nv_shell::user_keybindings_path() {
            nv_shell::load_user_keybindings(cx, &path);
        }
        // VS Code's reference window size (the parity screenshots are 1440x900 pt), centred,
        // unless NOTVSCODE_WINDOW_BOUNDS pins it.
        let display = cx.primary_display().map(|d| d.bounds());
        let spec = std::env::var(nv_window::BOUNDS_ENV).ok();
        let bounds = nv_window::initial_bounds(display, spec.as_deref()).unwrap_or_else(|err| {
            tracing::error!(%err, "ignoring window bounds");
            nv_window::initial_bounds(display, None).expect("default bounds")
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
        // Stage Manager (on here: `com.apple.WindowManager GloballyEnabled = 1`) may fit a new
        // window into its stage, which would explain the 1412x882 at (50,50) the task-11 review
        // saw. gpui passes the requested size to `initWithContentRect` unchanged, so re-assert
        // it once the window is on screen and log what AppKit did.
        window
            .update(cx, |_, window, _| {
                let actual = window.bounds();
                if actual.size != bounds.size {
                    tracing::warn!(?actual, requested = ?bounds, "window was resized on open");
                    window.resize(bounds.size);
                }
            })
            .expect("window is open");
        // `notvscode a b` opens every path like `code a b`; a missing one opens as a new file
        // that the first save creates.
        let paths: Vec<std::path::PathBuf> = std::env::args_os().skip(1).map(Into::into).collect();
        if !paths.is_empty() {
            window
                .update(cx, |wb, window, cx| wb.open_paths(paths, true, window, cx))
                .expect("window is open");
        }
        if !background {
            cx.activate(true);
        }
    });
}
