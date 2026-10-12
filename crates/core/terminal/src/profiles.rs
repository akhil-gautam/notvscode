//! The shells `workbench.action.terminal.selectDefaultShell` lists, and how a file's path is
//! written for the shell that will read it (`terminalProfiles` `detectAvailableProfiles` and
//! `terminalEnvironment.preparePathForShell` in VS Code 1.141.0).
use nv_settings::TerminalSettings;
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

/// A profile of the picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AvailableProfile {
    pub name: String,
    /// The shell, found.
    pub path: String,
    pub args: Vec<String>,
    pub env: Vec<(String, Option<String>)>,
    /// Found in `/etc/shells` and not configured in `terminal.integrated.profiles.osx`.
    pub auto_detected: bool,
    /// The configured path was a bare name found on `PATH`.
    pub from_path: bool,
}

impl AvailableProfile {
    /// The picker's description: the shell (its name when it was found on `PATH`), then its
    /// arguments, those with a space in double quotes.
    pub fn description(&self) -> String {
        let shell = if self.from_path {
            Path::new(&self.path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| self.path.clone())
        } else {
            self.path.clone()
        };
        if self.args.is_empty() {
            return shell;
        }
        let args: Vec<String> = self
            .args
            .iter()
            .map(|a| {
                if a.contains(' ') {
                    format!("\"{}\"", a.replace('"', "\\\""))
                } else {
                    a.clone()
                }
            })
            .collect();
        format!("{shell} {}", args.join(" "))
    }
}

/// The profile paths of a configured profile or `/etc/shells` entry that exist: a bare name is
/// looked up in `path` (`$PATH`), anything else must be a file (VS Code `validateProfilePaths`).
fn resolve(
    paths: &[String],
    path_env: Option<&OsStr>,
    exists: &dyn Fn(&Path) -> bool,
) -> Option<(String, bool)> {
    for p in paths {
        if p.is_empty() {
            continue;
        }
        let bare = Path::new(p).file_name().is_some_and(|n| n == OsStr::new(p));
        if bare {
            let dirs: Vec<PathBuf> = path_env
                .map(|v| std::env::split_paths(v).collect())
                .unwrap_or_default();
            if let Some(found) = dirs.iter().map(|d| d.join(p)).find(|f| exists(f)) {
                return Some((found.to_string_lossy().into_owned(), true));
            }
        } else if exists(Path::new(p)) {
            return Some((p.clone(), false));
        }
    }
    None
}

/// `detectAvailableUnixProfiles`: the shells of `/etc/shells` (`shells`, its text; named after
/// the file, a repeat `name (2)`) are the detected profiles; each profile of
/// `terminal.integrated.profiles.osx` replaces the one of its name (or is added) and counts as
/// configured, and one set to `null` removes it. Those with no shell that exists are dropped.
pub fn available_profiles(
    settings: &TerminalSettings,
    shells: Option<&str>,
    path_env: Option<&OsStr>,
    exists: &dyn Fn(&Path) -> bool,
) -> Vec<AvailableProfile> {
    struct Entry {
        name: String,
        paths: Vec<String>,
        args: Vec<String>,
        env: Vec<(String, Option<String>)>,
        auto_detected: bool,
    }
    let mut entries: Vec<Entry> = Vec::new();
    for line in shells.unwrap_or_default().lines() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        let base = Path::new(line)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| line.to_string());
        let seen = entries
            .iter()
            .filter(|e| e.name == base || e.name.starts_with(&format!("{base} (")))
            .count();
        let name = if seen > 0 {
            format!("{base} ({})", seen + 1)
        } else {
            base
        };
        entries.push(Entry {
            name,
            paths: vec![line.to_string()],
            args: Vec::new(),
            env: Vec::new(),
            auto_detected: true,
        });
    }
    for (name, profile) in &settings.profiles {
        let pos = entries.iter().position(|e| &e.name == name);
        match profile.as_ref().filter(|p| !p.path.is_empty()) {
            None => {
                if let Some(pos) = pos {
                    entries.remove(pos);
                }
            }
            Some(p) => {
                let entry = Entry {
                    name: name.clone(),
                    paths: p.path.clone(),
                    args: p.args.clone(),
                    env: p.env.clone(),
                    auto_detected: false,
                };
                match pos {
                    Some(pos) => entries[pos] = entry,
                    None => entries.push(entry),
                }
            }
        }
    }
    entries
        .into_iter()
        .filter_map(|e| {
            let (path, from_path) = resolve(&e.paths, path_env, exists)?;
            Some(AvailableProfile {
                name: e.name,
                path,
                args: e.args,
                env: e.env,
                auto_detected: e.auto_detected,
                from_path,
            })
        })
        .collect()
}

/// `_sortProfileQuickPickItems`: the default profile first, then by name.
pub fn sort_profiles(profiles: &mut [AvailableProfile], default: Option<&str>) {
    profiles.sort_by(|a, b| {
        let (da, db) = (
            Some(a.name.as_str()) == default,
            Some(b.name.as_str()) == default,
        );
        db.cmp(&da).then_with(|| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.name.cmp(&b.name))
        })
    });
}

/// The kinds of shell a path is quoted for (the others quote like bash).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShellKind {
    Posix,
    Fish,
    Pwsh,
}

fn stem_of(executable: &str) -> String {
    let name = Path::new(executable)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    name.strip_suffix(".exe").unwrap_or(&name).to_string()
}

/// `preparePathForShell` on a Unix host: control characters are dropped, and the path is
/// quoted for the shell (`executable` is the one the terminal runs, `title` its title): the
/// characters `` ` $ | & > ~ # ! ^ * ; < `` are removed, backslashes doubled, and the whole in
/// single quotes (an embedded `'` is escaped as the shell wants). PowerShell takes `& '…'`
/// when the path has a space, a quote or a parenthesis. No executable: the bare path.
pub fn prepare_path_for_shell(path: &str, executable: Option<&str>, title: &str) -> String {
    let path: String = path
        .chars()
        .filter(|c| !matches!(*c, '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}'))
        .collect();
    let Some(executable) = executable.filter(|e| !e.is_empty()) else {
        return path;
    };
    let stem = stem_of(executable);
    let pwsh = stem == "pwsh" || title == "pwsh" || stem == "powershell" || title == "powershell";
    let has_space = path.contains(' ');
    let has_paren = path.contains('(') || path.contains(')');
    if pwsh && (has_space || path.contains('\'')) {
        return format!("& '{}'", path.replace('\'', "''"));
    }
    if has_paren && pwsh {
        return format!("& '{path}'");
    }
    let kind = match stem.as_str() {
        "fish" => ShellKind::Fish,
        "pwsh" | "powershell" => ShellKind::Pwsh,
        _ => ShellKind::Posix,
    };
    quote(&path, kind)
}

fn quote(path: &str, kind: ShellKind) -> String {
    let mut p = path.to_string();
    if p.contains('\\') {
        p = p.replace('\\', "\\\\");
    }
    p.retain(|c| !"`$|&>~#!^*;<".contains(c));
    let (single, double) = (p.contains('\''), p.contains('"'));
    if single && double {
        match kind {
            ShellKind::Posix => format!("$'{}'", p.replace('\'', "\\'")),
            ShellKind::Fish => format!("\"{}\"", p.replace('"', "\\\"")),
            ShellKind::Pwsh => format!("\"{}\"", p.replace('"', "`\"")),
        }
    } else if single {
        match kind {
            ShellKind::Posix => format!("'{}'", p.replace('\'', "'\\''")),
            ShellKind::Fish => format!("'{}'", p.replace('\'', "\\'")),
            ShellKind::Pwsh => format!("'{}'", p.replace('\'', "''")),
        }
    } else {
        format!("'{p}'")
    }
}
