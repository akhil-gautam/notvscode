use gpui::{
    App, AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, point, px, size,
};
use nv_shell::Workbench;

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    gpui_platform::application().run(|cx: &mut App| {
        nv_shell::init(cx);
        nv_shell::keyboard::use_system_layout(cx);
        if let Some(path) = nv_shell::user_keybindings_path() {
            nv_shell::load_user_keybindings(cx, &path);
        }
        // VS Code's reference window size (the parity screenshots are 1440x900 pt).
        let (w, h) = nv_shell::layout::REFERENCE_WINDOW;
        let bounds = Bounds::centered(None, size(px(w), px(h)), cx);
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
                    ..Default::default()
                },
                |window, cx| cx.new(|cx| Workbench::new(window, cx)),
            )
            .expect("open window");
        // `notvscode a b` opens every path like `code a b`; a missing one opens as a new file
        // that the first save creates.
        let paths: Vec<std::path::PathBuf> = std::env::args_os().skip(1).map(Into::into).collect();
        if !paths.is_empty() {
            window
                .update(cx, |wb, window, cx| wb.open_paths(paths, true, window, cx))
                .expect("window is open");
        }
        cx.activate(true);
    });
}
