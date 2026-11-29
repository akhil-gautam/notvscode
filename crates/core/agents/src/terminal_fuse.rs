//! The test fuse for ACP terminal commands (P7-FU-1). An agent can ask the client to run a
//! command (`terminal/create`); a fake agent in a test that asked for `claude …` would start
//! the user's real CLI. While the fuse is armed (`nv_shell_env::agent_fuse::armed`, the same
//! condition as [`crate::refuses_real_agent`]) a request runs only if everything it would
//! execute is on an allowlist of the harmless programs the tests run ([`ALLOWED_PROGRAMS`]);
//! anything else is refused before it is spawned. It fails closed: what it cannot read, it
//! refuses.
//!
//! - A program word counts by its exact file name, bare or as `/bin/<name>` or
//!   `/usr/bin/<name>`; a path into any other directory is refused, except one under
//!   `/nonexistent/`, the tests' program that cannot start (while `/nonexistent` is absent).
//! - A request with `args` runs `command` directly: `command` must be allowed and its
//!   arguments are data. Exactly `sh -c <script>` or `bash -c <script>` runs the script, which
//!   is read as a shell line.
//! - A request without `args` is a shell line (`/bin/sh -c`). It must parse, and the first
//!   word of each of its commands must be allowed (or be a shell's exact `-c <script>`, read
//!   the same way). Command and process substitution, `${…}`, subshells and function
//!   definitions, assignments before a command, here-documents, and redirections other than
//!   to `/dev/null` or between descriptors are refused, as is input that does not parse.
//!   `eval`, `source`, `.`, `alias`, reserved words and wrappers (`env`, `exec`, `sudo`, …)
//!   are not on the allowlist.
//! - The request's environment may set only [`ALLOWED_ENV`] (not `PATH`).
//! - A request the armed fuse lets run gets a fixed environment and inherits nothing
//!   ([`confined_env`]; `Terminals::create` clears the child's environment and sets exactly
//!   that): `PATH` is [`CONFINED_PATH`], `HOME` and `TMPDIR` are this process's, and then
//!   the request's allowlisted variables. So a bare program name (`echo` in an argv request,
//!   `sleep` or `sh` in a line) is looked up in `/bin` and `/usr/bin` only, never on the
//!   login shell's `PATH` or the terminals' own, and no variable of the login shell or of
//!   the test process reaches the shell (`BASH_ENV`, `ENV`, `BASH_FUNC_*`).
use std::{ffi::OsString, fmt, path::Path};

/// Why a terminal command is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A command word is a builtin agent's binary or adapter (by file name, ignoring ASCII
    /// case): what the fuse is for.
    Agent(String),
    /// A command word (as the shell reads it, expansions left as written) is not allowed.
    NotAllowed(String),
    /// The line uses a shell construct the fuse does not run, or does not parse.
    Construct(&'static str),
    /// The request's environment sets a variable the fuse does not allow.
    Env(String),
    /// Shells nest deeper than the check follows, so it is refused unread.
    TooDeep,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Agent(name) => write!(f, "it may start the agent CLI `{name}`"),
            Refusal::NotAllowed(word) => write!(
                f,
                "it runs `{word}`, which is not on the fuse's allowlist of test programs"
            ),
            Refusal::Construct(what) => write!(f, "it uses {what}, which the fuse does not run"),
            Refusal::Env(name) => write!(f, "it sets `{name}`, which the fuse does not allow"),
            Refusal::TooDeep => write!(f, "it nests commands too deeply to check"),
        }
    }
}

/// The programs a request may run while the fuse is armed: the ones the tree's tests run (`:`
/// and `exit` are the shell's).
pub const ALLOWED_PROGRAMS: &[&str] = &["echo", "printf", "pwd", "sleep", ":", "exit"];

/// The variables a request's environment may set while the fuse is armed: the ones the tree's
/// tests set.
pub const ALLOWED_ENV: &[&str] = &["GREETING"];

/// The whole `PATH` of a command the armed fuse lets run: a bare name is found here or not at
/// all.
pub const CONFINED_PATH: &str = "/bin:/usr/bin";

/// Shells whose exact `-c <script>` runs the script.
const SHELLS: &[&str] = &["sh", "bash"];

/// The directories a program word may name a path in.
const SYSTEM_DIRS: &[&str] = &["/bin/", "/usr/bin/"];

/// The root of the tests' program that cannot start.
const NONEXISTENT: &str = "/nonexistent";

/// How deep nested `sh -c` scripts are followed.
const MAX_DEPTH: usize = 8;

const SUBSTITUTION: Refusal = Refusal::Construct("command substitution");
const UNPARSEABLE: Refusal = Refusal::Construct("unparseable input");

/// The file names of the builtin agents' binaries and their ACP adapters (`claude`,
/// `claude-code-acp`, `codex`, …), from the registry's builtin specs: a refusal names one
/// when the request has it as a command word.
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

/// The fuse's decision on a terminal request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The fuse is not armed: the request runs as the client builds it.
    Unarmed,
    /// Armed, and refused: nothing may be spawned.
    Refused(Refusal),
    /// Armed, and allowed: the command runs in exactly this environment (name, value), and
    /// inherits nothing else ([`confined_env`]).
    Confined(Vec<(String, OsString)>),
}

/// The fuse's decision on the terminal request `command` + `args` that sets the variables
/// `env` (name, value), with the fuse's state read once.
pub fn terminal_verdict<'a>(
    command: &str,
    args: &[String],
    env: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Verdict {
    if !nv_shell_env::agent_fuse::armed() {
        return Verdict::Unarmed;
    }
    let env: Vec<(&str, &str)> = env.into_iter().collect();
    match refused_request(command, args, env.iter().copied()) {
        Some(why) => Verdict::Refused(why),
        None => Verdict::Confined(confined_env(env)),
    }
}

/// Whether the fuse refuses the terminal request `command` + `args` that sets the variables
/// `env` (name, value): `None` when the fuse is not armed.
pub fn refused_terminal<'a>(
    command: &str,
    args: &[String],
    env: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Option<Refusal> {
    match terminal_verdict(command, args, env) {
        Verdict::Refused(why) => Some(why),
        Verdict::Unarmed | Verdict::Confined(_) => None,
    }
}

/// The whole environment of a command the armed fuse lets run: `PATH` is [`CONFINED_PATH`],
/// `HOME` and `TMPDIR` are this process's (cargo's config sets the test HOME), and then come
/// the variables of `env` whose names are on [`ALLOWED_ENV`]; nothing else.
pub fn confined_env<'a>(
    env: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Vec<(String, OsString)> {
    let mut out = vec![("PATH".to_string(), OsString::from(CONFINED_PATH))];
    for name in ["HOME", "TMPDIR"] {
        if let Some(value) = std::env::var_os(name) {
            out.push((name.to_string(), value));
        }
    }
    out.extend(
        env.into_iter()
            .filter(|(name, _)| ALLOWED_ENV.contains(name))
            .map(|(name, value)| (name.to_string(), OsString::from(value))),
    );
    out
}

/// Whether the armed fuse refuses the request (what [`refused_terminal`] decides, whatever
/// the fuse's state): with no `args`, `command` is a command line for `/bin/sh -c`; otherwise
/// `command` is the program and `args` its arguments.
pub fn refused_request<'a>(
    command: &str,
    args: &[String],
    env: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Option<Refusal> {
    if let Some((name, _)) = env.into_iter().find(|(n, _)| !ALLOWED_ENV.contains(n)) {
        return Some(Refusal::Env(name.to_string()));
    }
    if args.is_empty() {
        return refused_line(command, 0);
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match shell_script(command, &args) {
        Some(script) => refused_line(script, 1),
        None => refused_program(command),
    }
}

/// The script of `program args` when it is exactly a shell's `-c <script>`.
fn shell_script<'s>(program: &str, args: &[&'s str]) -> Option<&'s str> {
    let shell = SHELLS.contains(&file_name(program)) && in_system_dir(program);
    match args {
        [flag, script] if shell && *flag == "-c" => Some(*script),
        _ => None,
    }
}

/// `None` when `word` names an allowed program.
fn refused_program(word: &str) -> Option<Refusal> {
    let allowed =
        (ALLOWED_PROGRAMS.contains(&file_name(word)) && in_system_dir(word)) || nonexistent(word);
    if allowed {
        return None;
    }
    let names = agent_programs();
    Some(
        match names
            .iter()
            .find(|n| n.eq_ignore_ascii_case(file_name(word)))
        {
            Some(name) => Refusal::Agent(name.clone()),
            None => Refusal::NotAllowed(word.to_string()),
        },
    )
}

/// `word` is a bare name, `/bin/<name>` or `/usr/bin/<name>`.
fn in_system_dir(word: &str) -> bool {
    !word.contains('/')
        || SYSTEM_DIRS.iter().any(|d| {
            word.strip_prefix(d)
                .is_some_and(|name| !name.is_empty() && !name.contains('/'))
        })
}

/// `word` is a path under `/nonexistent/` (no `.` or `..` in it), and `/nonexistent` is not
/// there: the program cannot start.
fn nonexistent(word: &str) -> bool {
    word.strip_prefix(NONEXISTENT)
        .and_then(|rest| rest.strip_prefix('/'))
        .is_some_and(|rest| rest.split('/').all(|c| !matches!(c, "" | "." | "..")))
        && std::fs::symlink_metadata(NONEXISTENT).is_err()
}

fn file_name(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

/// What refuses the shell line `line`, read `depth` shells deep: the first refusal of its
/// commands, or the one that names an agent.
fn refused_line(line: &str, depth: usize) -> Option<Refusal> {
    if depth > MAX_DEPTH {
        return Some(Refusal::TooDeep);
    }
    let commands = match parse(line) {
        Ok(commands) => commands,
        Err(r) => return Some(r),
    };
    let mut first = None;
    for words in &commands {
        match refused_command(words, depth) {
            Some(r @ Refusal::Agent(_)) => return Some(r),
            Some(r) => {
                first.get_or_insert(r);
            }
            None => {}
        }
    }
    first
}

/// What refuses one simple command (its words, redirections already checked).
fn refused_command(words: &[Word], depth: usize) -> Option<Refusal> {
    let (program, args) = words.split_first()?;
    if program.assignment {
        return Some(Refusal::Construct("a variable assignment"));
    }
    if !program.plain {
        return Some(Refusal::NotAllowed(program.text.clone()));
    }
    if args.iter().all(|a| a.plain) {
        let args: Vec<&str> = args.iter().map(|a| a.text.as_str()).collect();
        if let Some(script) = shell_script(&program.text, &args) {
            return refused_line(script, depth + 1);
        }
    }
    refused_program(&program.text)
}

/// A word of a shell line.
struct Word {
    /// What the shell reads after removing quotes (expansions left as written).
    text: String,
    /// Nothing in it is expanded (`$…`, a glob, `~`, braces): `text` is what runs.
    plain: bool,
    /// `NAME=…`: an assignment, when it comes before the command.
    assignment: bool,
}

/// The simple commands of `line`, each as its words, or the construct that refuses it.
fn parse(line: &str) -> Result<Vec<Vec<Word>>, Refusal> {
    let c: Vec<char> = line.chars().collect();
    let mut commands: Vec<Vec<Word>> = vec![Vec::new()];
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            ' ' | '\t' => i += 1,
            '\n' | ';' | '|' => {
                commands.push(Vec::new());
                i += 1;
            }
            '&' if c.get(i + 1) == Some(&'>') => i = redirection(&c, i)?,
            '&' => {
                commands.push(Vec::new());
                i += 1;
            }
            '(' | ')' => return Err(Refusal::Construct("a subshell or function definition")),
            '<' | '>' => i = redirection(&c, i)?,
            '#' => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
            }
            _ => {
                let (word, next) = word(&c, i)?;
                let descriptor =
                    !word.text.is_empty() && word.text.chars().all(|d| d.is_ascii_digit());
                if descriptor && matches!(c.get(next), Some('<' | '>')) {
                    i = redirection(&c, next)?;
                } else {
                    commands.last_mut().expect("a command").push(word);
                    i = next;
                }
            }
        }
    }
    commands.retain(|words| !words.is_empty());
    Ok(commands)
}

/// The redirection whose operator starts at `c[i]`: allowed to `/dev/null` and between
/// descriptors (`>&2`, `2>&1`). Returns the index after its target.
fn redirection(c: &[char], i: usize) -> Result<usize, Refusal> {
    let file = Refusal::Construct("a redirection to a file");
    let rest: String = c[i..c.len().min(i + 3)].iter().collect();
    let (op, duplicates) = if rest.starts_with("<<") {
        return Err(Refusal::Construct("a here-document"));
    } else if rest.starts_with("<(") || rest.starts_with(">(") {
        return Err(Refusal::Construct("process substitution"));
    } else if rest.starts_with("&>>") {
        (3, false)
    } else if [">>", "&>", ">|", "<>"].iter().any(|o| rest.starts_with(o)) {
        (2, false)
    } else if rest.starts_with(">&") || rest.starts_with("<&") {
        (2, true)
    } else {
        (1, false)
    };
    let mut at = i + op;
    while matches!(c.get(at), Some(' ' | '\t')) {
        at += 1;
    }
    if c.get(at)
        .is_none_or(|ch| matches!(ch, '\n' | ';' | '&' | '|' | '(' | ')' | '<' | '>'))
    {
        return Err(UNPARSEABLE);
    }
    let (target, next) = word(c, at)?;
    let descriptor = target.text == "-"
        || (!target.text.is_empty() && target.text.chars().all(|d| d.is_ascii_digit()));
    match (target.plain, duplicates && descriptor, target.text.as_str()) {
        (true, true, _) | (true, _, "/dev/null") => Ok(next),
        _ => Err(file),
    }
}

/// The word that starts at `c[start]` and the index after it, quotes removed.
fn word(c: &[char], start: usize) -> Result<(Word, usize), Refusal> {
    let mut text = String::new();
    let mut plain = true;
    let mut quoted = false;
    let mut assignment = false;
    let mut i = start;
    while let Some(&ch) = c.get(i) {
        match ch {
            ' ' | '\t' | '\n' | ';' | '&' | '|' | '(' | ')' | '<' | '>' => break,
            '\\' => {
                match c.get(i + 1) {
                    None => return Err(UNPARSEABLE),
                    Some('\n') => {}
                    Some(&escaped) => text.push(escaped),
                }
                quoted = true;
                i += 2;
            }
            '\'' => {
                let len = c[i + 1..]
                    .iter()
                    .position(|&q| q == '\'')
                    .ok_or(UNPARSEABLE)?;
                text.extend(&c[i + 1..i + 1 + len]);
                quoted = true;
                i += len + 2;
            }
            '"' => {
                i = double_quoted(c, i + 1, &mut text, &mut plain)?;
                quoted = true;
            }
            '`' => return Err(SUBSTITUTION),
            '$' => {
                i = dollar(c, i, &mut text, false)?;
                plain = false;
            }
            '=' if !assignment && !quoted && is_name(&text) => {
                assignment = true;
                text.push('=');
                i += 1;
            }
            '*' | '?' | '[' | '{' => {
                plain = false;
                text.push(ch);
                i += 1;
            }
            '~' if i == start => {
                plain = false;
                text.push(ch);
                i += 1;
            }
            _ => {
                text.push(ch);
                i += 1;
            }
        }
    }
    Ok((
        Word {
            text,
            plain,
            assignment,
        },
        i,
    ))
}

/// The inside of a `"…"` from `c[start]` (just after the opening quote) into `text`; returns
/// the index after the closing quote.
fn double_quoted(
    c: &[char],
    start: usize,
    text: &mut String,
    plain: &mut bool,
) -> Result<usize, Refusal> {
    let mut i = start;
    while let Some(&ch) = c.get(i) {
        match ch {
            '"' => return Ok(i + 1),
            '\\' if matches!(c.get(i + 1), Some('$' | '`' | '"' | '\\' | '\n')) => {
                if c[i + 1] != '\n' {
                    text.push(c[i + 1]);
                }
                i += 2;
            }
            '`' => return Err(SUBSTITUTION),
            '$' => {
                i = dollar(c, i, text, true)?;
                *plain = false;
            }
            _ => {
                text.push(ch);
                i += 1;
            }
        }
    }
    Err(UNPARSEABLE)
}

/// The `$` at `c[i]` (`in_quotes`: inside `"…"`): a parameter (`$NAME`, `$!`, …) is kept as
/// written; a substitution, `${…}` and, unquoted, a `$'…'`/`$"…"` string are refused.
/// Returns the index after the `$`.
fn dollar(c: &[char], i: usize, text: &mut String, in_quotes: bool) -> Result<usize, Refusal> {
    match c.get(i + 1) {
        Some('(') => Err(SUBSTITUTION),
        Some('{') => Err(Refusal::Construct("a ${...} expansion")),
        Some('\'' | '"') if !in_quotes => Err(Refusal::Construct("a $'...' or $\"...\" string")),
        _ => {
            text.push('$');
            Ok(i + 1)
        }
    }
}

/// `text` is a shell variable name.
fn is_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}
