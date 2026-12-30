//! Rendering: the chat list (requests, responses, notices), the welcome view, and the input
//! part with its toolbars.
use crate::{
    codicon,
    input::FONT_FAMILY,
    metrics as m,
    panel::{AgentPanel, Page},
};
use gpui::{
    AnyElement, Context, Focusable, FontWeight, IntoElement, ParentElement, Render, SharedString,
    Styled, Window, div, prelude::*, px, relative,
};
use nv_chat::transcript::{self, Item};
use nv_threads::NoticeLevel;

impl AgentPanel {
    fn render_request(&self, text: &str) -> AnyElement {
        let c = &self.colors;
        div()
            .w_full()
            .px(px(m::ITEM_PADDING_X))
            .py(px(m::ITEM_PADDING_Y))
            .flex()
            .flex_col()
            .items_end()
            .child(
                div()
                    .debug_selector(|| "chat-request".into())
                    .max_w(relative(m::BUBBLE_MAX_WIDTH))
                    .mb(px(m::BUBBLE_MARGIN_BOTTOM))
                    .px(px(m::BUBBLE_PADDING_X))
                    .py(px(m::BUBBLE_PADDING_Y))
                    .rounded(px(m::BUBBLE_RADIUS))
                    .bg(c.request_background)
                    .text_color(c.foreground)
                    .child(SharedString::from(text.to_string())),
            )
            .into_any_element()
    }

    fn render_notice(&self, level: NoticeLevel, text: &str) -> AnyElement {
        let c = &self.colors;
        let (glyph, color) = match level {
            NoticeLevel::Error => (codicon::ERROR, c.error),
            NoticeLevel::Warning => (codicon::WARNING, c.warning),
            NoticeLevel::Info => (codicon::INFO, c.info),
        };
        div()
            .debug_selector(|| "chat-notice".into())
            .w_full()
            .px(px(m::ITEM_PADDING_X))
            .py(px(m::ITEM_PADDING_Y))
            .flex()
            .gap(px(6.))
            .child(codicon::glyph(glyph, px(m::ICON), color).mt(px(2.)))
            .child(
                div()
                    .flex_1()
                    .text_color(c.foreground)
                    .child(SharedString::from(text.to_string())),
            )
            .into_any_element()
    }

    fn render_welcome(&self) -> AnyElement {
        let c = &self.colors;
        div()
            .debug_selector(|| "chat-welcome".into())
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .p(px(12.))
            .child(
                codicon::glyph(codicon::CHAT_SPARKLE, px(m::WELCOME_ICON), c.description)
                    .mb(px(m::WELCOME_ICON_GAP)),
            )
            // `agentTitle`
            .child(
                div()
                    .mt(px(5.))
                    .text_color(c.foreground)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Build with Agent"),
            )
            // `chatDisclaimer`
            .child(
                div()
                    .mt(px(8.))
                    .text_color(c.description)
                    .text_size(px(m::LABEL_FONT_SIZE))
                    .child("AI responses may be inaccurate"),
            )
            .child(
                div()
                    .debug_selector(|| "chat-welcome-tip".into())
                    .mt(px(16.))
                    .max_w(px(320.))
                    .text_center()
                    .text_color(c.description)
                    .text_size(px(m::LABEL_FONT_SIZE))
                    .child(crate::attach_ui::ATTACH_TIP),
            )
            .into_any_element()
    }

    fn render_transcript(&self, cx: &mut Context<Self>) -> AnyElement {
        let thread = self.thread();
        let items = transcript::items(thread);
        let pending = self.pending_request();
        if items.is_empty() && self.notices.is_empty() && pending.is_none() {
            return self.render_welcome();
        }
        let mut list = div()
            .id("chat-list")
            .debug_selector(|| "chat-list".into())
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .pt(px(m::ITEM_PADDING_Y));
        for (entry, item) in items.iter().enumerate() {
            list = list.child(match item {
                Item::Request { text, .. } => self.render_request(text),
                Item::Response(r) => self.render_response(entry, r, cx),
                Item::Notice { level, text } => self.render_notice(*level, text),
            });
        }
        // Sent, waiting for the chat's worktree.
        if let Some(text) = pending {
            list = list.child(self.render_request(text));
        }
        for n in &self.notices {
            list = list.child(self.render_notice(n.level, &n.text));
        }
        list.into_any_element()
    }

    fn render_execute(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = self.colors;
        let busy = self.is_busy();
        let enabled = busy || !self.input.read(cx).is_empty();
        let (glyph, id, size) = if busy {
            // `workbench.action.chat.cancel`
            (codicon::STOP_CIRCLE, "chat-stop", m::ICON)
        } else {
            // `workbench.action.chat.submit`
            (codicon::ARROW_UP_COMPACT, "chat-send", m::COMPACT_ICON)
        };
        let (bg, fg) = if enabled && !busy {
            (c.button_background, c.button_foreground)
        } else {
            (gpui::transparent_black(), c.icon)
        };
        div()
            .id(id)
            .debug_selector(move || id.into())
            .size(px(m::CONTROL_HEIGHT))
            .flex_none()
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(bg)
            .when(enabled && !busy, |d| d.hover(move |s| s.bg(c.button_hover)))
            .when(busy, |d| d.hover(move |s| s.bg(c.hover)))
            .child(codicon::glyph(glyph, px(size), fg))
            .on_click(cx.listener(move |this, _, _, cx| {
                if busy {
                    this.cancel(cx)
                } else {
                    this.submit(cx)
                }
            }))
            .into_any_element()
    }

    fn render_input_part(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let c = self.colors;
        let input_focus = self.input.focus_handle(cx);
        // `.chat-input-container.focused { border-color: focusBorder }`
        let border = if input_focus.is_focused(window) {
            c.focus_border
        } else {
            c.input_border
        };
        let todo = self.render_todo(cx);
        let working_set = self.render_working_set(todo.is_none(), cx);
        // Widgets stacked on the input square off its top corners.
        let stacked = todo.is_some() || working_set.is_some();
        let top_radius = if stacked { 0. } else { m::INPUT_RADIUS };
        div()
            .debug_selector(|| "chat-input-part".into())
            .flex_none()
            .mx(px(m::INPUT_PART_MARGIN_X))
            .py(px(m::INPUT_PART_PADDING_Y))
            .children(todo)
            .children(working_set)
            .child(
                div()
                    .id("chat-input-container")
                    .debug_selector(|| "chat-input-container".into())
                    .w_full()
                    .bg(c.input_background)
                    .border_1()
                    .border_color(border)
                    .rounded_b(px(m::INPUT_RADIUS))
                    .rounded_t(px(top_radius))
                    .px(px(m::INPUT_PADDING_X))
                    .pb(px(m::INPUT_PADDING_BOTTOM))
                    .cursor_text()
                    .on_click(move |_, window, cx| window.focus(&input_focus, cx))
                    .relative()
                    .children(self.render_mention(cx))
                    .children(self.render_slash(cx))
                    .children(self.render_attachments(cx))
                    .child(
                        div()
                            .pl(px(m::EDITOR_PADDING_LEFT))
                            .child(self.input.clone()),
                    )
                    .child(
                        div()
                            .mt(px(m::TOOLBAR_MARGIN_TOP))
                            .flex()
                            .items_center()
                            .gap(px(m::TOOLBAR_GAP))
                            .child(self.render_pickers(cx))
                            .child(self.render_execute(cx)),
                    ),
            )
            .into_any_element()
    }
}

impl Render for AgentPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.colors;
        self.sync_sessions(cx);
        let sessions = self.sessions_shown().then(|| self.render_sessions(cx));
        // The list beside the chat is the history.
        let page = match self.page {
            Page::History if sessions.is_some() => Page::Chat,
            page => page,
        };
        self.drawn_permission.borrow_mut().take();
        match self.session().map(|s| s.permissions().len()) {
            Some(n) => self
                .confirmation_scrolls
                .borrow_mut()
                .retain(|(p, _), _| *p < n),
            None => self.confirmation_scrolls.borrow_mut().clear(),
        }
        let (body, input) = match page {
            Page::Chat => (
                self.render_transcript(cx),
                Some(self.render_input_part(window, cx)),
            ),
            Page::History => (self.render_history(cx), None),
            Page::Worktrees => (self.render_worktrees(cx), None),
        };
        div()
            .id("agent-panel")
            .debug_selector(|| "agent-panel".into())
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(Self::menu_key))
            .size_full()
            .flex()
            .when(self.sessions.on_left, |d| d.flex_row_reverse())
            .font_family(FONT_FAMILY)
            .text_size(px(m::FONT_SIZE))
            .line_height(px(m::LINE_HEIGHT))
            .text_color(c.foreground)
            .child(
                div().flex_1().min_w_0().h_full().child(
                    div()
                        .debug_selector(|| "chat-column".into())
                        .size_full()
                        .when(page == Page::Chat, |d| d.max_w(px(m::CHAT_MAX_WIDTH)))
                        .mx_auto()
                        .flex()
                        .flex_col()
                        .child(body)
                        .children(input),
                ),
            )
            .children(sessions)
    }
}
