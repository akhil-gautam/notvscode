//! What a tool confirmation shows about the call the user is approving, built from the tool
//! call's own data (`raw_input`, `content`, `locations`) rather than its title alone.
use nv_display::visible_controls;
use nv_threads::{Location, ToolContent, ToolKind};
use serde_json::Value;

/// One block of a confirmation card: an optional caption above its text, and whether the
/// text is drawn in the code font.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionSection {
    pub label: String,
    pub text: String,
    pub code: bool,
    /// A stable `debug_selector` for the text's container.
    pub selector: &'static str,
}

/// Readable diff text for `old_text` -> `new_text` (removed lines with `-`, added with `+`).
/// Each line is escaped with [`visible_controls`] so line endings or bidi controls inside a
/// diff line cannot hide or spoof neighbouring lines.
pub fn diff_preview(old_text: Option<&str>, new_text: &str) -> String {
    let old = old_text.unwrap_or("");
    let hunks = nv_review::hunks(old, new_text);
    let mut out = String::new();
    if hunks.is_empty() {
        if old == new_text {
            if new_text.is_empty() {
                out.push_str("(empty file)");
            } else {
                for line in new_text.lines() {
                    if !out.is_empty() {
                        out.push('\n');
                    }
                    out.push_str("  ");
                    out.push_str(&visible_controls(line, false));
                }
            }
        }
        return out;
    }
    for (i, h) in hunks.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&format!(
            "@@ hunk {} (old lines {}–{}, new lines {}–{}) @@\n",
            i + 1,
            h.old_lines.start + 1,
            h.old_lines.end,
            h.new_lines.start + 1,
            h.new_lines.end
        ));
        let mut lines = h
            .removed(old)
            .lines()
            .map(|l| ('-', l))
            .chain(h.added(new_text).lines().map(|l| ('+', l)))
            .peekable();
        while let Some((sign, line)) = lines.next() {
            out.push(sign);
            out.push(' ');
            out.push_str(&visible_controls(line, false));
            if lines.peek().is_some() {
                out.push('\n');
            }
        }
    }
    out
}

/// One argument as a POSIX shell word: left bare when every character is safe, else in
/// single quotes with `'` escaped as `'\''`, so `["rm", "a b"]` and `["rm", "a", "b"]` differ.
fn shell_quote_part(part: &str) -> String {
    if part.is_empty() {
        return "''".into();
    }
    if part.chars().all(|c| {
        c.is_ascii_alphanumeric()
            || matches!(c, '_' | '@' | '%' | '+' | '=' | ':' | ',' | '.' | '/' | '-')
    }) {
        return part.to_string();
    }
    let mut out = String::with_capacity(part.len() + 2);
    out.push('\'');
    for ch in part.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

/// `(command, key_it_came_from)`; `None` key means `raw_input` itself was the string.
fn shell_command(
    kind: ToolKind,
    raw_input: Option<&Value>,
) -> Option<(String, Option<&'static str>)> {
    let from_key = |key: &'static str| {
        let v = raw_input?.get(key)?;
        if let Some(s) = v.as_str() {
            return (!s.is_empty()).then(|| (s.to_string(), Some(key)));
        }
        v.as_array().and_then(|arr| {
            let parts: Vec<&str> = arr.iter().filter_map(Value::as_str).collect();
            (parts.len() == arr.len() && !parts.is_empty()).then(|| {
                let quoted: Vec<String> = parts.into_iter().map(shell_quote_part).collect();
                (quoted.join(" "), Some(key))
            })
        })
    };
    from_key("command").or_else(|| from_key("cmd")).or_else(|| {
        (kind == ToolKind::Execute)
            .then(|| raw_input.and_then(Value::as_str))
            .flatten()
            .filter(|s| !s.is_empty())
            .map(|s| (s.to_string(), None))
    })
}

/// The sections of a confirmation for a tool call, all control and bidirectional characters
/// made visible, and with no text cut away.
pub fn permission_sections(
    title: &str,
    kind: ToolKind,
    raw_input: Option<&Value>,
    content: &[ToolContent],
    locations: &[Location],
) -> Vec<PermissionSection> {
    let mut sections = Vec::new();
    let command = shell_command(kind, raw_input);
    let command_key = command.as_ref().and_then(|(_, k)| *k);
    let description = raw_input
        .and_then(|v| v.get("description"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());

    if let Some((cmd, _)) = &command {
        sections.push(PermissionSection {
            label: "Command to run".into(),
            text: visible_controls(cmd, false),
            code: true,
            selector: "chat-confirmation-command",
        });
        if let Some(desc) = description {
            sections.push(PermissionSection {
                label: "Agent description".into(),
                text: visible_controls(desc, false),
                code: false,
                selector: "chat-confirmation-description",
            });
        }
    }

    for c in content {
        if let ToolContent::Diff {
            path,
            old_text,
            new_text,
        } = c
        {
            sections.push(PermissionSection {
                label: format!(
                    "Diff: {}",
                    visible_controls(&path.display().to_string(), false)
                ),
                text: diff_preview(old_text.as_deref(), new_text),
                code: true,
                selector: "chat-confirmation-diff",
            });
        }
    }

    if !locations.is_empty() {
        let text = locations
            .iter()
            .map(|l| match l.line {
                Some(line) => format!(
                    "{}:{}",
                    visible_controls(&l.path.display().to_string(), false),
                    line + 1
                ),
                None => visible_controls(&l.path.display().to_string(), false),
            })
            .collect::<Vec<_>>()
            .join("\n");
        sections.push(PermissionSection {
            label: "Locations".into(),
            text,
            code: false,
            selector: "chat-confirmation-locations",
        });
    }

    for c in content {
        if let ToolContent::Text { text } = c
            && !text.trim().is_empty()
        {
            sections.push(PermissionSection {
                label: "Content".into(),
                text: visible_controls(text, true),
                code: true,
                selector: "chat-confirmation-text",
            });
        }
    }

    if command.is_some() {
        if let Some(map) = raw_input.and_then(Value::as_object) {
            let rest: serde_json::Map<String, Value> = map
                .iter()
                .filter(|(k, _)| {
                    !(k.as_str() == "command" && command_key == Some("command"))
                        && !(k.as_str() == "cmd" && command_key == Some("cmd"))
                        && !(k.as_str() == "description" && description.is_some())
                })
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            if !rest.is_empty() {
                let pretty = serde_json::to_string_pretty(&Value::Object(rest)).unwrap_or_default();
                sections.push(PermissionSection {
                    label: "Other arguments".into(),
                    text: visible_controls(&pretty, true),
                    code: true,
                    selector: "chat-confirmation-other-args",
                });
            }
        }
    } else {
        let args = raw_input.filter(|v| {
            !v.is_null() && (!v.is_object() || v.as_object().is_some_and(|m| !m.is_empty()))
        });
        if let Some(v) = args {
            let pretty = serde_json::to_string_pretty(v).unwrap_or_default();
            sections.push(PermissionSection {
                label: visible_controls(title, false),
                text: visible_controls(&pretty, true),
                code: true,
                selector: "chat-confirmation-json",
            });
        }
    }

    if sections.is_empty() {
        sections.push(PermissionSection {
            label: visible_controls(title, false),
            text: "The agent gave no details about this call.".into(),
            code: false,
            selector: "chat-confirmation-no-details",
        });
    } else if kind != ToolKind::Execute {
        sections.insert(
            0,
            PermissionSection {
                label: "Tool title".into(),
                text: visible_controls(title, false),
                code: false,
                selector: "chat-confirmation-tool-title",
            },
        );
    }
    sections
}
