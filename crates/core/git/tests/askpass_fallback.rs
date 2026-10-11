//! A process that never installs the scripts still never prompts.
#![cfg(unix)]
use std::{ffi::OsStr, time::Duration};

#[test]
fn without_install_the_fallback_still_never_prompts() {
    let out = nv_git::output(
        None,
        &[
            OsStr::new("-c"),
            OsStr::new(
                r#"alias.v=!printf '%s\n' "$GIT_ASKPASS" "$SSH_ASKPASS" "$SSH_ASKPASS_REQUIRE" "$GIT_EDITOR""#,
            ),
            OsStr::new("v"),
        ],
        &[],
        None,
        Duration::from_secs(60),
    )
    .expect("ran");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "true\ntrue\nforce\ntrue\n"
    );
}
