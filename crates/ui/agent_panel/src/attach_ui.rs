//! The next message's attachments in the panel: the `#` / `@` mention picker above the input,
//! the pills in the input, and pasted images. VS Code's `#` completes context variables in
//! the input editor (`tip.attachFiles`); `@` for files is the Claude Code convention (pre-audit
//! T13-07). The model is `nv_chat::attachment` / `nv_chat::mention`.
use crate::{
    codicon, metrics as m,
    panel::{AgentPanel, AgentPanelEvent, PanelNotice},
};
use gpui::{
    AnyElement, Context, ElementId, IntoElement, KeyDownEvent, ParentElement, SharedString, Styled,
    deferred, div, prelude::*, px,
};
use nv_chat::{
    attachment::{AddResult, Attachment, MAX_ATTACHMENTS},
    mention::{self, Mention, SpecialItem, Trigger},
};
use nv_threads::NoticeLevel;
use std::path::PathBuf;

/// `chat.attachment.clearButton` "Remove from context" (1.143.0 13615).
pub const REMOVE_ATTACHMENT_TOOLTIP: &str = "Remove from context";

/// A key for a menu over the input (the mention picker, the `/` menu): Up / Down move, Enter
/// or Tab accept, Escape dismisses; with no modifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuNav {
    Up,
    Down,
    Accept,
    Dismiss,
}

impl MenuNav {
    pub(crate) fn of(ev: &KeyDownEvent) -> Option<MenuNav> {
        let m = ev.keystroke.modifiers;
        if m.control || m.alt || m.platform || m.shift || m.function {
            return None;
        }
        Some(match ev.keystroke.key.as_str() {
            "up" => MenuNav::Up,
            "down" => MenuNav::Down,
            "enter" | "tab" => MenuNav::Accept,
            "escape" => MenuNav::Dismiss,
            _ => return None,
        })
    }

    /// `selected` moved by `delta` over `len` items, wrapping.
    pub(crate) fn step(selected: usize, delta: i32, len: usize) -> usize {
        (selected as i32 + delta).rem_euclid(len.max(1) as i32) as usize
    }
}

/// The picker lists at most this many items (ours).
pub const MENTION_ITEMS: usize = 8;
/// `#selection` with no selection in an editor (ours).
pub const NO_SELECTION: &str = "Select some text in an editor first.";
/// A pasted image an agent cannot take (ours; pre-audit T15-05).
pub const UNSUPPORTED_IMAGE: &str =
    "That image format is not supported (use PNG, JPEG, GIF or WebP).";
/// The attachment set is full (ours).
pub const TOO_MANY_ATTACHMENTS: &str = "A message can have at most 32 attachments.";
/// nls `tip.attachFiles` (1.143.0 15277; 1.141.0 13304).
pub const ATTACH_TIP: &str =
    "Reference files or folders with # to give the agent more context about the task.";

const _: () = assert!(MAX_ATTACHMENTS == 32);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MentionItem {
    Special(SpecialItem),
    Path(PathBuf),
}

impl MentionItem {
    /// The row's text: the special item's word, or the file name.
    pub fn label(&self) -> String {
        match self {
            MentionItem::Special(s) => s.word().to_string(),
            MentionItem::Path(p) => p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.display().to_string()),
        }
    }
}

/// The open mention picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MentionState {
    pub mention: Mention,
    pub items: Vec<MentionItem>,
    pub selected: usize,
}

impl AgentPanel {
    /// Attach `a` to the next message. A refusal other than a duplicate is a notice.
    pub fn attach(&mut self, a: Attachment, cx: &mut Context<Self>) -> AddResult {
        let result = self.attachments.add(a);
        let notice = match &result {
            AddResult::Added | AddResult::Duplicate => None,
            AddResult::Full => Some(TOO_MANY_ATTACHMENTS.to_string()),
            AddResult::TooLarge(text) | AddResult::OverBudget(text) => Some(text.clone()),
        };
        if let Some(text) = notice {
            self.notice(NoticeLevel::Warning, text);
        }
        cx.emit(AgentPanelEvent::ContextChanged);
        cx.notify();
        result
    }

    pub fn attachments(&self) -> &[Attachment] {
        self.attachments.items()
    }

    pub fn remove_attachment(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.attachments.remove(index).is_some() {
            cx.emit(AgentPanelEvent::ContextChanged);
            cx.notify();
        }
    }

    /// Drop File, Folder, and Selection pills whose file or folder was deleted on disk, as
    /// VS Code's `ChatAttachmentModel._watchAttachment` does (1.143.0
    /// `workbench.desktop.main.js` offset 10356898: `r.contains(t, 2)` -> `updateContext`).
    /// A rescan infers deletions from missing paths; it never drops a pill for a document
    /// that is still open with unsaved changes (a file never written to disk never had a
    /// DELETED event).
    pub fn drop_deleted_attachments(
        &mut self,
        paths: &[PathBuf],
        rescan: bool,
        unsaved: &[PathBuf],
        cx: &mut Context<Self>,
    ) {
        if self.attachments.is_empty() || (!rescan && paths.is_empty()) {
            return;
        }
        let changed = self.attachments.retain(|a| match a.file_path() {
            Some(p) if rescan || paths.iter().any(|c| path_matches_change(p, c)) => {
                (rescan && unsaved.iter().any(|u| path_matches_change(p, u))) || p.exists()
            }
            _ => true,
        });
        if changed {
            cx.emit(AgentPanelEvent::ContextChanged);
            cx.notify();
        }
    }

    /// The open mention picker.
    pub fn mention(&self) -> Option<&MentionState> {
        self.mention_state.as_ref()
    }

    pub fn mention_move(&mut self, delta: i32, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.mention_state {
            s.selected = MenuNav::step(s.selected, delta, s.items.len());
            cx.notify();
        }
    }

    /// Take the selected item: the mention's text leaves the input and the item is attached.
    pub fn mention_accept(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.mention_state.take() else {
            return;
        };
        let Some(item) = state.items.get(state.selected).cloned() else {
            return;
        };
        let (text, cursor) = {
            let input = self.input.read(cx);
            mention::remove_mention(input.text(), &state.mention, input.cursor())
        };
        self.input
            .update(cx, |i, cx| i.set_text_with_cursor(&text, cursor, cx));
        let docs = self.docs();
        match item {
            MentionItem::Special(SpecialItem::Selection) => match docs.active_selection(cx) {
                Some(a) => {
                    self.attach(a, cx);
                }
                None => self.notice(NoticeLevel::Info, NO_SELECTION.to_string()),
            },
            MentionItem::Special(SpecialItem::Problems) => {
                let path = docs.active_file(cx);
                let lines = docs.problems(path.as_deref(), cx);
                self.attach(Attachment::Problems { path, lines }, cx);
            }
            MentionItem::Path(path) => {
                // One stat, when the item is taken.
                let a = if path.is_dir() {
                    Attachment::Folder { path }
                } else {
                    Attachment::File { path }
                };
                self.attach(a, cx);
            }
        }
        cx.emit(AgentPanelEvent::ContextChanged);
        cx.notify();
    }

    /// Close the picker; it stays closed for this mention.
    pub fn mention_dismiss(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = self.mention_state.take() {
            self.mention_dismissed = Some(s.mention.start);
            cx.emit(AgentPanelEvent::ContextChanged);
            cx.notify();
        }
    }

    /// The input's text or cursor changed: open, refresh or close the picker.
    pub(crate) fn update_mention(&mut self, cx: &mut Context<Self>) {
        let found = {
            let input = self.input.read(cx);
            if input.selection().is_empty() {
                mention::active_mention(input.text(), input.cursor())
            } else {
                None
            }
        };
        let was_open = self.mention_state.is_some();
        match found {
            None => {
                self.mention_dismissed = None;
                self.mention_state = None;
            }
            Some(found) if self.mention_dismissed == Some(found.start) => {
                self.mention_state = None;
            }
            Some(found) => {
                if self
                    .mention_state
                    .as_ref()
                    .is_some_and(|s| s.mention == found)
                {
                    return;
                }
                self.mention_dismissed = None;
                let mut items: Vec<MentionItem> = Vec::new();
                if found.trigger == Trigger::Hash {
                    items.extend(
                        mention::special_items(&found.query)
                            .into_iter()
                            .map(MentionItem::Special),
                    );
                }
                let files = self.docs().workspace_files(&found.query, MENTION_ITEMS, cx);
                items.extend(files.into_iter().map(MentionItem::Path));
                items.truncate(MENTION_ITEMS);
                self.mention_state = (!items.is_empty()).then_some(MentionState {
                    mention: found,
                    items,
                    selected: 0,
                });
            }
        }
        if was_open != self.mention_state.is_some() {
            cx.emit(AgentPanelEvent::ContextChanged);
        }
        cx.notify();
    }

    /// The picker's keys, ahead of the input's: Up / Down move, Enter or Tab accept, Escape
    /// dismisses. Whether the key was taken.
    pub(crate) fn mention_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if self.mention_state.is_none() {
            return false;
        }
        match MenuNav::of(ev) {
            Some(MenuNav::Up) => self.mention_move(-1, cx),
            Some(MenuNav::Down) => self.mention_move(1, cx),
            Some(MenuNav::Accept) => self.mention_accept(cx),
            Some(MenuNav::Dismiss) => self.mention_dismiss(cx),
            None => return false,
        }
        true
    }

    /// A pasted image: attached as `Pasted Image` (numbered after the first).
    pub(crate) fn paste_image(&mut self, mime: String, data: Vec<u8>, cx: &mut Context<Self>) {
        let name = self.attachments.pasted_image_name();
        self.attach(Attachment::Image { name, mime, data }, cx);
    }

    pub(crate) fn notice(&mut self, level: NoticeLevel, text: String) {
        if !self.notices.iter().any(|n| n.text == text) {
            self.notices.push(PanelNotice { level, text });
        }
    }

    /// The pills row at the top of the input (`chat-attachments`), hidden when empty.
    pub(crate) fn render_attachments(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.attachments.is_empty() {
            return None;
        }
        let c = self.colors;
        let mut row = div()
            .debug_selector(|| "chat-attachments".into())
            .w_full()
            .pt(px(4.))
            .flex()
            .flex_wrap()
            .gap(px(4.));
        for (i, a) in self.attachments.items().iter().enumerate() {
            let glyph = match a {
                Attachment::File { .. } => codicon::FILE,
                Attachment::Folder { .. } => codicon::FOLDER,
                Attachment::Selection { .. } => codicon::FILE_CODE,
                Attachment::Problems { .. } => codicon::WARNING,
                Attachment::Image { .. } => codicon::FILE_MEDIA,
            };
            let pill = format!("chat-attachment-{i}");
            let remove = format!("chat-attachment-remove-{i}");
            let tip = self.tooltip.clone();
            row = row.child(
                div()
                    .debug_selector(move || pill.clone())
                    .h(px(m::CONTROL_HEIGHT))
                    .max_w_full()
                    .pl(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .border_1()
                    .border_color(c.input_border)
                    .rounded(px(m::RADIUS_SMALL))
                    .text_size(px(m::LABEL_FONT_SIZE))
                    .child(codicon::glyph(glyph, px(m::COMPACT_ICON), c.icon))
                    .child(
                        div()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(SharedString::from(a.label())),
                    )
                    // `chat.attachment.clearButton` "Remove from context" (1.143.0 13615).
                    .child(
                        div()
                            .id(ElementId::NamedInteger(
                                "chat-attachment-remove".into(),
                                i as u64,
                            ))
                            .debug_selector(move || remove.clone())
                            .size(px(m::CONTROL_HEIGHT - 4.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(m::RADIUS_XSMALL))
                            .cursor_pointer()
                            .hover(|d| d.bg(c.hover))
                            .child(codicon::glyph(codicon::CLOSE, px(m::COMPACT_ICON), c.icon))
                            .when_some(tip, move |d, tip| {
                                d.tooltip(move |_, cx| tip(REMOVE_ATTACHMENT_TOOLTIP, cx))
                            })
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.remove_attachment(i, cx)),
                            ),
                    ),
            );
        }
        Some(row.into_any_element())
    }

    /// The mention picker, above the input.
    pub(crate) fn render_mention(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = self.mention_state.as_ref()?;
        let c = self.colors;
        let mut list = div()
            .debug_selector(|| "chat-mention-picker".into())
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
        for (i, item) in state.items.iter().enumerate() {
            let selector = format!("chat-mention-item-{i}");
            let (glyph, detail) = match item {
                MentionItem::Special(SpecialItem::Selection) => (codicon::FILE_CODE, None),
                MentionItem::Special(SpecialItem::Problems) => (codicon::WARNING, None),
                // No file system call per frame: the kind is settled when it is taken.
                MentionItem::Path(p) => {
                    (codicon::FILE, p.parent().map(|d| d.display().to_string()))
                }
            };
            let hl = i == state.selected;
            list = list.child(
                div()
                    .id(ElementId::NamedInteger(
                        "chat-mention-item".into(),
                        i as u64,
                    ))
                    .debug_selector(move || selector.clone())
                    .mx(px(4.))
                    .h(px(22.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(m::RADIUS_SMALL))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .when(hl, |d| {
                        d.bg(c.menu_selection)
                            .text_color(c.menu_selection_foreground)
                    })
                    .child(codicon::glyph(glyph, px(m::ICON), c.icon))
                    .child(SharedString::from(item.label()))
                    .children(detail.map(|d| {
                        div()
                            .text_size(px(m::LABEL_FONT_SIZE))
                            .text_color(c.description)
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(SharedString::from(d))
                    }))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(s) = &mut this.mention_state {
                            s.selected = i;
                        }
                        this.mention_accept(cx);
                    })),
            );
        }
        Some(deferred(list).with_priority(1).into_any_element())
    }
}

fn path_matches_change(attachment: &std::path::Path, changed: &std::path::Path) -> bool {
    if attachment == changed || attachment.starts_with(changed) {
        return true;
    }
    #[cfg(target_os = "macos")]
    {
        fn norm(p: &std::path::Path) -> &std::path::Path {
            p.strip_prefix("/private")
                .or_else(|_| p.strip_prefix("/"))
                .unwrap_or(p)
        }
        let a = norm(attachment);
        let c = norm(changed);
        a == c || a.starts_with(c)
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}
