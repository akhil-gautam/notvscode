//! P7-FU-1 Fix 1 / Fix 2 (review M2, m8): the live tests' lift disarms the terminal fuse as
//! it does the binary fuse. The lift is scoped to the block that tests it and re-armed on
//! exit (even on panic) via [`Rearm`], so it is never left disarmed for the process. Its one
//! test starts nothing: it only queries the fuse. The static guard (`agents/tests/guard.rs`)
//! allows the lift here and in `live.rs` only. For this file it fails on a second test, on a
//! `mod`, `use`, `extern crate` or `macro_rules!`, and on any call other than the fuse's
//! queries, the lift, the re-arm, `Path::new`, `assert!`, `assert_eq!`, `.is_some()` and the
//! closures the file binds; a call it cannot name (`(f)(x)`) fails too.

struct Rearm;

impl Drop for Rearm {
    fn drop(&mut self) {
        nv_agents::rearm_real_agents_fuse();
    }
}

#[test]
fn the_live_lift_disarms_the_terminal_fuse() {
    let refused = || nv_agents::terminal_fuse::refused_terminal("claude --version", &[], []);
    let refuses_binary = || nv_agents::refuses_real_agent(std::path::Path::new("claude"));
    assert!(
        refused().is_some() && refuses_binary(),
        "cargo's config arms both fuses for tests"
    );
    {
        let _rearm = Rearm;
        nv_agents::allow_real_agents_for_live_tests();
        assert_eq!(refused(), None, "the lift disarms the terminal fuse");
    }
    assert!(
        refused().is_some() && refuses_binary(),
        "the lift is scoped and both fuses are re-armed after the block"
    );
}
