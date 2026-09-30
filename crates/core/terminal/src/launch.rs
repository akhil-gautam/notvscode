//! What a terminal runs: the shell, its arguments, starting folder and environment.
use nv_settings::{DetectLocale, TerminalSettings};
use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
};

/// A resolved shell launch (VS Code `IShellLaunchConfig`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launch {
    /// The shell: an absolute path, or a name looked up on `PATH`.
    pub program: String,
    pub args: Vec<String>,
    /// The starting folder; `None` inherits the app's.
    pub cwd: Option<PathBuf>,
    /// Variables set on top of the inherited environment.
    pub env: BTreeMap<String, String>,
    /// Inherited variables to remove (`terminal.integrated.env.osx` entries set to `null`).
    pub env_remove: Vec<String>,
}

impl Launch {
    /// The command line VS Code quotes in its exit messages: the program, then each
    /// argument as ` '<arg>'`, joined by commas (`/bin/zsh '-l'`).
    pub fn command_line(&self) -> String {
        let args: Vec<String> = self.args.iter().map(|a| format!(" '{a}'")).collect();
        format!("{}{}", self.program, args.join(","))
    }
}

/// What a launch depends on besides the settings: the window's folder and the process's
/// environment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaunchContext {
    /// The window's folder (VS Code's workspace root).
    pub workspace: Option<PathBuf>,
    pub home: Option<PathBuf>,
    /// `$SHELL`, else the user's login shell.
    pub system_shell: Option<String>,
    /// `PATH`, to find profile shells named without a folder.
    pub path: Option<OsString>,
    /// The inherited `LANG`.
    pub lang: Option<String>,
    /// `TERM_PROGRAM_VERSION`.
    pub version: String,
}

impl LaunchContext {
    /// The context of this process for a window showing `workspace`.
    pub fn current(workspace: Option<PathBuf>, version: &str) -> LaunchContext {
        let non_empty = |v: Option<std::ffi::OsString>| v.filter(|v| !v.is_empty());
        LaunchContext {
            workspace,
            home: non_empty(std::env::var_os("HOME")).map(PathBuf::from),
            system_shell: non_empty(std::env::var_os("SHELL"))
                .map(|s| s.to_string_lossy().into_owned())
                .or_else(crate::process::login_shell),
            path: std::env::var_os("PATH"),
            lang: std::env::var("LANG").ok(),
            version: version.to_string(),
        }
    }
}

/// VS Code's `terminal.integrated.defaultProfile.osx` when it names an available profile,
/// else the generated fallback: the system shell, as a login shell for zsh and bash
/// (`_getUnresolvedFallbackDefaultProfile`).
pub fn default_launch(settings: &TerminalSettings, ctx: &LaunchContext) -> Launch {
    let profile = settings
        .default_profile
        .as_deref()
        .and_then(|name| settings.profile(name))
        .and_then(|p| Some((first_available(&p.path, ctx.path.as_deref())?, p)));
    let (program, args, profile_env) = match profile {
        Some((program, p)) => (program, p.args.clone(), p.env.clone()),
        None => {
            let shell = ctx
                .system_shell
                .clone()
                .filter(|s| !s.is_empty() && s != "/bin/false")
                .unwrap_or_else(|| "sh".to_string());
            let name = Path::new(&shell)
                .file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let args = if name.contains("zsh") || name.contains("bash") {
                vec!["--login".to_string()]
            } else {
                Vec::new()
            };
            (shell, args, Vec::new())
        }
    };
    let mut launch = Launch {
        program,
        args,
        cwd: launch_cwd(settings, ctx),
        ..Launch::default()
    };
    // `createTerminalEnvironment`: the settings' variables, then the profile's, then the
    // keys every terminal gets.
    for (name, value) in settings.env.iter().chain(profile_env.iter()) {
        match value {
            Some(v) => {
                launch.env.insert(name.clone(), v.clone());
                launch.env_remove.retain(|n| n != name);
            }
            None => {
                launch.env.remove(name);
                if !launch.env_remove.contains(name) {
                    launch.env_remove.push(name.clone());
                }
            }
        }
    }
    let lang = launch.env.get("LANG").cloned().or_else(|| ctx.lang.clone());
    let set_lang = match settings.detect_locale {
        DetectLocale::On => true,
        DetectLocale::Off => false,
        DetectLocale::Auto => lang
            .as_deref()
            .is_none_or(|l| !(l.ends_with(".UTF-8") || l.ends_with(".utf8") || l.contains(".euc"))),
    };
    let env = &mut launch.env;
    env.insert("TERM".into(), "xterm-256color".into());
    env.insert("TERM_PROGRAM".into(), "notvscode".into());
    env.insert("TERM_PROGRAM_VERSION".into(), ctx.version.clone());
    if set_lang {
        // VS Code's `getLangEnvVariable` for its display language, English.
        env.insert("LANG".into(), "en_US.UTF-8".into());
    }
    env.insert("COLORTERM".into(), "truecolor".into());
    launch
}

/// VS Code `getCwd`: `terminal.integrated.cwd` (absolute, or relative to the folder), else
/// the folder, else home.
pub fn launch_cwd(settings: &TerminalSettings, ctx: &LaunchContext) -> Option<PathBuf> {
    let custom = settings.cwd.as_deref().and_then(|c| {
        let c = Path::new(c);
        if c.is_absolute() {
            Some(c.to_path_buf())
        } else {
            ctx.workspace.as_ref().map(|w| w.join(c))
        }
    });
    custom
        .or_else(|| ctx.workspace.clone())
        .or_else(|| ctx.home.clone())
}

/// The first of a profile's paths that is a file, looked up on `path` when it has no
/// folder (VS Code `validateProfilePaths`).
fn first_available(paths: &[String], path: Option<&OsStr>) -> Option<String> {
    paths.iter().find_map(|p| {
        crate::terminal::find_executable(p, path)
            .ok()
            .map(|found| found.to_string_lossy().into_owned())
    })
}
