//! Shared by every test binary of this crate (`mod support;`): each git they run, the test's
//! own and `nv_git`'s, sees a temp HOME, no system config and an empty global config, set
//! before `main` (pre-audit G-03).
use std::{
    fs,
    sync::{Once, OnceLock},
};

static ISOLATE: Once = Once::new();
static HOME: OnceLock<tempfile::TempDir> = OnceLock::new();

extern "C" fn remove_home() {
    if let Some(home) = HOME.get() {
        let _ = fs::remove_dir_all(home.path());
    }
}

// Called again by binaries that run git themselves, in case one runs before `main`.
#[allow(dead_code)]
pub fn isolate() {
    ISOLATE.call_once(|| {
        let home = HOME.get_or_init(|| tempfile::tempdir().unwrap());
        let global = home.path().join("gitconfig");
        fs::write(&global, "").unwrap();
        // SAFETY: runs once, before `main`, while the process has one thread.
        unsafe {
            std::env::set_var("HOME", home.path());
            std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
            std::env::set_var("GIT_CONFIG_GLOBAL", &global);
            libc::atexit(remove_home);
        }
    });
}

#[cfg(target_os = "macos")]
#[used]
#[unsafe(link_section = "__DATA,__mod_init_func")]
static ISOLATE_BEFORE_MAIN: extern "C" fn() = {
    extern "C" fn init() {
        isolate();
    }
    init
};

#[cfg(target_os = "linux")]
#[used]
#[unsafe(link_section = ".init_array")]
static ISOLATE_BEFORE_MAIN: extern "C" fn() = {
    extern "C" fn init() {
        isolate();
    }
    init
};
