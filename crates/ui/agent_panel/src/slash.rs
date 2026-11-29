//! The `/` menu above the input: the agent's slash commands (ACP `available_commands`), and
//! VS Code's core `/clear`. A command runs by being sent: `/name args` goes to the agent as an
//! ordinary message, verbatim. `/clear` is ours to run (a new chat).
use crate::{
    attach_ui::MenuNav,
    metrics as m,
    panel::{AgentPanel, AgentPanelEvent},
};
use gpui::{
    AnyElement, Context, ElementId, IntoElement, KeyDownEvent, ParentElement, SharedString, Styled,
    deferred, div, prelude::*, px,
};
use nv_agent_host::commands::{self, SlashCommand};

/// The menu lists at most this many commands (ours).
pub const SLASH_ITEMS: usize = 8;
/// VS Code's core `/clear` (`chatSlashCommands`): its description is `clear.archive`
/// (1.143.0 15158; 1.141.0 14076). Pre-audit T16-02.
pub const CLEAR: &str = "clear";
pub const CLEAR_DESCRIPTION: &str = "Start a new chat and archive the current one";

/// The open `/` menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlashState {
    pub items: Vec<SlashCommand>,
    pub selected: usize,
}

fn clear_command() -> SlashCommand {
    SlashCommand {
        name: CLEAR.to_string(),
        description: CLEAR_DESCRIPTION.to_string(),
        hint: None,
    }
}

impl AgentPanel {
    /// The agent's commands: its session's, or (before a new chat's agent has said) the last
    /// ones the same agent reported. Another agent's are never shown.
    fn agent_slash_commands(&self) -> &[SlashCommand] {
        if let Some(s) = self.session()
            && !s.slash_commands().is_empty()
        {
            return s.slash_commands();
        }
        match &self.slash_cache {
            Some((agent, list)) if self.agent_id.as_deref() == Some(agent.as_str()) => list,
            _ => &[],
        }
    }

    /// Everything the `/` menu can list, by name: the agent's commands and `/clear` (ours wins
    /// over an agent command of the same name).
    pub fn slash_commands(&self) -> Vec<SlashCommand> {
        let mut all: Vec<SlashCommand> = self
            .agent_slash_commands()
            .iter()
            .filter(|c| c.name != CLEAR)
            .cloned()
            .collect();
        all.push(clear_command());
        all.sort_by(|a, b| a.name.cmp(&b.name));
        all
    }

    /// Keep the current agent's commands for its next chat (a new chat's agent reports its own
    /// a moment after it starts).
    pub(crate) fn remember_slash_commands(&mut self) {
        let Some(s) = self.session() else {
            return;
        };
        if s.slash_commands().is_empty() {
            return;
        }
        let agent = s.agent().id.clone();
        if self
            .slash_cache
            .as_ref()
            .is_some_and(|(a, l)| *a == agent && l.as_slice() == s.slash_commands())
        {
            return;
        }
        self.slash_cache = Some((agent, s.slash_commands().to_vec()));
    }

    /// The open `/` menu.
    pub fn slash_menu(&self) -> Option<&SlashState> {
        self.slash_state.as_ref()
    }

    pub fn slash_move(&mut self, delta: i32, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.slash_state {
            s.selected = MenuNav::step(s.selected, delta, s.items.len());
            cx.notify();
        }
    }

    /// Take the selected command: the input becomes `/name ` (the cursor at its end), ready
    /// for the arguments. `/clear` runs at once.
    pub fn slash_accept(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.slash_state.take() else {
            return;
        };
        let Some(command) = state.items.get(state.selected).cloned() else {
            return;
        };
        if command.name == CLEAR {
            self.run_clear(cx);
        } else {
            let (text, cursor) = commands::complete(self.input.read(cx).text(), &command.name);
            self.input
                .update(cx, |i, cx| i.set_text_with_cursor(&text, cursor, cx));
        }
        cx.emit(AgentPanelEvent::ContextChanged);
        cx.notify();
    }

    /// `/clear`: a new chat, as `workbench.action.chat.newChat` (the input and pills are
    /// cleared with it).
    pub(crate) fn run_clear(&mut self, cx: &mut Context<Self>) {
        self.slash_state = None;
        self.clear_chat(cx);
    }

    /// Close the menu; it stays closed until the text stops being a command name.
    pub fn slash_dismiss(&mut self, cx: &mut Context<Self>) {
        if self.slash_state.take().is_some() {
            self.slash_dismissed = true;
            cx.emit(AgentPanelEvent::ContextChanged);
            cx.notify();
        }
    }

    /// The input's text or cursor changed: open, refresh or close the menu.
    pub(crate) fn update_slash(&mut self, cx: &mut Context<Self>) {
        let all = self.slash_commands();
        let items: Option<Vec<SlashCommand>> = {
            let input = self.input.read(cx);
            if input.selection().is_empty() {
                commands::filter(&all, input.text(), input.cursor())
                    .map(|v| v.into_iter().take(SLASH_ITEMS).cloned().collect())
            } else {
                None
            }
        };
        let was_open = self.slash_state.is_some();
        match items {
            None => {
                self.slash_dismissed = false;
                self.slash_state = None;
            }
            Some(_) if self.slash_dismissed => self.slash_state = None,
            Some(items) => {
                if self.slash_state.as_ref().is_some_and(|s| s.items == items) {
                    return;
                }
                self.slash_state = (!items.is_empty()).then_some(SlashState { items, selected: 0 });
            }
        }
        if was_open != self.slash_state.is_some() {
            cx.emit(AgentPanelEvent::ContextChanged);
        }
        cx.notify();
    }

    /// The menu's keys, ahead of the input's. Whether the key was taken.
    pub(crate) fn slash_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if self.slash_state.is_none() {
            return false;
        }
        match MenuNav::of(ev) {
            Some(MenuNav::Up) => self.slash_move(-1, cx),
            Some(MenuNav::Down) => self.slash_move(1, cx),
            Some(MenuNav::Accept) => self.slash_accept(cx),
            Some(MenuNav::Dismiss) => self.slash_dismiss(cx),
            None => return false,
        }
        true
    }

    /// The `/` menu, above the input (`chat-slash-menu`, items `chat-slash-item-N`): `/name`,
    /// its description, and the argument hint.
    pub(crate) fn render_slash(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = self.slash_state.as_ref()?;
        let c = self.colors;
        let mut list = div()
            .debug_selector(|| "chat-slash-menu".into())
            .absolute()
            .bottom_full()
            .left_0()
            .right_0()
            .mb(px(4.))
            .py(px(4.))
            .bg(c.menu_background)
            .border_1()
            .border_color(c.menu_border)
            .rounded(px(m::RADIUS_SMALL + 2.))
            .shadow_md()
            .flex()
            .flex_col()
            .text_color(c.menu_foreground);
        for (i, command) in state.items.iter().enumerate() {
            let selector = format!("chat-slash-item-{i}");
            let hl = i == state.selected;
            let detail = if hl {
                c.menu_selection_foreground
            } else {
                c.description
            };
            list = list.child(
                div()
                    .id(ElementId::NamedInteger("chat-slash-item".into(), i as u64))
                    .debug_selector(move || selector.clone())
                    .mx(px(4.))
                    .h(px(22.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(m::RADIUS_SMALL))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .when(hl, |d| {
                        d.bg(c.menu_selection)
                            .text_color(c.menu_selection_foreground)
                    })
                    .child(SharedString::from(format!("/{}", command.name)))
                    .when(!command.description.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(m::LABEL_FONT_SIZE))
                                .text_color(detail)
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(SharedString::from(command.description.clone())),
                        )
                    })
                    .children(command.hint.clone().map(|h| {
                        div()
                            .text_size(px(m::LABEL_FONT_SIZE))
                            .text_color(c.placeholder)
                            .child(SharedString::from(h))
                    }))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(s) = &mut this.slash_state {
                            s.selected = i;
                        }
                        this.slash_accept(cx);
                    })),
            );
        }
        Some(deferred(list).with_priority(1).into_any_element())
    }
}
