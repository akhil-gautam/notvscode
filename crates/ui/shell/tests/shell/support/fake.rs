//! Windows whose language server is the fake one, running in process.
use super::Harness;
use gpui::TestAppContext;
use nv_lsp::lsp::ExecuteCommandParams;
use nv_lsp::lsp::request::{ExecuteCommand, Request};
use nv_lsp::{Counts, HubConfig, Registry, SearchPath, ServerCommand, ServerSpec, Transport};
use nv_shell::lsp::LspConfig;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub fn fake_launcher(command: &ServerCommand, _root: &Path) -> std::io::Result<Transport> {
    let fake = nv_fake_lsp::in_process(nv_fake_lsp::Options::from_args(&command.args))?;
    Ok(Transport::Streams {
        reader: Box::new(fake.stdout),
        writer: Box::new(fake.stdin),
        stderr: Some(Box::new(fake.stderr)),
    })
}

/// The fake server, with `args`, for Rust files.
pub fn fake_config(args: &[&str]) -> LspConfig {
    LspConfig(HubConfig {
        registry: Registry {
            specs: vec![ServerSpec::new("Fake", &["rust"], &[("nv-fake-lsp", args)])],
        },
        search: SearchPath::Verbatim,
        launcher: Arc::new(fake_launcher),
    })
}

/// The fake server gives up on a request after `limit`.
pub fn setup_with_timeout(cx: &mut TestAppContext, args: &[&str], limit: Duration) -> Harness {
    let mut config = fake_config(args);
    config.0.registry.specs[0] = config.0.registry.specs[0]
        .clone()
        .with_request_timeout(limit);
    let h = super::setup_with(cx, move |cx| cx.set_global(config));
    cx.executor().allow_parking();
    h
}

pub fn setup(cx: &mut TestAppContext, args: &[&str]) -> Harness {
    let config = fake_config(args);
    let h = super::setup_with(cx, move |cx| cx.set_global(config));
    // The fake server answers from its own thread.
    cx.executor().allow_parking();
    h
}

/// The fake server and the fake agent (running in the temp directory on `script`).
pub fn setup_chat(
    cx: &mut TestAppContext,
    script: impl FnOnce(&Path) -> nv_fake_agent::Script,
) -> Harness {
    let config = fake_config(&[]);
    super::setup_chat_with(cx, script, move |cx| cx.set_global(config))
}

/// Run the app until `done` holds (the server works on other threads meanwhile).
pub fn until(
    cx: &mut TestAppContext,
    what: &str,
    mut done: impl FnMut(&mut TestAppContext) -> bool,
) {
    // Only a hang takes this long: on a busy machine a large file takes tens of seconds.
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub fn counts(h: &Harness, cx: &mut TestAppContext) -> Counts {
    h.window.update(cx, |wb, _, _| wb.problem_counts()).unwrap()
}

pub fn active_id(h: &Harness, cx: &mut TestAppContext) -> u64 {
    h.window
        .update(cx, |wb, _, _| wb.active_document().unwrap().id)
        .unwrap()
}

/// Wait for the active editor's server to initialize.
pub fn ready(h: &Harness, cx: &mut TestAppContext) {
    until(cx, "the server to initialize", |cx| {
        h.window
            .update(cx, |wb, _, _| {
                wb.active_document()
                    .is_some_and(|d| wb.server_for(d.id).is_some())
            })
            .unwrap()
    });
}

/// Replace the active editor's text through its view (as typing would).
pub fn set_text(h: &Harness, cx: &mut TestAppContext, text: &str) {
    let text = text.to_string();
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    let len = ed.rope().len_bytes();
                    ed.apply_edits(&[nv_text::TextEdit {
                        range: 0..len,
                        new_text: text,
                    }])
                    .unwrap()
                })
            });
        })
        .unwrap();
}

pub fn server_log(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    let id = active_id(h, cx);
    h.window
        .update(cx, |wb, _, _| {
            wb.server_for(id)
                .map(|s| s.server.log())
                .unwrap_or_default()
        })
        .unwrap()
}

pub enum DocumentText {}
impl Request for DocumentText {
    type Params = serde_json::Value;
    type Result = Option<String>;
    const METHOD: &'static str = "fake/documentText";
}

/// The active editor's server's copy of `path`.
pub fn server_text(h: &Harness, cx: &mut TestAppContext, path: &Path) -> Option<String> {
    let id = active_id(h, cx);
    let uri = nv_lsp::path_to_uri(path).as_str().to_string();
    let request = h
        .window
        .update(cx, |wb, _, _| {
            wb.server_for(id).map(|s| {
                s.server
                    .request::<DocumentText>(serde_json::json!({ "uri": uri }))
            })
        })
        .unwrap()?;
    futures::executor::block_on(request).ok().flatten()
}

pub enum OpenDocuments {}
impl Request for OpenDocuments {
    type Params = serde_json::Value;
    type Result = Vec<String>;
    const METHOD: &'static str = "fake/openDocuments";
}

/// The URIs the active editor's server has open, asked of it: its answer comes after every
/// notification the client sent before (one pipe, in order), so a late `didOpen` is in it.
/// Bounded: the request fails after ten seconds.
pub fn server_open_documents(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    let id = active_id(h, cx);
    let request = h
        .window
        .update(cx, |wb, _, _| {
            wb.server_for(id).map(|s| {
                s.server
                    .request_within::<OpenDocuments>(serde_json::json!({}), Duration::from_secs(10))
            })
        })
        .unwrap()
        .expect("the active document has a server");
    let mut open = futures::executor::block_on(request).expect("the server answers");
    open.sort();
    open
}

/// The active editor's text with its selection marked (`nv_editor::testing::marked`).
pub fn marked(h: &Harness, cx: &mut TestAppContext) -> String {
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view()
                .map(|v| nv_editor::testing::marked(v.read(cx).editor()))
                .unwrap_or_default()
        })
        .unwrap()
}

/// Apply `edit` as the servers' requests do, and wait for the outcome.
pub fn apply_edit(
    h: &Harness,
    cx: &mut TestAppContext,
    edit: &nv_lsp::lsp::WorkspaceEdit,
) -> Result<(), String> {
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    h.window
        .update(cx, |wb, window, cx| {
            wb.apply_workspace_edit(
                edit,
                Box::new(move |_, result, _, _| *out.borrow_mut() = Some(result)),
                window,
                cx,
            )
        })
        .unwrap();
    until(cx, "the workspace edit to finish", |_| {
        slot.borrow().is_some()
    });
    slot.borrow_mut().take().unwrap()
}

/// The active document's server runs `command` (the fake registers or unregisters).
pub fn server_runs(h: &Harness, cx: &mut TestAppContext, command: &str, args: serde_json::Value) {
    let request = h
        .window
        .update(cx, |wb, _, _| {
            let id = wb.active_document().unwrap().id;
            wb.server_for(id)
                .unwrap()
                .server
                .request::<ExecuteCommand>(ExecuteCommandParams {
                    command: command.into(),
                    arguments: args.as_array().cloned().unwrap_or_default(),
                    work_done_progress_params: Default::default(),
                })
        })
        .unwrap();
    futures::executor::block_on(request).expect("the fake runs it");
}
