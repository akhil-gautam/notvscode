use gpui::App;
use notvscode_launch::{Env, session_enabled, windows_to_open, with_empty_window_backups};
use nv_shell::window as nv_window;
use nv_workspace::instance::{Claim, Instance, Request};
use std::{ffi::OsString, rc::Rc};

fn main() {
    let mut args: Vec<OsString> = std::env::args_os().skip(1).collect();
    // Codex starts an MCP server that has `env` as this binary's exec shim: before anything
    // else, since its stdout is the server's MCP channel.
    if args
        .first()
        .is_some_and(|a| a == nv_adapters::mcp_exec::EXEC_MCP_ARG)
    {
        std::process::exit(nv_adapters::mcp_exec::main(&args[1..]));
    }
    // RUST_LOG when set, else info (keymap load reports, skipped keybindings).
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();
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
    // A Dock click with no window open opens an empty one (MAIN 1141444).
    application.on_reopen(nv_window::reopen);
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
            // The parity capture may run beside the user's notvscode: it reads the state and
            // writes none of it.
            if std::env::var_os(nv_window::BOUNDS_ENV).is_some() {
                nv_shell::folder::load_storage_read_only(cx, path);
            } else {
                nv_shell::load_storage(cx, path);
            }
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
        // does (`getEmptyWindowBackups`). The trust mementos of workspaces that are gone go.
        if let Some(root) = nv_workspace::Storage::default_path()
            .and_then(|p| p.parent().map(|d| d.join("Backups")))
        {
            nv_shell::hot_exit::install_backups(cx, root, session_enabled(&env));
            if session_enabled(&env) {
                nv_shell::hot_exit::prune_backups(cx);
                nv_shell::trust::prune_workspace_trust(cx);
                plans =
                    with_empty_window_backups(plans, nv_shell::hot_exit::empty_window_backups(cx));
            }
        }
        // NOTVSCODE_BACKGROUND=1: open behind the user's apps without activating (captures).
        let background = std::env::var_os(nv_window::BACKGROUND_ENV).is_some_and(|v| v == "1");
        cx.set_global(nv_window::WindowEnv {
            bounds_spec: env.bounds.clone(),
            background,
        });
        for plan in plans {
            nv_window::open_workbench_window(cx, plan, None);
        }
        // Later launches hand their paths to this process, which opens them like its own.
        if let Some(instance) = instance {
            let open: nv_shell::instance::OpenWindow = Rc::new(|cx, plan| {
                nv_window::open_workbench_window(cx, plan, None);
            });
            nv_shell::instance::serve(instance, open, cx);
        }
        // Opened a frame later when they arrive while the app is busy (a nested run loop).
        nv_shell::open_paths::serve_urls(urls_rx, cx);
        // Every way out ends here, the OS's too (Dock > Quit, logout, restart), which reach no
        // shutdown of the windows: their unsaved text is backed up and the session kept.
        cx.on_app_quit(|cx| {
            nv_shell::hot_exit::on_app_quit(cx);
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
