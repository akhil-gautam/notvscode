//! One [`Chat`] per session: the conversation, its input pump and ticker, and the message
//! queued behind its running turn. The panel's input from a session is routed by [`ChatId`],
//! so a session's late input never reaches another chat.
use crate::panel::PanelNotice;
use gpui::Task;
use nv_agent_host::{AgentSession, Status};
use nv_chat::attachment::Attachment;
use nv_threads::Thread;
use std::path::Path;

/// Live chats in one panel: the current chat plus three parked (ours; VS Code has no cap).
pub const MAX_LIVE_CHATS: usize = 4;
/// Finished background chats remembered for the history page's status (ours).
pub const MAX_FINISHED_CHATS: usize = 32;
/// The notice when a switch would park one chat too many (ours).
pub const TOO_MANY_CHATS: &str = "Too many chats are running (4). Stop one to start another.";
/// Chats kept, their agent shut down, for their pending Keep / Undo (ours; VS Code keeps every
/// session's edits). They run nothing, so they do not count against [`MAX_LIVE_CHATS`].
pub const MAX_KEPT_CHATS: usize = 32;
/// The notice when leaving a chat would keep one chat too many for its review (ours).
pub const TOO_MANY_KEPT: &str =
    "Too many chats have edits to review (32). Keep or undo the edits of one to start another.";

/// A chat's state as VS Code's agent sessions list names it (`agentSessionsViewer`, function
/// `AMi` in 1.143.0, `uCi` in 1.141.0: status 3 needs input, 2 in progress, 0 failed, the rest
/// completed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatStatus {
    InProgress,
    NeedsInput,
    Completed,
    Failed,
}

impl ChatStatus {
    /// nls `agentSessionsViewer` `agentSessionInProgress` / `agentSessionNeedsInput` /
    /// `agentSessionCompleted` / `agentSessionFailed`: 1.143.0 12230, 12232, 12228, 12229
    /// (function `AMi`, WB 14444515); 1.141.0 11216, 11218, 11214, 11215. 1.143 renamed
    /// status 3's text from "Needs Input" to "Needs Attention".
    pub fn label(self) -> &'static str {
        match self {
            ChatStatus::InProgress => "In Progress",
            ChatStatus::NeedsInput => "Needs Attention",
            ChatStatus::Completed => "Completed",
            ChatStatus::Failed => "Failed",
        }
    }
}

/// A chat the history page shows a status for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatRow {
    pub thread_id: String,
    pub title: String,
    pub status: ChatStatus,
    pub foreground: bool,
}

/// A background chat that finished with nothing left to review: only its summary is kept
/// (its thread is in the store), until it is opened (pre-audit T10-07).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Finished {
    pub thread_id: String,
    pub title: String,
    pub status: ChatStatus,
}

/// A chat's identity in its panel: allocated by [`crate::AgentPanel`], never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ChatId(pub(crate) u64);

/// The conversation: a thread nobody runs yet (new, or opened from history), or one an agent
/// is working on.
#[allow(clippy::large_enum_variant)] // a handful per panel
pub(crate) enum Conversation {
    Idle(Thread),
    Live(AgentSession),
}

/// A message not sent yet, with its attachments: `workbench.action.chat.queueMessage`'s (sent
/// when the running turn ends), one waiting for its worktree, or one that comes back to the
/// input (pre-audit T15-06).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Queued {
    pub text: String,
    pub attachments: Vec<Attachment>,
}

impl Queued {
    /// `later` after this one: the texts joined by a blank line, the attachments of both
    /// (one of each, the earlier first).
    pub fn merge(mut self, later: Queued) -> Queued {
        self.text = match (self.text.trim().is_empty(), later.text.trim().is_empty()) {
            (_, true) => self.text,
            (true, false) => later.text,
            (false, false) => format!("{}\n\n{}", self.text, later.text),
        };
        for a in later.attachments {
            if !self.attachments.iter().any(|x| x.key() == a.key()) {
                self.attachments.push(a);
            }
        }
        self
    }
}

pub(crate) struct Chat {
    pub id: ChatId,
    pub conversation: Conversation,
    pub pump: Option<Task<()>>,
    pub ticker: Option<Task<()>>,
    pub queued: Option<Queued>,
    /// The panel's notices while the chat is in the background (pre-audit T10-04).
    pub notices: Vec<PanelNotice>,
    /// A queued message the agent never took while the chat was in the background: back to
    /// the input when the chat comes forward.
    pub unsent: Option<Queued>,
    /// Its background turn ended in an error, or the agent went away.
    pub failed: bool,
    /// The background turn is over but the chat is kept for its pending Keep / Undo (the agent
    /// is shut down): how it ended.
    pub outcome: Option<ChatStatus>,
    /// Cross-window protection while this chat's edits wait for review with no live
    /// session; dropped with the chat.
    pub review_guard: Option<nv_agent_host::ReviewGuard>,
}

impl Chat {
    pub fn idle(id: ChatId, thread: Thread) -> Chat {
        Chat {
            id,
            conversation: Conversation::Idle(thread),
            pump: None,
            ticker: None,
            queued: None,
            notices: Vec::new(),
            unsent: None,
            failed: false,
            outcome: None,
            review_guard: None,
        }
    }

    /// Keep `review_guard` in step with `!is_live() && has_pending_review()` so another
    /// window cannot merge or delete this chat's worktree while its review is open here.
    pub fn sync_review_guard(&mut self, store_dir: Option<&Path>) {
        if !self.is_live() && self.has_pending_review() {
            if self.review_guard.is_none()
                && let Some(dir) = store_dir
            {
                self.review_guard =
                    Some(nv_agent_host::ReviewGuard::acquire(dir, &self.thread().id));
            }
        } else {
            self.review_guard = None;
        }
    }

    /// The agent is running (not closed).
    pub fn is_live(&self) -> bool {
        self.session().is_some_and(|s| s.status() != Status::Closed)
    }

    /// Moving away from this chat parks it instead of stopping it: its agent is working, is
    /// waiting on the user, or has a message to send next.
    pub fn should_park(&self) -> bool {
        self.session().is_some_and(|s| {
            s.status() != Status::Closed
                && (s.is_busy() || !s.permissions().is_empty() || self.queued.is_some())
        })
    }

    /// The agent's edits wait for Keep or Undo.
    pub fn has_pending_review(&self) -> bool {
        self.session()
            .is_some_and(|s| s.review().pending().next().is_some())
    }

    /// A background chat's status.
    pub fn status(&self) -> ChatStatus {
        if let Some(outcome) = self.outcome {
            return outcome;
        }
        match self.session() {
            Some(s) if !s.permissions().is_empty() => ChatStatus::NeedsInput,
            Some(s) if s.is_busy() || self.queued.is_some() => ChatStatus::InProgress,
            _ if self.failed => ChatStatus::Failed,
            _ => ChatStatus::Completed,
        }
    }

    /// The background turn is over: nothing runs, nothing is queued, the turn's diff is in.
    pub fn is_done(&self) -> bool {
        self.session().is_none_or(|s| {
            s.status() == Status::Closed
                || (!s.is_busy()
                    && !s.turn_diff_pending()
                    && s.permissions().is_empty()
                    && self.queued.is_none())
        })
    }

    pub fn session(&self) -> Option<&AgentSession> {
        match &self.conversation {
            Conversation::Live(s) => Some(s),
            Conversation::Idle(_) => None,
        }
    }

    pub fn session_mut(&mut self) -> Option<&mut AgentSession> {
        match &mut self.conversation {
            Conversation::Live(s) => Some(s),
            Conversation::Idle(_) => None,
        }
    }

    pub fn thread(&self) -> &Thread {
        match &self.conversation {
            Conversation::Idle(t) => t,
            Conversation::Live(s) => s.thread(),
        }
    }

    /// Shut the agent down (if any) and keep the thread: the pump and ticker go with it.
    pub fn stop(&mut self) {
        self.pump = None;
        self.ticker = None;
        let conversation = std::mem::replace(
            &mut self.conversation,
            Conversation::Idle(Thread::with_id(String::new(), Default::default(), 0)),
        );
        self.conversation = match conversation {
            Conversation::Live(mut s) => {
                s.shutdown();
                Conversation::Idle(s.into_thread())
            }
            idle => idle,
        };
    }
}
