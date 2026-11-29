//! One [`Chat`] per session: the conversation, its input pump and ticker, and the message
//! queued behind its running turn. The panel's input from a session is routed by [`ChatId`],
//! so a session's late input never reaches another chat.
use gpui::Task;
use nv_agent_host::AgentSession;
use nv_threads::Thread;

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

/// `workbench.action.chat.queueMessage`'s message: sent when the running turn ends.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Queued {
    pub text: String,
}

pub(crate) struct Chat {
    pub id: ChatId,
    pub conversation: Conversation,
    pub pump: Option<Task<()>>,
    pub ticker: Option<Task<()>>,
    pub queued: Option<Queued>,
}

impl Chat {
    pub fn idle(id: ChatId, thread: Thread) -> Chat {
        Chat {
            id,
            conversation: Conversation::Idle(thread),
            pump: None,
            ticker: None,
            queued: None,
        }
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
