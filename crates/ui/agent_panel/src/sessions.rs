//! The sessions beside the chat (`.sessions-control-orientation-sidebyside`): with room for
//! both, past chats are listed at the chat's outer edge instead of on a page of their own.
use crate::{chats::ChatStatus, codicon, metrics as m, panel::AgentPanel};
use gpui::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement, Styled, div, prelude::*, px,
};

#[derive(Default)]
pub(crate) struct Sessions {
    /// The width the chat view is drawn at, as the workbench says.
    room: f32,
    /// At the left of the chat: the chat is at the window's left.
    pub(crate) on_left: bool,
    /// The user hid the list.
    hidden: bool,
    /// What the list was last loaded for.
    loaded: Option<Loaded>,
}

/// A change of any of these may change the stored chats, or their order.
#[derive(PartialEq)]
struct Loaded {
    thread: String,
    title: String,
    busy: bool,
    background: Vec<(String, Option<ChatStatus>)>,
}

impl AgentPanel {
    /// The width the view is drawn at, and whether its outer edge is the left one.
    pub fn set_room(&mut self, width: f32, on_left: bool) {
        self.sessions.room = width;
        self.sessions.on_left = on_left;
    }

    pub(crate) fn sessions_fit(&self) -> bool {
        self.sessions.room >= m::SESSIONS_VIEW_MIN_WIDTH
    }

    pub fn sessions_shown(&self) -> bool {
        self.sessions_fit() && !self.sessions.hidden
    }

    pub(crate) fn toggle_sessions(&mut self, cx: &mut Context<Self>) {
        self.sessions.hidden = !self.sessions.hidden;
        self.page = crate::panel::Page::Chat;
        cx.notify();
    }

    /// Load the list when it comes up and when a chat started, ended or got its title.
    pub(crate) fn sync_sessions(&mut self, cx: &mut Context<Self>) {
        if !self.sessions_shown() {
            self.sessions.loaded = None;
            return;
        }
        let thread = self.thread();
        let now = Loaded {
            thread: thread.id.clone(),
            title: thread.title.clone(),
            busy: self.is_busy(),
            background: self
                .background
                .iter()
                .map(|c| {
                    let id = c.thread().id.clone();
                    let status = self.status_of(&id);
                    (id, status)
                })
                .collect(),
        };
        if self.sessions.loaded.as_ref() != Some(&now) {
            self.sessions.loaded = Some(now);
            self.refresh_history(cx);
        }
    }

    pub(crate) fn render_sessions(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = self.colors;
        let hide = if self.sessions.on_left {
            codicon::LAYOUT_SIDEBAR_LEFT
        } else {
            codicon::LAYOUT_SIDEBAR_RIGHT
        };
        div()
            .debug_selector(|| "chat-sessions".into())
            .flex_none()
            .w(px(m::SESSIONS_WIDTH + 1.))
            .h_full()
            .flex()
            .flex_col()
            // `--vscode-surface-border`: the foreground at 12%.
            .border_color(c.foreground.opacity(0.12))
            .map(|d| {
                if self.sessions.on_left {
                    d.border_r_1()
                } else {
                    d.border_l_1()
                }
            })
            .child(
                div()
                    .flex_none()
                    .h(px(m::SESSIONS_ROW_HEIGHT))
                    .pl(px(12.))
                    .pr(px(8.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(m::LABEL_FONT_SIZE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Sessions"),
                    )
                    .child(
                        div()
                            .id("chat-sessions-hide")
                            .debug_selector(|| "chat-sessions-hide".into())
                            .size(px(m::CONTROL_HEIGHT))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(m::RADIUS_SMALL))
                            .hover(move |s| s.bg(c.hover))
                            .child(codicon::glyph(hide, px(m::ICON), c.icon))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_sessions(cx))),
                    ),
            )
            .child(
                div().flex_none().p(px(8.)).child(
                    div()
                        .id("chat-sessions-new")
                        .debug_selector(|| "chat-sessions-new".into())
                        .h(px(m::SESSIONS_ROW_HEIGHT))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(m::RADIUS_SMALL))
                        .border_1()
                        .border_color(c.secondary_border)
                        .bg(c.secondary_background)
                        .text_color(c.secondary_foreground)
                        .hover(move |s| s.bg(c.secondary_hover))
                        .child("New Session")
                        .on_click(cx.listener(|this, _, window, cx| this.new_chat(window, cx))),
                ),
            )
            .child(self.render_history(cx))
            .into_any_element()
    }
}
