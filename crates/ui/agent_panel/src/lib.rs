//! The agent panel: VS Code's chat view in the auxiliary bar, driving the user's own agent
//! CLIs through `nv_agent_host`. The shell hosts [`AgentPanel`] in its aux card, runs the
//! chat commands on it and supplies its editors as [`Documents`].
mod chats;
pub mod codicon;
pub mod colors;
pub mod history;
pub mod input;
pub mod launcher;
mod links;
pub mod markdown;
pub mod metrics;
mod panel;
pub mod pickers;
mod response;
mod review;
pub mod todo;
mod view;
pub mod worktrees_ui;

pub use chats::{ChatId, ChatRow, ChatStatus, MAX_LIVE_CHATS, TOO_MANY_CHATS};
pub use colors::ChatColors;
pub use input::{ChatInput, ChatInputEvent, ChatInputStyle};
pub use launcher::{Agents, Detection, Launcher, ProcessLauncher};
pub use links::{is_web_link, open_web_link};
pub use panel::{
    AgentPanel, AgentPanelEvent, Documents, NoEditors, Page, PanelNotice, UNTRUSTED_NOTICE,
    stop_all_for_test,
};
