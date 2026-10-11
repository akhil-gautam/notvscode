#![cfg(unix)]
mod support;

use std::{fs, os::unix::fs::MetadataExt, os::unix::fs::PermissionsExt, process::Command};

use nv_git::askpass::{ASKPASS, Askpass, DIR_NAME, EDITOR};

const FILES: [(&str, &str); 3] = [
    ("askpass-empty.sh", ASKPASS),
    ("ssh-askpass-empty.sh", ASKPASS),
    ("git-editor-empty.sh", EDITOR),
];

#[test]
fn install_writes_executable_scripts_with_vs_codes_content() {
    support::isolate();
    let base = tempfile::tempdir().unwrap();
    let a = Askpass::install(base.path()).unwrap();
    assert_eq!(a.dir(), base.path().join(DIR_NAME));
    assert_eq!(ASKPASS.len(), 17);
    assert_eq!(EDITOR.len(), 10);
    for (name, content) in FILES {
        let p = a.dir().join(name);
        assert_eq!(fs::read_to_string(&p).unwrap(), content, "{name}");
        assert_eq!(
            fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
    let out = Command::new(a.dir().join("askpass-empty.sh"))
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(out.stdout, b"\n");
}

#[test]
fn install_twice_rewrites_nothing() {
    support::isolate();
    let base = tempfile::tempdir().unwrap();
    let a = Askpass::install(base.path()).unwrap();
    let stat = |name: &str| {
        let m = fs::metadata(a.dir().join(name)).unwrap();
        (m.ino(), m.mtime(), m.mtime_nsec())
    };
    let before: Vec<_> = FILES.iter().map(|(n, _)| stat(n)).collect();
    std::thread::sleep(std::time::Duration::from_millis(20));
    Askpass::install(base.path()).unwrap();
    let after: Vec<_> = FILES.iter().map(|(n, _)| stat(n)).collect();
    assert_eq!(before, after);

    // A script edited by hand is restored.
    let edited = a.dir().join("askpass-empty.sh");
    fs::write(&edited, "#!/bin/sh\necho evil").unwrap();
    Askpass::install(base.path()).unwrap();
    assert_eq!(fs::read_to_string(&edited).unwrap(), ASKPASS);
    // So is a script that lost its mode.
    fs::set_permissions(&edited, fs::Permissions::from_mode(0o644)).unwrap();
    Askpass::install(base.path()).unwrap();
    assert_eq!(
        fs::metadata(&edited).unwrap().permissions().mode() & 0o777,
        0o755
    );
}

#[test]
fn git_never_runs_with_a_credential_helper_override() {
    support::isolate();
    let cmd = nv_git::command(None);
    assert_eq!(cmd.get_args().count(), 0);
}
