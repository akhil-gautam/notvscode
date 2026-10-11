use gpui::{App, AppContext, Bounds, Pixels, WindowBounds};
use notvscode_launch::{Env, session_enabled, windows_to_open, with_empty_window_backups};
use nv_shell::{Workbench, window as nv_window};
use nv_workspace::{
    instance::{Claim, Instance, Request},
    session::WindowPlan,
};
use std::{ffi::OsString, rc::Rc};

fn main() {
    // RUST_LOG when set, else info (keymap load reports, skipped keybindings).
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();
    let mut args: Vec<OsString> = std::env::args_os().skip(1).collect();
    // Before anything reads or writes the user data (the backups' housekeeping, the empty
    // windows' backups, the session): a launch while notvscode runs hands its paths over and
    // exits here.
    let instance = claim_instance(&args);
    // The login shell's environment (language servers' `PATH`) is read while the app starts.
    nv_lsp::shell_env::start_capture();
    // Every git process gets the empty askpass and editor: nothing may wait for a prompt.
    install_git_askpass();
    // `--disable-workspace-trust` turns Workspace Trust off for the session; it is not a path.
    let trust_disabled = args.iter().any(|a| a == "--disable-workspace-trust");
    args.retain(|a| a != "--disable-workspace-trust");
    // The Dock and Finder hand paths over as `file://` URLs while the app runs; the callback
    // has no `App`, so they wait in a channel for the task that opens them.
    let (urls_tx, urls_rx) = async_channel::unbounded::<Vec<String>>();
    let application = gpui_platform::application();
    application.on_open_urls(move |urls| {
        let _ = urls_tx.send_blocking(urls);
    });
    application.run(move |cx: &mut App| {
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
        // Later launches hand their paths to this process, which opens them like its own.
        if let Some(instance) = instance {
            let open: nv_shell::instance::OpenWindow = Rc::new(|cx, plan| {
                let settings = nv_shell::settings::app_settings(cx);
                let env = Env::from_process(&settings);
                open_window(cx, plan, &env, settings.window.restore_fullscreen, false);
            });
            nv_shell::instance::serve(instance, open, cx);
        }
        cx.spawn(async move |cx| {
            while let Ok(urls) = urls_rx.recv().await {
                cx.update(|cx| nv_shell::open_paths::open_urls(cx, urls));
            }
        })
        .detach();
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

/// One notvscode per user data folder (VS Code's `claimInstance`, MAIN 1297103): the first
/// launch holds the lock and listens; a later one hands it its working folder and arguments
/// and exits 0 once they are open, or exits 1 when the running one does not answer. Either way
/// it never runs beside it. A pinned window (the parity capture) writes no session and no
/// backups and runs on its own; so does a process with no user data folder.
fn claim_instance(args: &[OsString]) -> Option<Instance> {
    if std::env::var_os(nv_window::BOUNDS_ENV).is_some() {
        return None;
    }
    let user_data = nv_workspace::Storage::default_path()?
        .parent()?
        .to_path_buf();
    let request = Request {
        cwd: std::env::current_dir().unwrap_or_default(),
        args: args.to_vec(),
    };
    match nv_workspace::instance::claim(&user_data, env!("CARGO_PKG_VERSION"), &request) {
        Ok(Claim::Primary(instance)) => Some(instance),
        Ok(Claim::Forwarded) => std::process::exit(0),
        Err(err) => {
            tracing::error!(%err, "not started");
            eprintln!("{err}");
            std::process::exit(1)
        }
    }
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
            nv_window::window_options(bounds, !background),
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
            } else {
                wb.apply_startup_editor(window, cx);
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

/// Install the empty askpass scripts beside the user's settings; without them git falls back
/// to `true` (`nv_git::askpass::env`).
fn install_git_askpass() {
    let Some(base) =
        nv_settings::user_settings_path().and_then(|p| p.parent().map(|d| d.to_path_buf()))
    else {
        return;
    };
    match nv_git::askpass::Askpass::install(&base) {
        Ok(askpass) => nv_git::askpass::set(askpass),
        Err(e) => tracing::warn!("cannot install the git askpass scripts in {base:?}: {e}"),
    }
}
