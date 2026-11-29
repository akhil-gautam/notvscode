//! The launch glue's pure half (plan 7E Task 5 as pre-audit R1, T5-02..T5-07 and T3-11
//! amend it).
use notvscode_launch::hooks::{
    Decision, VersionInfo, decide, log_home, log_setup, node_arch, random_name, startup_words,
    stdin_file, wait_for_marker, wait_marker, with_extra_words, without_stdin_dash,
};
use nv_launch::{cli::parse, urls::plan_from_args};
use std::{
    ffi::OsString,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

fn v() -> VersionInfo {
    VersionInfo {
        name_long: "notvscode",
        exe: "notvscode",
        version: "0.1.0",
        commit: "abc".into(),
        arch: "arm64",
    }
}

fn decided(words: &[&str]) -> Decision {
    decide(parse(words.iter().copied()), &v(), 80)
}

fn words(w: &[&str]) -> Vec<OsString> {
    w.iter().map(OsString::from).collect()
}

/// Runs `f` on a thread and panics when it takes longer than `limit`.
fn within<R: Send + 'static>(limit: Duration, f: impl FnOnce() -> R + Send + 'static) -> R {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(limit)
        .unwrap_or_else(|_| panic!("did not finish within {limit:?}"))
}

#[test]
fn version_flag_prints_three_lines_and_exits_zero() {
    assert_eq!(
        decided(&["-v"]),
        Decision::Exit {
            stdout: "0.1.0\nabc\narm64\n".into(),
            stderr: String::new(),
            code: 0
        }
    );
}

#[test]
fn help_flag_prints_usage_and_exits_zero() {
    let Decision::Exit { stdout, code, .. } = decided(&["-h"]) else {
        panic!("help runs nothing");
    };
    assert!(
        stdout.starts_with("notvscode 0.1.0\n\nUsage: notvscode [options] [paths...]\n"),
        "{stdout}"
    );
    assert!(stdout.ends_with("(implies --wait).\n\n"), "{stdout:?}");
    assert_eq!(code, 0);
    // T3-09: help wins over version.
    assert_eq!(decided(&["-v", "-h"]), decided(&["-h"]));
}

/// T5-02, T3-03: an unknown option warns, and the launch goes on.
#[test]
fn unknown_option_warns_and_runs() {
    let Decision::Run(args) = decided(&["--nope", "x", "a.rs"]) else {
        panic!("an unknown option does not stop the launch");
    };
    assert_eq!(args.paths, [PathBuf::from("a.rs")]);
    assert_eq!(
        args.warnings,
        ["Warning: 'nope' is not in the list of known options."]
    );
}

/// T3-04: a goto format error is printed on stderr, exits 0 and opens nothing.
#[test]
fn a_goto_format_error_exits_zero_with_the_message() {
    assert_eq!(
        decided(&["-g", "a.rs:x"]),
        Decision::Exit {
            stdout: String::new(),
            stderr:
                "Arguments in `--goto` mode should be in the format of `FILE(:LINE(:CHARACTER))`.\n"
                    .into(),
            code: 0
        }
    );
}

#[test]
fn arch_names_match_node() {
    assert_eq!(node_arch("aarch64"), "arm64");
    assert_eq!(node_arch("x86_64"), "x64");
    assert_eq!(node_arch("riscv64"), "riscv64");
}

/// T3-11: stdin becomes `<tmp>/code-stdin-XXX`, mode 0600.
#[test]
fn stdin_goes_into_a_code_stdin_file() {
    let tmp = tempfile::tempdir().unwrap();
    let path = stdin_file(tmp.path(), &mut &b"piped text\n"[..]).unwrap();
    let name = path.file_name().unwrap().to_str().unwrap().to_string();
    assert!(
        name.starts_with("code-stdin-") && name.len() == "code-stdin-".len() + 3,
        "{name}"
    );
    assert_eq!(path.parent(), Some(tmp.path()));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "piped text\n");
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let other = stdin_file(tmp.path(), &mut &b""[..]).unwrap();
    assert_ne!(other, path, "never the same file");
}

#[test]
fn random_names_use_the_alphabet_and_differ() {
    let a = random_name(8);
    let b = random_name(8);
    assert_eq!(a.len(), 8);
    assert!(a.chars().all(|c| c.is_ascii_alphanumeric()), "{a}");
    assert_ne!(a, b);
}

#[test]
fn the_wait_marker_is_an_empty_file() {
    let tmp = tempfile::tempdir().unwrap();
    let m = wait_marker(tmp.path()).unwrap();
    assert_eq!(std::fs::read(&m).unwrap(), b"");
    assert_eq!(m.file_name().unwrap().len(), 8);
}

/// `cli.js` `oe`: extra words go before `--`.
#[test]
fn extra_words_go_before_a_double_dash() {
    assert_eq!(
        with_extra_words(
            &words(&["a", "--", "-b"]),
            &words(&["--waitMarkerFilePath", "/m"])
        ),
        words(&["a", "--waitMarkerFilePath", "/m", "--", "-b"])
    );
    assert_eq!(
        with_extra_words(&words(&["a"]), &words(&["f"])),
        words(&["a", "f"])
    );
    assert_eq!(without_stdin_dash(&words(&["-", "a", "-"])), words(&["a"]));
}

/// T5-06: `--wait` returns when the marker goes, not when the forwarding child exits 0; a
/// failing child ends the wait with its code.
#[test]
fn wait_returns_when_the_marker_goes_or_the_app_fails() {
    let tmp = tempfile::tempdir().unwrap();
    let m = wait_marker(tmp.path()).unwrap();
    let deleter = m.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        std::fs::remove_file(deleter).unwrap();
    });
    let marker = m.clone();
    // The child handed the files over and exited 0 at once.
    let code = within(Duration::from_secs(10), move || {
        wait_for_marker(&marker, || Some(0), Duration::from_millis(10))
    });
    assert_eq!(code, 0);
    assert!(!m.exists(), "it returned only once the marker was gone");

    let m = wait_marker(tmp.path()).unwrap();
    let marker = m.clone();
    let code = within(Duration::from_secs(10), move || {
        wait_for_marker(&marker, || Some(3), Duration::from_millis(10))
    });
    assert_eq!(code, 3, "the app failed: no files will close");
    assert!(m.exists(), "the caller deletes it");
}

/// R1: 7C's planner gets the plan's paths, never an option or a goto suffix.
#[test]
fn startup_words_are_paths_only() {
    let args = parse(["-n", "-g", "a.rs:3", "--nope", "x", "dir", "-w"]).unwrap();
    let is_dir = |p: &Path| p == Path::new("/w/dir");
    let plan = plan_from_args(&args, Path::new("/w"), &is_dir);
    assert_eq!(startup_words(&plan), words(&["/w/dir", "/w/a.rs"]));
}

/// T5-07: building the log installs nothing; an unwritable directory falls back to stderr.
#[test]
fn unwritable_log_dir_falls_back_to_stderr() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("home-is-a-file");
    std::fs::write(&file, "x").unwrap();
    assert_eq!(log_setup(Some(&file), "info").log_dir, None);
    assert_eq!(log_setup(None, "info").log_dir, None);
    let home = tmp.path().join("home");
    let setup = log_setup(Some(&home), "info");
    assert_eq!(
        setup.log_dir.as_deref(),
        Some(home.join("Library/Logs/notvscode").as_path())
    );
    assert!(home.join("Library/Logs/notvscode/notvscode.log").is_file());
    assert!(
        !tracing::dispatcher::has_been_set(),
        "no global subscriber was installed"
    );
}

/// I-1 / AM-7E-C1-1: a pinned window (`NOTVSCODE_WINDOW_BOUNDS`) is not the primary, so it
/// must use stderr-only logging and never create `~/Library/Logs/notvscode` or install the
/// crash hook.
#[test]
fn pinned_window_uses_stderr_only_and_writes_no_log_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    assert_eq!(log_home(false, Some(&home)), Some(home.as_path()));
    assert_eq!(log_home(false, None), None);
    assert_eq!(log_home(true, Some(&home)), None);

    let setup = log_setup(log_home(true, Some(&home)), "info");
    assert_eq!(
        setup.log_dir, None,
        "pinned window must not set a log_dir (which also skips the crash hook)"
    );
    assert!(
        !home.join("Library").exists(),
        "pinned window must not create ~/Library/Logs/notvscode"
    );
}
