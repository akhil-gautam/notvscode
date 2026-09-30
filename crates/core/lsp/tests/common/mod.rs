//! Test helpers: the fake server in process, and waiting for events.
#![allow(dead_code)] // each test binary uses a different subset

use nv_lsp::lsp::request::Request;
use nv_lsp::{ServerCommand, ServerEvent, ServerId, Transport};
use std::path::Path;
use std::time::{Duration, Instant};

/// Runs `nv-fake-lsp` in process; the command's arguments are its options.
pub fn fake_launcher(command: &ServerCommand, _root: &Path) -> std::io::Result<Transport> {
    let fake = nv_fake_lsp::in_process(nv_fake_lsp::Options::from_args(&command.args))?;
    Ok(Transport::Streams {
        reader: Box::new(fake.stdout),
        writer: Box::new(fake.stdin),
        stderr: Some(Box::new(fake.stderr)),
    })
}

pub fn fake_command(args: &[&str]) -> ServerCommand {
    ServerCommand {
        program: "nv-fake-lsp".into(),
        args: args.iter().map(|a| a.to_string()).collect(),
    }
}

pub type Events = async_channel::Receiver<(ServerId, ServerEvent)>;

/// The next event matching `pred` (others are dropped); panics after 10 s.
pub fn wait_for(rx: &Events, what: &str, pred: impl Fn(&ServerEvent) -> bool) -> ServerEvent {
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

/// The fake server's copy of a document.
pub enum DocumentText {}
impl Request for DocumentText {
    type Params = serde_json::Value;
    type Result = Option<String>;
    const METHOD: &'static str = "fake/documentText";
}
