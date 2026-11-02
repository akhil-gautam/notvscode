//! `ProcessLaunch::launch` starts the Claude Code and Codex CLIs (the bridges only start one
//! through `Launch::launch`): behind the test fuse (P7-SAFE-1), a binary outside the temp dirs
//! is "not found" (`NV_TEST_NO_REAL_AGENTS=1` is set for every test by `.cargo/config.toml`).
use nv_adapters::{Launch, ProcessLaunch};
use std::{collections::BTreeMap, io::ErrorKind, path::Path};

#[test]
fn launching_a_binary_outside_the_temp_dirs_is_not_found() {
    let dir = tempfile::tempdir().unwrap();
    // Stand-ins, never an agent CLI: if the fuse broke, these would start harmlessly. `cat`
    // is a bare name that `PATH` (below) finds.
    for binary in ["/usr/bin/true", "/bin/cat", "cat"] {
        let launch = ProcessLaunch {
            binary: binary.into(),
            args: Vec::new(),
            env: BTreeMap::new(),
            path_var: "/usr/bin:/bin".into(),
        };
        let err = launch
            .launch(&[], Path::new(dir.path()))
            .err()
            .unwrap_or_else(|| panic!("{binary} started"));
        assert_eq!(err.kind(), ErrorKind::NotFound, "{binary}");
    }
}
