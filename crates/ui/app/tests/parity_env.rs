//! The parity capture (`NOTVSCODE_WINDOW_BOUNDS`) restores nothing and writes neither a
//! session nor backups: the launch reads the variable itself. Alone in its binary because it
//! sets a process variable.
use notvscode_launch::{Env, session_enabled};

#[test]
fn the_window_bounds_variable_turns_the_session_and_the_backups_off() {
    let settings = nv_settings::Settings::default();
    // SAFETY: the only test of this binary, so nothing else reads the environment meanwhile.
    unsafe { std::env::remove_var(nv_shell::window::BOUNDS_ENV) };
    assert!(
        session_enabled(&Env::from_process(&settings)),
        "without it the session and the backups are on"
    );
    unsafe { std::env::set_var(nv_shell::window::BOUNDS_ENV, "0,0,800,600") };
    assert!(!session_enabled(&Env::from_process(&settings)));
    unsafe { std::env::remove_var(nv_shell::window::BOUNDS_ENV) };
}
