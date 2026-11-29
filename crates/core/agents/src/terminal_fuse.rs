//! The test fuse for ACP terminal commands (P7-FU-1). An agent can ask the client to run a
//! command (`terminal/create`); a fake agent in a test that asked for `claude …` would start
//! the user's real CLI. While the fuse is armed (`nv_shell_env::agent_fuse::armed`, the same
//! condition as [`crate::refuses_real_agent`]) a request that may start a builtin agent's
//! binary or one of its ACP adapters is refused before anything is spawned.
//!
//! The check reads the command the way a shell would, well enough for literal names: every
//! word in command position (after `;`, `&`, `&&`, `|`, `||`, a newline, `(`, inside `$(…)`
//! or backticks, after `VAR=…` assignments, reserved words and `function name`), the command
//! under a wrapper (`exec`, `env`, `command`, `nohup`, `time`, `xargs`, `tmux`, …, each of
//! whose arguments is also read as a command line, so `env -S '…'` counts), the script of
//! `sh -c`, `bash -c`, `eval` and `trap`, and every word of a line that pipes into a shell
//! that reads its stdin. A path counts by its file name, compared ignoring ASCII case (macOS
//! volumes usually are). A package runner (`npx`, `bunx`, `pnpm dlx`, …) or an interpreter
//! (`python3 -c`, `node -e`, `perl -e`, `osascript`, `awk`, …) is refused when any argument
//! holds an agent's name as a word. It errs towards refusing: a wrapper's every argument
//! counts. A name built at run time (`$(echo cla)ude`, `${X:-claude}`) is beyond it; the
//! static guard in `tests/guard.rs` keeps such scripts out of the tests.
use std::{fmt, path::Path};

/// Why a terminal command is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The command may start this builtin agent's binary (its file name).
    Agent(String),
    /// The command invokes `open`, which launches through LaunchServices outside the test HOME.
    LaunchServices,
    /// The command nests deeper than the check follows, so it is refused unread.
    TooDeep,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Agent(name) => write!(f, "it may start the agent CLI `{name}`"),
            Refusal::LaunchServices => {
                write!(
                    f,
                    "it invokes `open` (LaunchServices escapes the test HOME)"
                )
            }
            Refusal::TooDeep => write!(f, "it nests commands too deeply to check"),
        }
    }
}

/// The file names of the builtin agents' binaries and their ACP adapters (`claude`,
/// `claude-code-acp`, `codex`, …), from the registry's builtin specs.
pub fn agent_programs() -> Vec<String> {
    crate::builtin_agents()
        .iter()
        .flat_map(|a| {
            let binary = Path::new(&a.command)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned());
            binary
                .into_iter()
                .chain(a.adapters().iter().map(|s| s.to_string()))
        })
        .collect()
}

/// Whether the fuse refuses the terminal request `command` + `args` (+ the values of its
/// `env`): `None` when the fuse is not armed.
pub fn refused_terminal<'a>(
    command: &str,
    args: &[String],
    env_values: impl IntoIterator<Item = &'a str>,
) -> Option<Refusal> {
    if !nv_shell_env::agent_fuse::armed() {
        return None;
    }
    let names = agent_programs();
    agent_in_request(command, args, &names).or_else(|| {
        // A value the command expands (`sh -c "$RUN"`) is checked as a command line.
        env_values
            .into_iter()
            .find_map(|v| agent_in_command_line(v, &names))
    })
}

/// What `terminal/create` would run: with no `args`, `command` is a command line for
/// `/bin/sh -c`; otherwise `command` is the program and `args` its arguments.
pub fn agent_in_request(command: &str, args: &[String], names: &[String]) -> Option<Refusal> {
    if args.is_empty() {
        return agent_in_command_line(command, names);
    }
    let argv: Vec<String> = std::iter::once(command.to_string())
        .chain(args.iter().cloned())
        .collect();
    agent_in_argv(&argv, names)
}

/// The agent among `names` that the shell command line `line` may start.
pub fn agent_in_command_line(line: &str, names: &[String]) -> Option<Refusal> {
    scan_line(line, names, 0)
}

/// The agent among `names` that the program and arguments `argv` may start.
pub fn agent_in_argv(argv: &[String], names: &[String]) -> Option<Refusal> {
    match scan_simple(argv, names, 0) {
        Scan::Hit(r) => Some(r),
        // A shell reading its stdin from a direct start reads nothing (stdin is null).
        Scan::Stdin | Scan::Clear => None,
    }
}

/// How far nested command lines are followed.
const MAX_DEPTH: usize = 32;

/// Programs that run a command line given with `-c`, or read one from stdin.
const SHELLS: &[&str] = &[
    "sh", "bash", "zsh", "dash", "ksh", "mksh", "yash", "fish", "csh", "tcsh",
];

/// Programs that run the command in their arguments.
const WRAPPERS: &[&str] = &[
    "exec",
    "command",
    "builtin",
    "nohup",
    "env",
    "time",
    "nice",
    "sudo",
    "doas",
    "xargs",
    "timeout",
    "gtimeout",
    "stdbuf",
    "caffeinate",
    "arch",
    "setsid",
    "unbuffer",
    "watch",
    "script",
    "find",
    "parallel",
    "sandbox-exec",
    "taskpolicy",
    "screen",
    "tmux",
    "ssh",
    "launchctl",
    "xcrun",
    "chroot",
    "mise",
    "direnv",
    "busybox",
    "corepack",
    "at",
];

/// Programs that run code given inline (`-c`, `-e`) or as a script: refused when an argument
/// holds an agent's name as a word. Any `python…` counts too.
const INTERPRETERS: &[&str] = &[
    "node",
    "nodejs",
    "deno",
    "bun",
    "perl",
    "ruby",
    "php",
    "lua",
    "osascript",
    "awk",
    "gawk",
    "mawk",
    "nawk",
    "tclsh",
    "pwsh",
    "rscript",
    "expect",
    "gdb",
    "lldb",
];

/// Package runners that download and run a package: refused when an argument holds an
/// agent's name as a word (`npx @anthropic-ai/claude-code`).
const RUNNERS: &[&str] = &["npx", "bunx", "pnpx", "uvx"];

/// Package managers whose `dlx`, `exec` or `x` runs a package.
const MANAGERS: &[&str] = &["npm", "pnpm", "yarn"];

/// Words that keep the next word in command position.
const RESERVED: &[&str] = &[
    "!", "{", "}", "if", "then", "elif", "else", "fi", "while", "until", "do", "done", "coproc",
];

enum Tok {
    Word(String),
    /// Ends a simple command: `;`, `&`, `|`, newline, `(`, `)`.
    Sep,
    /// `<`, `>` and their forms: the next word is a file, not a command.
    Redir,
}

/// What one simple command may start.
enum Scan {
    Clear,
    Hit(Refusal),
    /// A shell (or `xargs`) that takes its commands from stdin: anything on the line may be
    /// one.
    Stdin,
}

/// `line`'s simple commands, its substitutions and, piped into a shell, its words. Each
/// path down reaches [`scan_simple`], which holds the depth limit.
fn scan_line(line: &str, names: &[String], depth: usize) -> Option<Refusal> {
    let mut subs = Vec::new();
    let toks = lex(line, &mut subs);
    let mut words: Vec<String> = Vec::new();
    let mut every_word: Vec<&str> = Vec::new();
    let mut stdin = false;
    let mut skip_next = false;
    for tok in toks.iter().chain([&Tok::Sep]) {
        match tok {
            Tok::Word(w) => {
                every_word.push(w);
                if !std::mem::take(&mut skip_next) {
                    words.push(w.clone());
                }
            }
            Tok::Redir => skip_next = true,
            Tok::Sep => {
                skip_next = false;
                match scan_simple(&words, names, depth + 1) {
                    Scan::Hit(r) => return Some(r),
                    Scan::Stdin => stdin = true,
                    Scan::Clear => {}
                }
                words.clear();
            }
        }
    }
    if let Some(r) = subs.iter().find_map(|s| scan_line(s, names, depth + 1)) {
        return Some(r);
    }
    if stdin {
        // `echo 'x; claude' | sh`: each word may be (part of) what the shell reads.
        for w in every_word {
            if let Some(name) = agent_named(w, names) {
                return Some(Refusal::Agent(name));
            }
            if w.len() < line.len()
                && let Some(r) = scan_line(w, names, depth + 1)
            {
                return Some(r);
            }
        }
    }
    None
}

fn scan_simple(words: &[String], names: &[String], depth: usize) -> Scan {
    if depth > MAX_DEPTH {
        return Scan::Hit(Refusal::TooDeep);
    }
    let mut start = 0;
    while let Some(w) = words.get(start) {
        if w == "function" {
            // `function name { …; }`: the name is not a command; the body follows.
            start += 2;
        } else if is_assignment(w) || RESERVED.contains(&w.as_str()) {
            start += 1;
        } else {
            break;
        }
    }
    let Some((program, args)) = words.get(start..).and_then(|w| w.split_first()) else {
        return Scan::Clear;
    };
    if let Some(name) = agent_named(program, names).or_else(|| {
        program
            .contains('/')
            .then(|| agent_word(program, names))
            .flatten()
    }) {
        return Scan::Hit(Refusal::Agent(name));
    }
    let base = file_name(program).to_ascii_lowercase();
    if base == "open" {
        return Scan::Hit(Refusal::LaunchServices);
    }
    let hit = |r: Option<Refusal>| r.map_or(Scan::Clear, Scan::Hit);
    if base == "eval" {
        return hit(scan_line(&args.join(" "), names, depth + 1));
    }
    if base == "trap" {
        // `trap '<command line>' SIGNAL…`
        return hit(args.iter().find_map(|a| scan_line(a, names, depth + 1)));
    }
    if base == "git" {
        // `git -c alias.x='!claude' x`, `git -c core.pager=claude`: config values can run commands.
        return hit(git_config_commands(args).find_map(|v| {
            let cmd = v.strip_prefix('!').unwrap_or(v);
            scan_line(cmd, names, depth + 1)
        }));
    }
    let runs_package = RUNNERS.contains(&base.as_str())
        || (MANAGERS.contains(&base.as_str())
            && args
                .iter()
                .any(|a| matches!(a.as_str(), "dlx" | "exec" | "x")));
    if runs_package || base.starts_with("python") || INTERPRETERS.contains(&base.as_str()) {
        return hit(args
            .iter()
            .find_map(|a| agent_word(a, names))
            .map(Refusal::Agent));
    }
    let shell = SHELLS.contains(&base.as_str());
    if !shell && !WRAPPERS.contains(&base.as_str()) {
        return Scan::Clear;
    }
    // Any argument of a shell or a wrapper that names an agent may be what it runs.
    if let Some(name) = args.iter().find_map(|a| agent_named(a, names)) {
        return Scan::Hit(Refusal::Agent(name));
    }
    // A `--option=value` may be a command line (`env --split-string=…`, fish `--command=…`).
    if let Some(r) = args
        .iter()
        .filter_map(|a| a.strip_prefix("--")?.split_once('=').map(|(_, v)| v))
        .find_map(|v| scan_line(v, names, depth + 1))
    {
        return Scan::Hit(r);
    }
    if shell {
        let option = |a: &&String| a.starts_with('-') && !a.starts_with("--") && a.len() > 1;
        let operands: Vec<&String> = args.iter().filter(|a| !option(a)).collect();
        if args.iter().filter(option).any(|a| a.contains('c')) {
            // `sh -c <script>`: the script is one of the operands (an option such as `-o
            // pipefail` may take one too, so each is read).
            return match operands.iter().find_map(|s| scan_line(s, names, depth + 1)) {
                Some(r) => Scan::Hit(r),
                None => Scan::Clear,
            };
        }
        if operands.is_empty() || args.iter().filter(option).any(|a| a.contains('s')) {
            return Scan::Stdin;
        }
        return Scan::Clear;
    }
    // Each argument may be a command line of its own: `env -S 'claude --version'`,
    // `tmux new -d 'claude'`, `ssh host 'x; claude'`.
    if let Some(r) = args.iter().find_map(|a| scan_line(a, names, depth + 1)) {
        return Scan::Hit(r);
    }
    // `ssh -o ProxyCommand=claude x`, `-oProxyCommand=…`, `LocalCommand=…`: the RHS runs locally.
    if base == "ssh"
        && let Some(r) = args
            .iter()
            .filter_map(|a| a.split_once('=').map(|(_, v)| v))
            .find_map(|v| scan_line(v, names, depth + 1))
    {
        return Scan::Hit(r);
    }
    // The wrapped command, when it is itself classified (a shell, wrapper, runner, manager,
    // interpreter, `eval`, `trap`, `open` or `git`): `env sh -c '…'`, `env npx @anthropic-ai/claude-code`.
    let nested = args.iter().position(|a| {
        !is_assignment(a) && is_classified_program(&file_name(a).to_ascii_lowercase())
    });
    if let Some(j) = nested {
        match scan_simple(&args[j..], names, depth + 1) {
            Scan::Clear => {}
            other => return other,
        }
    }
    if matches!(base.as_str(), "xargs" | "at") {
        return Scan::Stdin;
    }
    Scan::Clear
}

/// Values of `git -c key=value` (or `-ckey=value`) configuration overrides.
fn git_config_commands(args: &[String]) -> impl Iterator<Item = &str> {
    let mut values = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "-c" {
            if let Some(kv) = args.get(i + 1)
                && let Some((_, v)) = kv.split_once('=')
            {
                values.push(v);
            }
            i += 2;
            continue;
        }
        if let Some(rest) = args[i].strip_prefix("-c")
            && let Some((_, v)) = rest.split_once('=')
        {
            values.push(v);
        }
        i += 1;
    }
    values.into_iter()
}

/// Whether `base` (a lowercased program file name) has its own rule in [`scan_simple`] and
/// therefore must be re-dispatched when it appears behind a wrapper.
fn is_classified_program(base: &str) -> bool {
    matches!(base, "eval" | "trap" | "open" | "git")
        || SHELLS.contains(&base)
        || WRAPPERS.contains(&base)
        || RUNNERS.contains(&base)
        || MANAGERS.contains(&base)
        || base.starts_with("python")
        || INTERPRETERS.contains(&base)
}

/// The agent in `names` that `word` names, by its file name ignoring ASCII case.
fn agent_named(word: &str, names: &[String]) -> Option<String> {
    let base = file_name(word);
    names.iter().find(|n| n.eq_ignore_ascii_case(base)).cloned()
}

/// The agent in `names` that occurs in `text` as a word (not inside a longer name of
/// letters, digits and `_`), ignoring ASCII case: `os.system("claude")`,
/// `@anthropic-ai/claude-code`.
fn agent_word(text: &str, names: &[String]) -> Option<String> {
    let text = text.to_ascii_lowercase();
    let b = text.as_bytes();
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    names
        .iter()
        .find(|n| {
            let n = n.to_ascii_lowercase();
            text.match_indices(&n).any(|(at, _)| {
                (at == 0 || !word(b[at - 1])) && b.get(at + n.len()).is_none_or(|&c| !word(c))
            })
        })
        .cloned()
}

fn file_name(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

/// `NAME=value`, a variable assignment before a command.
fn is_assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Split `line` into words and operators, unquoting as `sh` does. The text of each command
/// substitution (`$(…)`, backticks) goes to `subs` to be read as a command line of its own.
fn lex(line: &str, subs: &mut Vec<String>) -> Vec<Tok> {
    let c: Vec<char> = line.chars().collect();
    let mut toks = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let end = |toks: &mut Vec<Tok>, word: &mut String, in_word: &mut bool| {
        if std::mem::take(in_word) {
            toks.push(Tok::Word(std::mem::take(word)));
        }
    };
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            ' ' | '\t' | '\r' => end(&mut toks, &mut word, &mut in_word),
            '\n' | ';' | '&' | '|' | '(' | ')' => {
                end(&mut toks, &mut word, &mut in_word);
                toks.push(Tok::Sep);
            }
            '<' | '>' => {
                // `2>file`: the digits are the descriptor, not a word.
                if in_word && !word.is_empty() && word.chars().all(|d| d.is_ascii_digit()) {
                    word.clear();
                    in_word = false;
                } else {
                    end(&mut toks, &mut word, &mut in_word);
                }
                while matches!(c.get(i + 1), Some('<' | '>' | '&' | '|')) {
                    i += 1;
                }
                toks.push(Tok::Redir);
            }
            '#' if !in_word => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            '\\' => {
                i += 1;
                if let Some(&ch) = c.get(i)
                    && ch != '\n'
                {
                    word.push(ch);
                    in_word = true;
                }
            }
            '\'' => {
                in_word = true;
                i += 1;
                while i < c.len() && c[i] != '\'' {
                    word.push(c[i]);
                    i += 1;
                }
            }
            '"' => {
                in_word = true;
                i += 1;
                while i < c.len() && c[i] != '"' {
                    match c[i] {
                        '\\' if matches!(c.get(i + 1), Some('"' | '\\' | '$' | '`' | '\n')) => {
                            i += 1;
                            if c[i] != '\n' {
                                word.push(c[i]);
                            }
                        }
                        '$' if c.get(i + 1) == Some(&'(') => {
                            i = substitution(&c, i + 2, subs);
                            continue;
                        }
                        '`' => {
                            i = backticks(&c, i + 1, subs);
                            continue;
                        }
                        ch => word.push(ch),
                    }
                    i += 1;
                }
            }
            '$' if c.get(i + 1) == Some(&'(') => {
                in_word = true;
                i = substitution(&c, i + 2, subs);
                continue;
            }
            '`' => {
                in_word = true;
                i = backticks(&c, i + 1, subs);
                continue;
            }
            ch => {
                word.push(ch);
                in_word = true;
            }
        }
        i += 1;
    }
    end(&mut toks, &mut word, &mut in_word);
    toks
}

/// `$(` … `)` from `start` (just after `$(`): pushes the inner text, returns the index after
/// the closing `)` (or the end, unclosed).
fn substitution(c: &[char], start: usize, subs: &mut Vec<String>) -> usize {
    let mut depth = 1;
    let mut quote: Option<char> = None;
    let mut i = start;
    while i < c.len() {
        match (quote, c[i]) {
            (Some(q), ch) if ch == q => quote = None,
            (Some('"'), '\\') | (None, '\\') => i += 1,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c[i]),
            (None, '(') => depth += 1,
            (None, ')') => {
                depth -= 1;
                if depth == 0 {
                    subs.push(c[start..i].iter().collect());
                    return i + 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    subs.push(c[start.min(c.len())..].iter().collect());
    c.len()
}

/// `` ` `` … `` ` `` from `start` (just after the opening one): pushes the inner text, returns
/// the index after the closing backtick (or the end, unclosed).
fn backticks(c: &[char], start: usize, subs: &mut Vec<String>) -> usize {
    let mut inner = String::new();
    let mut i = start;
    while i < c.len() && c[i] != '`' {
        if c[i] == '\\' && i + 1 < c.len() {
            i += 1;
        }
        inner.push(c[i]);
        i += 1;
    }
    subs.push(inner);
    (i + 1).min(c.len())
}
