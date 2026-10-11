use gpui::{
    App, AppContext, Bounds, Pixels, TitlebarOptions, WindowBounds, WindowOptions, point, px,
};
use notvscode_launch::{Env, session_enabled, windows_to_open, with_empty_window_backups};
use nv_shell::{Workbench, window as nv_window};
use nv_workspace::session::WindowPlan;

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

        // Which windows open: the command line and the saved session (`window.restoreWindows`).
        // A pinned window (NOTVSCODE_WINDOW_BOUNDS, the parity capture) restores nothing and
        // writes no session.
        let settings = nv_shell::settings::app_settings(cx);
        let env = Env::from_process(&settings);
        if !session_enabled(&env) {
            nv_shell::session::disable_session_writes(cx);
        }
        let storage = nv_shell::folder::storage(cx).cloned().unwrap_or_default();
        let mut plans = windows_to_open(&args, &storage, &env);
        // Hot exit: backups of unsaved files live next to `storage.json`. A pinned window
        // (the parity capture) writes none. Nothing is deleted here but folders that hold no
        // backup: a folder's backups wait until that folder is opened again, and a window
        // without a folder that left backups opens again, as VS Code's `BackupMainService`
        // does (`getEmptyWindowBackups`).
        if let Some(root) = nv_workspace::Storage::default_path()
            .and_then(|p| p.parent().map(|d| d.join("Backups")))
        {
            nv_shell::hot_exit::install_backups(cx, root, session_enabled(&env));
            if session_enabled(&env) {
                nv_shell::hot_exit::prune_backups(cx);
                plans =
                    with_empty_window_backups(plans, nv_shell::hot_exit::empty_window_backups(cx));
            }
        }
        // NOTVSCODE_BACKGROUND=1: open behind the user's apps without activating (captures).
        let background = std::env::var_os(nv_window::BACKGROUND_ENV).is_some_and(|v| v == "1");
        for plan in plans {
            open_window(
                cx,
                plan,
                &env,
                settings.window.restore_fullscreen,
                background,
            );
        }
        // Quit keeps every window's session (the quit command did already, before it asked
        // about unsaved changes; this is for the other ways out).
        cx.on_app_quit(|cx| {
            nv_shell::session::save_all_windows(cx);
            async {}
        })
        .detach();
        if !background {
            cx.activate(true);
        }
    });
}

/// The display bounds, and the primary display's index among them.
fn displays(cx: &App) -> (Vec<Bounds<Pixels>>, usize) {
    let all = cx.displays();
    let primary = cx.primary_display().map(|d| d.id());
    let index = all
        .iter()
        .position(|d| Some(d.id()) == primary)
        .unwrap_or(0);
    (all.iter().map(|d| d.bounds()).collect(), index)
}

/// One window of the plan. The workbench is made empty; `restore_session` then opens the
/// folder (deciding trust first) and the tabs, so nothing starts before it.
fn open_window(
    cx: &mut App,
    plan: WindowPlan,
    env: &Env,
    restore_fullscreen: bool,
    background: bool,
) {
    let saved = plan
        .session
        .as_ref()
        .and_then(|s| s.bounds.map(|b| (b, s.mode)));
    let bounds = match saved {
        Some((bounds, mode)) => {
            let (all, primary) = displays(cx);
            nv_window::restored_bounds(bounds, mode, restore_fullscreen, &all, primary)
        }
        None => WindowBounds::Windowed(default_bounds(cx, env)),
    };
    let window = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(bounds),
                titlebar: Some(TitlebarOptions {
                    title: Some("notvscode".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(
                        px(nv_shell::layout::TRAFFIC_LIGHT_X),
                        px(nv_shell::layout::TRAFFIC_LIGHT_Y),
                    )),
                }),
                app_owns_titlebar_drag: true,
                window_min_size: Some(nv_window::min_size()),
                focus: !background,
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Workbench::new(window, cx)),
        )
        .expect("open window");
    window
        .update(cx, |wb, window, cx| {
            match plan.session {
                Some(session) => wb.restore_session(session, plan.restore_editors, window, cx),
                None => {
                    if let Some(folder) = plan.open_folder.clone() {
                        wb.open_paths_or_folder(vec![folder], true, window, cx);
                    }
                }
            }
            // `notvscode a b` opens every path like `code a b`: files open in tabs, and a
            // missing one opens as a new file that the first save creates. Files named
            // without a folder decide the trust of the empty window.
            if !plan.open_files.is_empty() {
                if plan.open_folder.is_none() {
                    wb.set_startup_files(plan.open_files.clone(), window, cx);
                }
                wb.open_paths_or_folder(plan.open_files, true, window, cx);
            }
        })
        .expect("window is open");
}

/// VS Code's new-window size, centred on the primary display and, when it is the only one,
/// fitted into its visible frame; NOTVSCODE_WINDOW_BOUNDS (the parity capture) pins it instead.
fn default_bounds(cx: &App, env: &Env) -> Bounds<Pixels> {
    let primary = cx.primary_display();
    let display = primary.as_ref().map(|d| d.bounds());
    let work_area = primary
        .filter(|_| cx.displays().len() == 1)
        .map(|d| d.visible_bounds());
    nv_window::initial_bounds(display, work_area, env.bounds.as_deref()).unwrap_or_else(|err| {
        tracing::error!(%err, "ignoring window bounds");
        nv_window::initial_bounds(display, work_area, None).expect("default bounds")
    })
}
