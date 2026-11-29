//! The URLs the OS hands the app, and what a command line asks to open.
//!
//! - `file:///…` comes from the Dock, Finder and "Open With" (`application:openURLs:`).
//! - `notvscode://file/<path>[:line[:column]]` is an external application's request, VS Code's
//!   `vscode://file/…` (1.143.0 MAIN `handleProtocolUrl` and `getWindowOpenableFromProtocolUrl`,
//!   ~1173233): the path opens in goto-line mode, `windowId=_blank` in the query forces a new
//!   window, and the app asks first (`shouldBlockOpenable`, the caller's job).
//! - [`plan_from_args`] is `windowsMainService.open` for a command line (MAIN ~919436): one
//!   open of folders and files together; diff takes the first two files and drops the rest.
use crate::cli::{Args, Target, parse_target};
use std::{
    ffi::OsString,
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
};

/// One URL from the OS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenUrl {
    /// A `file://` URL (the Dock, Finder): no prompt.
    File(PathBuf),
    /// `notvscode://file/…`: opened in goto mode once the user agrees.
    Protocol { target: Target, new_window: bool },
}

/// The URL scheme registered in `Info.plist` (VS Code's `urlProtocol`).
pub const URL_SCHEME: &str = "notvscode";

/// `%XX` escapes to bytes. A `%` without two hex digits stays as it is.
pub fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(hi), Some(lo)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push(hi << 4 | lo);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

fn path_of(bytes: Vec<u8>) -> PathBuf {
    PathBuf::from(OsString::from_vec(bytes))
}

/// Strips `scheme://` case-insensitively.
fn strip_scheme<'a>(url: &'a str, scheme: &str) -> Option<&'a str> {
    let prefix = url.get(..scheme.len() + 3)?;
    prefix
        .eq_ignore_ascii_case(&format!("{scheme}://"))
        .then(|| &url[scheme.len() + 3..])
}

/// Parses one URL; anything that is not a local file is `None`.
pub fn parse_open_url(url: &str) -> Option<OpenUrl> {
    if let Some(rest) = strip_scheme(url, "file") {
        // Only this machine: an empty or `localhost` authority.
        let slash = rest.find('/')?;
        let host = &rest[..slash];
        if !(host.is_empty() || host.eq_ignore_ascii_case("localhost")) {
            return None;
        }
        let path = &rest[slash..];
        let path = path.split(['?', '#']).next().unwrap_or(path);
        if path == "/" {
            return None;
        }
        return Some(OpenUrl::File(path_of(percent_decode(path))));
    }
    let rest = strip_scheme(url, URL_SCHEME)?;
    let (rest, _fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let path = rest.strip_prefix("file")?;
    if !path.starts_with('/') || path == "/" {
        return None;
    }
    let new_window = query
        .split('&')
        .any(|kv| kv == "windowId=_blank" || kv == "windowId=%5Fblank");
    let bytes = percent_decode(path);
    let target = match String::from_utf8(bytes) {
        Ok(s) => parse_target(&s),
        Err(e) => Target {
            path: path_of(e.into_bytes()),
            line: None,
            column: None,
        },
    };
    Some(OpenUrl::Protocol { target, new_window })
}

/// What a command line (or a later launch's) asks to open.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchPlan {
    /// Folders (by their real path), in order.
    pub folders: Vec<PathBuf>,
    /// Files, absolute, with the position to reveal in goto mode.
    pub files: Vec<Target>,
    /// `-d` with two files or more: the first two (the rest are dropped, as VS Code does).
    pub diff: Option<(PathBuf, PathBuf)>,
    /// `-a` (switched off on the initial startup or with no window open, T4-04).
    pub add: bool,
    /// `-n`: `forceNewWindow`.
    pub force_new_window: bool,
    /// `-r`: `forceReuseWindow`.
    pub force_reuse_window: bool,
    /// `-w` with its marker file.
    pub wait: bool,
    pub wait_marker: Option<PathBuf>,
}

impl LaunchPlan {
    /// `preferNewWindow: !reuse-window && !wait` (MAIN `startOpenWindow`).
    pub fn prefer_new_window(&self) -> bool {
        !self.force_reuse_window && !self.wait
    }

    /// Whether nothing but a window was asked for.
    pub fn has_paths(&self) -> bool {
        !self.folders.is_empty() || !self.files.is_empty() || self.diff.is_some()
    }

    /// The files the plan opens (the diff's two, or the files), as `filesToWait`.
    pub fn files_to_wait(&self) -> Vec<PathBuf> {
        match &self.diff {
            Some((a, b)) => vec![a.clone(), b.clone()],
            None => self.files.iter().map(|t| t.path.clone()).collect(),
        }
    }

    /// The paths as a plain command line (folders first, then files), for the session
    /// planner that predates the plan (`notvscode_launch::windows_to_open`).
    pub fn paths(&self) -> Vec<PathBuf> {
        let mut out = self.folders.clone();
        match &self.diff {
            Some((a, b)) => out.extend([a.clone(), b.clone()]),
            None => out.extend(self.files.iter().map(|t| t.path.clone())),
        }
        out
    }
}

/// The plan for `args` run in `cwd`: a directory is a folder (by its real path), anything else
/// a file (a missing one is a new file).
pub fn plan_from_args(args: &Args, cwd: &Path, is_dir: &dyn Fn(&Path) -> bool) -> LaunchPlan {
    let mut plan = LaunchPlan {
        add: args.add,
        force_new_window: args.new_window,
        force_reuse_window: args.reuse_window,
        wait: args.wait,
        wait_marker: args.wait_marker.clone(),
        ..LaunchPlan::default()
    };
    for target in args.targets() {
        let joined = cwd.join(&target.path);
        let path = std::path::absolute(&joined).unwrap_or(joined);
        if is_dir(&path) {
            plan.folders.push(path.canonicalize().unwrap_or(path));
        } else {
            plan.files.push(Target { path, ..target });
        }
    }
    if args.diff && plan.files.len() >= 2 {
        plan.diff = Some((plan.files[0].path.clone(), plan.files[1].path.clone()));
        plan.files.clear();
    }
    plan
}
