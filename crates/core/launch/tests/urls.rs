//! Open URLs and the launch plan (plan 7E Task 4, pre-audit T4-01, T4-03, T4-04).
use nv_launch::{
    cli::{Target, parse},
    urls::{LaunchPlan, OpenUrl, parse_open_url, percent_decode, plan_from_args},
};
use std::{
    ffi::OsString,
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
};

fn t(path: &str, line: Option<u32>, column: Option<u32>) -> Target {
    Target {
        path: path.into(),
        line,
        column,
    }
}

fn file(p: &str) -> Option<OpenUrl> {
    Some(OpenUrl::File(p.into()))
}

fn proto(target: Target, new_window: bool) -> Option<OpenUrl> {
    Some(OpenUrl::Protocol { target, new_window })
}

#[test]
fn file_url_decodes_percent_escapes() {
    assert_eq!(
        parse_open_url("file:///Users/a/My%20Dir/x.rs"),
        file("/Users/a/My Dir/x.rs")
    );
    assert_eq!(parse_open_url("file://localhost/a/b"), file("/a/b"));
    // T4-03: an escape in the last three bytes is decoded too.
    assert_eq!(parse_open_url("file:///a/b%20"), file("/a/b "));
    assert_eq!(percent_decode("%41"), b"A");
}

#[test]
fn notvscode_file_url_carries_line_and_column() {
    assert_eq!(
        parse_open_url("notvscode://file/Users/a/x.rs:12:5"),
        proto(t("/Users/a/x.rs", Some(12), Some(5)), false)
    );
    assert_eq!(
        parse_open_url("notvscode://file/Users/a/x.rs"),
        proto(t("/Users/a/x.rs", None, None), false)
    );
    assert_eq!(
        parse_open_url("notvscode://file/Users/a/x.rs:7"),
        proto(t("/Users/a/x.rs", Some(7), Some(1)), false),
        "the column is 1 with only a line"
    );
    assert_eq!(
        parse_open_url("notvscode://file/a/b:c.rs"),
        proto(t("/a/b:c.rs", None, None), false),
        "a ':' before non-digits stays in the path"
    );
    assert_eq!(
        parse_open_url("notvscode://file/a/My%20x.rs:3?windowId=_blank"),
        proto(t("/a/My x.rs", Some(3), Some(1)), true),
        "windowId=_blank forces a new window"
    );
    assert_eq!(
        parse_open_url("NotVSCode://file/a"),
        proto(t("/a", None, None), false)
    );
}

#[test]
fn other_urls_are_none() {
    for url in [
        "https://x",
        "notvscode://settings",
        "",
        "file://",
        "file:///",
        "notvscode://file/",
        "notvscode://file",
        "file://remote-host/x",
        "notvscode://filex/a",
        "vscode://file/a",
    ] {
        assert_eq!(parse_open_url(url), None, "{url}");
    }
}

#[test]
fn percent_escape_decoding_never_panics() {
    assert_eq!(parse_open_url("file:///a/%zz"), file("/a/%zz"));
    assert_eq!(parse_open_url("file:///a/%4"), file("/a/%4"));
    assert_eq!(parse_open_url("file:///a/%"), file("/a/%"));
    let invalid = PathBuf::from(OsString::from_vec(b"/a/\xff".to_vec()));
    assert_eq!(
        parse_open_url("file:///a/%ff"),
        Some(OpenUrl::File(invalid.clone()))
    );
    assert_eq!(
        parse_open_url("notvscode://file/a/%ff:3"),
        Some(OpenUrl::Protocol {
            target: Target {
                path: PathBuf::from(OsString::from_vec(b"/a/\xff:3".to_vec())),
                line: None,
                column: None
            },
            new_window: false
        }),
        "a path that is not UTF-8 keeps its colon"
    );
    assert_eq!(
        parse_open_url("file:///%E2%82"),
        Some(OpenUrl::File(PathBuf::from(OsString::from_vec(
            b"/\xe2\x82".to_vec()
        ))))
    );
}

fn plan(args: &[&str], dirs: &'static [&'static str]) -> LaunchPlan {
    let is_dir = move |p: &Path| dirs.iter().any(|d| p == Path::new(d));
    plan_from_args(
        &parse(args.iter().copied()).unwrap(),
        Path::new("/w"),
        &is_dir,
    )
}

/// T4-04: one open of folders and files, relative to the working folder.
#[test]
fn plan_from_args_routes_folders_and_files() {
    let p = plan(&["a", "/abs/b", "dir"], &["/w/dir"]);
    assert_eq!(p.folders, vec![PathBuf::from("/w/dir")]);
    assert_eq!(
        p.files,
        vec![t("/w/a", None, None), t("/abs/b", None, None)]
    );
    assert_eq!(p.diff, None);
    assert_eq!(
        p.paths(),
        vec![PathBuf::from("/w/dir"), "/w/a".into(), "/abs/b".into()]
    );
}

#[test]
fn goto_mode_applies_to_every_positional() {
    let p = plan(&["-g", "f:3", "g:4:2", "h"], &[]);
    assert_eq!(
        p.files,
        vec![
            t("/w/f", Some(3), Some(1)),
            t("/w/g", Some(4), Some(2)),
            t("/w/h", None, None)
        ]
    );
    // Without -g the colon is part of the name.
    assert_eq!(plan(&["f:3"], &[]).files, vec![t("/w/f:3", None, None)]);
}

/// T3-02: diff takes the first two files and drops the rest; with fewer it opens them.
#[test]
fn diff_takes_the_first_two_files() {
    let p = plan(&["-d", "a", "b", "c"], &[]);
    assert_eq!(p.diff, Some(("/w/a".into(), "/w/b".into())));
    assert!(p.files.is_empty());
    assert_eq!(
        p.files_to_wait(),
        vec![PathBuf::from("/w/a"), "/w/b".into()]
    );
    assert_eq!(
        plan(&["a", "b", "-d"], &[]).diff,
        Some(("/w/a".into(), "/w/b".into())),
        "exactly two"
    );
    let p = plan(&["-d", "a"], &[]);
    assert_eq!(p.diff, None);
    assert_eq!(p.files, vec![t("/w/a", None, None)]);
}

/// T4-05: the window flags.
#[test]
fn flags_are_carried() {
    let p = plan(&["-n", "a"], &[]);
    assert!(p.force_new_window && !p.force_reuse_window && p.prefer_new_window());
    let p = plan(&["-r", "a"], &[]);
    assert!(p.force_reuse_window && !p.prefer_new_window());
    let p = plan(&["-w", "a"], &[]);
    assert!(p.wait && !p.prefer_new_window());
    let p = plan(&["--verbose", "a"], &[]);
    assert!(!p.wait, "--verbose does not wait");
    let p = plan(&["-a", "d"], &["/w/d"]);
    assert!(p.add);
    let p = plan(&["--waitMarkerFilePath", "/m", "-w"], &[]);
    assert_eq!(p.wait_marker, Some(PathBuf::from("/m")));
    assert!(!p.has_paths());
}
