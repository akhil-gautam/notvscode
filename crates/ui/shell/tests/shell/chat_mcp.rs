//! Shell MCP integration (pre-audit T17-04, T18-03, T18-07):
//! - Uses `McpUserConfigGlobal` so tests never read `~/Library` or race on the shared test HOME.
//! - Uses real Workspace Trust (`Workbench::is_workspace_trusted`).
//! - Untrusted workspace drops workspace servers, flags `trust_required`, and `ensure_mcp_trust`
//!   asks with VS Code 1.143.0 nls 21947 (1.141.0 nls 20398).
use crate::support;

use gpui::TestAppContext;
use nv_agent_host::mcp::{MCP_WORKSPACE_TRUST_MESSAGE, McpDef};
use nv_agent_panel::Documents;
use nv_shell::chat::{McpUserConfigGlobal, WorkbenchDocuments};
use serde_json::json;
use std::{cell::RefCell, fs, rc::Rc};

#[gpui::test]
fn untrusted_workspace_drops_workspace_servers_and_asks_with_bundle_trust_message(
    cx: &mut TestAppContext,
) {
    let h = support::setup_chat(cx, |_| support::steps(json!([])));
    let user_dir = tempfile::tempdir().unwrap();
    let user_mcp = user_dir.path().join("mcp.json");
    fs::write(&user_mcp, r#"{"servers":{"u":{"command":"u-cmd"}}}"#).unwrap();
    cx.update(|cx| cx.set_global(McpUserConfigGlobal(Some(user_mcp))));

    let ws_mcp = h.dir.join(".vscode").join("mcp.json");
    fs::create_dir_all(ws_mcp.parent().unwrap()).unwrap();
    fs::write(&ws_mcp, r#"{"servers":{"w":{"command":"w-cmd"}}}"#).unwrap();

    // Open the folder and set workspace trust to false (untrusted).
    let folder = h.dir.clone();
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_folder(folder, window, cx);
            wb.set_workspace_trust(false, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(
        !h.window
            .update(cx, |wb, _, _| wb.is_workspace_trusted())
            .unwrap()
    );

    let weak = h
        .window
        .update(cx, |_, _, cx| cx.entity().downgrade())
        .unwrap();
    let docs = WorkbenchDocuments(weak);
    let untrusted = cx.update(|cx| docs.mcp_servers(cx));
    assert_eq!(untrusted.servers.len(), 1);
    assert_eq!(untrusted.servers[0].name(), "u");
    assert!(untrusted.trust_required);
    assert!(
        untrusted.notices.iter().any(|n| n.contains("not trusted")),
        "notices: {:?}",
        untrusted.notices
    );

    // Asking for MCP trust presents VS Code 1.143.0 nls 21947 (1.141.0 nls 20398).
    let slot: Rc<RefCell<Option<bool>>> = Rc::default();
    let out = slot.clone();
    let task = h
        .window
        .update(cx, |wb, window, cx| wb.ensure_mcp_trust(window, cx))
        .unwrap();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();

    let details = h
        .window
        .update(cx, |wb, _, cx| {
            wb.dialog_details(cx).expect("trust dialog open")
        })
        .unwrap();
    assert!(
        details
            .iter()
            .any(|d| d.contains(MCP_WORKSPACE_TRUST_MESSAGE)),
        "dialog details did not contain nls 21947: {details:?}"
    );

    // Confirming button 0 ("Trust Folder & Continue") grants trust -> workspace server loads.
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(*slot.borrow(), Some(true));
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.is_workspace_trusted())
            .unwrap()
    );

    let trusted = cx.update(|cx| docs.mcp_servers(cx));
    assert!(!trusted.trust_required);
    assert!(trusted.notices.is_empty());
    let names: Vec<&str> = trusted.servers.iter().map(McpDef::name).collect();
    assert_eq!(names, vec!["u", "w"]);
}

#[gpui::test]
fn user_servers_always_load_with_injected_path_and_workspace_overrides(cx: &mut TestAppContext) {
    let h = support::setup_chat(cx, |_| support::steps(json!([])));
    let user_dir = tempfile::tempdir().unwrap();
    let user_mcp = user_dir.path().join("mcp.json");
    fs::write(
        &user_mcp,
        r#"{"servers":{"shared":{"command":"user-cmd"},"u":{"command":"u-cmd"}}}"#,
    )
    .unwrap();
    cx.update(|cx| cx.set_global(McpUserConfigGlobal(Some(user_mcp))));

    let ws_mcp = h.dir.join(".vscode").join("mcp.json");
    fs::create_dir_all(ws_mcp.parent().unwrap()).unwrap();
    fs::write(&ws_mcp, r#"{"servers":{"shared":{"command":"ws-cmd"}}}"#).unwrap();

    let folder = h.dir.clone();
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_folder(folder, window, cx);
            wb.set_workspace_trust(true, window, cx);
        })
        .unwrap();
    cx.run_until_parked();

    let weak = h
        .window
        .update(cx, |_, _, cx| cx.entity().downgrade())
        .unwrap();
    let docs = WorkbenchDocuments(weak);
    let loaded = cx.update(|cx| docs.mcp_servers(cx));
    assert!(!loaded.trust_required);
    assert!(loaded.notices.is_empty());
    assert_eq!(
        loaded.servers,
        vec![
            McpDef::Stdio {
                name: "shared".into(),
                command: "ws-cmd".into(),
                args: vec![],
                env: vec![],
            },
            McpDef::Stdio {
                name: "u".into(),
                command: "u-cmd".into(),
                args: vec![],
                env: vec![],
            },
        ]
    );
}

#[gpui::test]
fn codex_dropped_http_headers_show_visible_workbench_notification(cx: &mut TestAppContext) {
    use nv_agents::{AgentSpec, Detected, Protocol};
    use nv_workspace::notifications::Severity;
    use std::collections::BTreeMap;

    let h = support::setup_chat(cx, |_| {
        serde_json::from_value(json!({
            "mcp_http": true,
            "turns": [{"steps": [{"do": "text", "text": "ok"}]}]
        }))
        .unwrap()
    });
    let user_dir = tempfile::tempdir().unwrap();
    let user_mcp = user_dir.path().join("mcp.json");
    fs::write(
        &user_mcp,
        r#"{"servers":{"remote":{"type":"http","url":"https://example.test/mcp","headers":{"Authorization":"Bearer tok"}}}}"#,
    )
    .unwrap();
    cx.update(|cx| cx.set_global(McpUserConfigGlobal(Some(user_mcp))));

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
            binary: Some(std::path::PathBuf::from("/usr/bin/true")),
            version: Some("1.0.0".into()),
        }],
        path_var: String::new(),
        warnings: Vec::new(),
    };
    h.panel(cx)
        .update(cx, |p, cx| p.set_agents(codex_agents, cx));
    cx.run_until_parked();

    cx.simulate_keystrokes(h.any, "ctrl-cmd-i");
    cx.simulate_input(h.any, "hi");
    cx.simulate_keystrokes(h.any, "enter");
    h.until(cx, "codex turn finishes", |p, _| !p.is_busy());
    cx.run_until_parked();

    let expected = "MCP server 'remote' was sent to Codex without HTTP headers because Codex does not support MCP HTTP headers.";
    assert!(
        h.bounds(cx, "notification-toast-0").is_some(),
        "dropped Codex HTTP headers must show a visible notification toast"
    );
    let shown: Vec<(Severity, String)> = h
        .window
        .update(cx, |wb, _, _| {
            wb.notifications()
                .items()
                .iter()
                .map(|n| (n.severity(), n.text().to_string()))
                .collect()
        })
        .unwrap();
    assert!(
        shown
            .iter()
            .any(|(sev, text)| *sev == Severity::Warning && text == expected),
        "expected visible warning notification, got: {shown:?}"
    );
}
