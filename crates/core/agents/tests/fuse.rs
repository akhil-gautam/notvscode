//! The test fuse (P7-SAFE-1): with `NV_TEST_NO_REAL_AGENTS=1` (forced for every test by
//! `.cargo/config.toml`) an agent CLI outside the temp dirs is "not found", never run.
use nv_agents::{
    NO_REAL_AGENTS_VAR, Registry, SearchPath, builtin_agents, probe_version, refuses_real_agent,
};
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

/// A relative path or a bare name is refused even when it names a file under the temp dir from
/// here: `Command` would resolve it elsewhere (a bare name on `PATH`, a relative one from the
/// child's directory), so the file the fuse checked is not the one that would run.
#[test]
fn a_relative_or_bare_name_is_refused_even_when_it_resolves_under_the_temp_dir() {
    let dir = tempfile::tempdir().unwrap();
    let script = std::fs::canonicalize(dir.path()).unwrap().join("claude");
    std::fs::write(&script, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    // The same file, as a path relative to this test's directory.
    let cwd = std::env::current_dir().unwrap();
    let mut relative = std::path::PathBuf::new();
    for _ in cwd.components().skip(1) {
        relative.push("..");
    }
    relative.push(script.strip_prefix("/").unwrap());
    assert_eq!(std::fs::canonicalize(&relative).unwrap(), script);
    assert!(!refuses_real_agent(&script), "the absolute path is allowed");
    assert!(refuses_real_agent(&relative), "{}", relative.display());
    assert!(refuses_real_agent(Path::new("claude")));
}

/// `AgentSpec::command` is the ACP start (`Peer::spawn(spec.command(..))`): a refused binary
/// becomes a program that is not there.
#[test]
fn a_spec_command_for_a_refused_binary_cannot_start() {
    let dir = tempfile::tempdir().unwrap();
    for spec in builtin_agents() {
        let mut cmd = spec.command(Path::new("/usr/bin/true"), dir.path(), "/usr/bin:/bin");
        let err = cmd
            .spawn()
            .err()
            .unwrap_or_else(|| panic!("{} started", spec.id));
        assert_eq!(err.kind(), std::io::ErrorKind::NotFound, "{}", spec.id);
    }
}

/// A binary the search finds but the fuse refuses is not found: the result does not depend on
/// the agents installed on the machine.
#[test]
fn a_refused_binary_is_not_listed_as_installed() {
    let mut registry = Registry::default();
    let mut warnings = Vec::new();
    registry.apply_config(r#"{"claude": {"command": "true"}}"#, &mut warnings);
    assert!(warnings.is_empty(), "{warnings:?}");
    let search = SearchPath {
        dirs: vec!["/usr/bin".into(), "/bin".into()],
    };
    let found = registry.detect_with(&search, |_| panic!("a refused binary is not probed"));
    let claude = found.iter().find(|d| d.spec.id == "claude").unwrap();
    assert!(!claude.installed(), "{:?}", claude.binary);
}
