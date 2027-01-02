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
    /// Workspace Trust refused this launch (set with [`Launch::allowed`]); [`crate::Terminal::spawn`]
    /// then starts no process. Unset for core callers, which have no workspace; the shell
    /// always sets it from its trust decision.
    pub untrusted: bool,
    /// What the terminal says before its program does (a task's "Executing task").
    pub banner: String,
}

impl Launch {
    /// Mark the launch as allowed or refused by Workspace Trust.
    pub fn allowed(mut self, allowed: bool) -> Self {
        self.untrusted = !allowed;
        self
    }

    pub fn is_allowed(&self) -> bool {
        !self.untrusted
    }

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
    /// The login shell's environment when it was read (an app started from the Dock, see
    /// [`crate::shell_env`]): terminals start from it rather than from this process's.
    pub env: Option<BTreeMap<String, String>>,
}

impl LaunchContext {
    /// The context of this process for a window showing `workspace`, with the login shell's
    /// environment once it has been read.
    pub fn current(workspace: Option<PathBuf>, version: &str) -> LaunchContext {
        LaunchContext::with_env(workspace, version, crate::shell_env::resolved().cloned())
    }

    /// [`LaunchContext::current`] with `env` as the login shell's environment (`None`: this
    /// process's is inherited).
    pub fn with_env(
        workspace: Option<PathBuf>,
        version: &str,
        env: Option<BTreeMap<String, String>>,
    ) -> LaunchContext {
        let var = |name: &str| match &env {
            Some(e) => e.get(name).map(OsString::from),
            None => std::env::var_os(name),
        };
        let non_empty = |v: Option<OsString>| v.filter(|v| !v.is_empty());
        LaunchContext {
            workspace,
            home: non_empty(var("HOME").or_else(|| std::env::var_os("HOME"))).map(PathBuf::from),
            system_shell: non_empty(var("SHELL"))
                .map(|s| s.to_string_lossy().into_owned())
                .or_else(system_shell),
            path: var("PATH"),
            lang: var("LANG").map(|l| l.to_string_lossy().into_owned()),
            version: version.to_string(),
            env,
        }
    }
}

/// `$SHELL`, else the user's login shell.
pub(crate) fn system_shell() -> Option<String> {
    nv_shell_env::system_shell()
}

/// VS Code's `terminal.integrated.defaultProfile.osx` when it names an available profile,
/// else [`fallback_profile`].
pub fn default_launch(settings: &TerminalSettings, ctx: &LaunchContext) -> Launch {
    let profile = settings
        .default_profile
        .as_deref()
        .and_then(|name| settings.profile(name))
        .and_then(|p| Some((first_available(&p.path, ctx.path.as_deref())?, p)));
    let (program, args, profile_env) = match profile {
        Some((program, p)) => (program, p.args.clone(), p.env.clone()),
        None => fallback_profile(settings, ctx),
    };
    let mut launch = Launch {
        program,
        args,
        cwd: launch_cwd(settings, ctx),
        env: ctx.env.clone().unwrap_or_default(),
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
    // A LANG the settings remove is not inherited.
    let lang_removed = launch.env_remove.iter().any(|n| n == "LANG");
    let lang = launch
        .env
        .get("LANG")
        .cloned()
        .or_else(|| ctx.lang.clone().filter(|_| !lang_removed));
    let set_lang = match settings.detect_locale {
        DetectLocale::On => true,
        DetectLocale::Off => false,
        DetectLocale::Auto => lang
            .as_deref()
            .is_none_or(|l| !(l.ends_with(".UTF-8") || l.ends_with(".utf8") || has_euc(l))),
    };
    let env = &mut launch.env;
    env.insert("TERM".into(), "xterm-256color".into());
    env.insert("TERM_PROGRAM".into(), "notvscode".into());
    env.insert("TERM_PROGRAM_VERSION".into(), ctx.version.clone());
    if set_lang {
        // VS Code's `getLangEnvVariable` for its display language, English.
        env.insert("LANG".into(), "en_US.UTF-8".into());
        launch.env_remove.retain(|n| n != "LANG");
    }
    env.insert("COLORTERM".into(), "truecolor".into());
    launch
}

/// A profile's program, arguments and environment.
type ProfileLaunch = (String, Vec<String>, Vec<(String, Option<String>)>);

/// VS Code `_getUnresolvedFallbackDefaultProfile`: the first available profile whose shell
/// has the system shell's name (so `$SHELL=/bin/zsh` starts the `zsh` profile, `zsh -l` from
/// PATH), else the system shell itself, as a login shell for zsh and bash.
fn fallback_profile(settings: &TerminalSettings, ctx: &LaunchContext) -> ProfileLaunch {
    // `getSystemShell`: `$SHELL`, where `/bin/false` (no login shell) means bash.
    let shell = match ctx.system_shell.as_deref().filter(|s| !s.is_empty()) {
        Some("/bin/false") => "/bin/bash".to_string(),
        Some(s) => s.to_string(),
        None => "sh".to_string(),
    };
    let stem = |p: &str| {
        Path::new(p)
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let name = stem(&shell);
    let matching = settings
        .profiles
        .iter()
        .filter_map(|(_, p)| p.as_ref())
        .find_map(|p| {
            let found = first_available(&p.path, ctx.path.as_deref())?;
            (stem(&found) == name).then(|| (found, p.args.clone(), p.env.clone()))
        });
    matching.unwrap_or_else(|| {
        let args = if name.contains("zsh") || name.contains("bash") {
            vec!["--login".to_string()]
        } else {
            Vec::new()
        };
        (shell, args, Vec::new())
    })
}

/// VS Code `getCwd`: `terminal.integrated.cwd` (absolute, or relative to the folder), else
/// the folder, else home.
pub fn launch_cwd(settings: &TerminalSettings, ctx: &LaunchContext) -> Option<PathBuf> {
    let custom = settings.cwd.as_deref().and_then(|c| {
        let c = resolve_variables(c, ctx)?;
        let c = Path::new(&c);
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

/// VS Code's configuration resolver on a setting: `${workspaceFolder}`,
/// `${workspaceFolderBasename}`, `${userHome}`, `${env:NAME}` (empty when unset),
/// `${pathSeparator}` and `${/}`; other variables stay as written. `None` when one needs a
/// folder and there is none.
fn resolve_variables(value: &str, ctx: &LaunchContext) -> Option<String> {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(start) = rest.find("${") {
        let Some(len) = rest[start..].find('}') else {
            break;
        };
        out.push_str(&rest[..start]);
        let name = &rest[start + 2..start + len];
        let whole = &rest[start..=start + len];
        rest = &rest[start + len + 1..];
        let lossy = |p: &Path| p.to_string_lossy().into_owned();
        match name {
            "workspaceFolder" => out.push_str(&lossy(ctx.workspace.as_deref()?)),
            "workspaceFolderBasename" => {
                let folder = ctx.workspace.as_deref()?;
                out.push_str(
                    &folder
                        .file_name()
                        .map(|n| lossy(Path::new(n)))
                        .unwrap_or_default(),
                );
            }
            "userHome" => out.push_str(&lossy(ctx.home.as_deref()?)),
            "pathSeparator" | "/" => out.push('/'),
            _ => match name.strip_prefix("env:") {
                Some(var) => {
                    let value = match &ctx.env {
                        Some(env) => env.get(var).cloned(),
                        None => std::env::var(var).ok(),
                    };
                    out.push_str(&value.unwrap_or_default());
                }
                None => out.push_str(whole),
            },
        }
    }
    out.push_str(rest);
    Some(out)
}

/// The first of a profile's paths that is a file, looked up on `path` when it has no
/// folder (VS Code `validateProfilePaths`).
fn first_available(paths: &[String], path: Option<&OsStr>) -> Option<String> {
    paths.iter().find_map(|p| {
        crate::terminal::find_executable(p, path, None)
            .ok()
            .map(|found| found.to_string_lossy().into_owned())
    })
}

/// VS Code's `/\.euc.+/`: `.euc` with something after it.
fn has_euc(lang: &str) -> bool {
    lang.find(".euc").is_some_and(|i| lang.len() > i + 4)
}
