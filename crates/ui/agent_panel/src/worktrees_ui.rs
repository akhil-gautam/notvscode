//! The worktrees page: the chats' session worktrees of the folder's repository, each with
//! Open, Merge (back) and Delete. VS Code has no such page; the strings are ours. Every git
//! command runs off the UI thread and never while the workspace is untrusted (a repository's
//! hooks and configuration can run programs; pre-audit T11-05). A result carries the page's
//! generation, so a stale one is dropped.
use crate::{
    codicon, metrics as m,
    panel::{AgentPanel, AgentPanelEvent, Page, PanelNotice, UNTRUSTED_NOTICE},
};
use gpui::{
    AnyElement, Context, ElementId, FontWeight, IntoElement, ParentElement, SharedString, Styled,
    Window, div, prelude::*, px,
};
use nv_agent_host::{DeleteOutcome, MergeBack, SessionWorktree, WorktreeError};
use nv_threads::NoticeLevel;
use std::path::PathBuf;

/// A row's buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowAction {
    Open,
    MergeBack,
    Delete,
}

/// The question a row asks before it acts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confirm {
    Delete { force: bool },
    MergeBack,
}

/// The listed worktrees, and the main checkout's branch (what a merge goes into).
#[derive(Clone, Debug, Default)]
pub(crate) struct WorktreePage {
    pub rows: Option<Vec<SessionWorktree>>,
    pub main_branch: Option<String>,
    /// Bumped by every load: an older load's rows are dropped.
    pub generation: u64,
    /// The row asking, and what.
    pub confirm: Option<(usize, Confirm)>,
    /// A merge or delete is running.
    pub working: bool,
}

/// The notice when the chat was deleted but its worktree has work (ours).
pub const KEPT_WORKTREE: &str = "The chat was deleted; its worktree has changes and was kept. \
                                 Remove it under Manage Worktrees.";

/// `1 commit` / `2 commits`.
fn commits(n: u32) -> String {
    if n == 1 {
        "1 commit".into()
    } else {
        format!("{n} commits")
    }
}

/// A row's state: `Clean`, `Has changes`, `N commit(s) not merged`, or both of the last two.
pub fn state_text(w: &SessionWorktree) -> String {
    match (w.dirty, w.ahead) {
        (false, 0) => "Clean".into(),
        (true, 0) => "Has changes".into(),
        (false, n) => format!("{} not merged", commits(n)),
        (true, n) => format!("Has changes, {} not merged", commits(n)),
    }
}

fn branch_of(w: &SessionWorktree) -> String {
    w.branch.clone().unwrap_or_else(|| "(no branch)".into())
}

/// The confirmation's question.
pub fn confirm_text(w: &SessionWorktree, confirm: Confirm, main: Option<&str>) -> String {
    match confirm {
        Confirm::MergeBack => format!(
            "Merge {} into {} and remove the worktree?",
            branch_of(w),
            main.unwrap_or("the current branch")
        ),
        Confirm::Delete { force: false } => {
            format!("Delete the worktree and branch {}?", branch_of(w))
        }
        Confirm::Delete { force: true } => {
            "It has uncommitted changes or commits that are not merged. Delete anyway?".into()
        }
    }
}

/// What a merge back says.
pub fn merge_notice(branch: &str, outcome: &MergeBack) -> PanelNotice {
    let (level, text) = match outcome {
        MergeBack::Merged => (NoticeLevel::Info, format!("Merged {branch}.")),
        MergeBack::UpToDate => (
            NoticeLevel::Info,
            "Already up to date; worktree removed.".to_string(),
        ),
        MergeBack::Conflicts(files) => (
            NoticeLevel::Warning,
            format!(
                "Merge stopped: conflicts in {}. The branch was kept.",
                files
                    .iter()
                    .map(|f| f.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ),
        MergeBack::MainTreeDirty => (
            NoticeLevel::Warning,
            "Merge stopped: your working tree has changes. Commit or stash them first.".to_string(),
        ),
    };
    PanelNotice { level, text }
}

enum Done {
    Deleted(Result<DeleteOutcome, WorktreeError>),
    Merged(Result<MergeBack, WorktreeError>),
}

impl AgentPanel {
    /// Git may run in the folder: false (with the trust notice, and the shell asked) while
    /// the workspace is untrusted.
    fn git_allowed(&mut self, cx: &mut Context<Self>) -> bool {
        if self.trusted() {
            return true;
        }
        if !self.notices.iter().any(|n| n.text == UNTRUSTED_NOTICE) {
            self.notices.push(PanelNotice {
                level: NoticeLevel::Error,
                text: UNTRUSTED_NOTICE.to_string(),
            });
        }
        cx.emit(AgentPanelEvent::TrustRequired);
        cx.notify();
        false
    }

    /// `workbench.action.chat.worktrees`: list the session worktrees (off the UI thread).
    pub fn show_worktrees(&mut self, cx: &mut Context<Self>) {
        if !self.git_allowed(cx) {
            return;
        }
        self.menu = None;
        self.page = Page::Worktrees;
        self.worktree_page.confirm = None;
        self.load_worktrees(cx);
        cx.notify();
    }

    fn load_worktrees(&mut self, cx: &mut Context<Self>) {
        self.worktree_page.generation += 1;
        let generation = self.worktree_page.generation;
        let cwd = self.cwd().to_path_buf();
        let store = self.store().cloned();
        let task = cx.background_spawn(async move {
            (
                nv_agent_host::session_worktrees(&cwd, store.as_ref()),
                nv_agent_host::current_branch(&cwd),
            )
        });
        cx.spawn(async move |this, cx| {
            let (rows, main) = task.await;
            crate::panel::update_panel(&this, cx, |this, cx| {
                if this.worktree_page.generation == generation {
                    this.worktree_page.rows = Some(rows);
                    this.worktree_page.main_branch = main;
                    cx.notify();
                }
            })
            .await;
        })
        .detach();
    }

    /// The listed worktrees; `None` until loaded.
    pub fn worktree_rows(&self) -> Option<&[SessionWorktree]> {
        self.worktree_page.rows.as_deref()
    }

    /// The row asking for confirmation, and its question.
    pub fn worktree_confirmation(&self) -> Option<(usize, String)> {
        let (ix, confirm) = self.worktree_page.confirm?;
        let w = self.worktree_page.rows.as_ref()?.get(ix)?;
        Some((
            ix,
            confirm_text(w, confirm, self.worktree_page.main_branch.as_deref()),
        ))
    }

    /// A row's button. Merge and Delete ask first ([`AgentPanel::confirm_worktree`]).
    pub fn worktree_action(
        &mut self,
        index: usize,
        action: RowAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(w) = self.worktree_rows().and_then(|r| r.get(index)).cloned() else {
            return;
        };
        match action {
            // A new window, as VS Code opens a worktree: this window's chats keep running.
            RowAction::Open => self.docs().open_folder(&w.path, window, cx),
            RowAction::MergeBack => {
                if self.refuse_if_worktree_in_use(&w.thread_id, cx) {
                    return;
                }
                self.worktree_page.confirm = Some((index, Confirm::MergeBack));
            }
            RowAction::Delete => {
                if self.refuse_if_worktree_in_use(&w.thread_id, cx) {
                    return;
                }
                self.worktree_page.confirm = Some((index, Confirm::Delete { force: false }));
            }
        }
        cx.notify();
    }

    /// Answer the open confirmation: `yes` runs it (off the UI thread), else it closes.
    pub fn confirm_worktree(&mut self, yes: bool, _window: &mut Window, cx: &mut Context<Self>) {
        let Some((index, confirm)) = self.worktree_page.confirm.take() else {
            return;
        };
        cx.notify();
        if !yes || self.worktree_page.working || !self.git_allowed(cx) {
            return;
        }
        let Some(w) = self.worktree_rows().and_then(|r| r.get(index)).cloned() else {
            return;
        };
        if self.refuse_if_worktree_in_use(&w.thread_id, cx) {
            return;
        }
        self.worktree_page.working = true;
        let generation = self.worktree_page.generation;
        let cwd = self.cwd().to_path_buf();
        let task = cx.background_spawn({
            let w = w.clone();
            async move {
                match confirm {
                    Confirm::Delete { force } => {
                        Done::Deleted(nv_agent_host::delete_session_worktree(&cwd, &w, force))
                    }
                    Confirm::MergeBack => Done::Merged(nv_agent_host::merge_back(&cwd, &w)),
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let done = task.await;
            crate::panel::update_panel(&this, cx, |this, cx| {
                this.worktree_page.working = false;
                this.worktree_done(generation, index, &w, done, cx)
            })
            .await;
        })
        .detach();
    }

    fn worktree_done(
        &mut self,
        generation: u64,
        index: usize,
        w: &SessionWorktree,
        done: Done,
        cx: &mut Context<Self>,
    ) {
        let error = |e: WorktreeError| PanelNotice {
            level: NoticeLevel::Error,
            text: e.to_string(),
        };
        match done {
            Done::Deleted(Ok(DeleteOutcome::NeedsForce { .. })) => {
                // Asked again, in the forced wording, if the page still lists it.
                if self.worktree_page.generation == generation && self.page == Page::Worktrees {
                    self.worktree_page.confirm = Some((index, Confirm::Delete { force: true }));
                }
            }
            Done::Deleted(Ok(DeleteOutcome::Deleted)) => {}
            Done::Deleted(Err(e)) | Done::Merged(Err(e)) => self.notices.push(error(e)),
            Done::Merged(Ok(outcome)) => self.notices.push(merge_notice(&branch_of(w), &outcome)),
        }
        if self.page == Page::Worktrees && self.worktree_page.confirm.is_none() {
            self.load_worktrees(cx);
        }
        cx.notify();
    }

    /// A deleted chat's worktree goes too, unless it has work (then a notice says it was
    /// kept). Off the UI thread, and not while untrusted (the worktree then stays).
    pub(crate) fn delete_chat_worktree(
        &mut self,
        thread_id: String,
        repo_cwd: PathBuf,
        cx: &mut Context<Self>,
    ) {
        if !self.trusted() {
            return;
        }
        let task = cx.background_spawn(async move {
            let w = nv_agent_host::session_worktrees(&repo_cwd, None)
                .into_iter()
                .find(|w| w.thread_id == thread_id)?;
            Some(nv_agent_host::delete_session_worktree(&repo_cwd, &w, false))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            crate::panel::update_panel(&this, cx, |this, cx| {
                match result {
                    Some(Ok(DeleteOutcome::NeedsForce { .. })) => this.notices.push(PanelNotice {
                        level: NoticeLevel::Warning,
                        text: KEPT_WORKTREE.to_string(),
                    }),
                    Some(Err(e)) => tracing::warn!("removing a deleted chat's worktree: {e}"),
                    _ => {}
                }
                cx.notify();
            })
            .await;
        })
        .detach();
    }

    pub(crate) fn render_worktrees(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = self.colors;
        let header = div()
            .flex_none()
            .h(px(m::CONTROL_HEIGHT + 6.))
            .px(px(m::ITEM_PADDING_X - 4.))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .id("chat-worktrees-back")
                    .debug_selector(|| "chat-worktrees-back".into())
                    .size(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(m::RADIUS_SMALL))
                    .cursor_pointer()
                    .hover(move |s| s.bg(c.hover))
                    .child(codicon::glyph(codicon::ARROW_LEFT, px(m::ICON), c.icon))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.page = Page::Chat;
                        this.worktree_page.confirm = None;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.foreground)
                    .child("Worktrees"),
            );
        let mut list = div()
            .id("chat-worktrees")
            .debug_selector(|| "chat-worktrees".into())
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .py(px(4.));
        let rows: &[SessionWorktree] = self.worktree_page.rows.as_deref().unwrap_or(&[]);
        let confirm = self.worktree_page.confirm;
        for (i, w) in rows.iter().enumerate() {
            let title = w
                .title
                .clone()
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| {
                    if w.title.is_none() {
                        "Deleted chat".into()
                    } else {
                        "New Chat".into()
                    }
                });
            let button = |name: &'static str, glyph: char, action: RowAction| {
                div()
                    .id(ElementId::NamedInteger(name.into(), i as u64))
                    .debug_selector(move || format!("{name}-{i}"))
                    .size(px(20.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(m::RADIUS_SMALL))
                    .cursor_pointer()
                    .hover(move |s| s.bg(c.hover))
                    .child(codicon::glyph(glyph, px(m::ICON), c.icon))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.worktree_action(i, action, window, cx)
                    }))
            };
            let mut row = div()
                .id(ElementId::NamedInteger(
                    "chat-worktree-row".into(),
                    i as u64,
                ))
                .debug_selector(move || format!("chat-worktree-row-{i}"))
                .mx(px(4.))
                .px(px(m::ITEM_PADDING_X - 4.))
                .py(px(4.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_color(c.foreground)
                                .child(SharedString::from(title)),
                        )
                        .child(button(
                            "chat-worktree-open",
                            codicon::FOLDER_OPENED,
                            RowAction::Open,
                        ))
                        .child(button(
                            "chat-worktree-merge",
                            codicon::GIT_MERGE,
                            RowAction::MergeBack,
                        ))
                        .child(button(
                            "chat-worktree-delete",
                            codicon::TRASH,
                            RowAction::Delete,
                        )),
                )
                .child(
                    div()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(m::LABEL_FONT_SIZE))
                        .text_color(c.description)
                        .child(SharedString::from(format!(
                            "{} · {}",
                            branch_of(w),
                            state_text(w)
                        ))),
                );
            if let Some((ix, ask)) = confirm
                && ix == i
            {
                let yes = match ask {
                    Confirm::MergeBack => "Merge",
                    Confirm::Delete { .. } => "Delete",
                };
                let text = confirm_text(w, ask, self.worktree_page.main_branch.as_deref());
                row = row.child(
                    div()
                        .debug_selector(|| "chat-worktree-confirm".into())
                        .pt(px(4.))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_color(c.foreground)
                                .child(SharedString::from(text)),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(6.))
                                .child(self.confirm_button(
                                    "chat-worktree-confirm-yes",
                                    yes,
                                    true,
                                    cx,
                                ))
                                .child(self.confirm_button(
                                    "chat-worktree-confirm-no",
                                    "Cancel",
                                    false,
                                    cx,
                                )),
                        ),
                );
            }
            list = list.child(row);
        }
        for n in &self.notices {
            list = list.child(
                div()
                    .debug_selector(|| "chat-notice".into())
                    .px(px(m::ITEM_PADDING_X))
                    .py(px(m::ITEM_PADDING_Y))
                    .text_color(c.foreground)
                    .child(SharedString::from(n.text.clone())),
            );
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(header)
            .child(list)
            .into_any_element()
    }

    fn confirm_button(
        &self,
        id: &'static str,
        label: &'static str,
        primary: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let c = self.colors;
        let (bg, fg, hover) = if primary {
            (c.button_background, c.button_foreground, c.button_hover)
        } else {
            (
                c.secondary_background,
                c.secondary_foreground,
                c.secondary_hover,
            )
        };
        div()
            .id(id)
            .debug_selector(move || id.into())
            .px(px(8.))
            .h(px(22.))
            .flex()
            .items_center()
            .rounded(px(m::RADIUS_SMALL))
            .bg(bg)
            .text_color(fg)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .child(label)
            .on_click(
                cx.listener(move |this, _, window, cx| this.confirm_worktree(primary, window, cx)),
            )
    }
}
