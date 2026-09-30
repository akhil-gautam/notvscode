//! ACP `session/update`s as thread events.
use crate::model::{
    Location, PlanItem, PlanStatus, Stop, ThreadEvent, ToolCall, ToolCallPatch, ToolContent,
    ToolKind, ToolStatus,
};
use agent_client_protocol_schema::v1 as acp;

fn kind(k: acp::ToolKind) -> ToolKind {
    match k {
        acp::ToolKind::Read => ToolKind::Read,
        acp::ToolKind::Edit => ToolKind::Edit,
        acp::ToolKind::Delete => ToolKind::Delete,
        acp::ToolKind::Move => ToolKind::Move,
        acp::ToolKind::Search => ToolKind::Search,
        acp::ToolKind::Execute => ToolKind::Execute,
        acp::ToolKind::Think => ToolKind::Think,
        acp::ToolKind::Fetch => ToolKind::Fetch,
        acp::ToolKind::SwitchMode => ToolKind::SwitchMode,
        _ => ToolKind::Other,
    }
}

fn status(s: acp::ToolCallStatus) -> ToolStatus {
    match s {
        acp::ToolCallStatus::Pending => ToolStatus::Pending,
        acp::ToolCallStatus::InProgress => ToolStatus::InProgress,
        acp::ToolCallStatus::Completed => ToolStatus::Completed,
        acp::ToolCallStatus::Failed => ToolStatus::Failed,
        _ => ToolStatus::Pending,
    }
}

/// The text of a content block; other blocks are shown by their kind.
pub fn block_text(block: &acp::ContentBlock) -> String {
    match block {
        acp::ContentBlock::Text(t) => t.text.clone(),
        acp::ContentBlock::Image(_) => "[image]".into(),
        acp::ContentBlock::Audio(_) => "[audio]".into(),
        acp::ContentBlock::ResourceLink(l) => format!("[{}]({})", l.name, l.uri),
        acp::ContentBlock::Resource(r) => match &r.resource {
            acp::EmbeddedResourceResource::TextResourceContents(t) => t.text.clone(),
            acp::EmbeddedResourceResource::BlobResourceContents(b) => format!("[{}]", b.uri),
            _ => String::new(),
        },
        _ => String::new(),
    }
}

fn content(c: &acp::ToolCallContent) -> ToolContent {
    match c {
        acp::ToolCallContent::Content(c) => ToolContent::Text {
            text: block_text(&c.content),
        },
        acp::ToolCallContent::Diff(d) => ToolContent::Diff {
            path: d.path.clone(),
            old_text: d.old_text.clone(),
            new_text: d.new_text.clone(),
        },
        acp::ToolCallContent::Terminal(t) => ToolContent::Terminal {
            id: t.terminal_id.0.to_string(),
        },
        _ => ToolContent::Text {
            text: String::new(),
        },
    }
}

fn locations(l: &[acp::ToolCallLocation]) -> Vec<Location> {
    l.iter()
        .map(|l| Location {
            path: l.path.clone(),
            line: l.line,
        })
        .collect()
}

pub fn tool_call(tc: &acp::ToolCall) -> ToolCall {
    ToolCall {
        id: tc.tool_call_id.0.to_string(),
        title: tc.title.clone(),
        kind: kind(tc.kind),
        status: status(tc.status),
        content: tc.content.iter().map(content).collect(),
        locations: locations(&tc.locations),
        raw_input: tc.raw_input.clone(),
    }
}

pub fn tool_patch(u: &acp::ToolCallUpdate) -> ToolCallPatch {
    let f = &u.fields;
    ToolCallPatch {
        id: u.tool_call_id.0.to_string(),
        title: f.title.clone(),
        kind: f.kind.map(kind),
        status: f.status.map(status),
        content: f.content.as_ref().map(|c| c.iter().map(content).collect()),
        locations: f.locations.as_deref().map(locations),
        raw_input: f.raw_input.clone(),
    }
}

pub fn stop(reason: acp::StopReason) -> Stop {
    match reason {
        acp::StopReason::EndTurn => Stop::EndTurn,
        acp::StopReason::MaxTokens => Stop::MaxTokens,
        acp::StopReason::MaxTurnRequests => Stop::MaxTurnRequests,
        acp::StopReason::Refusal => Stop::Refusal,
        acp::StopReason::Cancelled => Stop::Cancelled,
        _ => Stop::EndTurn,
    }
}

/// The thread event for one update, or `None` for updates the thread does not keep
/// (mode, config and usage updates, session info, and user chunks, which the client already
/// recorded when it sent the prompt).
pub fn event(update: &acp::SessionUpdate) -> Option<ThreadEvent> {
    Some(match update {
        acp::SessionUpdate::AgentMessageChunk(c) => ThreadEvent::AgentText {
            text: block_text(&c.content),
        },
        acp::SessionUpdate::AgentThoughtChunk(c) => ThreadEvent::AgentThought {
            text: block_text(&c.content),
        },
        acp::SessionUpdate::ToolCall(tc) => ThreadEvent::ToolCall(tool_call(tc)),
        acp::SessionUpdate::ToolCallUpdate(u) => ThreadEvent::ToolCallUpdate(tool_patch(u)),
        acp::SessionUpdate::Plan(p) => ThreadEvent::Plan {
            items: p
                .entries
                .iter()
                .map(|e| PlanItem {
                    content: e.content.clone(),
                    status: match e.status {
                        acp::PlanEntryStatus::Pending => PlanStatus::Pending,
                        acp::PlanEntryStatus::InProgress => PlanStatus::InProgress,
                        _ => PlanStatus::Completed,
                    },
                })
                .collect(),
        },
        acp::SessionUpdate::AvailableCommandsUpdate(c) => ThreadEvent::Commands {
            names: c
                .available_commands
                .iter()
                .map(|c| c.name.clone())
                .collect(),
        },
        _ => return None,
    })
}
