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
        // `notvscode path/to/file` opens it, like `code path/to/file`.
        if let Some(path) = std::env::args_os().nth(1).map(std::path::PathBuf::from) {
            window
                .update(cx, |wb, window, cx| wb.open_path(path, window, cx))
                .expect("window is open");
        }
        cx.activate(true);
    });
}
