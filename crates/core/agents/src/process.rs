use std::{
    path::Path,
    process::{Command, Output},
    time::Duration,
};

/// Run `cmd` with stdin closed, collecting its output; `None` if it cannot start or has not
/// exited within `timeout` (a CLI waiting on a prompt, a login shell stuck in an rc file), in
/// which case it is killed along with everything it started ([`nv_process::output`]).
pub fn output_with_timeout(cmd: Command, timeout: Duration) -> Option<Output> {
    nv_process::output(cmd, timeout).ok()
}

/// The version in a `--version` line: the first word that starts with a digit, trimmed of a
/// leading `v` and trailing punctuation ("2.1.285 (Claude Code)", "codex-cli 0.153.4").
pub fn parse_version(text: &str) -> Option<String> {
    text.lines()
        .flat_map(str::split_whitespace)
        .map(|w| w.trim_start_matches('v'))
        .find(|w| w.starts_with(|c: char| c.is_ascii_digit()))
        .map(|w| {
            w.trim_end_matches(|c: char| !c.is_ascii_alphanumeric())
                .to_string()
        })
}

/// `<binary> --version`, within `timeout`. `None` for a binary the fuse refuses.
pub fn probe_version(binary: &Path, path_var: &str, timeout: Duration) -> Option<String> {
    let mut cmd = nv_shell_env::agent_fuse::agent_command(binary);
    // Not in the process's directory: that may be an untrusted repository.
    cmd.arg("--version")
        .env("PATH", path_var)
        .current_dir(nv_shell_env::neutral_dir());
    let out = output_with_timeout(cmd, timeout)?;
    if !out.status.success() {
        return None;
    }
    parse_version(&String::from_utf8_lossy(&out.stdout))
        .or_else(|| parse_version(&String::from_utf8_lossy(&out.stderr)))
}
