//! The canonical thread: one conversation, possibly carried on by several agents. Every change
//! is a [`ThreadEvent`] applied by [`Thread::apply`]; the store persists the events.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// VS Code titles a chat after its first request; long requests are cut here.
pub const TITLE_MAX_CHARS: usize = 50;

/// The title for a thread whose first message is `text`: its first line, cut at
/// [`TITLE_MAX_CHARS`] with an ellipsis.
pub fn title_from(text: &str) -> String {
    let line = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    if line.chars().count() > TITLE_MAX_CHARS {
        let cut: String = line.chars().take(TITLE_MAX_CHARS - 1).collect();
        format!("{}…", cut.trim_end())
    } else {
        line.to_string()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeInfo {
    pub path: PathBuf,
    pub branch: String,
    /// The commit the worktree was created from.
    pub base: String,
}

/// One agent's stretch of a thread.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub agent_id: String,
    pub agent_name: String,
    /// The agent's own session id, once it has one (for `session/load` / `--resume`).
    pub session_id: Option<String>,
    pub started_at: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    Read,
    Edit,
    Delete,
    Move,
    Search,
    Execute,
    Think,
    Fetch,
    SwitchMode,
    #[serde(other)]
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolStatus {
    Pending,
    InProgress,
    Completed,
    Failed,
}

impl ToolStatus {
    pub fn is_done(self) -> bool {
        matches!(self, ToolStatus::Completed | ToolStatus::Failed)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolContent {
    Text {
        text: String,
    },
    Diff {
        path: PathBuf,
        old_text: Option<String>,
        new_text: String,
    },
    /// A terminal the client runs (`terminal/create`), by id.
    Terminal {
        id: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Location {
    pub path: PathBuf,
    pub line: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub title: String,
    pub kind: ToolKind,
    pub status: ToolStatus,
    #[serde(default)]
    pub content: Vec<ToolContent>,
    #[serde(default)]
    pub locations: Vec<Location>,
    #[serde(default)]
    pub raw_input: Option<Value>,
}

/// A partial update to a tool call; `None` fields are unchanged, `Some` lists replace.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolCallPatch {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ToolKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<ToolStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Vec<ToolContent>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locations: Option<Vec<Location>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_input: Option<Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanStatus {
    Pending,
    InProgress,
    Completed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanItem {
    pub content: String,
    pub status: PlanStatus,
}

/// How an agent turn ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Stop {
    EndTurn,
    MaxTokens,
    MaxTurnRequests,
    Refusal,
    Cancelled,
    /// The prompt failed or the agent died; the message is shown to the user.
    Error {
        message: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeLevel {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Part {
    Text { text: String },
    Thought { text: String },
    Tool(ToolCall),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum Entry {
    User {
        run: usize,
        text: String,
        at: u64,
        /// The attachments' labels (`a.rs`, `a.rs:12-20`), what the transcript lists. Their
        /// contents went to the agent and are not kept.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<String>,
    },
    Agent {
        run: usize,
        parts: Vec<Part>,
        /// `None` while the turn streams.
        stop: Option<Stop>,
        at: u64,
        ended_at: Option<u64>,
    },
    Notice {
        run: Option<usize>,
        level: NoticeLevel,
        text: String,
        at: u64,
    },
}

/// Everything that changes a thread, in order. The store writes one per line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ThreadEvent {
    /// An agent takes over the thread (the first one, or a handoff).
    RunStarted {
        agent_id: String,
        agent_name: String,
        at: u64,
    },
    /// The current run's agent session id.
    SessionBound {
        session_id: String,
    },
    UserMessage {
        text: String,
        at: u64,
    },
    /// The last user message's attachments, by label.
    Attachments {
        labels: Vec<String>,
    },
    AgentText {
        text: String,
    },
    AgentThought {
        text: String,
    },
    ToolCall(ToolCall),
    ToolCallUpdate(ToolCallPatch),
    Plan {
        items: Vec<PlanItem>,
    },
    Commands {
        names: Vec<String>,
    },
    TurnEnded {
        stop: Stop,
        at: u64,
    },
    Notice {
        level: NoticeLevel,
        text: String,
        at: u64,
    },
    Titled {
        title: String,
    },
    Worktree(WorktreeInfo),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Thread {
    pub id: String,
    pub title: String,
    pub created_at: u64,
    pub updated_at: u64,
    pub cwd: PathBuf,
    pub worktree: Option<WorktreeInfo>,
    pub runs: Vec<Run>,
    pub entries: Vec<Entry>,
    /// The agent's latest plan (ACP replaces the whole plan on every update).
    pub plan: Vec<PlanItem>,
    /// Slash commands the current agent advertises.
    pub commands: Vec<String>,
}

impl Thread {
    /// A new, empty thread with a fresh id.
    pub fn new(cwd: PathBuf, at: u64) -> Thread {
        Thread::with_id(uuid::Uuid::new_v4().to_string(), cwd, at)
    }

    pub fn with_id(id: String, cwd: PathBuf, at: u64) -> Thread {
        Thread {
            id,
            title: String::new(),
            created_at: at,
            updated_at: at,
            cwd,
            worktree: None,
            runs: Vec::new(),
            entries: Vec::new(),
            plan: Vec::new(),
            commands: Vec::new(),
        }
    }

    /// The run new entries belong to (0 before any run started).
    pub fn current_run(&self) -> usize {
        self.runs.len().saturating_sub(1)
    }

    pub fn current_agent(&self) -> Option<&Run> {
        self.runs.last()
    }

    /// True while the last agent entry has not ended (a turn is streaming). Notices recorded
    /// during a turn do not end it.
    pub fn in_turn(&self) -> bool {
        matches!(
            self.turn_entry().map(|i| &self.entries[i]),
            Some(Entry::Agent { stop: None, .. }) | Some(Entry::User { .. })
        )
    }

    /// The index of the last entry that is not a notice: the turn's user message or agent
    /// response.
    fn turn_entry(&self) -> Option<usize> {
        self.entries
            .iter()
            .rposition(|e| !matches!(e, Entry::Notice { .. }))
    }

    /// The last tool call with `id`, anywhere in the thread.
    pub fn tool_call(&self, id: &str) -> Option<&ToolCall> {
        self.entries.iter().rev().find_map(|e| match e {
            Entry::Agent { parts, .. } => parts.iter().rev().find_map(|p| match p {
                Part::Tool(t) if t.id == id => Some(t),
                _ => None,
            }),
            _ => None,
        })
    }

    /// Tool call `id` of the current turn (tool ids are only unique within a session, and a
    /// thread spans sessions).
    fn tool_call_mut(&mut self, id: &str) -> Option<&mut ToolCall> {
        self.entries
            .iter_mut()
            .rev()
            .take_while(|e| !matches!(e, Entry::User { .. }))
            .find_map(|e| match e {
                Entry::Agent { parts, .. } => parts.iter_mut().rev().find_map(|p| match p {
                    Part::Tool(t) if t.id == id => Some(t),
                    _ => None,
                }),
                _ => None,
            })
    }

    /// The index of the streaming agent entry (notices recorded since do not close it),
    /// starting one if the thread has none.
    fn open_entry(&mut self) -> usize {
        if let Some(i) = self.turn_entry()
            && matches!(self.entries[i], Entry::Agent { stop: None, .. })
        {
            return i;
        }
        let run = self.current_run();
        self.entries.push(Entry::Agent {
            run,
            parts: Vec::new(),
            stop: None,
            at: self.updated_at,
            ended_at: None,
        });
        self.entries.len() - 1
    }

    /// The parts of the streaming agent entry, starting one if the thread has none.
    fn open_parts(&mut self) -> &mut Vec<Part> {
        let i = self.open_entry();
        match &mut self.entries[i] {
            Entry::Agent { parts, .. } => parts,
            _ => unreachable!("open_entry returns an agent entry"),
        }
    }

    fn append_text(&mut self, text: &str, thought: bool) {
        let parts = self.open_parts();
        match (parts.last_mut(), thought) {
            (Some(Part::Text { text: t }), false) | (Some(Part::Thought { text: t }), true) => {
                t.push_str(text)
            }
            _ => parts.push(if thought {
                Part::Thought {
                    text: text.to_string(),
                }
            } else {
                Part::Text {
                    text: text.to_string(),
                }
            }),
        }
    }

    pub fn apply(&mut self, event: &ThreadEvent) {
        match event {
            ThreadEvent::RunStarted {
                agent_id,
                agent_name,
                at,
            } => {
                self.runs.push(Run {
                    agent_id: agent_id.clone(),
                    agent_name: agent_name.clone(),
                    session_id: None,
                    started_at: *at,
                });
                // A message sent while the agent was starting, still unanswered, is the new
                // run's first: it is not handed over as history, and the timeline shows it
                // under the agent that answers it.
                let run = self.current_run();
                if let Some(i) = self.turn_entry()
                    && let Entry::User { run: r, .. } = &mut self.entries[i]
                {
                    *r = run;
                }
                self.commands.clear();
                self.touch(*at);
            }
            ThreadEvent::SessionBound { session_id } => {
                if let Some(run) = self.runs.last_mut() {
                    run.session_id = Some(session_id.clone());
                }
            }
            ThreadEvent::UserMessage { text, at } => {
                if self.title.is_empty() {
                    self.title = title_from(text);
                }
                self.entries.push(Entry::User {
                    run: self.current_run(),
                    text: text.clone(),
                    at: *at,
                    attachments: Vec::new(),
                });
                self.touch(*at);
            }
            ThreadEvent::Attachments { labels } => {
                if let Some(Entry::User { attachments, .. }) = self
                    .entries
                    .iter_mut()
                    .rev()
                    .find(|e| matches!(e, Entry::User { .. }))
                {
                    *attachments = labels.clone();
                }
            }
            ThreadEvent::AgentText { text } => self.append_text(text, false),
            ThreadEvent::AgentThought { text } => self.append_text(text, true),
            ThreadEvent::ToolCall(call) => match self.tool_call_mut(&call.id) {
                Some(existing) => *existing = call.clone(),
                None => self.open_parts().push(Part::Tool(call.clone())),
            },
            ThreadEvent::ToolCallUpdate(patch) => {
                if self.tool_call_mut(&patch.id).is_none() {
                    // ACP lets an update introduce a call; start it from the patch.
                    self.open_parts().push(Part::Tool(ToolCall {
                        id: patch.id.clone(),
                        title: patch.title.clone().unwrap_or_else(|| patch.id.clone()),
                        kind: patch.kind.unwrap_or(ToolKind::Other),
                        status: patch.status.unwrap_or(ToolStatus::Pending),
                        content: Vec::new(),
                        locations: Vec::new(),
                        raw_input: None,
                    }));
                }
                if let Some(t) = self.tool_call_mut(&patch.id) {
                    if let Some(v) = &patch.title {
                        t.title = v.clone();
                    }
                    if let Some(v) = patch.kind {
                        t.kind = v;
                    }
                    if let Some(v) = patch.status {
                        t.status = v;
                    }
                    if let Some(v) = &patch.content {
                        t.content = v.clone();
                    }
                    if let Some(v) = &patch.locations {
                        t.locations = v.clone();
                    }
                    if let Some(v) = &patch.raw_input {
                        t.raw_input = Some(v.clone());
                    }
                }
            }
            ThreadEvent::Plan { items } => self.plan = items.clone(),
            ThreadEvent::Commands { names } => self.commands = names.clone(),
            ThreadEvent::TurnEnded { stop, at } => {
                let i = self.open_entry();
                // Calls a cancelled or failed turn never finished cannot finish now.
                let aborted = matches!(stop, Stop::Cancelled | Stop::Error { .. });
                if let Entry::Agent {
                    stop: s,
                    ended_at,
                    parts,
                    ..
                } = &mut self.entries[i]
                {
                    *s = Some(stop.clone());
                    *ended_at = Some(*at);
                    if aborted {
                        for p in parts {
                            if let Part::Tool(t) = p
                                && !t.status.is_done()
                            {
                                t.status = ToolStatus::Failed;
                            }
                        }
                    }
                }
                self.touch(*at);
            }
            ThreadEvent::Notice { level, text, at } => {
                let run = (!self.runs.is_empty()).then(|| self.current_run());
                self.entries.push(Entry::Notice {
                    run,
                    level: *level,
                    text: text.clone(),
                    at: *at,
                });
                self.touch(*at);
            }
            ThreadEvent::Titled { title } => self.title = title.clone(),
            ThreadEvent::Worktree(w) => self.worktree = Some(w.clone()),
        }
    }

    fn touch(&mut self, at: u64) {
        self.updated_at = self.updated_at.max(at);
    }

    /// Events that rebuild this thread from an empty one with the same id, cwd and creation
    /// time: what the store rewrites a log to when it compacts it (streamed chunks become one
    /// event per part).
    pub fn events(&self) -> Vec<ThreadEvent> {
        let mut out = Vec::new();
        if let Some(w) = &self.worktree {
            out.push(ThreadEvent::Worktree(w.clone()));
        }
        let mut runs = 0;
        let mut start_runs = |upto: usize, out: &mut Vec<ThreadEvent>| {
            while runs <= upto && runs < self.runs.len() {
                let run = &self.runs[runs];
                out.push(ThreadEvent::RunStarted {
                    agent_id: run.agent_id.clone(),
                    agent_name: run.agent_name.clone(),
                    at: run.started_at,
                });
                if let Some(session_id) = &run.session_id {
                    out.push(ThreadEvent::SessionBound {
                        session_id: session_id.clone(),
                    });
                }
                runs += 1;
            }
        };
        for entry in &self.entries {
            match entry {
                Entry::User {
                    run,
                    text,
                    at,
                    attachments,
                } => {
                    start_runs(*run, &mut out);
                    out.push(ThreadEvent::UserMessage {
                        text: text.clone(),
                        at: *at,
                    });
                    if !attachments.is_empty() {
                        out.push(ThreadEvent::Attachments {
                            labels: attachments.clone(),
                        });
                    }
                }
                Entry::Agent {
                    run,
                    parts,
                    stop,
                    ended_at,
                    ..
                } => {
                    start_runs(*run, &mut out);
                    if parts.is_empty() && stop.is_none() {
                        continue;
                    }
                    for part in parts {
                        out.push(match part {
                            Part::Text { text } => ThreadEvent::AgentText { text: text.clone() },
                            Part::Thought { text } => {
                                ThreadEvent::AgentThought { text: text.clone() }
                            }
                            Part::Tool(call) => ThreadEvent::ToolCall(call.clone()),
                        });
                    }
                    if let Some(stop) = stop {
                        out.push(ThreadEvent::TurnEnded {
                            stop: stop.clone(),
                            at: ended_at.unwrap_or_default(),
                        });
                    }
                }
                Entry::Notice {
                    run,
                    level,
                    text,
                    at,
                } => {
                    if let Some(run) = run {
                        start_runs(*run, &mut out);
                    }
                    out.push(ThreadEvent::Notice {
                        level: *level,
                        text: text.clone(),
                        at: *at,
                    });
                }
            }
        }
        start_runs(usize::MAX, &mut out);
        if !self.title.is_empty() {
            out.push(ThreadEvent::Titled {
                title: self.title.clone(),
            });
        }
        if !self.plan.is_empty() {
            out.push(ThreadEvent::Plan {
                items: self.plan.clone(),
            });
        }
        if !self.commands.is_empty() {
            out.push(ThreadEvent::Commands {
                names: self.commands.clone(),
            });
        }
        out
    }

    /// The user's messages, oldest first.
    pub fn user_messages(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().filter_map(|e| match e {
            Entry::User { text, .. } => Some(text.as_str()),
            _ => None,
        })
    }
}
