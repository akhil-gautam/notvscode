//! MCP servers passed from `Documents::mcp_servers` into starting sessions (T18).
mod support;

use gpui::{App, TestAppContext, Window};
use nv_agent_host::mcp::{McpDef, McpLoad};
use nv_agent_panel::{AgentPanelEvent, Documents};
use nv_fake_agent::{Recorder, Script};
use nv_text::TextEdit;
use serde_json::json;
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};
use support::*;

#[derive(Default)]
struct McpDocs {
    load: RefCell<McpLoad>,
    calls: RefCell<usize>,
}

impl Documents for McpDocs {
    fn open_text(&self, _: &Path, _: &App) -> Option<String> {
        None
    }
    fn edit_open(&self, path: &Path, _: &[TextEdit], _: &mut App) -> Result<(), String> {
        Err(format!("{} is not open", path.display()))
    }
    fn reload(&self, _: &[PathBuf], _: &mut App) {}
    fn open(&self, _: &Path, _: Option<u32>, _: &mut Window, _: &mut App) {}
    fn mcp_servers(&self, _: &App) -> McpLoad {
        *self.calls.borrow_mut() += 1;
        self.load.borrow().clone()
    }
}

#[gpui::test]
fn session_start_asks_documents_for_servers_and_surfaces_notices(cx: &mut TestAppContext) {
    let rec = Recorder::default();
    let mut script: Script = serde_json::from_value(json!({
        "turns": [{"steps": [{"do": "text", "text": "hi"}]}]
    }))
    .unwrap();
    script.record = Some(rec.clone());

    let docs = Rc::new(McpDocs::default());
    *docs.load.borrow_mut() = McpLoad {
        servers: vec![McpDef::Stdio {
            name: "fs".into(),
            command: "npx".into(),
            args: vec!["-y".into(), "x".into()],
            env: vec![],
        }],
        notices: vec!["Skipped MCP server \"ws\": the \"ws\" transport is not supported".into()],
        trust_required: false,
    };

    let mut h = setup_docs(
        cx,
        script,
        Some(agents()),
        None,
        |d| d.to_path_buf(),
        docs.clone(),
    );
    h.type_text("hello");
    h.keys("enter");
    h.until("reply", |p, _| !p.is_busy() && said(p) == "hi");

    assert_eq!(*docs.calls.borrow(), 1);
    let new_reqs = rec.get().new_sessions;
    assert_eq!(new_reqs.len(), 1);
    assert_eq!(new_reqs[0]["mcpServers"][0]["name"], json!("fs"));

    let notices = h.read(|p, _| {
        p.notices()
            .iter()
            .map(|n| n.text.clone())
            .collect::<Vec<_>>()
    });
    assert!(
        notices.iter().any(|t| t.contains("Skipped MCP server")),
        "notices: {notices:?}"
    );
}

#[gpui::test]
fn mcp_trust_required_emits_event(cx: &mut TestAppContext) {
    let script: Script = serde_json::from_value(json!({
        "turns": [{"steps": [{"do": "text", "text": "ok"}]}]
    }))
    .unwrap();
    let docs = Rc::new(McpDocs::default());
    *docs.load.borrow_mut() = McpLoad {
        servers: vec![],
        notices: vec!["Workspace MCP servers were not started.".into()],
        trust_required: true,
    };

    let mut h = setup_docs(cx, script, Some(agents()), None, |d| d.to_path_buf(), docs);
    let saw_mcp_trust = Rc::new(RefCell::new(false));
    let flag = saw_mcp_trust.clone();
    let panel = h.panel.clone();
    let _sub = h.cx.update(|_, cx| {
        cx.subscribe(&panel, move |_, event, _| {
            if matches!(event, AgentPanelEvent::McpTrustRequired) {
                *flag.borrow_mut() = true;
            }
        })
    });

    h.type_text("go");
    h.keys("enter");
    h.until("reply", |p, _| !p.is_busy() && said(p) == "ok");
    assert!(
        *saw_mcp_trust.borrow(),
        "expected AgentPanelEvent::McpTrustRequired"
    );
}
