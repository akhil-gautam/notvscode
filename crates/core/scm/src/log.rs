//! The Git output channel's lines, as the extension writes them (`_exec`, bundle offset
//! 370528): `> git <args> [<ms>ms]` (plus ` (cancelled)`), then stderr when there is any, and
//! stdout only when one of the arguments is in `git.commandsToLog`.
use std::sync::Arc;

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
    /// argument is in `commands_to_log`.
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
            stderr: stderr.to_string(),
            stdout: (listed && !stdout.is_empty()).then(|| stdout.to_string()),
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

    /// [`text`](Self::text), then the stdout (when listed) and the stderr (when any), each on
    /// its own line.
    pub fn full_text(&self) -> String {
        let mut text = self.text();
        for part in [self.stdout.as_deref(), Some(self.stderr.as_str())] {
            if let Some(part) = part.filter(|p| !p.is_empty()) {
                text.push('\n');
                text.push_str(part);
            }
        }
        text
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
        let unlisted = CommandLogLine::new(&a, 5, false, "Already up to date.", "warn", &[]);
        assert_eq!(unlisted.stdout, None);
        assert_eq!(unlisted.full_text(), "> git -c x=y pull [5ms]\nwarn");
        // Any argument counts, as `e.find(s => commandsToLog.includes(s))` does.
        let listed = CommandLogLine::new(&a, 5, false, "Already up to date.", "", &["pull".into()]);
        assert_eq!(listed.stdout.as_deref(), Some("Already up to date."));
        assert_eq!(
            listed.full_text(),
            "> git -c x=y pull [5ms]\nAlready up to date."
        );
        let both = CommandLogLine::new(&a, 5, false, "out", "err", &["pull".into()]);
        assert_eq!(both.full_text(), "> git -c x=y pull [5ms]\nout\nerr");
        // Nothing to say, nothing logged beyond the line.
        let empty = CommandLogLine::new(&a, 5, false, "", "", &["pull".into()]);
        assert_eq!(empty.stdout, None);
        assert_eq!(empty.full_text(), empty.text());
    }
}
