//! Past chats: the threads in the store, newest first, in VS Code's agent-session sections
//! (Today, Yesterday, Last 7 days, Older) with its relative times ("5 mins ago").
use crate::{codicon, metrics as m, panel::AgentPanel};
use gpui::{
    AnyElement, Context, ElementId, FontWeight, IntoElement, ParentElement, SharedString, Styled,
    div, prelude::*, px,
};
use nv_agent_host::{ReviewGuard, ThreadClaim};
use nv_threads::ThreadSummary;

/// Deleting a chat whose agent runs in the background (ours).
pub const STILL_RUNNING: &str =
    "This chat is still running in the background. Open it and stop it before deleting it.";
/// The notice when opening a chat that has a live session in another window of this process
/// (ours: every notvscode window shares one process and one log, so one registry guards it).
pub const OPEN_IN_OTHER_WINDOW: &str = "This chat is open in another window.";
/// The notice when a worktree is merged or deleted while its chat has edits to review (ours:
/// VS Code has no session worktrees).
pub const EDITS_TO_REVIEW: &str = "This chat has edits to review in its worktree. Keep or undo them before merging or deleting the worktree.";

const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;
const WEEK: u64 = 7 * DAY;
const MONTH: u64 = 30 * DAY;
const YEAR: u64 = 365 * DAY;

/// VS Code's `fromNow(date, true)`: how long ago, in its short units.
pub fn from_now(elapsed_ms: u64) -> String {
    let secs = elapsed_ms / 1000;
    if secs < 30 {
        return "now".to_string();
    }
    let (n, one, many) = if secs < MINUTE {
        (secs, "sec", "secs")
    } else if secs < HOUR {
        (secs / MINUTE, "min", "mins")
    } else if secs < DAY {
        (secs / HOUR, "hr", "hrs")
    } else if secs < WEEK {
        (secs / DAY, "day", "days")
    } else if secs < MONTH {
        (secs / WEEK, "wk", "wks")
    } else if secs < YEAR {
        (secs / MONTH, "mo", "mos")
    } else {
        (secs / YEAR, "yr", "yrs")
    };
    format!("{n} {} ago", if n == 1 { one } else { many })
}

/// The agent-sessions section a thread updated at `at` falls in, `today` being the start of
/// the local day (ms).
pub fn section(at: u64, today: u64) -> &'static str {
    let day = DAY * 1000;
    if at >= today {
        "Today"
    } else if at >= today.saturating_sub(day) {
        "Yesterday"
    } else if at >= today.saturating_sub(7 * day) {
        "Last 7 days"
    } else {
        "Older"
    }
}

/// The start of today, local time, in ms since the epoch.
fn start_of_today() -> u64 {
    use chrono::{Local, TimeZone};
    let now = Local::now();
    now.date_naive()
        .and_hms_opt(0, 0, 0)
        .and_then(|midnight| Local.from_local_datetime(&midnight).earliest())
        .map(|t| t.timestamp_millis().max(0) as u64)
        .unwrap_or(0)
}

impl AgentPanel {
    /// `workbench.action.chat.history`: list past chats; run again, back to the chat. With
    /// room for them beside the chat it shows or hides them there.
    pub fn show_history(&mut self, cx: &mut Context<Self>) {
        if self.sessions_fit() {
            self.toggle_sessions(cx);
            return;
        }
        if self.page == crate::panel::Page::History {
            self.page = crate::panel::Page::Chat;
            cx.notify();
            return;
        }
        self.page = crate::panel::Page::History;
        self.refresh_history(cx);
        cx.notify();
    }

    /// The past chats as last listed, newest first; `None` until the list has loaded.
    pub fn history(&self) -> Option<&[ThreadSummary]> {
        self.history.as_deref()
    }

    pub(crate) fn refresh_history(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.store().cloned() else {
            self.history = Some(Vec::new());
            return;
        };
        let task = cx.background_spawn(async move { store.list() });
        cx.spawn(async move |this, cx| {
            let list = task.await;
            crate::panel::update_panel(&this, cx, |this, cx| {
                this.history = Some(list);
                cx.notify();
            })
            .await;
        })
        .detach();
    }

    /// Continue a past chat: it becomes the panel's thread, with its last agent picked. A
    /// chat running in the background comes forward as it is (one session per thread: two
    /// writers would corrupt its log).
    pub fn open_thread(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.thread().id == id {
            self.page = crate::panel::Page::Chat;
            cx.notify();
            return;
        }
        if let Some(ix) = self.background.iter().position(|c| c.thread().id == id) {
            self.swap_in(ix, cx);
            return;
        }
        let Some(store) = self.store().cloned() else {
            return;
        };
        if ThreadClaim::is_claimed(store.dir(), id) {
            self.notices.push(crate::panel::PanelNotice {
                level: nv_threads::NoticeLevel::Error,
                text: OPEN_IN_OTHER_WINDOW.to_string(),
            });
            cx.notify();
            return;
        }
        match store.load(id) {
            Ok(thread) => {
                let agent = thread.current_agent().map(|r| r.agent_id.clone());
                if !self.show_thread(thread, cx) {
                    // Too many chats run: the notice says so, and the list stays.
                    return;
                }
                self.forget_finished(id);
                if let Some(agent) = agent {
                    self.set_agent(&agent, cx);
                }
            }
            Err(e) => self.notices.push(crate::panel::PanelNotice {
                level: nv_threads::NoticeLevel::Error,
                text: format!("Could not open the chat: {e}"),
            }),
        }
        self.page = crate::panel::Page::Chat;
        cx.notify();
    }

    /// Refuse an action on `id` if a live chat is using it: one of ours shows
    /// [`STILL_RUNNING`]; one claimed by a session in another window shows
    /// [`OPEN_IN_OTHER_WINDOW`]. When `include_current` is true, checks the foreground
    /// chat as well as background chats.
    pub(crate) fn refuse_if_live(
        &mut self,
        id: &str,
        include_current: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let live = (include_current && self.current.is_live() && self.current.thread().id == id)
            || self
                .background
                .iter()
                .any(|c| c.is_live() && c.thread().id == id);
        if live {
            self.notices.push(crate::panel::PanelNotice {
                level: nv_threads::NoticeLevel::Error,
                text: STILL_RUNNING.to_string(),
            });
            cx.notify();
            return true;
        }
        let claimed_elsewhere = self.store().is_some_and(|store| {
            let own: Vec<u64> = std::iter::once(&self.current)
                .chain(self.background.iter())
                .filter_map(|c| c.session().and_then(|s| s.claim_token()))
                .collect();
            ThreadClaim::is_claimed_by_other(store.dir(), id, &own)
        });
        if !claimed_elsewhere {
            return false;
        }
        self.notices.push(crate::panel::PanelNotice {
            level: nv_threads::NoticeLevel::Error,
            text: OPEN_IN_OTHER_WINDOW.to_string(),
        });
        cx.notify();
        true
    }

    /// Refuse merging or deleting `id`'s worktree while a chat uses it: one that runs
    /// ([`Self::refuse_if_live`]), or one kept with edits to review here or in another
    /// window, whose Keep or Undo would then reach a tree that is gone ([`EDITS_TO_REVIEW`]).
    pub(crate) fn refuse_if_worktree_in_use(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        if self.refuse_if_live(id, true, cx) {
            return true;
        }
        let kept = std::iter::once(&self.current)
            .chain(&self.background)
            .any(|c| c.thread().id == id && c.has_pending_review());
        let kept_elsewhere = self
            .store()
            .is_some_and(|s| ReviewGuard::is_kept(s.dir(), id));
        if !kept && !kept_elsewhere {
            return false;
        }
        self.notices.push(crate::panel::PanelNotice {
            level: nv_threads::NoticeLevel::Error,
            text: EDITS_TO_REVIEW.to_string(),
        });
        cx.notify();
        true
    }

    /// Delete a past chat; the open one starts over empty. A chat whose agent runs in the
    /// background is not deleted (its session still writes the thread's log): the notice
    /// says to stop it first (pre-audit T10-05).
    pub fn delete_thread(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(store) = self.store().cloned() else {
            return;
        };
        if self.refuse_if_live(id, false, cx) {
            return;
        }
        let own_kept = std::iter::once(&self.current)
            .chain(&self.background)
            .any(|c| c.thread().id == id && c.has_pending_review());
        if !own_kept && ReviewGuard::is_kept(store.dir(), id) {
            self.notices.push(crate::panel::PanelNotice {
                level: nv_threads::NoticeLevel::Error,
                text: OPEN_IN_OTHER_WINDOW.to_string(),
            });
            cx.notify();
            return;
        }
        if let Some(ix) = self.background.iter().position(|c| c.thread().id == id) {
            // Finished, kept for its review: the user deletes it with its pending edits.
            self.background.remove(ix);
        }
        // Its worktree goes too, unless it has work (pre-audit T12-03).
        let worktree = if self.thread().id == id {
            Some(self.thread().clone())
        } else {
            store.load(id).ok()
        }
        .filter(|t| t.worktree.is_some())
        .map(|t| t.cwd);
        if self.thread().id == id {
            // Stopped before its file goes, so nothing writes the log afterwards. The user is
            // in the list: they stay there.
            let page = self.page;
            self.stop_current();
            self.clear_thread(cx);
            self.page = page;
        }
        self.forget_finished(id);
        if let Err(e) = store.delete(id) {
            tracing::warn!("delete thread {id}: {e}");
        }
        if let Some(repo) = worktree {
            self.delete_chat_worktree(id.to_string(), repo, cx);
        }
        if let Some(list) = &mut self.history {
            list.retain(|t| t.id != id);
        }
        cx.notify();
    }

    pub(crate) fn render_history(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = self.colors;
        let now = nv_threads::now_ms();
        let today = start_of_today();
        let mut list = div()
            .id("chat-history")
            .debug_selector(|| "chat-history".into())
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .py(px(4.));
        let threads: &[ThreadSummary] = self.history.as_deref().unwrap_or(&[]);
        let mut last_section = "";
        for (i, t) in threads.iter().enumerate() {
            let s = section(t.updated_at, today);
            if s != last_section {
                last_section = s;
                list = list.child(
                    div()
                        .h(px(m::CONTROL_HEIGHT))
                        .px(px(m::ITEM_PADDING_X))
                        .flex()
                        .items_center()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c.description)
                        .child(s),
                );
            }
            let id = t.id.clone();
            let id2 = t.id.clone();
            let title = if t.title.is_empty() {
                // `New Chat`
                "New Chat".to_string()
            } else {
                t.title.clone()
            };
            let detail = match &t.agent_name {
                Some(agent) => format!("{agent} · {}", from_now(now.saturating_sub(t.updated_at))),
                None => from_now(now.saturating_sub(t.updated_at)),
            };
            let current = t.id == self.thread().id;
            let status = self.status_of(&t.id);
            list = list.child(
                div()
                    .id(ElementId::NamedInteger("chat-history-row".into(), i as u64))
                    .debug_selector(move || format!("chat-history-row-{i}"))
                    .group("history-row")
                    .mx(px(4.))
                    .px(px(m::ITEM_PADDING_X - 4.))
                    .py(px(4.))
                    .rounded(px(m::RADIUS_SMALL))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .cursor_pointer()
                    .when(current, |d| d.bg(c.hover))
                    .hover(move |s| s.bg(c.hover))
                    .child(codicon::glyph(codicon::CHAT_SPARKLE, px(m::ICON), c.icon))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_color(c.foreground)
                                    .child(SharedString::from(title)),
                            )
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(m::LABEL_FONT_SIZE))
                                    .text_color(c.description)
                                    .child(SharedString::from(detail)),
                            ),
                    )
                    .when_some(status, |row, status| {
                        // Right-aligned in the description color; Needs Input stands out in
                        // the permission prompt's warning color (VS Code's `needs-input`).
                        let color = if status == crate::chats::ChatStatus::NeedsInput {
                            c.warning
                        } else {
                            c.description
                        };
                        row.child(
                            div()
                                .debug_selector(move || format!("chat-history-status-{i}"))
                                .flex_none()
                                .text_size(px(m::LABEL_FONT_SIZE))
                                .text_color(color)
                                .child(status.label()),
                        )
                    })
                    .child(
                        div()
                            .id(ElementId::NamedInteger(
                                "chat-history-delete".into(),
                                i as u64,
                            ))
                            .debug_selector(move || format!("chat-history-delete-{i}"))
                            .size(px(20.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(m::RADIUS_SMALL))
                            .invisible()
                            .group_hover("history-row", |s| s.visible())
                            .hover(move |s| s.bg(c.hover))
                            .child(codicon::glyph(codicon::TRASH, px(m::ICON), c.icon))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.delete_thread(&id2, cx)
                            })),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.open_thread(&id, cx))),
            );
        }
        list.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_now_speaks_vs_code() {
        assert_eq!(from_now(10_000), "now");
        assert_eq!(from_now(45_000), "45 secs ago");
        assert_eq!(from_now(61_000), "1 min ago");
        assert_eq!(from_now(5 * 60_000), "5 mins ago");
        assert_eq!(from_now(3 * 3_600_000), "3 hrs ago");
        assert_eq!(from_now(26 * 3_600_000), "1 day ago");
        assert_eq!(from_now(15 * 86_400_000), "2 wks ago");
        assert_eq!(from_now(400 * 86_400_000), "1 yr ago");
    }

    #[test]
    fn sections_by_local_day() {
        let today = 10 * 86_400_000;
        assert_eq!(section(today + 5, today), "Today");
        assert_eq!(section(today - 5, today), "Yesterday");
        assert_eq!(section(today - 3 * 86_400_000, today), "Last 7 days");
        assert_eq!(section(today - 9 * 86_400_000, today), "Older");
    }
}
