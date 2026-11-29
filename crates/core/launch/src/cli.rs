//! The command line, as VS Code's `code` reads it (1.143.0 `out/cli.js`: the option table
//! `Gt`, the parser `Vr` over minimist and its check `bc`, usage `Br`/`ls`/`hc`, version `cs`).
//!
//! - `-g`, `-d` and `-a` are mode flags over the positionals, wherever they sit (`Gt` has them
//!   as `type:"boolean"`; their `args` are only for the usage text; pre-audit T3-01).
//! - Short flags cluster (`-rg` = `-r -g`, T3-10).
//! - An unknown option warns and the launch goes on (T3-03); like minimist it takes the next
//!   word that is not an option as its value. VS Code's own options that notvscode does not
//!   support keep their arity (a boolean takes no value), and warn the same way.
//! - In goto mode every positional must be `FILE(:LINE(:CHARACTER))` (T3-04).
//! - `-` is stdin (T3-11), never a path.
use std::{
    ffi::{OsStr, OsString},
    path::PathBuf,
};

/// A file and the position to reveal (1-based; a line of 0 is clamped by the opener).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub path: PathBuf,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Args {
    /// The positionals, in order (without `-`).
    pub paths: Vec<PathBuf>,
    /// `-g`: every positional is `file:line[:character]`.
    pub goto: bool,
    /// `-d`: the first two files are compared.
    pub diff: bool,
    /// `-a`: the folders are added to the last active window.
    pub add: bool,
    /// `-n`
    pub new_window: bool,
    /// `-r`
    pub reuse_window: bool,
    /// `-w`
    pub wait: bool,
    /// `--verbose` (does not set `wait`: T3-12).
    pub verbose: bool,
    /// `-v`
    pub version: bool,
    /// `-h`
    pub help: bool,
    /// `--disable-workspace-trust` (7C).
    pub disable_workspace_trust: bool,
    /// `--waitMarkerFilePath`: the file `--wait` waits on (deleted when the files close).
    pub wait_marker: Option<PathBuf>,
    /// A lone `-`: read stdin into a file.
    pub stdin: bool,
    /// Unknown options, as the lines to print on stderr.
    pub warnings: Vec<String>,
}

impl Args {
    /// The positionals as targets: in goto mode with their line and column (MAIN `El`),
    /// otherwise whole.
    pub fn targets(&self) -> Vec<Target> {
        self.paths
            .iter()
            .map(|p| match (self.goto, p.to_str()) {
                (true, Some(s)) => parse_target(s),
                _ => Target {
                    path: p.clone(),
                    line: None,
                    column: None,
                },
            })
            .collect()
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum CliError {
    /// `argvHelper / gotoValidation` (nls 3878 in 1.143.0, 3591 in 1.141.0).
    #[error("Arguments in `--goto` mode should be in the format of `FILE(:LINE(:CHARACTER))`.")]
    GotoFormat,
}

/// `argvHelper / unknownOption` (nls 3880; 3593 in 1.141.0) without its clause "but still
/// passed to Electron/Chromium", which means nothing here (a declared deviation).
fn unknown_option(name: &str) -> String {
    format!("Warning: '{name}' is not in the list of known options.")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cat {
    Options,
    Troubleshooting,
}

struct Opt {
    long: &'static str,
    short: Option<char>,
    args: &'static [&'static str],
    description: &'static str,
    cat: Cat,
}

/// notvscode's options, in `Gt`'s order (which is the usage order). The descriptions are
/// `vs/platform/environment/node/argv` (1.143.0 nls: diff 3827, add 3817, goto 3836,
/// newWindow 3848, reuseWindow 3857, wait 3875, help 3837, version 3874, verbose 3873).
const OPTIONS: &[Opt] = &[
    Opt {
        long: "diff",
        short: Some('d'),
        args: &["file", "file"],
        description: "Compare two files with each other.",
        cat: Cat::Options,
    },
    Opt {
        long: "add",
        short: Some('a'),
        args: &["folder"],
        description: "Add folder(s) to the last active window.",
        cat: Cat::Options,
    },
    Opt {
        long: "goto",
        short: Some('g'),
        args: &["file:line[:character]"],
        description: "Open a file at the path on the specified line and character position.",
        cat: Cat::Options,
    },
    Opt {
        long: "new-window",
        short: Some('n'),
        args: &[],
        description: "Force to open a new window.",
        cat: Cat::Options,
    },
    Opt {
        long: "reuse-window",
        short: Some('r'),
        args: &[],
        description: "Force to open a file or folder in an already opened window.",
        cat: Cat::Options,
    },
    Opt {
        long: "wait",
        short: Some('w'),
        args: &[],
        description: "Wait for the files to be closed before returning.",
        cat: Cat::Options,
    },
    Opt {
        long: "help",
        short: Some('h'),
        args: &[],
        description: "Print usage.",
        cat: Cat::Options,
    },
    Opt {
        long: "version",
        short: Some('v'),
        args: &[],
        description: "Print version.",
        cat: Cat::Troubleshooting,
    },
    Opt {
        long: "verbose",
        short: None,
        args: &[],
        description: "Print verbose output (implies --wait).",
        cat: Cat::Troubleshooting,
    },
];

/// VS Code's boolean options (`Gt`, 1.143.0) that notvscode does not support: they take no
/// value. `m` (`--merge`) and `s` (`--status`) are their short aliases.
const VSCODE_BOOLEANS: &[&str] = &[
    "merge",
    "remove",
    "agents",
    "list-extensions",
    "show-versions",
    "pre-release",
    "update-extensions",
    "status",
    "prof-startup",
    "no-cached-data",
    "prof-v8-extensions",
    "disable-extensions",
    "disable-lcd-text",
    "disable-gpu",
    "disable-chromium-sandbox",
    "sandbox",
    "telemetry",
    "debugRenderer",
    "enable-smoke-test-driver",
    "skip-sessions-welcome",
    "logExtensionHostCommunication",
    "skip-release-notes",
    "skip-welcome",
    "disable-telemetry",
    "disable-updates",
    "share-secrets-with-agents-app",
    "transient",
    "use-inmemory-secretstorage",
    "disable-crash-reporter",
    "skip-add-to-recently-opened",
    "open-url",
    "file-write",
    "file-chmod",
    "force",
    "do-not-sync",
    "do-not-include-pack-dependencies",
    "trace",
    "trace-memory-infra",
    "preserve-env",
    "force-user-env",
    "force-disable-user-env",
    "open-devtools",
    "disable-gpu-sandbox",
    "__enable-file-policy",
    "enable-coi",
    "enable-rdp-display-tracking",
    "disable-layout-restore",
    "disable-experiments",
    "no-proxy-server",
    "no-sandbox",
    "nolazy",
    "force-renderer-accessibility",
    "ignore-certificate-errors",
    "allow-insecure-localhost",
    "disable-dev-shm-usage",
    "profile-temp",
];
const VSCODE_BOOLEAN_ALIASES: &[char] = &['m', 's'];

enum Kind {
    Ours(&'static str),
    WaitMarker,
    VsCodeBoolean,
    /// Unknown, or one of VS Code's string options: takes a value.
    Other,
}

fn kind(long: &str) -> Kind {
    if let Some(o) = OPTIONS.iter().find(|o| o.long == long) {
        return Kind::Ours(o.long);
    }
    match long {
        "disable-workspace-trust" => Kind::Ours("disable-workspace-trust"),
        "waitMarkerFilePath" => Kind::WaitMarker,
        l if VSCODE_BOOLEANS.contains(&l) => Kind::VsCodeBoolean,
        _ => Kind::Other,
    }
}

fn set(args: &mut Args, long: &str, value: bool) {
    let field = match long {
        "diff" => &mut args.diff,
        "add" => &mut args.add,
        "goto" => &mut args.goto,
        "new-window" => &mut args.new_window,
        "reuse-window" => &mut args.reuse_window,
        "wait" => &mut args.wait,
        "help" => &mut args.help,
        "version" => &mut args.version,
        "verbose" => &mut args.verbose,
        "disable-workspace-trust" => &mut args.disable_workspace_trust,
        _ => return,
    };
    *field = value;
}

/// minimist's "is the next word an option" (`/^(-|--)[^-]/`): `-` and `--` are not.
fn is_flag(word: &OsStr) -> bool {
    let b = word.as_encoded_bytes();
    (b.len() >= 2 && b[0] == b'-' && b[1] != b'-')
        || (b.len() >= 3 && b.starts_with(b"--") && b[2] != b'-')
}

fn positional(args: &mut Args, word: &OsStr) {
    if word.is_empty() {
        return;
    }
    if word == "-" {
        args.stdin = true;
        return;
    }
    args.paths.push(PathBuf::from(word));
}

/// Parses the words after the program name.
pub fn parse<I, S>(words: I) -> Result<Args, CliError>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    let words: Vec<OsString> = words.into_iter().map(Into::into).collect();
    let mut args = Args::default();
    let mut i = 0;
    // The word after `i`, taken as a value unless it is an option.
    let take_value = |i: &mut usize| -> Option<OsString> {
        let next = words.get(*i + 1)?;
        if is_flag(next) {
            return None;
        }
        *i += 1;
        Some(next.clone())
    };
    while i < words.len() {
        let word = &words[i];
        let Some(s) = word.to_str() else {
            positional(&mut args, word);
            i += 1;
            continue;
        };
        if s == "--" {
            for w in &words[i + 1..] {
                positional(&mut args, w);
            }
            break;
        }
        if let Some(long) = s.strip_prefix("--") {
            let (key, inline) = match long.split_once('=') {
                Some((k, v)) => (k, Some(v)),
                None => (long, None),
            };
            if inline.is_none()
                && let Some(negated) = key.strip_prefix("no-")
                && let Kind::Ours(o) = kind(negated)
            {
                set(&mut args, o, false);
                i += 1;
                continue;
            }
            match kind(key) {
                Kind::Ours(o) => set(&mut args, o, inline != Some("false")),
                Kind::WaitMarker => {
                    let value = match inline {
                        Some(v) => Some(OsString::from(v)),
                        None => take_value(&mut i),
                    };
                    args.wait_marker = value.filter(|v| !v.is_empty()).map(PathBuf::from);
                }
                Kind::VsCodeBoolean => args.warnings.push(unknown_option(key)),
                Kind::Other => {
                    if inline.is_none() {
                        take_value(&mut i);
                    }
                    args.warnings.push(unknown_option(key));
                }
            }
            i += 1;
            continue;
        }
        if s.len() > 1 && s.starts_with('-') {
            let letters: Vec<char> = s[1..].chars().collect();
            for (j, c) in letters.iter().enumerate() {
                if let Some(o) = OPTIONS.iter().find(|o| o.short == Some(*c)) {
                    set(&mut args, o.long, true);
                } else {
                    if j + 1 == letters.len() && !VSCODE_BOOLEAN_ALIASES.contains(c) {
                        take_value(&mut i);
                    }
                    args.warnings.push(unknown_option(&c.to_string()));
                }
            }
            i += 1;
            continue;
        }
        positional(&mut args, word);
        i += 1;
    }
    if args.goto
        && args
            .paths
            .iter()
            .any(|p| !goto_word_is_valid(&p.to_string_lossy()))
    {
        return Err(CliError::GotoFormat);
    }
    Ok(args)
}

/// `bc`'s check: `/^(\w:)?[^:]+(:\d*){0,2}:?$/`.
fn goto_word_is_valid(s: &str) -> bool {
    fn rest(s: &str) -> bool {
        let head = s.find(':').unwrap_or(s.len());
        if head == 0 {
            return false;
        }
        let tail = &s[head..];
        if tail.is_empty() {
            return true;
        }
        let groups: Vec<&str> = tail[1..].split(':').collect();
        groups.iter().all(|g| g.bytes().all(|b| b.is_ascii_digit()))
            && (groups.len() <= 2 || (groups.len() == 3 && groups[2].is_empty()))
    }
    let b = s.as_bytes();
    rest(s)
        || (b.len() >= 2
            && (b[0].is_ascii_alphanumeric() || b[0] == b'_')
            && b[1] == b':'
            && rest(&s[2..]))
}

/// MAIN `El` (`parseLineAndColumnAware`, 1.143.0 MAIN 120338; `Sl` in 1.141.0): every `:`
/// splits; the first numeric segment is the line, the second the column, later ones are
/// ignored; the other segments, joined with `:`, are the path. An empty segment is the number
/// 0. The column is 1 when only a line is given.
pub fn parse_target(s: &str) -> Target {
    let mut path: Option<String> = None;
    let (mut line, mut column) = (None, None);
    for seg in s.split(':') {
        if seg.bytes().all(|b| b.is_ascii_digit()) {
            let n = seg
                .parse::<u64>()
                .map_or(if seg.is_empty() { 0 } else { u32::MAX }, |n| {
                    n.min(u32::MAX as u64) as u32
                });
            if line.is_none() {
                line = Some(n);
            } else if column.is_none() {
                column = Some(n);
            }
        } else {
            path = Some(match path {
                Some(p) => format!("{p}:{seg}"),
                None => seg.to_string(),
            });
        }
    }
    let Some(path) = path else {
        return Target {
            path: s.into(),
            line: None,
            column: None,
        };
    };
    Target {
        path: path.into(),
        line,
        column: column.or(line.map(|_| 1)),
    }
}

/// `cs`: version, commit and the architecture (Node's `process.arch`), with the nls fallbacks
/// `argv / unknownVersion` (3869) and `unknownCommit` (3868).
pub fn version_text(version: &str, commit: &str, arch: &str) -> String {
    let version = if version.is_empty() {
        "Unknown version"
    } else {
        version
    };
    let commit = if commit.is_empty() {
        "Unknown commit"
    } else {
        commit
    };
    format!("{version}\n{commit}\n{arch}")
}

/// `fc`: `-d --diff <file> <file>`.
fn left_column(o: &Opt) -> String {
    let args: String = o.args.iter().map(|a| format!(" <{a}>")).collect();
    match o.short {
        Some(c) => format!("-{c} --{}{args}", o.long),
        None => format!("--{}{args}", o.long),
    }
}

/// `hc`: wraps at `width`, breaking at the last space.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut t = text;
    while !t.is_empty() {
        let mut cut = if t.len() < width {
            t.len()
        } else {
            t[..=width.min(t.len() - 1)].rfind(' ').unwrap_or(width)
        };
        if cut == 0 {
            cut = width;
        }
        let cut = cut.min(t.len());
        out.push(t[..cut].trim().to_string());
        t = t[cut..].trim_start();
    }
    out
}

/// `ls`: the description column is `max(left, 12) + 3`; a terminal too narrow for 25 columns
/// of description puts each description on its own line.
fn layout(rows: &[(String, &str)], columns: usize) -> Vec<String> {
    let r = rows.iter().map(|(l, _)| l.len()).fold(12, usize::max) + 3;
    if columns < r + 25 {
        return rows
            .iter()
            .flat_map(|(l, d)| [format!("  {l}"), format!("      {d}")])
            .collect();
    }
    let width = columns - r - 1;
    let mut out = Vec::new();
    for (left, description) in rows {
        let lines = wrap(description, width);
        out.push(format!(
            "  {left}{}{}",
            " ".repeat(r - left.len() - 2),
            lines.first().map_or("", String::as_str)
        ));
        for l in lines.iter().skip(1) {
            out.push(format!("{}{l}", " ".repeat(r)));
        }
    }
    out
}

/// `Br`: the `--help` text for a terminal `columns` wide (80 when stdout is not a terminal).
/// `argv / usage` 3871, `options` 3850, `paths` 3852, `stdinUsage` 3861, `optionsUpperCase`
/// 3851, `troubleshooting` 3865 (1.143.0).
pub fn usage(name_long: &str, exe: &str, version: &str, columns: usize) -> String {
    let mut lines = vec![
        format!("{name_long} {version}"),
        String::new(),
        format!("Usage: {exe} [options] [paths...]"),
        String::new(),
        format!("To read from stdin, append '-' (e.g. 'ps aux | grep code | {exe} -')"),
        String::new(),
    ];
    for (cat, title) in [
        (Cat::Options, "Options"),
        (Cat::Troubleshooting, "Troubleshooting"),
    ] {
        let rows: Vec<(String, &str)> = OPTIONS
            .iter()
            .filter(|o| o.cat == cat)
            .map(|o| (left_column(o), o.description))
            .collect();
        lines.push(title.to_string());
        lines.extend(layout(&rows, columns));
        lines.push(String::new());
    }
    lines.join("\n")
}
