use nv_perf::fixture::{
    FIXTURE_VERSION, MIN_REMAINING_FREE_BYTES, ONE_GIB, Rng, available_space, cache_dir,
    ensure_lines_cached, ensure_one_gb_with_free, prune_old_versions, source_line, wide_root_array,
    write_bytes, write_lines,
};
use nv_syntax::{LanguageRegistry, SyntaxState};
use nv_text::Rope;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

fn read_text(path: &Path) -> String {
    fs::read_to_string(path).expect("read fixture")
}

fn newlines(text: &str) -> usize {
    text.bytes().filter(|b| *b == b'\n').count()
}

#[test]
fn rng_is_deterministic_and_bounded() {
    let mut a = Rng::new(12345);
    let mut b = Rng::new(12345);
    for _ in 0..1000 {
        assert_eq!(a.next(), b.next());
        let below = a.below(17);
        assert!(below < 17);
        assert_eq!(below, b.below(17));
        assert_eq!(b.below(0), 0);
        assert_eq!(a.below(0), 0);
    }
    let mut zero = Rng::new(0);
    assert!(zero.below(10) < 10);
}

#[test]
fn same_seed_same_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.rs");
    let b = dir.path().join("b.rs");
    let na = write_lines(&a, 500, 99).unwrap();
    let nb = write_lines(&b, 500, 99).unwrap();
    assert_eq!(na, nb);
    assert_eq!(fs::read(&a).unwrap(), fs::read(&b).unwrap());
    assert!(na > 500);
}

#[test]
fn different_seed_differs() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.rs");
    let b = dir.path().join("b.rs");
    write_lines(&a, 200, 1).unwrap();
    write_lines(&b, 200, 2).unwrap();
    assert_ne!(fs::read(&a).unwrap(), fs::read(&b).unwrap());
}

#[test]
fn write_lines_counts_lines() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lines.rs");
    let bytes = write_lines(&path, 1000, 7).unwrap();
    let text = read_text(&path);
    assert_eq!(newlines(&text), 1000);
    assert_eq!(text.len() as u64, bytes);
    assert_eq!(fs::metadata(&path).unwrap().len(), bytes);
}

#[test]
fn wide_root_array_is_valid_json_with_n_items() {
    let text = wide_root_array(1000);
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    let arr = value.as_array().expect("root is an array");
    assert_eq!(arr.len(), 1000);
    assert_eq!(arr[0]["name"], "item-0");
    assert_eq!(arr[999]["id"], 999);
    assert_eq!(newlines(&text), 1002);
    assert_eq!(text.lines().count(), 1002);
    assert_eq!(wide_root_array(0).lines().count(), 2);
}

#[test]
fn write_bytes_ends_on_a_line() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bytes.rs");
    for requested in [1u64, 4096, 100_000] {
        let written = write_bytes(&path, requested, 11).unwrap();
        let bytes = fs::read(&path).unwrap();
        assert_eq!(bytes.len() as u64, written);
        assert!(bytes.len() as u64 >= requested);
        assert_eq!(bytes.last(), Some(&b'\n'));
        assert!((bytes.len() as u64 - requested) < 200, "overshoot too big");
    }
}

#[test]
fn lines_are_valid_utf8_and_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("utf8.rs");
    write_lines(&path, 5000, 3).unwrap();
    let text = read_text(&path);
    for line in text.lines() {
        assert!(!line.is_empty());
        assert!(line.len() < 160, "line too long: {} bytes", line.len());
    }
    let mut rng = Rng::new(5);
    for _ in 0..2000 {
        assert!(source_line(&mut rng).len() < 160);
    }
}

#[test]
fn ensure_reuses_the_cache() {
    let dir = tempfile::tempdir().unwrap();
    let p1 = ensure_lines_cached(dir.path(), "sample", 2000, 7).unwrap();
    assert_eq!(
        p1.file_name().unwrap().to_str().unwrap(),
        format!("sample-v{FIXTURE_VERSION}.rs")
    );
    assert!(dir.path().join("sample.len").is_file());
    let mtime1 = fs::metadata(&p1).unwrap().modified().unwrap();
    std::thread::sleep(Duration::from_millis(30));
    let p2 = ensure_lines_cached(dir.path(), "sample", 2000, 7).unwrap();
    assert_eq!(p1, p2);
    assert_eq!(fs::metadata(&p2).unwrap().modified().unwrap(), mtime1);
}

#[test]
fn a_half_written_file_is_not_reused() {
    let dir = tempfile::tempdir().unwrap();
    let path = ensure_lines_cached(dir.path(), "sample", 500, 7).unwrap();
    let original = read_text(&path);
    let len_before = fs::metadata(&path).unwrap().len();

    fs::write(dir.path().join("sample.len"), b"12345\n").unwrap();
    let again = ensure_lines_cached(dir.path(), "sample", 500, 7).unwrap();
    assert_eq!(again, path);
    assert_eq!(read_text(&path), original, "stale marker must regenerate");
    assert_eq!(fs::metadata(&path).unwrap().len(), len_before);

    fs::write(&path, b"pub fn cut(").unwrap();
    ensure_lines_cached(dir.path(), "sample", 500, 7).unwrap();
    assert_eq!(read_text(&path), original, "short file must regenerate");
}

#[test]
fn write_is_atomic() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("atomic.rs");
    write_lines(&path, 50, 1).unwrap();
    write_lines(&path, 80, 2).unwrap();
    write_bytes(&path, 4096, 3).unwrap();
    let entries: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(
        entries,
        vec!["atomic.rs"],
        "no leftover temp files: {entries:?}"
    );
    assert!(fs::read_to_string(&path).unwrap().ends_with('\n'));
}

#[test]
fn million_lines_fixture_has_versioned_name_and_one_million_lines() {
    let dir = tempfile::tempdir().unwrap();
    let path = nv_perf::fixture::ensure_million_lines(dir.path()).unwrap();
    assert_eq!(
        path.file_name().unwrap().to_str().unwrap(),
        format!("million-lines-v{FIXTURE_VERSION}.rs")
    );
    let bytes = fs::read(&path).unwrap();
    assert_eq!(bytes.iter().filter(|&&b| b == b'\n').count(), 1_000_000);
}

#[test]
fn source_lines_tokenise_as_rust() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rust.rs");
    write_lines(&path, 200, 21).unwrap();
    let rope = Rope::from_str(&read_text(&path));
    let lang = LanguageRegistry::builtin()
        .by_id("rust")
        .expect("rust language");
    let mut syntax = SyntaxState::new(lang, &rope);
    assert!(
        syntax.disabled().is_none(),
        "syntax disabled: {:?}",
        syntax.disabled()
    );
    let spans = syntax.highlights(0..rope.len_bytes());
    let texts: Vec<(String, &str)> = spans
        .iter()
        .map(|(r, id)| (rope.slice(r.clone()).into_owned(), id.name()))
        .collect();
    assert!(
        texts.iter().any(|(_, name)| name.starts_with("keyword")),
        "expected keyword spans, got {texts:?}"
    );
    assert!(
        texts.iter().any(|(_, name)| name.starts_with("string")),
        "expected string spans, got {texts:?}"
    );
}

#[test]
fn cache_dir_has_no_home_fallback() {
    if let Ok(expect) = std::env::var("NV_PERF_CACHE_CHILD") {
        let got = cache_dir();
        match expect.as_str() {
            "none" => assert_eq!(got, None, "cache_dir must not fall back to HOME"),
            "some" => assert_eq!(got, Some(std::env::var_os("NV_PERF_CACHE").unwrap().into())),
            other => panic!("bad child mode {other}"),
        }
        return;
    }

    for (mode, nv_cache, home) in [
        ("none", None, Some("/sentinel/real/home")),
        ("none", None, None),
        (
            "some",
            Some("/sentinel/cache/dir"),
            Some("/sentinel/real/home"),
        ),
    ] {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", "cache_dir_has_no_home_fallback", "--nocapture"])
            .env("NV_PERF_CACHE_CHILD", mode)
            .env_remove("NV_PERF_CACHE");
        match home {
            Some(h) => cmd.env("HOME", h),
            None => cmd.env_remove("HOME"),
        };
        if let Some(c) = nv_cache {
            cmd.env("NV_PERF_CACHE", c);
        }
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "child failed ({mode}): {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn one_gb_free_space_guard_and_injected_free_value() {
    assert_eq!(MIN_REMAINING_FREE_BYTES, 20 * 1024 * 1024 * 1024);
    let dir = tempfile::tempdir().unwrap();
    let small_target = 8192u64;

    let refuse_free = MIN_REMAINING_FREE_BYTES + small_target - 1;
    let err = ensure_one_gb_with_free(dir.path(), small_target, Some(refuse_free)).unwrap_err();
    assert!(
        err.to_string().contains("free space"),
        "error should mention free space: {err}"
    );
    assert!(
        !dir.path()
            .join(format!("one-gb-v{FIXTURE_VERSION}.rs"))
            .exists()
    );

    let exact_free = MIN_REMAINING_FREE_BYTES + small_target;
    let path = ensure_one_gb_with_free(dir.path(), small_target, Some(exact_free)).unwrap();
    assert_eq!(
        path.file_name().unwrap().to_str().unwrap(),
        format!("one-gb-v{FIXTURE_VERSION}.rs")
    );
    let bytes = fs::read(&path).unwrap();
    assert!(bytes.len() as u64 >= small_target);
    assert_eq!(bytes.last(), Some(&b'\n'));
    let newlines = bytes.iter().filter(|&&b| b == b'\n').count();
    assert!(newlines > 0, "fixture uses one line ending per line");

    let real_free = available_space(dir.path()).unwrap();
    assert!(real_free > 0 && real_free < u64::MAX);
    assert_eq!(ONE_GIB, 1_073_741_824);
}

#[test]
fn prune_removes_only_old_fixture_versions() {
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "million-lines-v0.rs",
        "old-thing-v99.rs",
        "million-lines-v1.rs",
        "million-lines.len",
        "notes.rs",
        "weird-vabc.rs",
    ] {
        fs::write(dir.path().join(name), b"x").unwrap();
    }
    let mut removed = prune_old_versions(dir.path()).unwrap();
    removed.sort();
    assert_eq!(removed.len(), 2, "removed {removed:?}");
    assert!(!dir.path().join("million-lines-v0.rs").exists());
    assert!(!dir.path().join("old-thing-v99.rs").exists());
    for keep in [
        "million-lines-v1.rs",
        "million-lines.len",
        "notes.rs",
        "weird-vabc.rs",
    ] {
        assert!(dir.path().join(keep).exists(), "kept {keep}");
    }
}
