//! The one way the app runs `git`, for Source Control (`nv_scm`) and the agent's checkpoints
//! and worktrees ([`crate::Repo`]).
//!
//! It starts from the login shell's environment (`nv_shell_env`), like the terminals: an app
//! started from the Dock has launchd's `PATH`, which has neither the `node` a husky hook
//! needs, nor Homebrew's `git-lfs` and `gpg`. VS Code's Git extension runs in the extension
//! host with that environment too. On top of it go the settings every call needs: English
//! messages to parse, no pager, no optional locks, no credential prompt nobody could
//! answer, literal pathspecs (`[id].txt` is a file name, not a pattern).
//!
//! The call is [`nv_process::output_with_input`]: git leads its own process group, which is
//! killed with everything a hook started when git times out or exits, and its output is
//! read until a short grace after git exits at most, so a hook's daemon holding the pipes
//! open cannot freeze the caller.
use std::{
    ffi::OsStr,
    io,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::{Mutex, OnceLock},
    time::Duration,
};

type RecordedGitCall = (Option<PathBuf>, Vec<String>);
static RECORDED_GIT_CALLS: OnceLock<Mutex<Option<Vec<RecordedGitCall>>>> = OnceLock::new();

/// Start recording every git command `output` is asked to run (tests).
#[doc(hidden)]
pub fn start_git_call_recording() {
    let slot = RECORDED_GIT_CALLS.get_or_init(|| Mutex::new(None));
    *slot.lock().unwrap() = Some(Vec::new());
}

/// Stop recording git commands.
#[doc(hidden)]
pub fn stop_git_call_recording() {
    if let Some(slot) = RECORDED_GIT_CALLS.get() {
        *slot.lock().unwrap() = None;
    }
}

/// The `(dir, args)` of the git commands recorded since [`start_git_call_recording`].
#[doc(hidden)]
pub fn recorded_git_calls() -> Vec<RecordedGitCall> {
    RECORDED_GIT_CALLS
        .get()
        .and_then(|s| s.lock().unwrap().clone())
        .unwrap_or_default()
}

/// `git`, in `dir` when given, with the environment described above.
pub fn command(dir: Option<&Path>) -> Command {
    let mut cmd = Command::new("git");
    nv_shell_env::apply(&mut cmd);
    cmd.env("LANGUAGE", "en")
        .env("LC_ALL", "en_US.UTF-8")
        .env("LANG", "en_US.UTF-8")
        .env("GIT_PAGER", "cat")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_LITERAL_PATHSPECS", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    // After the login environment: an askpass or editor the user's shell exports is replaced.
    cmd.envs(crate::askpass::env());
    if let Some(dir) = dir {
        cmd.current_dir(dir);
    }
    cmd
}

/// Run `git args` (in `dir` when given, with `env` besides [`command`]'s) feeding `input` to
/// its stdin, and collect its output. Fails with [`io::ErrorKind::TimedOut`] after
/// `timeout`, with the whole group killed.
pub fn output<S: AsRef<OsStr>>(
    dir: Option<&Path>,
    args: &[S],
    env: &[(&str, &OsStr)],
    input: Option<&[u8]>,
    timeout: Duration,
) -> io::Result<Output> {
    if let Some(slot) = RECORDED_GIT_CALLS.get()
        && let Some(list) = &mut *slot.lock().unwrap()
    {
        list.push((
            dir.map(Path::to_path_buf),
            args.iter()
                .map(|a| a.as_ref().to_string_lossy().into_owned())
                .collect(),
        ));
    }
    let mut cmd = command(dir);
    cmd.args(args);
    for (k, v) in env {
        cmd.env(k, v);
    }
    nv_process::output_with_input(cmd, input, timeout)
}
