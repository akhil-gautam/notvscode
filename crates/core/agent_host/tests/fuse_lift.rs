//! P7-FU-1 Fix 1 (review M2): the live tests' lift disarms the terminal fuse as it does the
//! binary fuse. This is a test binary of its own because the lift holds for the whole
//! process. Its one test starts nothing: it only asks the fuse. The static guard allows the
//! lift here and in `live.rs` only.

#[test]
fn the_live_lift_disarms_the_terminal_fuse() {
    let refused = || nv_agents::terminal_fuse::refused_terminal("claude --version", &[], []);
    assert!(
        refused().is_some(),
        "cargo's config arms the fuse for tests"
    );
    nv_agents::allow_real_agents_for_live_tests();
    assert_eq!(refused(), None, "the lift disarms the terminal fuse");
}
