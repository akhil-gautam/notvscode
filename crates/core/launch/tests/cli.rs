//! The command line (plan 7E Task 3 as the pre-audit amends it: T3-01..T3-13). VS Code 1.143.0
//! `out/cli.js`: the option table `Gt`, the parser `Vr`/`bc`, usage `Br`/`ls`, version `cs`.
use nv_launch::cli::{Args, CliError, Target, parse, parse_target, usage, version_text};
use std::{ffi::OsString, path::PathBuf};

fn p(args: &[&str]) -> Args {
    parse(args.iter().copied()).unwrap()
}

fn paths(v: &[&str]) -> Vec<PathBuf> {
    v.iter().map(PathBuf::from).collect()
}

fn t(path: &str, line: Option<u32>, column: Option<u32>) -> Target {
    Target {
        path: path.into(),
        line,
        column,
    }
}

#[test]
fn version_text_is_three_lines() {
    assert_eq!(version_text("0.1.0", "abc", "arm64"), "0.1.0\nabc\narm64");
    assert_eq!(
        version_text("", "", "arm64"),
        "Unknown version\nUnknown commit\narm64"
    );
}

#[test]
fn plain_paths_are_positional() {
    let a = p(&["a.rs", "b/"]);
    assert_eq!(a.paths, paths(&["a.rs", "b/"]));
    assert_eq!(
        a,
        Args {
            paths: paths(&["a.rs", "b/"]),
            ..Args::default()
        },
        "every flag false"
    );
}

/// T3-01: `-g`, `-d` and `-a` are mode flags over the positionals, wherever they sit.
#[test]
fn goto_diff_and_add_are_modes_over_the_paths() {
    let a = p(&["a.rs:3", "-g"]);
    assert!(a.goto);
    assert_eq!(a.targets(), vec![t("a.rs", Some(3), Some(1))]);
    let a = p(&["-a", "d1", "d2"]);
    assert!(a.add);
    assert_eq!(a.paths, paths(&["d1", "d2"]), "-a adds both folders");
    let a = p(&["a", "-d", "b"]);
    assert!(a.diff);
    assert_eq!(a.paths, paths(&["a", "b"]));
    // T3-02: no "needs two" error; the launch plan decides.
    assert_eq!(p(&["-d", "a"]).paths, paths(&["a"]));
}

#[test]
fn goto_parses_line_and_column() {
    assert_eq!(
        p(&["-g", "src/a.rs:12:5"]).targets(),
        vec![t("src/a.rs", Some(12), Some(5))]
    );
    // T3-05: the column is 1 when only a line is given.
    assert_eq!(
        p(&["--goto", "a.rs:7"]).targets(),
        vec![t("a.rs", Some(7), Some(1))]
    );
    assert_eq!(p(&["-g", "a.rs"]).targets(), vec![t("a.rs", None, None)]);
    assert_eq!(
        p(&["-g", "a:b.rs:3"]).targets(),
        vec![t("a:b.rs", Some(3), Some(1))]
    );
    // Without --goto the words are paths, colons and all.
    assert_eq!(p(&["a.rs:3"]).targets(), vec![t("a.rs:3", None, None)]);
}

#[test]
fn parse_target_follows_mains_split() {
    assert_eq!(parse_target("a.rs:12:5:9"), t("a.rs", Some(12), Some(5)));
    assert_eq!(parse_target("a.rs:"), t("a.rs", Some(0), Some(1)));
    assert_eq!(parse_target("x:y:3"), t("x:y", Some(3), Some(1)));
    assert_eq!(parse_target("a.rs"), t("a.rs", None, None));
}

/// T3-04: in goto mode a word that is not `FILE(:LINE(:CHARACTER))` is an error and nothing
/// opens.
#[test]
fn goto_format_error() {
    assert_eq!(parse(["-g", "a.rs:x"]), Err(CliError::GotoFormat));
    assert_eq!(parse(["-g", "a.rs:1:2:3"]), Err(CliError::GotoFormat));
    assert_eq!(
        CliError::GotoFormat.to_string(),
        "Arguments in `--goto` mode should be in the format of `FILE(:LINE(:CHARACTER))`."
    );
    for ok in ["a.rs:1:2:", "a.rs:", "C:x.rs:3", "a.rs::"] {
        assert!(parse(["-g", ok]).is_ok(), "{ok}");
    }
}

#[test]
fn flags_and_aliases() {
    let a = p(&["-n", "-r", "-w", "-v", "-h", "--disable-workspace-trust"]);
    assert!(a.new_window && a.reuse_window && a.wait && a.version && a.help);
    assert!(a.disable_workspace_trust);
    let a = p(&[
        "--new-window",
        "--reuse-window",
        "--wait",
        "--version",
        "--help",
    ]);
    assert!(a.new_window && a.reuse_window && a.wait && a.version && a.help);
    // T3-12: --verbose is its own flag.
    let a = p(&["--verbose"]);
    assert!(a.verbose && !a.wait);
    let a = p(&["--waitMarkerFilePath", "/m/x", "f"]);
    assert_eq!(a.wait_marker, Some(PathBuf::from("/m/x")));
    assert_eq!(a.paths, paths(&["f"]));
    assert_eq!(
        p(&["--waitMarkerFilePath=/m/y"]).wait_marker,
        Some(PathBuf::from("/m/y"))
    );
    assert!(!p(&["--no-wait"]).wait);
}

/// T3-10: clusters of short flags.
#[test]
fn combined_short_flags() {
    let a = p(&["-rg", "a.rs:3"]);
    assert!(a.reuse_window && a.goto);
    assert_eq!(a.targets(), vec![t("a.rs", Some(3), Some(1))]);
    let a = p(&["-nw", "x"]);
    assert!(a.new_window && a.wait);
    assert_eq!(a.paths, paths(&["x"]));
}

#[test]
fn double_dash_ends_options() {
    let a = p(&["--", "-weird.txt", "--wait"]);
    assert_eq!(a.paths, paths(&["-weird.txt", "--wait"]));
    assert!(!a.wait);
}

/// T3-03: an unknown option warns and the launch goes on; like minimist, it takes the next
/// word as its value.
#[test]
fn unknown_options_warn_and_are_dropped() {
    let a = p(&["--nope", "a.rs", "b.rs"]);
    assert_eq!(a.paths, paths(&["b.rs"]));
    assert_eq!(
        a.warnings,
        vec!["Warning: 'nope' is not in the list of known options.".to_string()]
    );
    let a = p(&["--nope=1", "a.rs"]);
    assert_eq!(a.paths, paths(&["a.rs"]));
    let a = p(&["-x", "a.rs"]);
    assert_eq!(a.paths, Vec::<PathBuf>::new());
    assert_eq!(
        a.warnings,
        vec!["Warning: 'x' is not in the list of known options.".to_string()]
    );
    // A VS Code flag notvscode does not support keeps VS Code's arity: a boolean takes no
    // value, a string option takes one.
    let a = p(&["--disable-extensions", "a.rs"]);
    assert_eq!(a.paths, paths(&["a.rs"]));
    assert_eq!(a.warnings.len(), 1);
    let a = p(&["--locale", "de", "a.rs"]);
    assert_eq!(a.paths, paths(&["a.rs"]));
}

/// T3-11: `-` is stdin, never a path.
#[test]
fn a_lone_dash_is_stdin() {
    let a = p(&["-", "a.rs"]);
    assert!(a.stdin);
    assert_eq!(a.paths, paths(&["a.rs"]));
    assert!(p(&["--", "-"]).stdin);
    assert!(!p(&["a"]).stdin);
}

#[test]
fn empty_words_are_dropped() {
    assert_eq!(p(&["", "a"]).paths, paths(&["a"]));
}

#[test]
fn non_utf8_args_do_not_panic() {
    use std::os::unix::ffi::OsStringExt;
    let raw = OsString::from_vec(vec![0x66, 0x80, 0x6f]);
    let a = parse(vec![raw.clone()]).unwrap();
    assert_eq!(a.paths, vec![PathBuf::from(raw.clone())]);
    let a = parse(vec![OsString::from("-g"), raw.clone()]).unwrap();
    assert_eq!(
        a.targets(),
        vec![Target {
            path: PathBuf::from(raw),
            line: None,
            column: None
        }]
    );
}

/// T3-06, T3-07: `Br` and `ls`, at 80 columns.
#[test]
fn usage_is_vscodes_layout() {
    let u = usage("notvscode", "notvscode", "0.1.0", 80);
    let expected = "\
notvscode 0.1.0

Usage: notvscode [options] [paths...]

To read from stdin, append '-' (e.g. 'ps aux | grep code | notvscode -')

Options
  -d --diff <file> <file>           Compare two files with each other.
  -a --add <folder>                 Add folder(s) to the last active window.
  -g --goto <file:line[:character]> Open a file at the path on the specified
                                    line and character position.
  -n --new-window                   Force to open a new window.
  -r --reuse-window                 Force to open a file or folder in an
                                    already opened window.
  -w --wait                         Wait for the files to be closed before
                                    returning.
  -h --help                         Print usage.

Troubleshooting
  -v --version Print version.
  --verbose    Print verbose output (implies --wait).
";
    assert_eq!(u, expected);
}

#[test]
fn usage_on_a_narrow_terminal_puts_descriptions_under() {
    let u = usage("notvscode", "notvscode", "0.1.0", 50);
    assert!(
        u.contains("\n  -d --diff <file> <file>\n      Compare two files with each other.\n"),
        "{u}"
    );
    assert!(
        u.contains("\n  -v --version Print version.\n"),
        "Troubleshooting is wide enough at 50: {u}"
    );
}
