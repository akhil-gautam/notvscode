use gpui::App;
use notvscode_launch::hooks::{
    Decision, VersionInfo, crash_context, decide, log_home, log_setup, shell_command_env,
    startup_words, stdin_file, wait_for_marker, wait_marker, with_extra_words, without_stdin_dash,
};
use notvscode_launch::{Env, session_enabled, windows_to_open, with_empty_window_backups};
use nv_launch::cli;
use nv_shell::window as nv_window;
use nv_workspace::instance::{Claim, Instance, Request};
use std::{
    ffi::OsString,
    io::IsTerminal,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

fn main() {
    let raw: Vec<OsString> = std::env::args_os().skip(1).collect();
    // Codex starts an MCP server that has `env` as this binary's exec shim: MUST stay the very
    // first statement of `main()`, before pre-audit R1's order (`VersionInfo`, `cli::parse` /
    // `decide`, stdin, `--wait`, `claim_instance`, `primary_log_setup`), since stdout is the
    // server's JSON-RPC channel and any warning, log or instance hand-off breaks MCP startup.
    if raw
        .first()
        .is_some_and(|a| a == nv_adapters::mcp_exec::EXEC_MCP_ARG)
    {
        std::process::exit(nv_adapters::mcp_exec::main(&raw[1..]));
    }
    let probe_env = std::env::var("NOTVSCODE_PROBE").ok();
    let probe_startup =
        notvscode_launch::probe::startup_plan(probe_env.as_deref(), cfg!(feature = "probe"));
    if probe_startup.active {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        if let Err(msg) = notvscode_launch::probe::probe_home_refusal(
            home.as_deref(),
            notvscode_launch::probe::passwd_home_dir().as_deref(),
        ) {
            eprintln!("notvscode probe: {msg}");
            if let Some(out) = std::env::var_os("NOTVSCODE_PROBE_OUT").map(PathBuf::from) {
                let report =
                    notvscode_launch::probe::startup_refusal_report(probe_env.as_deref(), &msg);
                let _ = notvscode_launch::probe::write_report_file(&out, &report);
            }
            std::process::exit(3);
        }
    }
    // The order is pre-audit R1's: the command line first (help, version and a goto format
    // error touch nothing), then stdin and --wait as `cli.js` does them, then the instance
    // claim, and only then the log and the crash hook, in the primary.
    let version = VersionInfo::current();
    let args = match decide(
        cli::parse(raw.iter().cloned()),
        &version,
        terminal_columns(),
    ) {
        Decision::Exit {
            stdout,
            stderr,
            code,
        } => {
            print!("{stdout}");
            eprint!("{stderr}");
            std::process::exit(code)
        }
        Decision::Run(args) => args,
    };
    for warning in &args.warnings {
        eprintln!("{warning}");
    }
    let (words, stdin_path) = with_stdin(raw, &args);
    if args.wait && args.wait_marker.is_none() {
        let code = wait_for_files(&words, args.verbose);
        if let Some(path) = stdin_path {
            let _ = std::fs::remove_file(path);
        }
        std::process::exit(code);
    }
    let args = cli::parse(words.iter().cloned()).unwrap_or(args);
    // Before anything reads or writes the user data (the backups' housekeeping, the empty
    // windows' backups, the session): a launch while notvscode runs hands its words over and
    // exits here.
    let instance = if probe_startup.skip_instance {
        None
    } else {
        claim_instance(&words)
    };
    // The primary: the log file and the crash report (`~/Library/Logs/notvscode`).
    // A pinned window (`NOTVSCODE_WINDOW_BOUNDS`, parity capture) is not the primary: it uses
    // stderr-only logging and installs no crash hook (AM-7E-C1-1).
    primary_log_setup(|k| std::env::var_os(k)).install(crash_context(&version, &os_version()));
    // The login shell's environment (language servers' `PATH`) is read while the app starts.
    if !probe_startup.skip_shell_env {
        nv_lsp::shell_env::start_capture();
    }
    // Every git process gets the empty askpass and editor: nothing may wait for a prompt.
    if !probe_startup.skip_askpass {
        install_git_askpass();
    }
    // `--disable-workspace-trust` turns Workspace Trust off for the session.
    let trust_disabled = args.disable_workspace_trust;
    let cwd = std::env::current_dir().unwrap_or_default();
    let launch = nv_launch::urls::plan_from_args(&args, &cwd, &|p: &Path| p.is_dir());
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
        // Shell Command: Install 'notvscode' command in PATH (the real /usr/local/bin).
        let exe = std::env::current_exe().unwrap_or_default();
        nv_shell::shell_command::set_env(shell_command_env(&exe), cx);
        if trust_disabled {
            nv_shell::trust::disable_workspace_trust(cx);
        }
        nv_shell::settings::enable_file_watching(cx);
        let agent_host = if probe_startup.stub_agents {
            notvscode_launch::probe::empty_agents_global()
        } else {
            nv_shell::chat::AgentHostGlobal::installed()
        };
        cx.set_global(agent_host);
        if !probe_startup.stub_agents {
            cx.set_global(nv_shell::git_photos::Photos::installed());
            if let Some(extensions) = nv_shell::extensions::Extensions::of_user() {
                nv_shell::extensions::load_extensions(extensions, cx);
            }
        }
        nv_shell::terminal_panel::enable_pty(cx);
        nv_shell::exthost_pages::enable_pages(cx);
        nv_shell::exthost_accounts::enable_keychain(cx);
        nv_shell::keyboard::use_system_layout(cx);
        nv_shell::lsp::enable_language_servers(cx);
        if let Some(path) = nv_shell::user_keybindings_path() {
            nv_shell::load_user_keybindings(cx, &path);
        }
        if let Some(path) = nv_settings::user_settings_path() {
            nv_shell::load_user_settings(cx, path);
        }
        nv_shell::snippets::load_user_snippets(cx, nv_shell::snippets::user_snippets_dir());
        if let Some(path) = nv_workspace::Storage::default_path() {
            // The parity capture may run beside the user's notvscode: it reads the state and
            // writes none of it.
            if std::env::var_os(nv_window::BOUNDS_ENV).is_some() || probe_startup.skip_session {
                nv_shell::folder::load_storage_read_only(cx, path);
            } else {
                nv_shell::load_storage(cx, path);
            }
        }

        // Which windows open: the command line and the saved session (`window.restoreWindows`).
        // A pinned window (NOTVSCODE_WINDOW_BOUNDS, the parity capture) restores nothing and
        // writes no session.
        let settings = nv_shell::settings::app_settings(cx);
        let mut env = Env::from_process(&settings);
        let window_bounds_spec = env.bounds.clone();
        let restore_sessions = session_enabled(&env) && !probe_startup.skip_session;
        if probe_startup.skip_session {
            env.bounds = Some(String::new());
            env.restore = nv_workspace::session::RestoreSetting::None;
        }
        if !restore_sessions {
            nv_shell::session::disable_session_writes(cx);
        }
        let storage = nv_shell::folder::storage(cx).cloned().unwrap_or_default();
        // The plan's paths, never the raw words: an option is never a path (R1).
        let mut plans = windows_to_open(&startup_words(&launch), &storage, &env);
        // Hot exit: backups of unsaved files live next to `storage.json`. A pinned window
        // (the parity capture) writes none. Nothing is deleted here but folders that hold no
        // backup: a folder's backups wait until that folder is opened again, and a window
        // without a folder that left backups opens again, as VS Code's `BackupMainService`
        // does (`getEmptyWindowBackups`). The trust mementos of workspaces that are gone go.
        if let Some(root) = nv_workspace::Storage::default_path()
            .and_then(|p| p.parent().map(|d| d.join("Backups")))
        {
            nv_shell::hot_exit::install_backups(cx, root, restore_sessions);
            if restore_sessions && !probe_startup.skip_backup_prune {
                nv_shell::hot_exit::prune_backups(cx);
            }
            if restore_sessions && !probe_startup.skip_trust_prune {
                nv_shell::trust::prune_workspace_trust(cx);
            }
            if restore_sessions {
                plans =
                    with_empty_window_backups(plans, nv_shell::hot_exit::empty_window_backups(cx));
            }
        }
        // NOTVSCODE_BACKGROUND=1: open behind the user's apps without activating (captures).
        let background = std::env::var_os(nv_window::BACKGROUND_ENV).is_some_and(|v| v == "1");
        cx.set_global(nv_window::WindowEnv {
            bounds_spec: window_bounds_spec,
            background,
            full_frame_rate: probe_startup.active,
        });
        let mut opened = Vec::new();
        for plan in plans {
            if let Some(window) = nv_window::open_workbench_window(cx, plan.clone(), None) {
                opened.push((plan, window));
            }
        }
        if let Some((_, first_window)) = opened.first() {
            notvscode_launch::probe::start_if_requested(first_window, cx);
        } else if probe_startup.active {
            eprintln!("notvscode probe: no workbench window opened");
            if let Some(out) = std::env::var_os("NOTVSCODE_PROBE_OUT").map(PathBuf::from) {
                let report = notvscode_launch::probe::startup_refusal_report(
                    probe_env.as_deref(),
                    "no workbench window opened",
                );
                let _ = notvscode_launch::probe::write_report_file(&out, &report);
            }
            std::process::exit(3);
        }
        // `-g` positions, `-d` and `--wait` on the windows that opened.
        nv_shell::open_paths::after_launch(&opened, &launch, cx);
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
            // Launches waiting on files (`--wait`) return.
            nv_shell::open_paths::delete_wait_markers(cx);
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

/// Base directory for the git askpass scripts, or `None` for a pinned parity window
/// (`NOTVSCODE_WINDOW_BOUNDS`), which must not write under `~/Library/Application Support/notvscode`
/// (without them git falls back to `true` via `nv_git::askpass::env`).
fn git_askpass_base(
    env_var: impl Fn(&str) -> Option<OsString>,
    settings_path: Option<PathBuf>,
) -> Option<PathBuf> {
    if env_var(nv_window::BOUNDS_ENV).is_some() {
        return None;
    }
    settings_path.and_then(|p| p.parent().map(Path::to_path_buf))
}

/// Install the empty askpass scripts beside the user's settings; without them git falls back
/// to `true` (`nv_git::askpass::env`). Skipped in pinned parity windows (`NOTVSCODE_WINDOW_BOUNDS`).
fn install_git_askpass() {
    let Some(base) = git_askpass_base(|k| std::env::var_os(k), nv_settings::user_settings_path())
    else {
        return;
    };
    match nv_git::askpass::Askpass::install(&base) {
        Ok(askpass) => nv_git::askpass::set(askpass),
        Err(e) => tracing::warn!("cannot install the git askpass scripts in {base:?}: {e}"),
    }
}

/// `-` with stdin not a terminal: stdin goes into a temporary file that opens in its place
/// (`cli.js`; it prints where). With stdin a terminal the `-` is dropped. Returns the words to
/// launch with and the file.
fn with_stdin(raw: Vec<OsString>, args: &cli::Args) -> (Vec<OsString>, Option<PathBuf>) {
    if !args.stdin {
        return (raw, None);
    }
    let words = without_stdin_dash(&raw);
    if std::io::stdin().is_terminal() {
        return (words, None);
    }
    match stdin_file(&std::env::temp_dir(), &mut std::io::stdin().lock()) {
        Ok(path) => {
            println!("Reading from stdin via: {}", path.display());
            let words = with_extra_words(&words, &[path.clone().into_os_string()]);
            (words, Some(path))
        }
        Err(e) => {
            println!("Failed to create file to read via stdin: {e}");
            (words, None)
        }
    }
}

/// `--wait` (`cli.js`): a marker file, the app started with `--waitMarkerFilePath` beside it,
/// and this process returns once the marker is gone (the files closed) or the app failed. The
/// app either is the instance or hands the files to the running one and exits 0.
fn wait_for_files(words: &[OsString], verbose: bool) -> i32 {
    use std::os::unix::process::CommandExt;
    let marker = match wait_marker(&std::env::temp_dir()) {
        Ok(marker) => marker,
        Err(e) => {
            eprintln!("Failed to create marker file for --wait: {e}");
            return 1;
        }
    };
    if verbose {
        println!("Marker file for --wait created: {}", marker.display());
    }
    let words = with_extra_words(
        words,
        &[
            "--waitMarkerFilePath".into(),
            marker.clone().into_os_string(),
        ],
    );
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            eprintln!("{e}");
            let _ = std::fs::remove_file(&marker);
            return 1;
        }
    };
    let output = || {
        if verbose {
            std::process::Stdio::inherit()
        } else {
            std::process::Stdio::null()
        }
    };
    let child = std::process::Command::new(exe)
        .args(&words)
        .stdin(std::process::Stdio::null())
        .stdout(output())
        .stderr(output())
        // Its own process group: a Ctrl-C of the waiting shell does not end the app.
        .process_group(0)
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(e) => {
            eprintln!("{e}");
            let _ = std::fs::remove_file(&marker);
            return 1;
        }
    };
    record_wait_child_pid(child.id());
    let code = wait_for_marker(
        &marker,
        || {
            child
                .try_wait()
                .ok()
                .flatten()
                .map(|s| s.code().unwrap_or(1))
        },
        Duration::from_millis(250),
    );
    let _ = std::fs::remove_file(&marker);
    code
}

/// `process.stdout.columns` when stdout is a terminal, else 80 (`Br`).
fn terminal_columns() -> usize {
    if !std::io::stdout().is_terminal() {
        return 80;
    }
    // SAFETY: TIOCGWINSZ writes a `winsize` into the struct we pass.
    let mut size: libc::winsize = unsafe { std::mem::zeroed() };
    let ok = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut size) } == 0;
    if ok && size.ws_col > 0 {
        size.ws_col as usize
    } else {
        80
    }
}

/// `kern.osproductversion` (`15.1`), for the crash report.
fn os_version() -> String {
    let mut buf = [0u8; 64];
    let mut len = buf.len();
    // SAFETY: the name is NUL-terminated and `len` is the buffer's size.
    let rc = unsafe {
        libc::sysctlbyname(
            c"kern.osproductversion".as_ptr(),
            buf.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return String::new();
    }
    String::from_utf8_lossy(&buf[..len.min(buf.len())])
        .trim_end_matches('\0')
        .to_string()
}

/// Builds the primary logging setup from the process environment. A pinned window
/// (`NOTVSCODE_WINDOW_BOUNDS`) gets stderr-only logging (`log_dir == None`) and no crash hook.
fn primary_log_setup(
    env_var: impl Fn(&str) -> Option<OsString>,
) -> notvscode_launch::hooks::LogSetup {
    let bounds_set = env_var(nv_window::BOUNDS_ENV).is_some();
    let filter = env_var("RUST_LOG")
        .and_then(|v| v.into_string().ok())
        .unwrap_or_else(|| "info".to_string());
    let home = env_var("HOME").map(PathBuf::from);
    log_setup(log_home(bounds_set, home.as_deref()), &filter)
}

/// Test-only seam (`single_instance` integration test): records the `--wait` child pid so
/// `WaitChildGuard` can verify ownership and clean up on test failure. Compiled out in release
/// builds (`#[cfg(debug_assertions)]`).
#[cfg(debug_assertions)]
fn record_wait_child_pid(pid: u32) {
    record_wait_child_pid_for(true, |k| std::env::var_os(k), pid);
}

#[cfg(not(debug_assertions))]
fn record_wait_child_pid(_pid: u32) {}

#[cfg(any(debug_assertions, test))]
fn record_wait_child_pid_for(
    debug_assertions: bool,
    env_var: impl Fn(&str) -> Option<OsString>,
    pid: u32,
) {
    if !debug_assertions {
        return;
    }
    if let Some(pid_file) = env_var("NV_TEST_WAIT_CHILD_PID_FILE") {
        let _ = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(pid_file)
            .and_then(|mut f| std::io::Write::write_all(&mut f, pid.to_string().as_bytes()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_window_skips_git_askpass_install() {
        let tmp = tempfile::tempdir().unwrap();
        let app_support = tmp.path().join("Library/Application Support/notvscode");
        let settings_path = app_support.join("settings.json");

        for val in ["36,41,1440,900", ""] {
            let base = git_askpass_base(
                |k| (k == nv_window::BOUNDS_ENV).then(|| OsString::from(val)),
                Some(settings_path.clone()),
            );
            assert_eq!(
                base, None,
                "pinned window (BOUNDS={val:?}) must skip install_git_askpass"
            );
        }

        let base = git_askpass_base(|_| None, Some(settings_path));
        assert_eq!(base.as_deref(), Some(app_support.as_path()));
    }

    #[test]
    fn wait_child_pid_seam_is_disabled_in_release_builds() {
        let tmp = tempfile::tempdir().unwrap();
        let pid_file = tmp.path().join("wait-child.pid");
        let env_read = std::cell::Cell::new(false);

        record_wait_child_pid_for(
            false,
            |k| {
                env_read.set(true);
                (k == "NV_TEST_WAIT_CHILD_PID_FILE").then(|| pid_file.clone().into_os_string())
            },
            4242,
        );
        assert!(
            !env_read.get(),
            "release path must not even read NV_TEST_WAIT_CHILD_PID_FILE"
        );
        assert!(
            !pid_file.exists(),
            "release path must not write NV_TEST_WAIT_CHILD_PID_FILE"
        );

        // In debug builds, it writes the pid to a new file and refuses to overwrite an existing one.
        record_wait_child_pid_for(
            true,
            |k| (k == "NV_TEST_WAIT_CHILD_PID_FILE").then(|| pid_file.clone().into_os_string()),
            4242,
        );
        assert_eq!(std::fs::read_to_string(&pid_file).unwrap(), "4242");

        record_wait_child_pid_for(
            true,
            |k| (k == "NV_TEST_WAIT_CHILD_PID_FILE").then(|| pid_file.clone().into_os_string()),
            9999,
        );
        assert_eq!(
            std::fs::read_to_string(&pid_file).unwrap(),
            "4242",
            "seam must use create_new and never overwrite an existing file"
        );
    }

    #[test]
    fn main_primary_log_setup_skips_file_log_when_bounds_env_is_set() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");

        // Pinned window: NOTVSCODE_WINDOW_BOUNDS set (non-empty and empty alike) skips file log.
        for val in ["36,41,1440,900", ""] {
            let setup = primary_log_setup(|k| match k {
                k if k == nv_window::BOUNDS_ENV => Some(OsString::from(val)),
                "HOME" => Some(home.clone().into_os_string()),
                _ => None,
            });
            assert_eq!(
                setup.log_dir, None,
                "pinned window (BOUNDS={val:?}) must not open a log dir or install crash hook"
            );
            assert!(
                !home.join("Library").exists(),
                "pinned window (BOUNDS={val:?}) must not create ~/Library"
            );
        }

        // Normal primary launch: NOTVSCODE_WINDOW_BOUNDS unset opens the log under HOME.
        let setup = primary_log_setup(|k| match k {
            "HOME" => Some(home.clone().into_os_string()),
            _ => None,
        });
        assert_eq!(
            setup.log_dir.as_deref(),
            Some(home.join("Library/Logs/notvscode").as_path())
        );
        assert!(home.join("Library/Logs/notvscode/notvscode.log").is_file());
    }
}
