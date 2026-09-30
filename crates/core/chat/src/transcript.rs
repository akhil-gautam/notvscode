//! A thread as VS Code's chat list shows it: each request, then the response: the agent's
//! markdown, with its thinking and tool calls between the text gathered into collapsible
//! "Working" sections (VS Code's thinking content part).
use nv_threads::{Entry, NoticeLevel, Part, Stop, Thread, ToolCall, ToolKind, ToolStatus};

#[derive(Debug, PartialEq)]
pub enum Item<'a> {
    Request { text: &'a str, at: u64 },
    Response(Response<'a>),
    Notice { level: NoticeLevel, text: &'a str },
}

#[derive(Debug, PartialEq)]
pub struct Response<'a> {
    /// The agent that answered (the thread's run for this entry).
    pub agent: &'a str,
    pub blocks: Vec<ResponseBlock<'a>>,
    /// `None` while the turn streams.
    pub stop: Option<&'a Stop>,
    pub at: u64,
    pub ended_at: Option<u64>,
}

#[derive(Debug, PartialEq)]
pub enum ResponseBlock<'a> {
    Markdown(&'a str),
    Working(Working<'a>),
}

/// Consecutive thinking and tool calls.
#[derive(Debug, PartialEq)]
pub struct Working<'a> {
    pub steps: Vec<Step<'a>>,
    /// The turn is still in this section (nothing came after it yet).
    pub active: bool,
}

#[derive(Debug, PartialEq)]
pub enum Step<'a> {
    Thought(&'a str),
    Tool(&'a ToolCall),
}

impl Working<'_> {
    pub fn tool_count(&self) -> usize {
        self.steps
            .iter()
            .filter(|s| matches!(s, Step::Tool(_)))
            .count()
    }

    /// The section's header: VS Code's `chat.thinking.*` strings.
    pub fn title(&self) -> String {
        let tools = self.tool_count();
        if self.active {
            return match self.steps.last() {
                Some(Step::Tool(_)) => "Working".to_string(),
                _ => "Thinking".to_string(),
            };
        }
        match tools {
            0 => "Thinking".to_string(),
            1 => "Finished with 1 step".to_string(),
            n => format!("Finished with {n} steps"),
        }
    }

    /// A tool is waiting for the user or still running.
    pub fn has_pending_tool(&self) -> bool {
        self.steps
            .iter()
            .any(|s| matches!(s, Step::Tool(t) if !t.status.is_done()))
    }
}

/// The items of `thread`, oldest first.
pub fn items(thread: &Thread) -> Vec<Item<'_>> {
    thread
        .entries
        .iter()
        .map(|entry| match entry {
            Entry::User { text, at, .. } => Item::Request { text, at: *at },
            Entry::Notice { level, text, .. } => Item::Notice {
                level: *level,
                text,
            },
            Entry::Agent {
                run,
                parts,
                stop,
                at,
                ended_at,
            } => Item::Response(Response {
                agent: thread
                    .runs
                    .get(*run)
                    .map(|r| r.agent_name.as_str())
                    .unwrap_or(""),
                blocks: blocks(parts, stop.is_none()),
                stop: stop.as_ref(),
                at: *at,
                ended_at: *ended_at,
            }),
        })
        .collect()
}

fn blocks(parts: &[Part], streaming: bool) -> Vec<ResponseBlock<'_>> {
    let mut out: Vec<ResponseBlock<'_>> = Vec::new();
    for part in parts {
        match part {
            Part::Text { text } => {
                if !text.is_empty() {
                    out.push(ResponseBlock::Markdown(text));
                }
            }
            Part::Thought { text } => working(&mut out).push(Step::Thought(text)),
            Part::Tool(call) => working(&mut out).push(Step::Tool(call)),
        }
    }
    let last = out.len().saturating_sub(1);
    for (i, block) in out.iter_mut().enumerate() {
        if let ResponseBlock::Working(w) = block {
            // A section is active while the turn is in it, or while a tool in it is unfinished.
            w.active = streaming && (i == last || w.has_pending_tool());
        }
    }
    out
}

fn working<'a, 'b>(out: &'b mut Vec<ResponseBlock<'a>>) -> &'b mut Vec<Step<'a>> {
    if !matches!(out.last(), Some(ResponseBlock::Working(_))) {
        out.push(ResponseBlock::Working(Working {
            steps: Vec::new(),
            active: false,
        }));
    }
    match out.last_mut() {
        Some(ResponseBlock::Working(w)) => &mut w.steps,
        _ => unreachable!("a working section was just pushed"),
    }
}

/// The codicon for a tool call of `kind` (VS Code's tool icons: file ops, terminal, search).
pub fn tool_icon(kind: ToolKind) -> &'static str {
    match kind {
        ToolKind::Read => "eye",
        ToolKind::Edit => "edit",
        ToolKind::Delete => "trash",
        ToolKind::Move => "arrow-swap",
        ToolKind::Search => "search",
        ToolKind::Execute => "terminal",
        ToolKind::Think => "lightbulb",
        ToolKind::Fetch => "globe",
        ToolKind::SwitchMode => "arrow-swap",
        ToolKind::Other => "tools",
    }
}

/// The codicon for a tool call's status: a spinner, a check, an error; `None` when pending
/// (waiting for permission shows the confirmation instead).
pub fn status_icon(status: ToolStatus) -> Option<&'static str> {
    match status {
        ToolStatus::Pending => None,
        ToolStatus::InProgress => Some("loading"),
        ToolStatus::Completed => Some("check"),
        ToolStatus::Failed => Some("error"),
    }
}

/// How long a turn took, as VS Code's `chat.thinking.duration.seconds` / minutes.
pub fn duration_label(ms: u64) -> String {
    let secs = ms / 1000;
    if secs < 60 {
        format!("{secs}s")
    } else {
        format!("{}m {}s", secs / 60, secs % 60)
    }
}

/// What a stopped turn says under the response (nothing for a normal end).
pub fn stop_notice(stop: &Stop) -> Option<String> {
    match stop {
        Stop::EndTurn => None,
        Stop::Cancelled => Some("Canceled".to_string()),
        Stop::MaxTokens => Some("The response hit the length limit.".to_string()),
        Stop::MaxTurnRequests => {
            Some("The agent reached its limit of steps for one request.".to_string())
        }
        Stop::Refusal => Some("The agent declined to answer.".to_string()),
        Stop::Error { message } => Some(message.clone()),
    }
}
