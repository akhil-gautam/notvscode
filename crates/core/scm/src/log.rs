//! The Git output channel's entries, as the extension writes them (`_exec`, bundle offset
//! 369845, and the listener at activation, 761198): one `Git.onOutput` for the whole process,
//! so `rev-parse --show-toplevel` and `init` are logged like every other command. A command
//! is up to three entries: `> git <args> [<ms>ms]` (plus ` (cancelled)`; a cancelled command
//! logs nothing else), its stdout when one of the arguments is in `git.commandsToLog`, and its
//! stderr when there is any. Each entry loses its trailing blank lines.
use std::{
    cell::RefCell,
    sync::{Arc, RwLock},
};

/// `text` with the `user:password@` of every URL in it replaced: for logs.
pub(crate) fn redact_url_userinfo(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find("://") {
        let before = &rest[..pos];
        let scheme_start = before
            .char_indices()
            .rev()
            .take_while(|(_, c)| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
            .last()
            .map(|(i, _)| i)
            .unwrap_or(before.len());
        let scheme = &before[scheme_start..];
        if !scheme
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic)
        {
            out.push_str(&rest[..pos + 3]);
            rest = &rest[pos + 3..];
            continue;
        }
        out.push_str(&rest[..pos + 3]);
        let after = &rest[pos + 3..];
        let auth_end = after
            .char_indices()
            .find(|(_, c)| {
                matches!(
                    c,
                    '/' | '?' | '#' | '\\' | ' ' | '\t' | '\n' | '\r' | '"' | '<' | '>'
                )
            })
            .map(|(i, _)| i)
            .unwrap_or(after.len());
        let authority = &after[..auth_end];
        if let Some(at) = authority.rfind('@') {
            out.push_str("<redacted>@");
            out.push_str(&authority[at + 1..]);
        } else {
            out.push_str(authority);
        }
        rest = &after[auth_end..];
    }
    out.push_str(rest);
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandLogLine {
    pub args: Vec<String>,
    pub millis: u64,
    pub cancelled: bool,
    pub stderr: String,
    pub stdout: Option<String>,
}

pub type CommandLog = Arc<dyn Fn(CommandLogLine) + Send + Sync>;

impl CommandLogLine {
    /// The line of one finished command. `stdout` is kept only when it is not empty and an
    /// argument is in `commands_to_log`; a cancelled command keeps neither output.
    pub fn new(
        args: &[String],
        millis: u64,
        cancelled: bool,
        stdout: &str,
        stderr: &str,
        commands_to_log: &[String],
    ) -> CommandLogLine {
        let listed = args.iter().any(|a| commands_to_log.contains(a));
        CommandLogLine {
            args: args.iter().map(|a| redact_url_userinfo(a)).collect(),
            millis,
            cancelled,
            stderr: if cancelled {
                String::new()
            } else {
                redact_url_userinfo(stderr)
            },
            stdout: (listed && !cancelled && !stdout.is_empty())
                .then(|| redact_url_userinfo(stdout)),
        }
    }

    /// `> git fetch --all [12ms]`. VS Code prints one leading space after the level tag; the
    /// channel adds it.
    pub fn text(&self) -> String {
        let cancelled = if self.cancelled { " (cancelled)" } else { "" };
        format!(
            "> git {} [{}ms]{cancelled}",
            self.args.join(" "),
            self.millis
        )
    }

    /// The channel entries of this command, in the order VS Code logs them.
    pub fn entries(&self) -> Vec<String> {
        let mut entries = vec![self.text()];
        for part in [self.stdout.as_deref(), Some(self.stderr.as_str())] {
            if let Some(part) = part.filter(|p| !p.is_empty()) {
                entries.push(trim_blank_lines(part));
            }
        }
        entries
    }
}

/// Lines split at `\r?\n`, trailing blank ones dropped, joined with `\n` (the listener `P`).
fn trim_blank_lines(text: &str) -> String {
    let mut lines: Vec<&str> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

pub(crate) struct Sink {
    log: CommandLog,
    /// A scope's own `git.commandsToLog`; the process-wide sink reads the global list.
    commands_to_log: Option<Vec<String>>,
}

#[derive(Clone)]
struct Scoped {
    log: CommandLog,
    commands_to_log: Vec<String>,
}

static SINK: RwLock<Option<CommandLog>> = RwLock::new(None);
/// `git.commandsToLog`, kept apart from the sink so that a settings pass that runs before the
/// Output channel exists is not lost.
static COMMANDS_TO_LOG: RwLock<Vec<String>> = RwLock::new(Vec::new());

thread_local! {
    /// A log for the git calls of this thread only, which wins over the process-wide one.
    static SCOPED: RefCell<Option<Scoped>> = const { RefCell::new(None) };
}

/// Report every git command of the process to `log` (the Git output channel), or stop with
/// `None`. Replaces the previous sink; `git.commandsToLog` is kept.
pub fn set_command_log(log: Option<CommandLog>) {
    *SINK.write().unwrap_or_else(|e| e.into_inner()) = log;
}

/// `git.commandsToLog`: the commands whose stdout goes to the log. Takes effect at once, with
/// or without a sink.
pub fn set_commands_to_log(commands: Vec<String>) {
    *COMMANDS_TO_LOG.write().unwrap_or_else(|e| e.into_inner()) = commands;
}

/// Run `f` with the git commands it runs on this thread reported to `log` instead of the
/// process-wide sink, with the window's own `git.commandsToLog`: one window's operation logs
/// to that window's channel, whatever other windows (or concurrent tests) do.
pub fn with_scoped_log<T>(
    log: CommandLog,
    commands_to_log: Vec<String>,
    f: impl FnOnce() -> T,
) -> T {
    struct Restore(Option<Scoped>);
    impl Drop for Restore {
        fn drop(&mut self) {
            SCOPED.with(|s| *s.borrow_mut() = self.0.take());
        }
    }
    let scoped = Scoped {
        log,
        commands_to_log,
    };
    let _restore = Restore(SCOPED.with(|s| s.borrow_mut().replace(scoped)));
    f()
}

/// The sink for a call on this thread, when there is one: callers do no log work without it.
pub(crate) fn sink() -> Option<Sink> {
    if let Some(scoped) = SCOPED.with(|s| s.borrow().clone()) {
        return Some(Sink {
            log: scoped.log,
            commands_to_log: Some(scoped.commands_to_log),
        });
    }
    let log = SINK.read().unwrap_or_else(|e| e.into_inner()).clone()?;
    Some(Sink {
        log,
        commands_to_log: None,
    })
}

impl Sink {
    /// `cancelled`: the command was stopped by its caller; it logs its line and nothing else.
    pub(crate) fn report(
        &self,
        args: &[String],
        elapsed: std::time::Duration,
        cancelled: bool,
        stdout: &[u8],
        stderr: &[u8],
    ) {
        let millis = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
        let global = COMMANDS_TO_LOG.read().unwrap_or_else(|e| e.into_inner());
        let commands = self.commands_to_log.as_deref().unwrap_or(&global);
        (self.log)(CommandLogLine::new(
            args,
            millis,
            cancelled,
            &String::from_utf8_lossy(stdout),
            &String::from_utf8_lossy(stderr),
            commands,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn the_line_has_the_args_the_time_and_the_cancel_mark() {
        let line = CommandLogLine::new(&args(&["fetch", "--all"]), 12, false, "", "", &[]);
        assert_eq!(line.text(), "> git fetch --all [12ms]");
        let line = CommandLogLine::new(&args(&["push"]), 3, true, "", "", &[]);
        assert_eq!(line.text(), "> git push [3ms] (cancelled)");
    }

    #[test]
    fn stderr_follows_and_stdout_only_when_the_command_is_listed() {
        let a = args(&["-c", "x=y", "pull"]);
        let unlisted = CommandLogLine::new(&a, 5, false, "Already up to date.", "warn\n", &[]);
        assert_eq!(unlisted.stdout, None);
        assert_eq!(unlisted.entries(), ["> git -c x=y pull [5ms]", "warn"]);
        // Any argument counts, as `e.find(s => commandsToLog.includes(s))` does.
        let listed =
            CommandLogLine::new(&a, 5, false, "Already up to date.\n", "", &["pull".into()]);
        assert_eq!(listed.stdout.as_deref(), Some("Already up to date.\n"));
        assert_eq!(
            listed.entries(),
            ["> git -c x=y pull [5ms]", "Already up to date."]
        );
        let both = CommandLogLine::new(&a, 5, false, "out\n", "err\n", &["pull".into()]);
        assert_eq!(both.entries(), ["> git -c x=y pull [5ms]", "out", "err"]);
        // Nothing to say, nothing logged beyond the line.
        let empty = CommandLogLine::new(&a, 5, false, "", "", &["pull".into()]);
        assert_eq!(empty.entries(), [empty.text()]);
    }

    #[test]
    fn entries_lose_trailing_blank_lines_but_keep_inner_ones() {
        let line = CommandLogLine::new(&args(&["fetch"]), 1, false, "", "a\r\n\r\nb\n\n  \n", &[]);
        assert_eq!(line.entries()[1], "a\n\nb");
    }

    #[test]
    fn a_cancelled_command_logs_only_its_line() {
        let line = CommandLogLine::new(&args(&["push"]), 9, true, "out", "err", &["push".into()]);
        assert_eq!(line.entries(), ["> git push [9ms] (cancelled)"]);
    }

    #[test]
    fn git_urls_redact_userinfo_in_args_stdout_and_stderr() {
        let a = args(&[
            "fetch",
            "https://user:token@example.com:8443/org/repo.git",
            "ssh://git:secret@example.com/org/repo.git",
        ]);
        let line = CommandLogLine::new(
            &a,
            4,
            false,
            "from https://outuser:outpass@other.example/repo\n",
            "fatal: could not read https://erruser:errpass@third.example/x (or git@github.com:org/repo.git)\n",
            &["fetch".into()],
        );
        let entries = line.entries().join("\n");
        for secret in [
            "user:token",
            "git:secret",
            "outuser:outpass",
            "erruser:errpass",
        ] {
            assert!(!entries.contains(secret), "{secret} leaked in {entries}");
            assert!(
                !line.args.join(" ").contains(secret),
                "{secret} in {:?}",
                line.args
            );
        }
        assert!(entries.contains("https://<redacted>@example.com:8443/org/repo.git"));
        assert!(entries.contains("ssh://<redacted>@example.com/org/repo.git"));
        assert!(entries.contains("from https://<redacted>@other.example/repo"));
        assert!(entries.contains("https://<redacted>@third.example/x"));
        assert!(
            entries.contains("git@github.com:org/repo.git"),
            "scp syntax is not a URL authority"
        );
        assert_eq!(redact_url_userinfo("plain text"), "plain text");
        // `( ) '` are legal in a password, and an IPv6 host has brackets.
        for url in ["https://u:p(a)s's@example.com/r", "https://u:pass@[::1]/r"] {
            let out = redact_url_userinfo(url);
            assert!(out.starts_with("https://<redacted>@"), "{out}");
            assert!(!out.contains("s's") && !out.contains("pass"), "{out}");
        }
        assert_eq!(
            redact_url_userinfo("https://example.com/org/repo.git"),
            "https://example.com/org/repo.git"
        );
    }
}
