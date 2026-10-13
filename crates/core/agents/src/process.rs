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

/// The variable that makes the agent probes and spawns refuse a binary outside the temp
/// directories (P7-SAFE-1): set for every test by `.cargo/config.toml`, so a test that reaches
/// the default lookup cannot run an agent CLI installed on the machine.
pub const NO_REAL_AGENTS_VAR: &str = "NV_TEST_NO_REAL_AGENTS";

static LIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Disarms the fuse for this process: only `agent_host/tests/live.rs` calls it, once
/// `NV_LIVE_AGENTS=1` says the user asked for the real agents (the variable is forced by
/// `.cargo/config.toml`, and a process cannot unset it without `unsafe`).
#[doc(hidden)]
pub fn allow_real_agents_for_live_tests() {
    LIVE.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// `binary` is refused: the fuse is armed (`NV_TEST_NO_REAL_AGENTS=1`) and the binary is not
/// under `std::env::temp_dir()` or `CARGO_TARGET_TMPDIR`. The caller reports "not found".
pub fn refuses_real_agent(binary: &Path) -> bool {
    if LIVE.load(std::sync::atomic::Ordering::Relaxed) {
        return false;
    }
    if std::env::var_os(NO_REAL_AGENTS_VAR).is_none_or(|v| v != "1") {
        return false;
    }
    let mut roots = vec![std::env::temp_dir()];
    roots.extend(std::env::var_os("CARGO_TARGET_TMPDIR").map(std::path::PathBuf::from));
    !is_under_any(binary, &roots)
}

/// `binary` is inside one of `roots`, by real path where the files exist (macOS: `/var` is
/// `/private/var`).
fn is_under_any(binary: &Path, roots: &[std::path::PathBuf]) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let binary = real(binary);
    roots.iter().any(|r| binary.starts_with(real(r)))
}

/// `<binary> --version`, within `timeout`. `None` for a binary the fuse refuses.
pub fn probe_version(binary: &Path, path_var: &str, timeout: Duration) -> Option<String> {
    if refuses_real_agent(binary) {
        return None;
    }
    let mut cmd = Command::new(binary);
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn a_binary_outside_the_roots_is_not_under_them() {
        let roots = [std::env::temp_dir()];
        assert!(!is_under_any(Path::new("/usr/bin/true"), &roots));
        assert!(!is_under_any(Path::new("/opt/homebrew/bin/claude"), &roots));
    }

    #[test]
    fn a_tempdir_script_is_under_the_roots_by_real_path() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("claude");
        std::fs::write(&script, "#!/bin/sh\n").unwrap();
        assert!(is_under_any(&script, &[std::env::temp_dir()]));
        // A `..` out of the root is not under it.
        let escape: PathBuf = dir.path().join("../../../usr/bin/true");
        assert!(!is_under_any(&escape, &[dir.path().to_path_buf()]));
    }
}
