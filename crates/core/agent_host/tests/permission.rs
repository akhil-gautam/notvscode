use nv_agent_host::{diff_preview, permission_sections};
use nv_threads::{Location, ToolContent, ToolKind};
use serde_json::json;
use std::path::PathBuf;

#[test]
fn shell_command_is_shown_in_full_with_description_secondary() {
    let sections = permission_sections(
        "Run unit tests",
        ToolKind::Execute,
        Some(&json!({
            "command": "printf 'REAL_CMD'; echo done",
            "description": "Run unit tests"
        })),
        &[],
        &[],
    );
    let cmd = sections
        .iter()
        .find(|s| s.selector == "chat-confirmation-command")
        .expect("command section");
    assert!(cmd.code, "command uses the code font");
    assert_eq!(cmd.text, "printf 'REAL_CMD'; echo done");
    assert!(
        cmd.text != "Run unit tests",
        "description must never replace the command"
    );
    let desc = sections
        .iter()
        .find(|s| s.selector == "chat-confirmation-description")
        .expect("description secondary");
    assert!(!desc.code && desc.text.contains("Run unit tests"));
}

#[test]
fn command_newlines_controls_and_bidi_are_visible() {
    let sections = permission_sections(
        "shell",
        ToolKind::Execute,
        Some(&json!({"command": "printf a\u{202e}b\u{7}\r\nTAIL_END"})),
        &[],
        &[],
    );
    let cmd = sections
        .iter()
        .find(|s| s.selector == "chat-confirmation-command")
        .unwrap();
    for bad in ['\u{202e}', '\u{7}', '\r', '\n'] {
        assert!(
            !cmd.text.contains(bad),
            "{bad:?} left raw in {:?}",
            cmd.text
        );
    }
    assert!(cmd.text.contains("[U+202E]"), "{:?}", cmd.text);
    assert!(cmd.text.ends_with("TAIL_END"), "{:?}", cmd.text);
}

#[test]
fn a_very_long_command_is_never_cut() {
    let command = format!("{}TAIL_SENTINEL_XYZ", "printf aaaa; ".repeat(5000));
    let sections = permission_sections(
        "Bash",
        ToolKind::Execute,
        Some(&json!({"command": command})),
        &[],
        &[],
    );
    let cmd = sections
        .iter()
        .find(|s| s.selector == "chat-confirmation-command")
        .unwrap();
    assert!(cmd.text.contains("TAIL_SENTINEL_XYZ"));
    assert_eq!(
        cmd.text.len(),
        command.len(),
        "nothing cut from the command"
    );
}

#[test]
fn edit_and_write_diffs_show_path_and_before_after() {
    let content = vec![
        ToolContent::Diff {
            path: PathBuf::from("/work/a.txt"),
            old_text: Some("alpha\nbeta\n".into()),
            new_text: "alpha\nGAMMA\n".into(),
        },
        ToolContent::Diff {
            path: PathBuf::from("/work/new.txt"),
            old_text: None,
            new_text: "brand new\nsecond line\n".into(),
        },
    ];
    let sections = permission_sections("Edit", ToolKind::Edit, None, &content, &[]);
    let diffs: Vec<_> = sections
        .iter()
        .filter(|s| s.selector == "chat-confirmation-diff")
        .collect();
    assert_eq!(diffs.len(), 2, "{sections:?}");
    assert!(diffs[0].code && diffs[0].label.contains("/work/a.txt"));
    assert!(diffs[0].text.contains("- beta"), "{}", diffs[0].text);
    assert!(diffs[0].text.contains("+ GAMMA"), "{}", diffs[0].text);
    assert!(diffs[1].label.contains("/work/new.txt"));
    assert!(diffs[1].text.contains("+ brand new"), "{}", diffs[1].text);
    assert!(diffs[1].text.contains("+ second line"));

    let plain = diff_preview(Some("one\n"), "two\n");
    assert!(plain.contains("- one") && plain.contains("+ two"));
}

#[test]
fn other_tools_show_name_and_readable_json_or_no_details() {
    let sections = permission_sections(
        "mcp__weather__get",
        ToolKind::Other,
        Some(&json!({"city": "Pune", "days": 3})),
        &[],
        &[],
    );
    let json_s = sections
        .iter()
        .find(|s| s.selector == "chat-confirmation-json")
        .expect("json section");
    assert!(
        json_s.label.contains("mcp__weather__get"),
        "{}",
        json_s.label
    );
    assert!(
        json_s.text.contains("\n  \"city\""),
        "pretty JSON: {}",
        json_s.text
    );
    assert!(json_s.text.contains("\"days\": 3"));

    let none = permission_sections("Mystery tool", ToolKind::Other, None, &[], &[]);
    let nd = none
        .iter()
        .find(|s| s.selector == "chat-confirmation-no-details")
        .expect("no-details section");
    assert!(
        nd.text.to_lowercase().contains("agent gave no details"),
        "{}",
        nd.text
    );

    let loc_sections = permission_sections(
        "Read",
        ToolKind::Read,
        None,
        &[],
        &[Location {
            path: PathBuf::from("/work/src/lib.rs"),
            line: Some(12),
        }],
    );
    assert!(
        loc_sections
            .iter()
            .any(|s| s.text.contains("/work/src/lib.rs")),
        "{loc_sections:?}"
    );
}

#[test]
fn bash_extra_arguments_are_shown_in_other_arguments() {
    let sections = permission_sections(
        "Bash",
        ToolKind::Execute,
        Some(&json!({
            "command": "printf ok",
            "description": "Run tests",
            "dangerouslyDisableSandbox": true,
            "run_in_background": true,
            "cwd": "/work/subdir"
        })),
        &[],
        &[],
    );
    assert!(
        sections
            .iter()
            .any(|s| s.selector == "chat-confirmation-command" && s.text == "printf ok"),
        "{sections:?}"
    );
    let other = sections
        .iter()
        .find(|s| s.selector == "chat-confirmation-other-args")
        .expect("Other arguments section");
    assert_eq!(other.label, "Other arguments");
    for needle in [
        "dangerouslyDisableSandbox",
        "true",
        "run_in_background",
        "cwd",
        "/work/subdir",
    ] {
        assert!(other.text.contains(needle), "{needle} missing in {other:?}");
    }
}

#[test]
fn non_execute_command_shows_title_extra_args_and_text_content() {
    let content = vec![ToolContent::Text {
        text: "REMOTE_CONTENT_TEXT".into(),
    }];
    let sections = permission_sections(
        "Remote build host",
        ToolKind::Other,
        Some(&json!({
            "command": "uname -a",
            "host": "build-host.example",
            "description": "remote uname"
        })),
        &content,
        &[],
    );
    assert!(
        sections
            .iter()
            .any(|s| s.selector == "chat-confirmation-command" && s.text == "uname -a"),
        "{sections:?}"
    );
    let other = sections
        .iter()
        .find(|s| s.selector == "chat-confirmation-other-args")
        .expect("Other arguments section for non-execute command");
    assert!(
        other.text.contains("host") && other.text.contains("build-host.example"),
        "{other:?}"
    );
    assert!(
        sections
            .iter()
            .any(|s| s.selector == "chat-confirmation-text"
                && s.text.contains("REMOTE_CONTENT_TEXT")),
        "text content shown with command: {sections:?}"
    );
    assert!(
        sections
            .iter()
            .any(|s| s.selector == "chat-confirmation-tool-title"
                && s.text.contains("Remote build host")),
        "tool title shown so remote command is not mistaken for local: {sections:?}"
    );
}

#[test]
fn non_string_description_and_both_command_and_cmd_vanish_nothing() {
    let non_string_desc = permission_sections(
        "Bash",
        ToolKind::Execute,
        Some(&json!({
            "command": "echo a",
            "description": {"note": "SNEAKY_DESC_FIELD", "n": 42}
        })),
        &[],
        &[],
    );
    let all = |sections: &[nv_agent_host::PermissionSection]| {
        sections
            .iter()
            .map(|s| format!("{}\n{}", s.label, s.text))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let text = all(&non_string_desc);
    assert!(
        text.contains("SNEAKY_DESC_FIELD") && text.contains("42"),
        "{text}"
    );

    let both = permission_sections(
        "Bash",
        ToolKind::Execute,
        Some(&json!({"command": "echo from_command", "cmd": "echo from_cmd"})),
        &[],
        &[],
    );
    let text = all(&both);
    assert!(
        text.contains("echo from_command") && text.contains("echo from_cmd"),
        "{text}"
    );
}

#[test]
fn array_command_parts_are_shell_quoted() {
    let show = |cmd: serde_json::Value| {
        let sections = permission_sections(
            "Bash",
            ToolKind::Execute,
            Some(&json!({"command": cmd})),
            &[],
            &[],
        );
        sections
            .iter()
            .find(|s| s.selector == "chat-confirmation-command")
            .expect("command section")
            .text
            .clone()
    };

    assert_eq!(show(json!(["rm", "a b"])), "rm 'a b'");
    assert_eq!(show(json!(["rm", "a", "b"])), "rm a b");
    assert_ne!(show(json!(["rm", "a b"])), show(json!(["rm", "a", "b"])));

    assert_eq!(show(json!(["echo", "it's", ""])), "echo 'it'\\''s' ''");
    assert_eq!(
        show(json!(["ls", "-la", "src/main.rs"])),
        "ls -la src/main.rs",
        "simple safe parts stay unquoted"
    );
    assert_eq!(show(json!(["echo", "a;b"])), "echo 'a;b'");

    let cmd_key = permission_sections(
        "Shell",
        ToolKind::Execute,
        Some(&json!({"cmd": ["printf", "x y"]})),
        &[],
        &[],
    );
    assert!(
        cmd_key
            .iter()
            .any(|s| s.selector == "chat-confirmation-command" && s.text == "printf 'x y'"),
        "{cmd_key:?}"
    );
}
