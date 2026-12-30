//! The agent panel: VS Code's chat view in the auxiliary bar, driving the user's own agent
//! CLIs through `nv_agent_host`. The shell hosts [`AgentPanel`] in its aux card, runs the
//! chat commands on it and supplies its editors as [`Documents`].
pub mod attach_ui;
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
mod sessions;
pub mod slash;
pub mod todo;
mod view;
pub mod worktrees_ui;

pub use attach_ui::{MentionItem, MentionState};
pub use chats::{
    ChatId, ChatRow, ChatStatus, MAX_KEPT_CHATS, MAX_LIVE_CHATS, TOO_MANY_CHATS, TOO_MANY_KEPT,
};
pub use colors::ChatColors;
pub use input::{ChatInput, ChatInputEvent, ChatInputStyle};
pub use launcher::{Agents, Detection, Launcher, ProcessLauncher};
pub use links::{is_web_link, open_web_link};
pub use nv_agent_host::commands::SlashCommand;
pub use nv_chat::{
    attachment::{AddResult, Attachment, MAX_PROBLEMS, TextPos, cap_problems},
    mention::SpecialItem,
};
pub use panel::{
    AgentPanel, AgentPanelEvent, Documents, NoEditors, Page, PanelNotice, TooltipBuilder,
    UNTRUSTED_NOTICE, stop_all_for_test,
};
pub use slash::SlashState;
