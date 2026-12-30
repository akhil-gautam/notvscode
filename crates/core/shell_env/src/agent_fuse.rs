//! The test fuse for agent CLIs (P7-SAFE-1): with `NV_TEST_NO_REAL_AGENTS=1` no agent binary
//! outside `std::env::temp_dir()` is started. It lives here, below every crate that starts
//! one (`nv_agents`' probe and spec command, `nv_adapters`' launch), so each `Command` for an
//! agent binary is made by [`agent_command`] and a refused one cannot start: its program is
//! a path that does not exist, so starting it fails with `NotFound`, and nothing panics.
use std::{
    path::{Path, PathBuf},
    process::Command,
};

/// The variable that arms the fuse (only the exact value `1` does). The repository's
/// `.cargo/config.toml` sets it for every `cargo` run; `NV_TEST_NO_REAL_AGENTS=0` starts real
/// agents from a `cargo run`.
pub const NO_REAL_AGENTS_VAR: &str = "NV_TEST_NO_REAL_AGENTS";

/// What a refused binary is replaced by: a path that is never there.
const REFUSED_PROGRAM: &str = "/nonexistent/notvscode-refused-agent-binary";

static LIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Disarms the fuse for this process. Only `agent_host/tests/live.rs` (once
/// `NV_LIVE_AGENTS=1` says the user asked for their real agents) and
/// `agent_host/tests/fuse_lift.rs` (which scopes the lift and restores it via
/// [`rearm_for_live_tests`] on exit) may call it; the static guard in `nv_agents` enforces
/// that. The variable is set by cargo's config and a process cannot unset it without `unsafe`.
#[cfg(feature = "live-agents")]
pub fn lift_for_live_tests() {
    LIVE.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Re-arms the fuse after a scoped lift in `agent_host/tests/fuse_lift.rs`.
#[cfg(feature = "live-agents")]
pub fn rearm_for_live_tests() {
    LIVE.store(false, std::sync::atomic::Ordering::Relaxed);
}

/// `binary` is refused: the fuse is armed and the binary is not an absolute path under the
/// temp directory (by real path, so `..` and symlink escapes do not count). A bare name or a
/// relative path is refused whatever it resolves to here: `Command` looks a bare name up on
/// `PATH` and a relative one from the child's directory, not from the file this checks. The
/// app's binaries come from `SearchPath::resolve` and are absolute. The caller treats a
/// refused binary as not found.
pub fn refuses_real_agent(binary: &Path) -> bool {
    armed() && (!binary.is_absolute() || !is_under_any(binary, &[std::env::temp_dir()]))
}

/// The fuse is armed in this process and the live tests have not lifted it: when
/// [`NO_REAL_AGENTS_VAR`] is set it must be exactly `1`; when it is unset (a test binary run
/// directly, outside cargo's `[env]`) the fuse is armed if this process's executable is in a
/// `target*` `deps` directory. `nv_agents`' terminal fuse checks the same condition.
pub fn armed() -> bool {
    !LIVE.load(std::sync::atomic::Ordering::Relaxed)
        && match std::env::var_os(NO_REAL_AGENTS_VAR) {
            Some(v) => arms(Some(&v)),
            None => running_test_binary_from_deps(),
        }
}

fn running_test_binary_from_deps() -> bool {
    std::env::current_exe()
        .ok()
        .is_some_and(|exe| in_test_deps_dir(&exe))
}

fn in_test_deps_dir(exe: &Path) -> bool {
    let in_deps = exe
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|n| n == "deps");
    let under_target = exe.ancestors().skip(2).any(|dir| {
        dir.file_name()
            .is_some_and(|n| n.to_string_lossy().contains("target"))
    });
    in_deps && under_target
}

/// `value` of [`NO_REAL_AGENTS_VAR`] arms the fuse: only the exact value `1` does, so `0` (or
/// any other value) starts the real agents from a `cargo run`.
fn arms(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|v| v == "1")
}

/// `binary` is inside one of `roots`, by real path where the files exist (macOS: `/var` is
/// `/private/var`), compared component by component.
pub fn is_under_any(binary: &Path, roots: &[PathBuf]) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let binary = real(binary);
    roots.iter().any(|r| binary.starts_with(real(r)))
}

/// The command that starts the agent binary `binary`: the binary, or when the fuse refuses it
/// a program that cannot start (so every spawn of it fails with `NotFound`).
pub fn agent_command(binary: &Path) -> Command {
    if refuses_real_agent(binary) {
        return Command::new(REFUSED_PROGRAM);
    }
    Command::new(binary)
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn armed_in_a_cargo_or_test_binary() {
        assert!(armed());
    }

    #[test]
    fn only_the_exact_value_1_arms_the_fuse() {
        use std::ffi::OsStr;
        assert!(arms(Some(OsStr::new("1"))));
        for value in ["0", "", "true", "yes", " 1", "1 ", "01", "11"] {
            assert!(!arms(Some(OsStr::new(value))), "{value:?} armed the fuse");
        }
        assert!(!arms(None));
    }

    #[test]
    fn direct_test_binary_paths_are_recognised() {
        assert!(in_test_deps_dir(Path::new(
            "/w/targets/lane/debug/deps/nv_shell_env-0123456789abcdef"
        )));
        assert!(in_test_deps_dir(Path::new(
            "/w/p7-target/debug/deps/agents-0123456789abcdef"
        )));
        assert!(!in_test_deps_dir(Path::new("/w/target/debug/notvscode")));
        assert!(!in_test_deps_dir(Path::new("/usr/local/bin/something")));
    }

    #[test]
    fn a_sibling_that_only_shares_a_name_prefix_is_not_under_a_root() {
        assert!(!is_under_any(
            Path::new("/tmp-evil/claude"),
            &[PathBuf::from("/tmp")]
        ));
    }
}
