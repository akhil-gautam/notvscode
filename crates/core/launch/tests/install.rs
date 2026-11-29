//! The shell command's install and uninstall (plan 7E Task 8, pre-audit T8-03..T8-06), all
//! in temp directories: nothing here touches `/usr/local/bin` or runs `osascript`.
use nv_launch::install::{
    Elevate, InstallError, InstallPaths, Step, app_root, install, install_elevated, install_shell,
    osascript_script, paths, uninstall, uninstall_elevated, uninstall_shell,
};
use std::{
    io,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    sync::Mutex,
};

/// A temp dir holding `notvscode.app` with its launcher and an empty `link_dir` parent.
struct Fixture {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    app: PathBuf,
    link_dir: PathBuf,
}

fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let app = root.join("notvscode.app");
    let bin = app.join("Contents/Resources/bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("notvscode"), "#!/bin/sh\n").unwrap();
    Fixture {
        link_dir: root.join("usr/local/bin"),
        root,
        app,
        _tmp: tmp,
    }
}

impl Fixture {
    fn paths(&self) -> InstallPaths {
        paths(&self.app, &self.link_dir, "notvscode").unwrap()
    }
}

/// Records the scripts it is asked to run; fails when told to.
#[derive(Default)]
struct Recorder {
    scripts: Mutex<Vec<String>>,
    fail: bool,
}

impl Elevate for Recorder {
    fn run(&self, shell_script: &str) -> io::Result<()> {
        self.scripts.lock().unwrap().push(shell_script.to_string());
        if self.fail {
            Err(io::Error::other("cancelled"))
        } else {
            Ok(())
        }
    }
}

fn is_root() -> bool {
    // SAFETY: geteuid has no preconditions.
    unsafe { libc::geteuid() == 0 }
}

/// Makes `dir` read-only for the test and restores it after (so the temp dir can go).
struct ReadOnly<'a>(&'a Path);

impl<'a> ReadOnly<'a> {
    fn new(dir: &'a Path) -> Self {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        ReadOnly(dir)
    }
}

impl Drop for ReadOnly<'_> {
    fn drop(&mut self) {
        let _ = std::fs::set_permissions(self.0, std::fs::Permissions::from_mode(0o755));
    }
}

#[test]
fn paths_requires_the_launcher() {
    let f = fixture();
    let bare = f.root.join("bare.app");
    std::fs::create_dir_all(&bare).unwrap();
    let target = bare.join("Contents/Resources/bin/notvscode");
    let err = paths(&bare, &f.link_dir, "notvscode").unwrap_err();
    assert_eq!(err, InstallError::SourceMissing(target.clone()));
    assert_eq!(
        err.to_string(),
        format!("Unable to find shell script in '{}'", target.display())
    );
    let p = f.paths();
    assert_eq!(p.link, f.link_dir.join("notvscode"));
    assert_eq!(p.target, f.app.join("Contents/Resources/bin/notvscode"));
}

#[test]
fn install_creates_the_link() {
    let f = fixture();
    let p = f.paths();
    assert!(!f.link_dir.exists());
    assert_eq!(install(&p), Ok(Step::Done));
    assert_eq!(std::fs::read_link(&p.link).unwrap(), p.target);
    assert_eq!(install(&p), Ok(Step::AlreadyInstalled));
    let leftovers: Vec<_> = std::fs::read_dir(&f.link_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(leftovers, ["notvscode"], "no temp link left behind");
}

#[test]
fn install_replaces_a_stale_link() {
    let f = fixture();
    let p = f.paths();
    std::fs::create_dir_all(&f.link_dir).unwrap();
    let other = f.root.join("other");
    std::fs::write(&other, "").unwrap();
    symlink(&other, &p.link).unwrap();
    assert_eq!(install(&p), Ok(Step::Done));
    assert_eq!(std::fs::read_link(&p.link).unwrap(), p.target);
    assert_eq!(
        std::fs::read(&other).unwrap(),
        b"",
        "the old target is untouched"
    );

    // Dangling.
    std::fs::remove_file(&p.link).unwrap();
    symlink(f.root.join("gone"), &p.link).unwrap();
    assert_eq!(install(&p), Ok(Step::Done));
    assert_eq!(std::fs::read_link(&p.link).unwrap(), p.target);
}

/// T8-03: the app folder reached through a symlink still counts as installed.
#[test]
fn a_link_through_a_symlinked_app_is_already_installed() {
    let f = fixture();
    let alias = f.root.join("Alias.app");
    symlink(&f.app, &alias).unwrap();
    let p = f.paths();
    std::fs::create_dir_all(&f.link_dir).unwrap();
    symlink(alias.join("Contents/Resources/bin/notvscode"), &p.link).unwrap();
    assert_ne!(std::fs::read_link(&p.link).unwrap(), p.target);
    assert_eq!(install(&p), Ok(Step::AlreadyInstalled));
}

#[test]
fn install_does_not_replace_a_regular_file() {
    let f = fixture();
    let p = f.paths();
    std::fs::create_dir_all(&f.link_dir).unwrap();
    std::fs::write(&p.link, "mine").unwrap();
    assert_eq!(
        install(&p),
        Err(InstallError::CannotInstall(p.link.clone()))
    );
    assert_eq!(std::fs::read_to_string(&p.link).unwrap(), "mine");
}

/// T8-06: under root the write succeeds, so the case says nothing there.
#[test]
fn install_reports_needs_privileges() {
    if is_root() {
        eprintln!("skipped: running as root");
        return;
    }
    let f = fixture();
    let p = f.paths();
    std::fs::create_dir_all(&f.link_dir).unwrap();
    let _ro = ReadOnly::new(&f.link_dir);
    assert_eq!(install(&p), Ok(Step::NeedsPrivileges));
    assert_eq!(
        std::fs::read_dir(&f.link_dir).unwrap().count(),
        0,
        "nothing created"
    );

    // The directory itself cannot be made.
    let g = fixture();
    let parent = g.root.join("usr");
    std::fs::create_dir_all(&parent).unwrap();
    let _ro = ReadOnly::new(&parent);
    assert_eq!(install(&g.paths()), Ok(Step::NeedsPrivileges));
}

#[test]
fn elevated_install_runs_the_exact_script() {
    let f = fixture();
    let p = f.paths();
    let rec = Recorder::default();
    assert_eq!(install_elevated(&p, &rec), Ok(()));
    let script = format!(
        "mkdir -p '{}' && ln -sf '{}' '{}'",
        f.link_dir.display(),
        p.target.display(),
        p.link.display()
    );
    assert_eq!(*rec.scripts.lock().unwrap(), [script.as_str()]);
    assert_eq!(install_shell(&p), script);
    assert_eq!(
        osascript_script(&script),
        format!(
            "osascript -e \"do shell script \\\"mkdir -p '{}' && ln -sf '{}' '{}'\\\" with administrator privileges\"",
            f.link_dir.display(),
            p.target.display(),
            p.link.display()
        )
    );
    let failing = Recorder {
        fail: true,
        ..Recorder::default()
    };
    let err = install_elevated(&p, &failing).unwrap_err();
    assert_eq!(err, InstallError::CannotInstall(p.link.clone()));
    assert_eq!(
        err.to_string(),
        format!(
            "Unable to install the shell command '{}'.",
            p.link.display()
        )
    );
}

/// A `'` in a path cannot end the quote of the root shell script.
#[test]
fn quotes_in_paths_stay_quoted() {
    let p = InstallPaths {
        link: PathBuf::from("/l/notvscode"),
        target: PathBuf::from("/Apps/Bob's.app/Contents/Resources/bin/notvscode"),
    };
    assert_eq!(
        install_shell(&p),
        r"mkdir -p '/l' && ln -sf '/Apps/Bob'\''s.app/Contents/Resources/bin/notvscode' '/l/notvscode'"
    );
}

#[test]
fn uninstall_removes_the_link_and_tolerates_missing() {
    let f = fixture();
    let p = f.paths();
    assert_eq!(install(&p), Ok(Step::Done));
    assert_eq!(uninstall(&p), Ok(Step::Done));
    assert!(std::fs::symlink_metadata(&p.link).is_err());
    assert_eq!(uninstall(&p), Ok(Step::Done), "a missing link is done");

    if !is_root() {
        assert_eq!(install(&p), Ok(Step::Done));
        let _ro = ReadOnly::new(&f.link_dir);
        assert_eq!(uninstall(&p), Ok(Step::NeedsPrivileges));
    }

    let rec = Recorder::default();
    assert_eq!(uninstall_elevated(&p, &rec), Ok(()));
    assert_eq!(
        *rec.scripts.lock().unwrap(),
        [format!("rm '{}'", p.link.display())]
    );
    assert_eq!(uninstall_shell(&p), format!("rm '{}'", p.link.display()));
    let failing = Recorder {
        fail: true,
        ..Recorder::default()
    };
    let err = uninstall_elevated(&p, &failing).unwrap_err();
    assert_eq!(
        err.to_string(),
        format!(
            "Unable to uninstall the shell command '{}'.",
            p.link.display()
        )
    );
}

/// T8-05: only our link is removed; a file or another app's link stays.
#[test]
fn uninstall_leaves_what_is_not_ours() {
    let f = fixture();
    let p = f.paths();
    std::fs::create_dir_all(&f.link_dir).unwrap();
    std::fs::write(&p.link, "mine").unwrap();
    assert_eq!(
        uninstall(&p),
        Err(InstallError::CannotUninstall(p.link.clone()))
    );
    assert_eq!(std::fs::read_to_string(&p.link).unwrap(), "mine");

    std::fs::remove_file(&p.link).unwrap();
    let other = f.root.join("other-app-launcher");
    std::fs::write(&other, "").unwrap();
    symlink(&other, &p.link).unwrap();
    assert_eq!(
        uninstall(&p),
        Err(InstallError::CannotUninstall(p.link.clone()))
    );
    assert_eq!(std::fs::read_link(&p.link).unwrap(), other);
}

/// The app root is the `.app` the binary is in; a dev binary's own directory otherwise.
#[test]
fn the_app_root_is_the_enclosing_bundle() {
    assert_eq!(
        app_root(Path::new(
            "/Applications/notvscode.app/Contents/MacOS/notvscode"
        )),
        Path::new("/Applications/notvscode.app")
    );
    assert_eq!(
        app_root(Path::new("/w/target/debug/notvscode")),
        Path::new("/w/target/debug")
    );
}
