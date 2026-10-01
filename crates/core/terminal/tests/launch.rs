//! Which shell a new terminal runs, where, and with what environment: VS Code's default
//! profile resolution, `getCwd` and `createTerminalEnvironment` on macOS.
use nv_settings::{SettingsStore, TerminalSettings};
use nv_terminal::{Launch, LaunchContext, default_launch, launch_cwd};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

fn settings(user: &str) -> TerminalSettings {
    let mut store = SettingsStore::new();
    store.set_user(Some(user)).unwrap();
    store.settings().terminal.clone()
}

fn ctx(shell: &str) -> LaunchContext {
    LaunchContext {
        workspace: Some(PathBuf::from("/work/space")),
        home: Some(PathBuf::from("/Users/me")),
        system_shell: Some(shell.to_string()),
        path: Some("/nonexistent:/bin:/usr/bin".into()),
        lang: None,
        version: "0.1.0".into(),
        env: None,
    }
}

#[test]
fn without_a_default_profile_the_matching_profile_starts() {
    // VS Code `_getUnresolvedFallbackDefaultProfile`: the first available profile whose
    // shell has the system shell's name, so zsh and bash start as the `-l` profiles, found
    // on PATH.
    let l = default_launch(&settings("{}"), &ctx("/bin/zsh"));
    assert_eq!(
        (l.program.as_str(), l.args.as_slice()),
        ("/bin/zsh", &["-l".to_string()][..])
    );
    let l = default_launch(&settings("{}"), &ctx("/usr/local/bin/bash"));
    assert_eq!(
        (l.program.as_str(), l.args.as_slice()),
        ("/bin/bash", &["-l".to_string()][..]),
        "the bash profile, found on PATH"
    );
    // fish too, when it is on PATH (Homebrew's, say).
    let dir = tempfile::tempdir().unwrap();
    let fish = dir.path().join("fish");
    std::fs::write(&fish, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&fish, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let mut c = ctx("/opt/homebrew/bin/fish");
    c.path = Some(std::env::join_paths([dir.path(), Path::new("/bin")]).unwrap());
    let l = default_launch(&settings("{}"), &c);
    assert_eq!(l.program, fish.to_string_lossy());
    assert_eq!(l.args, ["-l"]);
    // A profile the user defines with that name wins, with its own arguments and env.
    let t = settings(
        r#"{"terminal.integrated.profiles.osx": {"zsh": {"path": "/bin/zsh", "args": ["-i"], "env": {"Z": "1"}}}}"#,
    );
    let l = default_launch(&t, &ctx("/bin/zsh"));
    assert_eq!(l.args, ["-i"]);
    assert_eq!(l.env.get("Z").map(String::as_str), Some("1"));
}

#[test]
fn without_a_matching_profile_the_system_shell_is_generated() {
    let l = default_launch(&settings("{}"), &ctx("/bin/sh"));
    assert_eq!(l.program, "/bin/sh");
    assert!(l.args.is_empty());
    // A removed zsh profile: zsh itself, as a login shell.
    let t = settings(r#"{"terminal.integrated.profiles.osx": {"zsh": null}}"#);
    let l = default_launch(&t, &ctx("/bin/zsh"));
    assert_eq!(
        (l.program.as_str(), l.args.as_slice()),
        ("/bin/zsh", &["--login".to_string()][..])
    );
    // `/bin/false` (no login shell) is bash, like VS Code's pty host.
    let l = default_launch(&settings("{}"), &ctx("/bin/false"));
    assert_eq!((l.program.as_str(), l.args.len()), ("/bin/bash", 1));
    // No $SHELL and no login shell: `sh`.
    let mut c = ctx("");
    c.system_shell = None;
    assert_eq!(default_launch(&settings("{}"), &c).program, "sh");
}

#[test]
fn the_default_profile_is_found_on_path_with_its_arguments() {
    let t = settings(r#"{"terminal.integrated.defaultProfile.osx": "zsh"}"#);
    let l = default_launch(&t, &ctx("/bin/sh"));
    assert_eq!(l.program, "/bin/zsh");
    assert_eq!(l.args, ["-l"]);
}

#[test]
fn an_unavailable_or_unknown_default_profile_falls_back_to_the_system_shell() {
    let t = settings(r#"{"terminal.integrated.defaultProfile.osx": "fish"}"#);
    let l = default_launch(&t, &ctx("/bin/zsh"));
    assert_eq!(
        (l.program.as_str(), l.args.as_slice()),
        ("/bin/zsh", &["-l".to_string()][..])
    );
    let t = settings(r#"{"terminal.integrated.defaultProfile.osx": "nope"}"#);
    assert_eq!(default_launch(&t, &ctx("/bin/zsh")).program, "/bin/zsh");
}

#[test]
fn profile_paths_are_tried_in_order() {
    let t = settings(
        r#"{
        "terminal.integrated.defaultProfile.osx": "mine",
        "terminal.integrated.profiles.osx": {
            "mine": { "path": ["/nope/fish", "sh"], "args": ["-e"], "env": { "MINE": "1" } }
        }
    }"#,
    );
    let l = default_launch(&t, &ctx("/bin/zsh"));
    assert_eq!(l.program, "/bin/sh");
    assert_eq!(l.args, ["-e"]);
    assert_eq!(l.env.get("MINE").map(String::as_str), Some("1"));
}

#[test]
fn the_folder_is_the_setting_else_the_workspace_else_home() {
    let c = ctx("/bin/zsh");
    assert_eq!(
        launch_cwd(&settings("{}"), &c),
        Some(PathBuf::from("/work/space"))
    );
    let t = settings(r#"{"terminal.integrated.cwd": "/tmp"}"#);
    assert_eq!(launch_cwd(&t, &c), Some(PathBuf::from("/tmp")));
    let t = settings(r#"{"terminal.integrated.cwd": "sub/dir"}"#);
    assert_eq!(
        launch_cwd(&t, &c),
        Some(PathBuf::from("/work/space/sub/dir"))
    );
    let mut no_folder = ctx("/bin/zsh");
    no_folder.workspace = None;
    assert_eq!(launch_cwd(&t, &no_folder), Some(PathBuf::from("/Users/me")));
    assert_eq!(
        default_launch(&settings("{}"), &no_folder).cwd.as_deref(),
        Some(Path::new("/Users/me"))
    );
}

#[test]
fn the_folder_setting_expands_variables() {
    // VS Code resolves `terminal.integrated.cwd` with the configuration resolver.
    let mut c = ctx("/bin/zsh");
    c.env = Some(BTreeMap::from([("PROJ".to_string(), "/p/q".to_string())]));
    let cwd = |value: &str, c: &LaunchContext| {
        let t = settings(&format!(r#"{{"terminal.integrated.cwd": {value:?}}}"#));
        launch_cwd(&t, c)
    };
    assert_eq!(
        cwd("${workspaceFolder}/sub", &c),
        Some(PathBuf::from("/work/space/sub"))
    );
    assert_eq!(
        cwd(
            "${userHome}${/}src${pathSeparator}${workspaceFolderBasename}",
            &c
        ),
        Some(PathBuf::from("/Users/me/src/space"))
    );
    assert_eq!(cwd("${env:PROJ}/x", &c), Some(PathBuf::from("/p/q/x")));
    // An unset variable is empty; an unknown one is left as written.
    assert_eq!(
        cwd("${env:NOT_SET_ANYWHERE}sub", &c),
        Some(PathBuf::from("/work/space/sub"))
    );
    assert_eq!(
        cwd("${nope}", &c),
        Some(PathBuf::from("/work/space/${nope}"))
    );
    // So is an unclosed one.
    assert_eq!(cwd("a/${b", &c), Some(PathBuf::from("/work/space/a/${b")));
    // Without a folder `${workspaceFolder}` cannot resolve, so the folder is home.
    c.workspace = None;
    assert_eq!(
        cwd("${workspaceFolder}/sub", &c),
        Some(PathBuf::from("/Users/me"))
    );
}

#[test]
fn the_environment_has_the_terminal_keys_and_the_settings() {
    let t = settings(r#"{"terminal.integrated.env.osx": {"EDITOR": "vim", "PAGER": null}}"#);
    let l: Launch = default_launch(&t, &ctx("/bin/zsh"));
    let get = |k: &str| l.env.get(k).map(String::as_str);
    assert_eq!(get("TERM"), Some("xterm-256color"));
    assert_eq!(get("COLORTERM"), Some("truecolor"));
    assert_eq!(get("TERM_PROGRAM"), Some("notvscode"));
    assert_eq!(get("TERM_PROGRAM_VERSION"), Some("0.1.0"));
    assert_eq!(get("EDITOR"), Some("vim"));
    assert_eq!(l.env_remove, ["PAGER"]);
}

#[test]
fn lang_is_set_like_detect_locale() {
    let auto = settings("{}");
    let with_lang = |lang: Option<&str>| {
        let mut c = ctx("/bin/zsh");
        c.lang = lang.map(str::to_string);
        c
    };
    let lang =
        |t: &TerminalSettings, c: &LaunchContext| default_launch(t, c).env.get("LANG").cloned();
    assert_eq!(
        lang(&auto, &with_lang(None)).as_deref(),
        Some("en_US.UTF-8")
    );
    assert_eq!(
        lang(&auto, &with_lang(Some("C"))).as_deref(),
        Some("en_US.UTF-8")
    );
    assert_eq!(lang(&auto, &with_lang(Some("de_DE.UTF-8"))), None);
    assert_eq!(lang(&auto, &with_lang(Some("ja_JP.eucJP"))), None);
    let off = settings(r#"{"terminal.integrated.detectLocale": "off"}"#);
    assert_eq!(lang(&off, &with_lang(None)), None);
    let on = settings(r#"{"terminal.integrated.detectLocale": "on"}"#);
    assert_eq!(
        lang(&on, &with_lang(Some("de_DE.UTF-8"))).as_deref(),
        Some("en_US.UTF-8")
    );
    // A LANG the settings remove is absent: `auto` sets it, and it is not removed after.
    let removed = settings(r#"{"terminal.integrated.env.osx": {"LANG": null}}"#);
    let l = default_launch(&removed, &with_lang(Some("de_DE.UTF-8")));
    assert_eq!(l.env.get("LANG").map(String::as_str), Some("en_US.UTF-8"));
    assert!(!l.env_remove.contains(&"LANG".to_string()));
    // A LANG from the settings counts as the inherited one.
    let set = settings(r#"{"terminal.integrated.env.osx": {"LANG": "fr_FR.UTF-8"}}"#);
    assert_eq!(lang(&set, &with_lang(None)).as_deref(), Some("fr_FR.UTF-8"));
}

#[test]
fn the_command_line_is_quoted_like_vs_code() {
    let l = Launch {
        program: "/bin/zsh".into(),
        args: vec!["-l".into(), "-i".into()],
        ..Launch::default()
    };
    assert_eq!(l.command_line(), "/bin/zsh '-l', '-i'");
    assert_eq!(
        Launch {
            program: "/bin/sh".into(),
            ..Launch::default()
        }
        .command_line(),
        "/bin/sh"
    );
}

#[test]
fn the_current_context_reads_this_process() {
    let c = LaunchContext::current(Some(PathBuf::from("/w")), "9.9");
    assert_eq!(c.workspace.as_deref(), Some(Path::new("/w")));
    assert_eq!(c.version, "9.9");
    // Every macOS account has a login shell, whether or not $SHELL is set.
    assert!(c.system_shell.is_some_and(|s| s.starts_with('/')));
}

/// A timeout for a probe that should finish: macOS can take seconds to first run a new
/// script while it assesses it, more with several at once.
const SLOW: Duration = Duration::from_secs(20);

fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    path
}

#[test]
fn the_login_shells_environment_is_read_with_a_timeout() {
    use nv_terminal::shell_env::{ShellEnvError, resolve};
    let dir = tempfile::tempdir().unwrap();
    // A "login shell" whose rc file prints noise and sets variables, then runs `-i -l -c`'s
    // command. It knows it is the probe (VS Code's `VSCODE_RESOLVING_ENVIRONMENT`).
    let shell = script(
        dir.path(),
        "rcsh",
        "echo 'welcome to rcsh'\n[ \"$VSCODE_RESOLVING_ENVIRONMENT\" = 1 ] && export PROBED=yes\n\
         export FROM_RC=yes XDG_RUNTIME_DIR=/run/x\nexport PATH=\"/opt/fake/bin:$PATH\"\n\
         [ \"$1 $2 $3\" = '-i -l -c' ] && exec /bin/sh -c \"$4\"",
    );
    let env = resolve(&shell, SLOW).unwrap();
    assert_eq!(env.get("FROM_RC").map(String::as_str), Some("yes"));
    assert_eq!(env.get("PROBED").map(String::as_str), Some("yes"));
    assert!(env["PATH"].starts_with("/opt/fake/bin:"), "{}", env["PATH"]);
    for dropped in [
        "SHLVL",
        "PWD",
        "VSCODE_RESOLVING_ENVIRONMENT",
        "XDG_RUNTIME_DIR",
    ] {
        assert!(!env.contains_key(dropped), "{dropped}");
    }
    // One that hangs is given up on, and killed.
    let hang = script(dir.path(), "hangsh", "sleep 30");
    let started = Instant::now();
    assert_eq!(
        resolve(&hang, Duration::from_millis(300)),
        Err(ShellEnvError::Timeout)
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    // One that is not there, that fails, or that prints nothing (VS Code: `{}`).
    assert!(matches!(
        resolve(Path::new("/nope/sh"), Duration::from_secs(1)),
        Err(ShellEnvError::Failed(_))
    ));
    let failing = script(dir.path(), "failsh", "exit 3");
    assert_eq!(
        resolve(&failing, SLOW),
        Err(ShellEnvError::Exit {
            code: Some(3),
            signal: None
        })
    );
    // One whose job holds its output open after it exits.
    let held = script(dir.path(), "heldsh", "sleep 30 &\nexit 3");
    assert_eq!(
        resolve(&held, SLOW),
        Err(ShellEnvError::Exit {
            code: Some(3),
            signal: None
        })
    );
    let quiet = script(dir.path(), "quietsh", "exit 0");
    assert_eq!(resolve(&quiet, SLOW), Ok(BTreeMap::new()));
}

/// Whether process `pid` runs, waiting up to 2 s for it to go.
fn still_runs(pid: libc::pid_t) -> bool {
    !(0..200).any(|_| {
        // SAFETY: signal 0 only checks that the process exists.
        let gone = unsafe { libc::kill(pid, 0) } != 0;
        if !gone {
            std::thread::sleep(Duration::from_millis(10));
        }
        gone
    })
}

/// Kills the processes whose ids a test's shell wrote to `file`, when the test ends or fails.
struct KillPids<'a>(&'a Path);

impl Drop for KillPids<'_> {
    fn drop(&mut self) {
        for pid in std::fs::read_to_string(self.0)
            .unwrap_or_default()
            .split_whitespace()
            .filter_map(|p| p.parse::<libc::pid_t>().ok())
        {
            // SAFETY: the ids are the test's own shell and job (the kill of one that is gone
            // fails and does nothing).
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
    }
}

#[test]
fn the_probe_shell_is_killed_once_the_environment_is_read() {
    // Its rc files' jobs live on, as in VS Code.
    let dir = tempfile::tempdir().unwrap();
    let pids = dir.path().join("pids");
    // Whatever happens, no process outlives the test.
    let _cleanup = KillPids(&pids);
    // The shell prints the environment, then stays (as `sleep`, with the shell's id) until
    // it is killed.
    let shell = script(
        dir.path(),
        "lingersh",
        &format!(
            "sleep 30 &\necho $$ $! > '{}'\nexec /bin/sh -c \"$4; exec sleep 30\"",
            pids.display()
        ),
    );
    let started = Instant::now();
    assert!(nv_terminal::shell_env::resolve(&shell, SLOW).is_ok());
    assert!(started.elapsed() < Duration::from_secs(25));
    let text = std::fs::read_to_string(&pids).unwrap();
    let pids: Vec<libc::pid_t> = text
        .split_whitespace()
        .map(|p| p.parse().unwrap())
        .collect();
    let (shell, job) = (pids[0], pids[1]);
    assert!(still_runs(job), "the rc file's job was killed");
    assert!(!still_runs(shell), "the shell still runs");
}

#[test]
fn a_shell_whose_output_does_not_end_after_it_exits_is_a_failed_read() {
    // Its job holds the output open and nothing was printed: the read did not finish, so
    // it is reported rather than taken as an empty environment.
    let dir = tempfile::tempdir().unwrap();
    let shell = script(dir.path(), "stallsh", "sleep 30 &\nexit 0");
    let err = nv_terminal::shell_env::resolve(&shell, SLOW).unwrap_err();
    assert!(
        matches!(err, nv_terminal::shell_env::ShellEnvError::Failed(_)),
        "{err:?}"
    );
    assert!(
        err.to_string()
            .starts_with("Unable to resolve your shell environment: "),
        "{err}"
    );
}

#[test]
fn csh_and_tcsh_are_probed_with_their_own_flags() {
    // VS Code runs csh and tcsh with `-ic`: tcsh rejects `-l` with other flags. Each runs
    // under its own name with an empty home, so no rc file of the machine's is read.
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    for shell in ["tcsh", "csh"] {
        let real = Path::new("/bin").join(shell);
        if !real.exists() {
            eprintln!("{} is not installed", real.display());
            continue;
        }
        let bin = dir.path().join(shell);
        std::fs::create_dir(&bin).unwrap();
        let wrapper = script(
            &bin,
            shell,
            &format!(
                "[ \"$1\" = -ic ] || exit 9\nHOME='{}' exec {} \"$@\"",
                home.display(),
                real.display()
            ),
        );
        let env = nv_terminal::shell_env::resolve(&wrapper, SLOW)
            .unwrap_or_else(|err| panic!("{shell}: {err}"));
        assert_eq!(
            env.get("HOME").map(PathBuf::from),
            Some(home.clone()),
            "{shell}"
        );
        assert!(env.contains_key("PATH"), "{shell}: {env:?}");
    }
}

#[test]
fn terminals_start_from_the_login_shells_environment() {
    let dir = tempfile::tempdir().unwrap();
    let fish = script(dir.path(), "fish", "exit 0");
    let env: BTreeMap<String, String> = [
        ("PATH", format!("{}:/bin:/usr/bin", dir.path().display())),
        ("FROM_RC", "yes".to_string()),
        ("SHELL", "/opt/homebrew/bin/fish".to_string()),
        ("LANG", "de_DE.UTF-8".to_string()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect();
    let c = LaunchContext::with_env(Some(PathBuf::from("/w")), "0.1.0", Some(env));
    assert_eq!(c.system_shell.as_deref(), Some("/opt/homebrew/bin/fish"));
    assert_eq!(c.lang.as_deref(), Some("de_DE.UTF-8"));
    // fish is found on the shell's PATH, and the terminal gets the shell's variables.
    let t = settings(r#"{"terminal.integrated.env.osx": {"FROM_RC": "settings win"}}"#);
    let l = default_launch(&t, &c);
    assert_eq!(l.program, fish.to_string_lossy());
    assert_eq!(l.args, ["-l"]);
    assert_eq!(
        l.env.get("FROM_RC").map(String::as_str),
        Some("settings win")
    );
    assert!(l.env["PATH"].starts_with(&dir.path().display().to_string()));
    assert_eq!(
        l.env.get("TERM").map(String::as_str),
        Some("xterm-256color")
    );
    // Without one, this process's environment is inherited as before.
    let plain = LaunchContext::with_env(None, "0.1.0", None);
    assert_eq!(plain.path, std::env::var_os("PATH"));
    assert!(!default_launch(&t, &plain).env.contains_key("PATH"));
}
