//! The default profile picker's list and a path written for a shell (VS Code 1.141.0
//! `detectAvailableUnixProfiles`, `_sortProfileQuickPickItems`, `preparePathForShell`).
use nv_settings::{SettingsStore, TerminalSettings};
use nv_terminal::{
    input::send_text_bytes,
    profiles::{available_profiles, prepare_path_for_shell, sort_profiles},
};
use std::path::Path;

fn settings(user: &str) -> TerminalSettings {
    let mut store = SettingsStore::new();
    store.set_user(Some(user)).unwrap();
    store.settings().terminal.clone()
}

const SHELLS: &str = "# List of acceptable shells\n/bin/bash\n/bin/csh\n/bin/dash\n/bin/ksh\n/bin/sh\n/bin/tcsh\n/bin/zsh\n";

fn exists(files: &'static [&'static str]) -> impl Fn(&Path) -> bool {
    move |p| files.iter().any(|f| Path::new(f) == p)
}

#[test]
fn the_default_profiles_are_configured_and_the_other_shells_detected() {
    let have = exists(&[
        "/bin/bash",
        "/bin/csh",
        "/bin/dash",
        "/bin/zsh",
        "/usr/bin/zsh",
        "/bin/sh",
    ]);
    let profiles = available_profiles(
        &settings("{}"),
        Some(SHELLS),
        Some("/nonexistent:/bin:/usr/bin".as_ref()),
        &have,
    );
    let named = |n: &str| profiles.iter().find(|p| p.name == n);
    // The default profiles, found on PATH.
    let zsh = named("zsh").expect("zsh");
    assert!(!zsh.auto_detected && zsh.from_path);
    assert_eq!(zsh.path, "/bin/zsh");
    assert_eq!(zsh.args, ["-l"]);
    assert_eq!(zsh.description(), "zsh -l");
    // fish, pwsh and tmux are configured but not installed: dropped.
    assert!(named("fish").is_none() && named("pwsh").is_none() && named("tmux").is_none());
    // /etc/shells entries with no configured profile are detected, with their full path.
    let dash = named("dash").expect("dash");
    assert!(dash.auto_detected && !dash.from_path);
    assert_eq!(dash.description(), "/bin/dash");
    assert!(named("csh").is_some_and(|p| p.auto_detected));
    // A listed shell that does not exist is not offered; `bash` and `sh` are configured / listed.
    assert!(named("ksh").is_none());
    assert!(named("bash").is_some_and(|p| !p.auto_detected));
    assert!(named("sh").is_some_and(|p| p.auto_detected));
}

#[test]
fn a_user_profile_replaces_the_detected_one_and_null_removes_it() {
    let have = exists(&["/bin/dash", "/bin/zsh", "/opt/x/mysh"]);
    let user = r#"{"terminal.integrated.profiles.osx": {
        "dash": {"path": "/opt/x/mysh", "args": ["a b", "c"]},
        "zsh": null,
        "mine": {"path": ["/missing", "/opt/x/mysh"]}
    }}"#;
    let profiles = available_profiles(&settings(user), Some(SHELLS), Some("/bin".as_ref()), &have);
    let names: Vec<&str> = profiles.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(
        names,
        ["dash", "mine"],
        "zsh removed, dash replaced in place"
    );
    assert!(!profiles[0].auto_detected);
    assert_eq!(profiles[0].path, "/opt/x/mysh");
    assert_eq!(profiles[0].description(), "/opt/x/mysh \"a b\" c");
    assert_eq!(
        profiles[1].path, "/opt/x/mysh",
        "the first path that exists"
    );
}

#[test]
fn repeated_shell_names_are_numbered() {
    let have = exists(&["/bin/sh", "/usr/local/bin/sh"]);
    let profiles = available_profiles(
        &settings("{}"),
        Some("/bin/sh\n/usr/local/bin/sh\n"),
        None,
        &have,
    );
    let names: Vec<&str> = profiles.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["sh", "sh (2)"]);
}

#[test]
fn the_default_profile_sorts_first_then_by_name() {
    let have = exists(&["/bin/bash", "/bin/zsh", "/bin/dash"]);
    let mut profiles =
        available_profiles(&settings("{}"), Some(SHELLS), Some("/bin".as_ref()), &have);
    sort_profiles(&mut profiles, Some("zsh"));
    let names: Vec<&str> = profiles.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["zsh", "bash", "dash"]);
}

#[test]
fn a_path_is_quoted_for_the_shell() {
    let q = |p: &str, exe: &str| prepare_path_for_shell(p, Some(exe), "");
    assert_eq!(q("/a/b.sh", "/bin/zsh"), "'/a/b.sh'");
    assert_eq!(q("/a b/c.sh", "/bin/zsh"), "'/a b/c.sh'");
    // Characters the shell would act on are dropped; a backslash is doubled.
    assert_eq!(q("/a/$b;`c`.sh", "/bin/bash"), "'/a/bc.sh'");
    assert_eq!(q("/a\\b", "/bin/bash"), "'/a\\\\b'");
    // A single quote: bash `'\''`, fish `\'`, pwsh `''`; with both quotes, bash `$'..\'..'`.
    assert_eq!(q("/it's", "/bin/bash"), "'/it'\\''s'");
    assert_eq!(q("/it's", "/usr/local/bin/fish"), "'/it\\'s'");
    assert_eq!(q("/it's \"x\"", "/bin/bash"), "$'/it\\'s \"x\"'");
    assert_eq!(q("/it's \"x\"", "/usr/bin/fish"), "\"/it's \\\"x\\\"\"");
    // PowerShell: `& '…'` for a space, quote or parenthesis.
    assert_eq!(q("/a b", "/usr/local/bin/pwsh"), "& '/a b'");
    assert_eq!(q("/it's", "/usr/local/bin/pwsh"), "& '/it''s'");
    assert_eq!(q("/a(1)", "/usr/local/bin/pwsh"), "& '/a(1)'");
    assert_eq!(q("/plain", "/usr/local/bin/pwsh"), "'/plain'");
    // The terminal's title can say it is PowerShell too.
    assert_eq!(
        prepare_path_for_shell("/a b", Some("/bin/sh"), "pwsh"),
        "& '/a b'"
    );
    // Control characters go; no executable: the bare path.
    assert_eq!(q("/a\u{7}b\n", "/bin/zsh"), "'/ab'");
    assert_eq!(prepare_path_for_shell("/a b", None, ""), "/a b");
}

#[test]
fn send_text_brackets_then_joins_lines_with_carriage_returns_then_executes() {
    let s = |t: &str, run, br| String::from_utf8(send_text_bytes(t, run, br)).unwrap();
    assert_eq!(s("echo hi", true, false), "echo hi\r");
    assert_eq!(s("echo hi", false, false), "echo hi");
    assert_eq!(s("line1\r\nline2", true, false), "line1\rline2\r");
    assert_eq!(
        s("a\nb\n", true, false),
        "a\rb\r",
        "an ending line break is the Enter"
    );
    assert_eq!(
        s("line1\nline2", true, true),
        "\x1b[200~line1\rline2\x1b[201~\r"
    );
    // Unlike a paste, an escape inside the brackets is sent as it is.
    assert_eq!(s("a\x1bb", false, true), "\x1b[200~a\x1bb\x1b[201~");
}
