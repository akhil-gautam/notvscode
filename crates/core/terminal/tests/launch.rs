//! Which shell a new terminal runs, where, and with what environment: VS Code's default
//! profile resolution, `getCwd` and `createTerminalEnvironment` on macOS.
use nv_settings::{SettingsStore, TerminalSettings};
use nv_terminal::{Launch, LaunchContext, default_launch, launch_cwd};
use std::path::{Path, PathBuf};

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
    }
}

#[test]
fn without_a_default_profile_zsh_and_bash_start_as_login_shells() {
    let l = default_launch(&settings("{}"), &ctx("/bin/zsh"));
    assert_eq!(
        (l.program.as_str(), l.args.as_slice()),
        ("/bin/zsh", &["--login".to_string()][..])
    );
    let l = default_launch(&settings("{}"), &ctx("/usr/local/bin/bash"));
    assert_eq!(l.args, ["--login"]);
    let l = default_launch(&settings("{}"), &ctx("/bin/sh"));
    assert!(l.args.is_empty());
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
    assert_eq!((l.program.as_str(), l.args.len()), ("/bin/zsh", 1));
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
