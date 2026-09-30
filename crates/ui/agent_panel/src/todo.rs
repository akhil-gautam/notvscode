//! The agent's plan as VS Code's todo list widget, stacked on the chat input: folded, the
//! current task and its position; unfolded, every item with its status icon.
use crate::{codicon, colors::ChatColors, metrics as m, panel::AgentPanel};
use gpui::{
    AnyElement, Context, Hsla, IntoElement, ParentElement, SharedString, Styled, div, prelude::*,
    px,
};
use nv_threads::{PlanItem, PlanStatus};

/// The title row, as `ChatTodoListWidget.updateTitleElement` builds it: the icon (when
/// folded on a task) and the text.
pub fn title(items: &[PlanItem], expanded: bool) -> (Option<PlanStatus>, String) {
    let done = items
        .iter()
        .filter(|i| i.status == PlanStatus::Completed)
        .count();
    let n = items.len();
    if expanded {
        return (
            None,
            if done > 0 {
                format!("Todos ({done}/{n})")
            } else {
                "Todos".to_string()
            },
        );
    }
    let current = items.iter().find(|i| i.status == PlanStatus::InProgress);
    let next = items.iter().find(|i| i.status == PlanStatus::Pending);
    let position = if current.is_some() {
        done + 1
    } else {
        done.max(1)
    };
    match current.or(next) {
        Some(item) => (
            Some(item.status),
            format!("{} ({position}/{n})", item.content),
        ),
        None if n > 0 && done == n => (None, format!("Todos ({n}/{n})")),
        None => (None, "Todos".to_string()),
    }
}

/// `getStatusIconClass` / `getStatusIconColor`.
pub fn status_icon(status: PlanStatus, c: &ChatColors) -> (char, Hsla) {
    match status {
        PlanStatus::Completed => (codicon::PASS, c.charts_green),
        PlanStatus::InProgress => (codicon::RECORD, c.charts_blue),
        PlanStatus::Pending => (codicon::CIRCLE_OUTLINE, c.foreground),
    }
}

impl AgentPanel {
    pub(crate) fn render_todo(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let plan = &self.thread().plan;
        if plan.is_empty() {
            return None;
        }
        let c = self.colors;
        let expanded = self.plan_expanded;
        let (icon, text) = title(plan, expanded);
        let header = div()
            .id("chat-todo-toggle")
            .debug_selector(|| "chat-todo-toggle".into())
            .h(px(m::CONTROL_HEIGHT))
            .flex()
            .items_center()
            .gap(px(4.))
            .pl(px(4.))
            .cursor_pointer()
            .text_size(px(m::LABEL_FONT_SIZE))
            .text_color(c.foreground)
            .child(codicon::glyph(
                if expanded {
                    codicon::CHEVRON_DOWN
                } else {
                    codicon::CHEVRON_RIGHT
                },
                px(m::ICON),
                c.icon,
            ))
            .when_some(icon, |d, status| {
                let (g, color) = status_icon(status, &c);
                d.child(codicon::glyph(g, px(m::ICON), color))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(SharedString::from(text)),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.plan_expanded = !this.plan_expanded;
                cx.notify();
            }));
        let mut widget = div()
            .debug_selector(|| "chat-todo".into())
            .w_full()
            .p(px(4.))
            .border_1()
            .border_b_0()
            .border_color(c.input_border)
            .rounded_t(px(m::INPUT_RADIUS))
            .bg(c.editor_background)
            .child(header);
        if expanded {
            let mut list = div().mt(px(2.)).flex().flex_col();
            for item in plan {
                let (g, color) = status_icon(item.status, &c);
                list = list.child(
                    div()
                        .debug_selector(|| "chat-todo-item".into())
                        .min_h(px(m::CONTROL_HEIGHT))
                        .px(px(4.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(codicon::glyph(g, px(m::ICON), color))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(c.foreground)
                                .child(SharedString::from(item.content.clone())),
                        ),
                );
            }
            widget = widget.child(list);
        }
        Some(widget.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(items: &[(&str, PlanStatus)]) -> Vec<PlanItem> {
        items
            .iter()
            .map(|(c, s)| PlanItem {
                content: c.to_string(),
                status: *s,
            })
            .collect()
    }

    #[test]
    fn titles_follow_vs_code() {
        use PlanStatus::*;
        let p = plan(&[("Read", Completed), ("Fix", InProgress), ("Test", Pending)]);
        assert_eq!(title(&p, false), (Some(InProgress), "Fix (2/3)".into()));
        assert_eq!(title(&p, true), (None, "Todos (1/3)".into()));
        let p = plan(&[("Read", Pending), ("Fix", Pending)]);
        assert_eq!(title(&p, false), (Some(Pending), "Read (1/2)".into()));
        assert_eq!(title(&p, true), (None, "Todos".into()));
        let p = plan(&[("Read", Completed), ("Fix", Completed)]);
        assert_eq!(title(&p, false), (None, "Todos (2/2)".into()));
    }
}
