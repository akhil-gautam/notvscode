//! The Git output channel's entries, as the extension writes them (`_exec`, bundle offset
//! 369845, and the listener at activation, 761198): one `Git.onOutput` for the whole process,
//! so `rev-parse --show-toplevel` and `init` are logged like every other command. A command
//! is up to three entries: `> git <args> [<ms>ms]` (plus ` (cancelled)`; a cancelled command
//! logs nothing else), its stdout when one of the arguments is in `git.commandsToLog`, and its
//! stderr when there is any. Each entry loses its trailing blank lines.
use std::sync::{Arc, RwLock};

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
            args: args.to_vec(),
            millis,
            cancelled,
            stderr: if cancelled {
                String::new()
            } else {
                stderr.to_string()
            },
            stdout: (listed && !cancelled && !stdout.is_empty()).then(|| stdout.to_string()),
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
    commands_to_log: Vec<String>,
}

static SINK: RwLock<Option<Arc<Sink>>> = RwLock::new(None);

/// Report every git command of the process to `log` (the Git output channel), or stop with
/// `None`. Replaces the previous sink; `git.commandsToLog` is kept.
pub fn set_command_log(log: Option<CommandLog>) {
    let mut guard = SINK.write().unwrap_or_else(|e| e.into_inner());
    let commands_to_log = guard
        .as_ref()
        .map(|s| s.commands_to_log.clone())
        .unwrap_or_default();
    *guard = log.map(|log| {
        Arc::new(Sink {
            log,
            commands_to_log,
        })
    });
}

/// `git.commandsToLog`: the commands whose stdout goes to the log. Takes effect with the sink.
pub fn set_commands_to_log(commands: Vec<String>) {
    let mut guard = SINK.write().unwrap_or_else(|e| e.into_inner());
    if let Some(sink) = guard.as_ref() {
        *guard = Some(Arc::new(Sink {
            log: sink.log.clone(),
            commands_to_log: commands,
        }));
    }
}

/// The sink, when one is set: callers do no log work without it.
pub(crate) fn sink() -> Option<Arc<Sink>> {
    SINK.read().unwrap_or_else(|e| e.into_inner()).clone()
}

impl Sink {
    pub(crate) fn report(
        &self,
        args: &[String],
        elapsed: std::time::Duration,
        stdout: &[u8],
        stderr: &[u8],
    ) {
        let millis = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
        (self.log)(CommandLogLine::new(
            args,
            millis,
            false,
            &String::from_utf8_lossy(stdout),
            &String::from_utf8_lossy(stderr),
            &self.commands_to_log,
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
}
