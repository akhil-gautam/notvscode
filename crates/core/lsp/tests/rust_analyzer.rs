//! Smoke test against the real rust-analyzer; skipped (passes without checking anything)
//! when `rust-analyzer --version` does not run.
use futures::executor::block_on;
use nv_lsp::lsp::{self, notification, request};
use nv_lsp::{LanguageServer, ProcessLauncher, ServerCommand, ServerEvent, ServerId, StartOptions};
use std::time::{Duration, Instant};

#[test]
fn rust_analyzer_reports_a_syntax_error_and_hovers() {
    let available = std::process::Command::new("rust-analyzer")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !available {
        eprintln!("rust-analyzer is not installed; skipping");
        return;
    }
    let dir = std::env::temp_dir().join(format!("nv-ra-smoke-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname = \"smoke\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    let text = "pub fn add(a: i32) -> i32 { a + }\n";
    std::fs::write(dir.join("src/lib.rs"), text).unwrap();
    let (tx, rx) = async_channel::unbounded();
    let command = ServerCommand {
        program: "rust-analyzer".into(),
        args: vec![],
    };
    let options = StartOptions {
        name: "rust-analyzer".into(),
        root: dir.clone(),
        initialization_options: None,
    };
    let server =
        LanguageServer::start(ServerId(1), &command, options, &ProcessLauncher, tx).unwrap();
    let deadline = Instant::now() + Duration::from_secs(120);
    let uri = nv_lsp::path_to_uri(&dir.join("src/lib.rs"));
    let mut opened = false;
    let mut diagnosed = false;
    while !diagnosed {
        assert!(
            Instant::now() < deadline,
            "rust-analyzer sent no diagnostics"
        );
        match rx.try_recv() {
            Ok((_, ServerEvent::Initialized(_))) if !opened => {
                opened = true;
                server.notify::<notification::DidOpenTextDocument>(
                    lsp::DidOpenTextDocumentParams {
                        text_document: lsp::TextDocumentItem::new(
                            uri.clone(),
                            "rust".into(),
                            1,
                            text.into(),
                        ),
                    },
                );
            }
            Ok((_, ServerEvent::Diagnostics(d))) if d.uri == uri && !d.diagnostics.is_empty() => {
                diagnosed = true;
            }
            Ok((_, ServerEvent::Request(r))) => drop(r),
            Ok((_, ServerEvent::Exited(info))) => panic!("rust-analyzer exited: {info:?}"),
            Ok(_) => {}
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    let hover = loop {
        let params = lsp::HoverParams {
            text_document_position_params: lsp::TextDocumentPositionParams::new(
                lsp::TextDocumentIdentifier::new(uri.clone()),
                lsp::Position::new(0, 8),
            ),
            work_done_progress_params: Default::default(),
        };
        match block_on(server.request::<request::HoverRequest>(params)) {
            Ok(Some(h)) => break h,
            Ok(None) | Err(_) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(200))
            }
            other => panic!("no hover: {other:?}"),
        }
    };
    let lsp::HoverContents::Markup(m) = hover.contents else {
        panic!("{hover:?}")
    };
    assert!(m.value.contains("fn add"), "{}", m.value);
    server.stop();
    let _ = std::fs::remove_dir_all(&dir);
}
