//! `AgentSession::spawn` is behind the test fuse (P7-SAFE-1): a binary outside the temp dirs
//! is "not found" (`NV_TEST_NO_REAL_AGENTS=1` is forced for every test by `.cargo/config.toml`).
// Every git this binary runs is isolated from the real config, before `main` (G-03).
mod support;
use nv_agent_host::AgentSession;
use nv_agents::builtin_agents;
use nv_threads::Thread;
use std::{io::ErrorKind, path::Path};

#[test]
fn spawning_a_binary_outside_the_temp_dirs_is_not_found() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().canonicalize().unwrap();
    for spec in builtin_agents() {
        let thread = Thread::new(cwd.clone(), nv_threads::now_ms());
        let err = AgentSession::spawn(
            &spec,
            Path::new("/usr/bin/true"),
            "/usr/bin:/bin",
            cwd.clone(),
            thread,
            None,
        )
        .err()
        .unwrap_or_else(|| panic!("{} started /usr/bin/true", spec.id));
        assert_eq!(err.kind(), ErrorKind::NotFound, "{}", spec.id);
    }
}
