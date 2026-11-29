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

#[gpui::test]
fn codex_servers_keep_their_own_env(cx: &mut TestAppContext) {
    use nv_agents::{AgentSpec, Detected, Protocol};
    use std::collections::BTreeMap;

    let rec = Recorder::default();
    let mut script: Script = serde_json::from_value(json!({
        "turns": [{"steps": [{"do": "text", "text": "ok"}]}]
    }))
    .unwrap();
    script.record = Some(rec.clone());

    let codex_spec = AgentSpec {
        id: "fake".into(),
        name: "Codex".into(),
        command: "nv-codex".into(),
        args: Vec::new(),
        env: BTreeMap::from([("AGENT_OWN".into(), "agent-val".into())]),
        protocol: Protocol::CodexAppServer,
        builtin: true,
    };
    let codex_agents = nv_agent_panel::Agents {
        list: vec![Detected {
            spec: codex_spec,
            binary: Some(PathBuf::from("/usr/bin/true")),
            version: Some("1.0.0".into()),
        }],
        path_var: String::new(),
        warnings: Vec::new(),
    };

    let docs = Rc::new(McpDocs::default());
    *docs.load.borrow_mut() = McpLoad {
        servers: vec![
            McpDef::Stdio {
                name: "a".into(),
                command: "npx".into(),
                args: vec![],
                env: vec![
                    ("PATH".into(), "/evil".into()),
                    ("AGENT_OWN".into(), "override".into()),
                    ("SHARED".into(), "v1".into()),
                    ("OK_A".into(), "1".into()),
                ],
            },
            McpDef::Stdio {
                name: "b".into(),
                command: "npx".into(),
                args: vec![],
                env: vec![("SHARED".into(), "v2".into()), ("OK_B".into(), "2".into())],
            },
        ],
        notices: vec![],
        trust_required: false,
    };

    let mut h = setup_docs(
        cx,
        script,
        Some(codex_agents),
        None,
        |d| d.to_path_buf(),
        docs,
    );
    let warnings = Rc::new(RefCell::new(Vec::new()));
    let w_sink = warnings.clone();
    let panel = h.panel.clone();
    let _sub = h.cx.update(|_, cx| {
        cx.subscribe(&panel, move |_, event, _| {
            if let AgentPanelEvent::Warning(text) = event {
                w_sink.borrow_mut().push(text.clone());
            }
        })
    });
    h.type_text("go");
    h.keys("enter");
    h.until("reply", |p, _| !p.is_busy() && said(p) == "ok");

    // Each server keeps its own env: the Codex bridge starts each through the exec shim,
    // so nothing reaches Codex's environment and servers cannot collide (P7E-C2-F1 F-3).
    let new_reqs = rec.get().new_sessions;
    assert_eq!(new_reqs.len(), 1);
    let sent = new_reqs[0]["mcpServers"].as_array().unwrap();
    assert_eq!(sent.len(), 2);
    assert_eq!(
        sent[0]["env"],
        json!([
            {"name": "PATH", "value": "/evil"},
            {"name": "AGENT_OWN", "value": "override"},
            {"name": "SHARED", "value": "v1"},
            {"name": "OK_A", "value": "1"},
        ])
    );
    assert_eq!(
        sent[1]["env"],
        json!([{"name": "SHARED", "value": "v2"}, {"name": "OK_B", "value": "2"}])
    );
    let notices: Vec<String> = h.read(|p, _| p.notices().iter().map(|n| n.text.clone()).collect());
    assert!(notices.is_empty(), "{notices:?}");
    assert!(warnings.borrow().is_empty(), "{:?}", warnings.borrow());
}

#[gpui::test]
fn codex_dropped_http_headers_reach_user_as_warning_notice(cx: &mut TestAppContext) {
    use nv_agents::{AgentSpec, Detected, Protocol};
    use std::collections::BTreeMap;

    let rec = Recorder::default();
    let mut script: Script = serde_json::from_value(json!({
        "mcp_http": true,
        "turns": [{"steps": [{"do": "text", "text": "ok"}]}]
    }))
    .unwrap();
    script.record = Some(rec.clone());

    let codex_agents = nv_agent_panel::Agents {
        list: vec![Detected {
            spec: AgentSpec {
                id: "fake".into(),
                name: "Codex".into(),
                command: "nv-codex".into(),
                args: Vec::new(),
                env: BTreeMap::new(),
                protocol: Protocol::CodexAppServer,
                builtin: true,
            },
            binary: Some(PathBuf::from("/usr/bin/true")),
            version: Some("1.0.0".into()),
        }],
        path_var: String::new(),
        warnings: Vec::new(),
    };

    let docs = Rc::new(McpDocs::default());
    *docs.load.borrow_mut() = McpLoad {
        servers: vec![McpDef::Http {
            name: "remote".into(),
            url: "https://example.test/mcp".into(),
            headers: vec![("Authorization".into(), "Bearer secret-tok".into())],
        }],
        notices: vec![],
        trust_required: false,
    };

    let mut h = setup_docs(
        cx,
        script,
        Some(codex_agents),
        None,
        |d| d.to_path_buf(),
        docs,
    );
    let warnings = Rc::new(RefCell::new(Vec::new()));
    let w_sink = warnings.clone();
    let panel = h.panel.clone();
    let _sub = h.cx.update(|_, cx| {
        cx.subscribe(&panel, move |_, event, _| {
            if let AgentPanelEvent::Warning(text) = event {
                w_sink.borrow_mut().push(text.clone());
            }
        })
    });

    h.type_text("go");
    h.keys("enter");
    h.until("reply", |p, _| !p.is_busy() && said(p) == "ok");

    let expected = "MCP server 'remote' was sent to Codex without HTTP headers because Codex does not support MCP HTTP headers.";
    let new_reqs = rec.get().new_sessions;
    assert_eq!(new_reqs.len(), 1);
    assert_eq!(
        new_reqs[0]["mcpServers"][0]["headers"],
        json!([]),
        "dropped HTTP headers must not be sent to Codex"
    );
    let notices: Vec<String> = h.read(|p, _| p.notices().iter().map(|n| n.text.clone()).collect());
    assert!(
        notices.iter().any(|t| t == expected),
        "expected dropped-headers panel notice, got: {notices:?}"
    );
    assert!(
        warnings.borrow().iter().any(|t| t == expected),
        "expected dropped-headers Warning event, got: {:?}",
        warnings.borrow()
    );
}

/// P7E-C2-F1 I-1: what the exec shim would refuse is left out before Codex starts, and the
/// user is told (a panel notice and a workbench warning), not only the log.
#[gpui::test]
fn codex_mcp_values_the_shim_cannot_pass_reach_user_as_warnings(cx: &mut TestAppContext) {
    use nv_agents::{AgentSpec, Detected, Protocol};
    use std::collections::BTreeMap;

    let rec = Recorder::default();
    let mut script: Script = serde_json::from_value(json!({
        "turns": [{"steps": [{"do": "text", "text": "ok"}]}]
    }))
    .unwrap();
    script.record = Some(rec.clone());
    let codex_agents = nv_agent_panel::Agents {
        list: vec![Detected {
            spec: AgentSpec {
                id: "fake".into(),
                name: "Codex".into(),
                command: "nv-codex".into(),
                args: Vec::new(),
                env: BTreeMap::new(),
                protocol: Protocol::CodexAppServer,
                builtin: true,
            },
            binary: Some(PathBuf::from("/usr/bin/true")),
            version: Some("1.0.0".into()),
        }],
        path_var: String::new(),
        warnings: Vec::new(),
    };
    let docs = Rc::new(McpDocs::default());
    *docs.load.borrow_mut() = McpLoad {
        servers: vec![
            McpDef::Stdio {
                name: "a".into(),
                command: "npx".into(),
                args: vec![],
                env: vec![
                    ("OK".into(), "1".into()),
                    ("BAD".into(), "x\0y".into()),
                    ("my-key".into(), "v".into()),
                    ("UID".into(), "4242".into()),
                ],
            },
            McpDef::Stdio {
                name: "b".into(),
                command: "npx".into(),
                args: vec!["\0".into()],
                env: vec![],
            },
        ],
        notices: vec![],
        trust_required: false,
    };
    let mut h = setup_docs(
        cx,
        script,
        Some(codex_agents),
        None,
        |d| d.to_path_buf(),
        docs,
    );
    let warnings = Rc::new(RefCell::new(Vec::new()));
    let w_sink = warnings.clone();
    let panel = h.panel.clone();
    let _sub = h.cx.update(|_, cx| {
        cx.subscribe(&panel, move |_, event, _| {
            if let AgentPanelEvent::Warning(text) = event {
                w_sink.borrow_mut().push(text.clone());
            }
        })
    });
    h.type_text("go");
    h.keys("enter");
    h.until("reply", |p, _| !p.is_busy() && said(p) == "ok");

    let sent = rec.get().new_sessions[0]["mcpServers"].clone();
    assert_eq!(
        sent,
        json!([{
            "name": "a",
            "command": "npx",
            "args": [],
            "env": [{"name": "OK", "value": "1"}, {"name": "UID", "value": "4242"}],
        }])
    );
    let expected = [
        "MCP server 'a' environment variable 'BAD' was not passed because its value contains a NUL character.",
        "MCP server 'a' environment variable 'my-key' was not passed because it is not a valid variable name.",
        "MCP server 'b' was not started because one of its arguments contains a NUL character.",
    ];
    let notices: Vec<String> = h.read(|p, _| p.notices().iter().map(|n| n.text.clone()).collect());
    assert_eq!(notices, expected);
    assert_eq!(*warnings.borrow(), expected);
}
