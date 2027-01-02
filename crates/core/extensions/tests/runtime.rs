//! Fetching the program that runs extensions, from archives made here.
use nv_extensions::{Build, Fetch, FetchError, Runtime, RuntimeError, gallery::checksum};
use nv_process::CancelToken;
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

/// Hands out one file, and counts how often.
struct One(PathBuf, AtomicUsize);

impl Fetch for One {
    fn get(&self, _: &str, _: &CancelToken) -> Result<Vec<u8>, FetchError> {
        Err(FetchError::Failed("not asked for".into()))
    }

    fn download(&self, url: &str, to: &Path, _: u64, _: &CancelToken) -> Result<(), FetchError> {
        assert!(url.starts_with("https://github.com/VSCodium/"), "{url}");
        self.1.fetch_add(1, Ordering::Relaxed);
        let copied = std::fs::copy(&self.0, to);
        copied
            .map(drop)
            .map_err(|e| FetchError::Failed(e.to_string()))
    }
}

fn archive(dir: &Path, files: &[&str]) -> PathBuf {
    let from = tempfile::tempdir_in(dir).unwrap();
    for f in files {
        let path = from.path().join(f);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, f).unwrap();
    }
    let to = from.path().with_extension("tgz");
    let made = Command::new("/usr/bin/tar")
        .arg("-czf")
        .arg(&to)
        .arg("-C")
        .arg(from.path())
        .arg(".")
        .status();
    assert!(made.unwrap().success());
    to
}

const WHOLE: [&str; 6] = [
    "node",
    "out/bootstrap-fork.js",
    "node_modules/a/index.js",
    "package.json",
    "product.json",
    "extensions/git/package.json",
];

fn build(version: &'static str, archive: &Path) -> Build {
    Build {
        target: "darwin-arm64",
        version,
        sha256: checksum(archive).unwrap().leak(),
    }
}

#[test]
fn it_is_fetched_once_without_what_is_not_used_and_replaces_an_older_one() {
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("runtime");
    let file = archive(dir.path(), &WHOLE);
    let net = One(file.clone(), AtomicUsize::new(0));
    let never = CancelToken::new();
    let old = build("1.2.3", &file);
    assert_eq!(Runtime::find(&to, &old), None);
    Runtime::fetch(&to, &old, &net, &never).unwrap();
    let new = build("1.2.4", &file);
    let got = Runtime::fetch(&to, &new, &net, &never).unwrap();
    assert_eq!(Runtime::fetch(&to, &new, &net, &never).unwrap(), got);
    assert_eq!(net.1.load(Ordering::Relaxed), 2, "once for each");
    assert!(got.root.join("node_modules/a/index.js").is_file());
    assert!(!got.root.join("extensions").exists());
    let left: Vec<_> = std::fs::read_dir(&to).unwrap().flatten().collect();
    assert_eq!(left.len(), 1, "{left:?}");
}

#[test]
fn a_file_that_is_not_the_known_one_is_never_unpacked() {
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("runtime");
    let net = One(archive(dir.path(), &WHOLE), AtomicUsize::new(0));
    let never = CancelToken::new();
    let other = Build {
        target: "darwin-arm64",
        version: "1.2.3",
        sha256: "00",
    };
    let e = Runtime::fetch(&to, &other, &net, &never);
    assert!(matches!(e, Err(RuntimeError::Checksum)), "{e:?}");
    // The known file, but not what it should hold.
    let part = archive(dir.path(), &["node"]);
    let known = build("1.2.3", &part);
    let e = Runtime::fetch(&to, &known, &One(part, AtomicUsize::new(0)), &never);
    assert!(matches!(e, Err(RuntimeError::Unpack(_))), "{e:?}");
    assert_eq!(
        std::fs::read_dir(&to).unwrap().count(),
        0,
        "nothing is left"
    );
}

/// `NV_RUNTIME_ARCHIVE=<the real file> NV_RUNTIME_TO=<folder> cargo test ... -- --ignored`.
#[test]
#[ignore = "needs the real archive on disk"]
fn the_real_one_unpacks() {
    let var = |name: &str| PathBuf::from(std::env::var_os(name).expect(name));
    let net = One(var("NV_RUNTIME_ARCHIVE"), AtomicUsize::new(0));
    let build = Build::of_this_computer().unwrap();
    let began = std::time::Instant::now();
    let got = Runtime::fetch(&var("NV_RUNTIME_TO"), &build, &net, &CancelToken::new()).unwrap();
    println!("{} after {:?}", got.root.display(), began.elapsed());
}
