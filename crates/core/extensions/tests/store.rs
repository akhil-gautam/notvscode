//! Installing from package files, and the list of what is installed.
use nv_extensions::{ExtensionId, Limits, Store, StoreError, UnpackError, vsix::unpack};
use semver::Version;
use serde_json::{Value, json};
use std::{
    io::Write,
    path::{Path, PathBuf},
};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

const OURS: Version = Version::new(1, 143, 0);

/// A package of `files` (name, mode, content), in `dir`.
fn package(dir: &Path, files: &[(&str, u32, &[u8])]) -> PathBuf {
    let path = tempfile::Builder::new()
        .suffix(".vsix")
        .tempfile_in(dir)
        .unwrap()
        .into_temp_path()
        .keep()
        .unwrap();
    let mut zip = ZipWriter::new(std::fs::File::create(&path).unwrap());
    for (name, mode, content) in files {
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .unix_permissions(*mode);
        zip.start_file(*name, options).unwrap();
        zip.write_all(content).unwrap();
    }
    zip.finish().unwrap();
    path
}

fn manifest(id: &str, version: &str, more: Value) -> Vec<u8> {
    let (publisher, name) = id.split_once('.').unwrap();
    let mut m = json!({
        "publisher": publisher, "name": name, "version": version, "engines": {"vscode": "^1.90.0"},
    });
    for (k, v) in more.as_object().into_iter().flatten() {
        m[k] = v.clone();
    }
    m.to_string().into_bytes()
}

fn simple(dir: &Path, id: &str, version: &str, more: Value) -> PathBuf {
    let m = manifest(id, version, more);
    package(
        dir,
        &[
            ("extension.vsixmanifest", 0o644, b"<x/>"),
            ("extension/package.json", 0o644, &m),
            ("extension/out/main.js", 0o644, version.as_bytes()),
        ],
    )
}

fn id(s: &str) -> ExtensionId {
    ExtensionId::parse(s).unwrap()
}

/// What is in the store's folder, half-done folders included.
fn names(store: &Store) -> Vec<String> {
    let mut all: Vec<String> = std::fs::read_dir(store.root())
        .into_iter()
        .flatten()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    all.sort();
    all
}

#[test]
fn an_update_takes_the_place_of_the_old_version_and_keeps_the_switch() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().join("extensions"));
    assert!(store.installed().is_empty(), "no folder yet");
    let a = id("Some.Tool");
    store
        .install(
            &simple(dir.path(), "Some.Tool", "1.0.0", json!({})),
            Some(&a),
            &OURS,
        )
        .unwrap();
    store.set_enabled(&a, false).unwrap();
    let new = simple(
        dir.path(),
        "some.tool",
        "1.10.0",
        json!({"displayName": "Tool"}),
    );
    for _ in 0..2 {
        let got = store.install(&new, Some(&a), &OURS).unwrap();
        assert!(!got.enabled);
        assert_eq!(
            std::fs::read(got.folder.join("out/main.js")).unwrap(),
            b"1.10.0"
        );
    }
    assert_eq!(names(&store), ["choices.json", "some.tool-1.10.0"]);
    let all = Store::new(store.root()).installed();
    assert_eq!(all.len(), 1);
    assert!(!all[0].enabled, "read back from the disk");
    store.uninstall(&a).unwrap();
    assert!(store.installed().is_empty());
    assert!(
        store.install(&new, None, &OURS).unwrap().enabled,
        "on when it comes back"
    );
}

#[test]
fn a_package_that_is_not_what_was_asked_for_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().join("extensions"));
    let other = simple(dir.path(), "evil.tool", "1.0.0", json!({}));
    let e = store.install(&other, Some(&id("good.tool")), &OURS);
    assert!(matches!(e, Err(StoreError::Another { .. })), "{e:?}");
    let newer = simple(
        dir.path(),
        "good.tool",
        "1.0.0",
        json!({"engines": {"vscode": "^1.144.0"}}),
    );
    let e = store.install(&newer, None, &OURS).unwrap_err();
    assert_eq!(
        e.to_string(),
        "good.tool needs VS Code ^1.144.0; this app runs extensions for 1.143.0"
    );
    let text = dir.path().join("text.vsix");
    std::fs::write(&text, "not a zip file").unwrap();
    assert!(matches!(
        store.install(&text, None, &OURS),
        Err(StoreError::Unpack(_))
    ));
    assert!(names(&store).is_empty(), "nothing is left behind");
}

#[test]
fn one_that_another_needs_stays() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().join("extensions"));
    store
        .install(
            &simple(dir.path(), "a.base", "1.0.0", json!({})),
            None,
            &OURS,
        )
        .unwrap();
    let needs = json!({"extensionDependencies": ["A.Base"]});
    store
        .install(&simple(dir.path(), "a.driver", "1.0.0", needs), None, &OURS)
        .unwrap();
    let e = store.uninstall(&id("a.base")).unwrap_err();
    assert!(matches!(e, StoreError::Needed(by) if by == id("a.driver")));
    store.uninstall(&id("a.driver")).unwrap();
    store.uninstall(&id("a.base")).unwrap();
    assert!(store.installed().is_empty());
}

#[test]
fn publishers_are_trusted_one_by_one_and_leftovers_are_swept() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().join("extensions"));
    assert!(!store.trusts("Some"));
    store.trust("Some").unwrap();
    assert!(store.trusts("some") && !store.trusts("other"));
    std::fs::create_dir_all(store.root().join(".half-x/extension")).unwrap();
    std::fs::create_dir_all(store.root().join("no-extension")).unwrap();
    store.sweep();
    assert_eq!(names(&store), ["choices.json", "no-extension"]);
    assert!(store.installed().is_empty());
}

#[test]
fn a_hostile_package_writes_nothing_outside_its_folder() {
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("deep/er/to");
    for name in [
        "extension/../../out",
        "extension/a/../../../out",
        "extension//etc/out",
        "extension/./out",
        "extension/a\\..\\out",
    ] {
        std::fs::create_dir_all(&to).unwrap();
        let p = package(dir.path(), &[(name, 0o644, b"x")]);
        let e = unpack(&p, &to, Limits::default());
        assert!(matches!(e, Err(UnpackError::Name(_))), "{name}: {e:?}");
        assert_eq!(std::fs::read_dir(&to).unwrap().count(), 0, "{name}");
        std::fs::remove_dir_all(&to).unwrap();
    }
    assert!(!dir.path().join("out").exists() && !dir.path().join("deep/er/out").exists());
}

#[test]
fn links_twins_and_bombs_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let fresh = || tempfile::tempdir_in(dir.path()).unwrap();
    // A link to a folder outside, which the next file would be written through.
    let path = dir.path().join("link.vsix");
    let mut zip = ZipWriter::new(std::fs::File::create(&path).unwrap());
    zip.add_symlink("extension/l", "/tmp", SimpleFileOptions::default())
        .unwrap();
    zip.finish().unwrap();
    let e = unpack(&path, fresh().path(), Limits::default());
    assert!(matches!(e, Err(UnpackError::Name(_))), "{e:?}");

    let twins = package(
        dir.path(),
        &[("extension/a", 0o644, b"1"), ("extension/A", 0o644, b"2")],
    );
    let e = unpack(&twins, fresh().path(), Limits::default());
    assert!(matches!(e, Err(UnpackError::Name(_))), "{e:?}");

    let zeros = vec![0; 300_000];
    let bomb = package(
        dir.path(),
        &[("extension/a", 0o644, &zeros), ("extension/b", 0o644, b"")],
    );
    let limits = |files, bytes| Limits { files, bytes };
    for l in [limits(10, 299_999), limits(1, 1 << 20)] {
        let e = unpack(&bomb, fresh().path(), l);
        assert!(matches!(e, Err(UnpackError::TooLarge)), "{l:?} {e:?}");
    }
    unpack(&bomb, fresh().path(), limits(2, 300_000)).unwrap();

    let none = package(dir.path(), &[("readme.md", 0o644, b"hello")]);
    let e = unpack(&none, fresh().path(), Limits::default());
    assert!(matches!(e, Err(UnpackError::Empty)), "{e:?}");
}

#[cfg(unix)]
#[test]
fn a_program_in_a_package_can_be_run() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let to = tempfile::tempdir().unwrap();
    let files: [(&str, u32, &[u8]); 2] = [
        ("extension/bin/tool", 0o4755, b"#!"),
        ("extension/read.me", 0o666, b""),
    ];
    unpack(&package(dir.path(), &files), to.path(), Limits::default()).unwrap();
    let mode = |f: &str| {
        std::fs::metadata(to.path().join(f))
            .unwrap()
            .permissions()
            .mode()
    };
    assert_eq!(
        mode("bin/tool") & 0o7777,
        0o755,
        "runnable, and no more than that"
    );
    assert_eq!(mode("read.me") & 0o111, 0);
}

/// `NV_EXTENSION_PACKAGES=<folder of .vsix files> cargo test -p nv_extensions -- --ignored`.
#[test]
#[ignore = "needs real packages on disk"]
fn real_packages_install() {
    let from = std::env::var_os("NV_EXTENSION_PACKAGES").expect("NV_EXTENSION_PACKAGES");
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    for e in std::fs::read_dir(from).unwrap().flatten() {
        if e.path().extension().is_some_and(|x| x == "vsix") {
            let began = std::time::Instant::now();
            let got = store.install(&e.path(), None, &OURS).unwrap();
            let m = &got.manifest;
            println!(
                "{} {} {:?} {:?}",
                m.display_name,
                m.version,
                m.untrusted,
                began.elapsed()
            );
            assert!(m.has_code && !m.display_name.contains('%') && !m.description.contains('%'));
            assert!(m.icon.as_ref().is_none_or(|i| got.folder.join(i).is_file()));
        }
    }
    assert_eq!(store.installed().len(), 6);
}
