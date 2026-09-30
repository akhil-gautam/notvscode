//! nv_lsp's client against the fake server run as a real process.
use nv_lsp::lsp::{self, notification};
use nv_lsp::{LanguageServer, ProcessLauncher, ServerCommand, ServerEvent, ServerId, StartOptions};
use std::time::{Duration, Instant};

type Events = async_channel::Receiver<(ServerId, ServerEvent)>;

fn start(args: &[&str]) -> (LanguageServer, Events, tempfile_dir::Dir) {
    let dir = tempfile_dir::Dir::new();
    let (tx, rx) = async_channel::unbounded();
    let command = ServerCommand {
        program: env!("CARGO_BIN_EXE_nv-fake-lsp").into(),
        args: args.iter().map(|a| a.to_string()).collect(),
    };
    let options = StartOptions {
        name: "fake".into(),
        root: dir.0.clone(),
        initialization_options: None,
    };
    let server =
        LanguageServer::start(ServerId(1), &command, options, &ProcessLauncher, tx).unwrap();
    (server, rx, dir)
}

/// A scratch directory under the target dir (no tempfile dependency).
mod tempfile_dir {
    pub struct Dir(pub std::path::PathBuf);
    impl Dir {
        pub fn new() -> Dir {
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let p = std::env::temp_dir().join(format!("nv-fake-lsp-{}-{n}", std::process::id()));
            std::fs::create_dir_all(&p).unwrap();
            Dir(p)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

fn wait_for(rx: &Events, what: &str, pred: impl Fn(&ServerEvent) -> bool) -> ServerEvent {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match rx.try_recv() {
            Ok((_, ev)) if pred(&ev) => return ev,
            Ok(_) => {}
            Err(_) => {
                assert!(Instant::now() < deadline, "timed out waiting for {what}");
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
}

#[test]
fn a_crashed_process_reports_its_exit_code_and_stderr() {
    let (server, rx, _dir) = start(&["--crash-on", "boom", "--stderr", "fake: starting"]);
    wait_for(&rx, "initialized", |e| {
        matches!(e, ServerEvent::Initialized(_))
    });
    let uri = nv_lsp::path_to_uri(std::path::Path::new("/x/a.fake"));
    server.notify::<notification::DidOpenTextDocument>(lsp::DidOpenTextDocumentParams {
        text_document: lsp::TextDocumentItem::new(uri, "fake".into(), 1, "boom".into()),
    });
    let ServerEvent::Exited(info) = wait_for(&rx, "exit", |e| matches!(e, ServerEvent::Exited(_)))
    else {
        unreachable!()
    };
    assert_eq!(info.code, Some(nv_fake_lsp::CRASH_EXIT_CODE));
    assert!(!info.requested);
    assert_eq!(info.stderr_tail, "fake: starting\n");
}

#[test]
fn a_stopped_process_exits_cleanly() {
    let (server, rx, _dir) = start(&[]);
    wait_for(&rx, "initialized", |e| {
        matches!(e, ServerEvent::Initialized(_))
    });
    server.stop();
    let ServerEvent::Exited(info) = wait_for(&rx, "exit", |e| matches!(e, ServerEvent::Exited(_)))
    else {
        unreachable!()
    };
    assert_eq!((info.code, info.requested), (Some(0), true));
}

#[test]
fn a_missing_program_fails_to_start() {
    let (tx, _rx) = async_channel::unbounded();
    let command = ServerCommand {
        program: "/nonexistent/nv-no-such-server".into(),
        args: vec![],
    };
    let options = StartOptions {
        name: "none".into(),
        root: "/".into(),
        initialization_options: None,
    };
    let err =
        LanguageServer::start(ServerId(2), &command, options, &ProcessLauncher, tx).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
}
