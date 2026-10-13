//! The test fuse (P7-SAFE-1): with `NV_TEST_NO_REAL_AGENTS=1` (forced for every test by
//! `.cargo/config.toml`) an agent CLI outside the temp dirs is "not found", never run.
use nv_agents::{NO_REAL_AGENTS_VAR, probe_version, refuses_real_agent};
use std::{os::unix::fs::PermissionsExt, path::Path, time::Duration};

#[test]
fn the_fuse_is_armed_for_tests() {
    assert_eq!(
        std::env::var(NO_REAL_AGENTS_VAR).as_deref(),
        Ok("1"),
        "`.cargo/config.toml` [env] sets it for every test"
    );
}

#[test]
fn a_binary_outside_the_temp_dirs_is_refused_and_not_probed() {
    // `git --version` prints a version, so a probe that ran it would find one.
    for real in ["/usr/bin/git", "/usr/bin/true", "/opt/homebrew/bin/claude"] {
        assert!(refuses_real_agent(Path::new(real)), "{real}");
    }
    assert_eq!(
        probe_version(
            Path::new("/usr/bin/git"),
            "/usr/bin:/bin",
            Duration::from_secs(5)
        ),
        None
    );
}

#[test]
fn a_script_in_a_temp_dir_is_probed() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("claude");
    std::fs::write(&script, "#!/bin/sh\necho 'claude 9.8.7'\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!refuses_real_agent(&script));
    assert_eq!(
        probe_version(&script, "/usr/bin:/bin", Duration::from_secs(5)).as_deref(),
        Some("9.8.7")
    );
}
