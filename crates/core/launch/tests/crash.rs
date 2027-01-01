//! The crash report files and the panic hook (plan 7E Task 1, pre-audit T1-02..T1-04).
//!
//! The panic hook is process-global: every test that sets it holds `HOOK`, puts the hook it
//! found back when it ends (T1-03), and survives a poisoned lock (these tests panic on purpose).
use chrono::{TimeZone, Utc};
use nv_launch::crash::{
    Admit, CrashContext, KEEP_REPORTS, PanicReport, RateLimit, ReportWriter, current_thread_name,
    latest_report, log_dir, make_hook, prune, render, report_file_name, write_report,
};
use std::{
    fs,
    panic::{self, PanicHookInfo},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

static HOOK: Mutex<()> = Mutex::new(());

type Hook = Box<dyn Fn(&PanicHookInfo<'_>) + Send + Sync + 'static>;

/// Runs `f` with `hook` installed, then puts the previous hook back.
fn with_hook(hook: Hook, f: impl FnOnce()) {
    let _guard = HOOK.lock().unwrap_or_else(PoisonError::into_inner);
    let previous = panic::take_hook();
    panic::set_hook(hook);
    let outcome = panic::catch_unwind(panic::AssertUnwindSafe(f));
    panic::set_hook(previous);
    if let Err(e) = outcome {
        panic::resume_unwind(e);
    }
}

fn ctx() -> CrashContext {
    CrashContext {
        product: "notvscode".into(),
        version: "0.1.0".into(),
        commit: "abc1234".into(),
        os: "macOS 15.1".into(),
        arch: "aarch64".into(),
    }
}

fn report(message: &str, location: Option<&str>) -> PanicReport {
    PanicReport {
        message: message.into(),
        location: location.map(str::to_string),
        thread: "main".into(),
        backtrace: "0: f\n1: g".into(),
        suppressed: 0,
    }
}

fn reports_in(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| {
                    let n = p.file_name().unwrap().to_string_lossy().to_string();
                    n.starts_with("crash-") && n.ends_with(".txt")
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

fn default_writer() -> ReportWriter {
    Arc::new(|dir: &Path, ctx: &CrashContext, r: &PanicReport| {
        write_report(dir, ctx, r, Utc::now())
    })
}

/// What a thread without a name is reported as: Linux gives a new thread the name of the one
/// that started it, which here is the caller.
fn unnamed_thread() -> String {
    if cfg!(target_os = "macos") {
        "<unnamed>".into()
    } else {
        current_thread_name()
    }
}

fn quiet_previous(ran: Arc<AtomicUsize>) -> Hook {
    Box::new(move |_| {
        ran.fetch_add(1, Ordering::SeqCst);
    })
}

#[test]
fn report_file_name_is_utc_and_sortable() {
    let a = Utc.with_ymd_and_hms(2026, 10, 2, 14, 15, 0).unwrap();
    let b = Utc.with_ymd_and_hms(2026, 10, 2, 14, 15, 1).unwrap();
    assert_eq!(report_file_name(a), "crash-20261002T141500Z.txt");
    assert!(
        report_file_name(a) < report_file_name(b),
        "names sort in time order"
    );
}

#[test]
fn report_contains_version_thread_location_and_backtrace() {
    let at = Utc.with_ymd_and_hms(2026, 10, 2, 14, 15, 0).unwrap();
    let text = render(&ctx(), &report("boom", Some("crates/x.rs:10:5")), at);
    assert_eq!(
        text.lines().next(),
        Some("notvscode 0.1.0 (abc1234) crash report")
    );
    for needle in [
        "\nTime: 2026-10-02T14:15:00Z\n",
        "\nThread: main\n",
        "\nLocation: crates/x.rs:10:5\n",
        "\nMessage: boom\n",
        "\nOS: macOS 15.1 aarch64\n",
    ] {
        assert!(text.contains(needle), "missing {needle:?} in:\n{text}");
    }
    assert!(text.ends_with("Backtrace:\n0: f\n1: g"), "{text}");
    assert!(!text.contains("Suppressed"), "{text}");
    let text = render(&ctx(), &report("boom", None), at);
    assert!(text.contains("\nLocation: unknown\n"), "{text}");
}

#[test]
fn a_report_after_suppressed_panics_counts_them() {
    let at = Utc.with_ymd_and_hms(2026, 10, 2, 14, 15, 0).unwrap();
    let mut r = report("boom", None);
    r.suppressed = 7;
    let text = render(&ctx(), &r, at);
    assert!(
        text.contains("\nMessage: boom\nSuppressed: 7 earlier panics were not reported\n"),
        "{text}"
    );
}

#[test]
fn log_dir_is_under_the_given_home() {
    assert_eq!(
        log_dir(Path::new("/h")),
        Path::new("/h/Library/Logs/notvscode")
    );
}

#[test]
fn write_report_never_overwrites() {
    let tmp = tempfile::tempdir().unwrap();
    let at = Utc.with_ymd_and_hms(2026, 10, 2, 14, 15, 0).unwrap();
    let a = write_report(tmp.path(), &ctx(), &report("first", None), at).unwrap();
    let b = write_report(tmp.path(), &ctx(), &report("second", None), at).unwrap();
    assert_eq!(a.file_name().unwrap(), "crash-20261002T141500Z.txt");
    assert_eq!(b.file_name().unwrap(), "crash-20261002T141500Z-1.txt");
    assert!(fs::read_to_string(&a).unwrap().contains("Message: first"));
    assert!(fs::read_to_string(&b).unwrap().contains("Message: second"));
}

#[test]
fn write_report_creates_the_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("a/b");
    let at = Utc.with_ymd_and_hms(2026, 10, 2, 14, 15, 0).unwrap();
    let path = write_report(&dir, &ctx(), &report("x", None), at).unwrap();
    assert!(path.is_file(), "{path:?}");
}

#[test]
fn prune_keeps_the_newest() {
    let tmp = tempfile::tempdir().unwrap();
    for d in 1..=25 {
        fs::write(
            tmp.path().join(format!("crash-202610{d:02}T000000Z.txt")),
            "x",
        )
        .unwrap();
    }
    fs::write(tmp.path().join("notvscode.log"), "log").unwrap();
    fs::write(tmp.path().join("crash-notes.md"), "notes").unwrap();
    assert_eq!(prune(tmp.path(), KEEP_REPORTS).unwrap(), 5);
    for d in 1..=5 {
        assert!(
            !tmp.path()
                .join(format!("crash-202610{d:02}T000000Z.txt"))
                .exists(),
            "day {d} should be pruned"
        );
    }
    for d in 6..=25 {
        assert!(
            tmp.path()
                .join(format!("crash-202610{d:02}T000000Z.txt"))
                .exists(),
            "day {d} should stay"
        );
    }
    assert!(tmp.path().join("notvscode.log").exists());
    assert!(tmp.path().join("crash-notes.md").exists());
}

#[test]
fn latest_report_is_the_newest_name() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(latest_report(tmp.path()), None);
    assert_eq!(latest_report(&tmp.path().join("missing")), None);
    for n in [
        "crash-20261001T000000Z.txt",
        "crash-20261003T000000Z.txt",
        "crash-20261002T000000Z.txt",
    ] {
        fs::write(tmp.path().join(n), "x").unwrap();
    }
    assert_eq!(
        latest_report(tmp.path()),
        Some(tmp.path().join("crash-20261003T000000Z.txt"))
    );
}

#[test]
fn hook_chains_the_previous_hook() {
    let tmp = tempfile::tempdir().unwrap();
    let ran = Arc::new(AtomicBool::new(false));
    let flag = ran.clone();
    let previous: Hook = Box::new(move |_| flag.store(true, Ordering::SeqCst));
    let hook = make_hook(tmp.path().to_path_buf(), ctx(), default_writer(), previous);
    with_hook(hook, || {
        assert!(panic::catch_unwind(|| panic!("chained")).is_err());
    });
    assert!(ran.load(Ordering::SeqCst), "the previous hook ran");
    let files = reports_in(tmp.path());
    assert_eq!(files.len(), 1, "{files:?}");
    let text = fs::read_to_string(&files[0]).unwrap();
    assert!(text.contains("Message: chained"), "{text}");
    assert!(
        text.contains("Location: crates/core/launch/tests/crash.rs:"),
        "{text}"
    );
}

#[test]
fn hook_unwritable_dir_does_not_abort() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("a-file");
    fs::write(&file, "x").unwrap();
    let ran = Arc::new(AtomicUsize::new(0));
    let hook = make_hook(
        file.clone(),
        ctx(),
        default_writer(),
        quiet_previous(ran.clone()),
    );
    with_hook(hook, || {
        assert!(panic::catch_unwind(|| panic!("nowhere")).is_err());
    });
    assert_eq!(ran.load(Ordering::SeqCst), 1, "the previous hook still ran");
    assert_eq!(fs::read_to_string(&file).unwrap(), "x");
}

#[test]
fn hook_survives_a_panicking_writer_and_still_reports_the_next_panic() {
    let tmp = tempfile::tempdir().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    let writer: ReportWriter = Arc::new(move |dir: &Path, ctx: &CrashContext, r: &PanicReport| {
        if c.fetch_add(1, Ordering::SeqCst) == 0 {
            panic!("the writer broke");
        }
        write_report(dir, ctx, r, Utc::now())
    });
    let ran = Arc::new(AtomicUsize::new(0));
    let hook = make_hook(
        tmp.path().to_path_buf(),
        ctx(),
        writer,
        quiet_previous(ran.clone()),
    );
    with_hook(hook, || {
        assert!(panic::catch_unwind(|| panic!("one")).is_err());
        assert!(
            reports_in(tmp.path()).is_empty(),
            "no report from the broken writer"
        );
        assert!(panic::catch_unwind(|| panic!("two")).is_err());
    });
    assert_eq!(
        calls.load(Ordering::SeqCst),
        2,
        "the writer's own panic is not reported"
    );
    let files = reports_in(tmp.path());
    assert_eq!(files.len(), 1, "{files:?}");
    let text = fs::read_to_string(&files[0]).unwrap();
    assert!(text.contains("Message: two"), "{text}");
    assert_eq!(
        ran.load(Ordering::SeqCst),
        3,
        "previous ran for both panics and for the writer's own (std prints it)"
    );
}

#[test]
fn hook_reports_the_panicking_thread_name() {
    let tmp = tempfile::tempdir().unwrap();
    let ran = Arc::new(AtomicUsize::new(0));
    let hook = make_hook(
        tmp.path().to_path_buf(),
        ctx(),
        default_writer(),
        quiet_previous(ran),
    );
    with_hook(hook, || {
        let named = std::thread::Builder::new()
            .name("worker-7".into())
            .spawn(|| panic!("named"))
            .unwrap();
        assert!(named.join().is_err());
        let unnamed = std::thread::spawn(|| panic!("unnamed"));
        assert!(unnamed.join().is_err());
    });
    let texts: Vec<String> = reports_in(tmp.path())
        .iter()
        .map(|p| fs::read_to_string(p).unwrap())
        .collect();
    assert_eq!(texts.len(), 2, "{texts:?}");
    let named = texts.iter().find(|t| t.contains("Message: named")).unwrap();
    assert!(named.contains("\nThread: worker-7\n"), "{named}");
    let unnamed = texts
        .iter()
        .find(|t| t.contains("Message: unnamed"))
        .unwrap();
    let thread = format!("\nThread: {}\n", unnamed_thread());
    assert!(unnamed.contains(&thread), "{unnamed}");
}

/// T1-04: a panic that repeats at one site (a watcher batch, a parse) writes one report.
#[test]
fn a_hundred_panics_at_one_site_write_one_report() {
    let tmp = tempfile::tempdir().unwrap();
    let ran = Arc::new(AtomicUsize::new(0));
    let hook = make_hook(
        tmp.path().to_path_buf(),
        ctx(),
        default_writer(),
        quiet_previous(ran.clone()),
    );
    with_hook(hook, || {
        for i in 0..100 {
            assert!(panic::catch_unwind(|| panic!("again {i}")).is_err());
        }
    });
    let files = reports_in(tmp.path());
    assert_eq!(files.len(), 1, "{files:?}");
    assert!(
        fs::read_to_string(&files[0])
            .unwrap()
            .contains("Message: again 0")
    );
    assert_eq!(
        ran.load(Ordering::SeqCst),
        100,
        "previous ran for every panic"
    );
}

/// T1-04: at most five reports a minute; the next report counts the ones left out.
#[test]
fn rate_limit_admits_one_per_site_and_five_a_minute() {
    let t0 = Instant::now();
    let mut rl = RateLimit::default();
    assert_eq!(rl.admit("a.rs:1:1", t0), Admit::Report { suppressed: 0 });
    assert_eq!(rl.admit("a.rs:1:1", t0), Admit::Suppress, "same site again");
    assert_eq!(
        rl.admit("b", t0),
        Admit::Report { suppressed: 1 },
        "the next report counts the repeat"
    );
    for site in ["c", "d", "e"] {
        assert_eq!(
            rl.admit(site, t0),
            Admit::Report { suppressed: 0 },
            "{site}"
        );
    }
    assert_eq!(
        rl.admit("f", t0 + Duration::from_secs(30)),
        Admit::Suppress,
        "sixth in a minute"
    );
    assert_eq!(
        rl.admit("g", t0 + Duration::from_secs(61)),
        Admit::Report { suppressed: 1 },
        "a minute later; the sixth is counted"
    );
    assert_eq!(
        rl.admit("f", t0 + Duration::from_secs(62)),
        Admit::Report { suppressed: 0 },
        "a site left out by the minute's cap was never reported, so it still may be"
    );
}

/// M-1: `current_thread_name` reads the OS thread name without touching Rust's TLS
/// `std::thread::current()`, so it works on named/unnamed threads and during TLS teardown.
#[test]
fn current_thread_name_works_without_std_thread_tls() {
    let named = std::thread::Builder::new()
        .name("crash-name-test".into())
        .spawn(current_thread_name)
        .unwrap()
        .join()
        .unwrap();
    assert_eq!(named, "crash-name-test");

    let unnamed = std::thread::spawn(current_thread_name).join().unwrap();
    assert_eq!(unnamed, unnamed_thread());

    // Also verify it does not panic when called inside a TLS destructor during thread teardown.
    struct RecordOnDrop(std::sync::mpsc::Sender<String>);
    impl Drop for RecordOnDrop {
        fn drop(&mut self) {
            let _ = self.0.send(current_thread_name());
        }
    }
    thread_local! {
        static TEARDOWN: std::cell::RefCell<Option<RecordOnDrop>> = const { std::cell::RefCell::new(None) };
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("tls-drop-test".into())
        .spawn(move || {
            TEARDOWN.with(|c| *c.borrow_mut() = Some(RecordOnDrop(tx)));
        })
        .unwrap()
        .join()
        .unwrap();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        "tls-drop-test"
    );
}
