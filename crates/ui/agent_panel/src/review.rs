//! What the agent changed, for the user to keep or undo: VS Code's working set on the chat
//! input ("2 files changed +12 -3", Keep, Undo), its file list, and under each file its
//! hunks with their own Keep and Undo; and the tool confirmation (Allow, Always Allow, Deny).
use crate::{codicon, metrics as m, panel::AgentPanel};
use gpui::{
    AnyElement, Context, ElementId, FontWeight, Hsla, IntoElement, ParentElement, SharedString,
    Styled, div, prelude::*, px,
};
use nv_acp::schema::v1::PermissionOptionKind;
use nv_agent_host::{PermissionPrompt, ReviewDecision};
use nv_chat::working_set::{self, ChangedFile};
use std::path::{Path, PathBuf};

/// Lines of a hunk the list shows before eliding.
const HUNK_LINES: usize = 8;

/// Maximum height of a confirmation section's scroll box, in pixels, and how many of its
/// 16 px lines fit inside it with padding and borders.
const SECTION_MAX_H: f32 = 200.;
const SECTION_MAX_VISIBLE_LINES: usize = 11;

fn estimated_visual_lines(text: &str, handle: &gpui::ScrollHandle, code: bool) -> usize {
    let mut width = f32::from(handle.bounds().size.width);
    if width <= 20. {
        width = 250.;
    }
    let char_w = if code { 6.62 } else { 6.4 };
    let cols = (((width - 14.) / char_w) as usize).max(8);
    text.split('\n')
        .map(|line| line.chars().count().max(1).div_ceil(cols).max(1))
        .sum()
}

/// The visible line shown under a section whose content overflows its scroll box.
fn section_overflow_hint(text: &str, code: bool, handle: &gpui::ScrollHandle) -> Option<String> {
    let visual = estimated_visual_lines(text, handle, code);
    if handle.max_offset().y > px(0.5) || visual > SECTION_MAX_VISIBLE_LINES {
        let n = text.split('\n').count().max(visual);
        Some(format!("Scroll to see all {n} lines"))
    } else {
        None
    }
}

/// A text button as `.monaco-text-button` draws it (12 px, 4 px radius), primary or secondary.
pub(crate) fn text_button(
    panel: &AgentPanel,
    id: impl Into<ElementId>,
    selector: &'static str,
    label: impl Into<SharedString>,
    primary: bool,
) -> gpui::Stateful<gpui::Div> {
    let c = panel.colors;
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
        .debug_selector(move || selector.into())
        .flex_none()
        .min_w(px(60.))
        .max_w_full()
        .h(px(26.))
        .px(px(8.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(m::RADIUS_SMALL))
        .border_1()
        .border_color(if primary {
            gpui::transparent_black()
        } else {
            c.secondary_border
        })
        .bg(bg)
        .text_color(fg)
        .text_size(px(m::LABEL_FONT_SIZE))
        .line_height(px(16.))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(label.into()),
        )
}

/// The confirmation header's title, with invisible controls made visible and on one line.
fn header_title_text(title: &str) -> String {
    nv_display::visible_controls(title, false)
}

/// The confirmation's buttons: the agent's own options, in its order, with its labels (controls
/// made visible). The first one-time allow (else the first allow) is the primary button.
fn confirmation_buttons(prompt: &PermissionPrompt) -> Vec<(&'static str, String, &str, bool)> {
    use PermissionOptionKind as K;
    let primary = prompt
        .options
        .iter()
        .position(|o| o.kind == K::AllowOnce)
        .or_else(|| prompt.options.iter().position(|o| o.kind == K::AllowAlways));
    prompt
        .options
        .iter()
        .enumerate()
        .map(|(i, o)| {
            let selector = match o.kind {
                K::AllowOnce => "chat-allow",
                K::AllowAlways => "chat-allow-always",
                K::RejectOnce => "chat-deny",
                K::RejectAlways => "chat-deny-always",
                // A kind from a newer protocol: shown, never primary.
                _ => "chat-permission-option",
            };
            (
                selector,
                nv_display::visible_controls(&o.name, false),
                o.id.as_str(),
                primary == Some(i),
            )
        })
        .collect()
}

impl AgentPanel {
    /// `(label, text)` of every detail section drawn on each open confirmation card.
    pub fn confirmation_details(&self) -> Vec<Vec<(String, String)>> {
        self.session()
            .map(|s| {
                s.permissions()
                    .iter()
                    .map(|p| {
                        p.sections()
                            .into_iter()
                            .map(|sec| (sec.label, sec.text))
                            .collect()
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The overflow hint lines currently shown on confirmation sections.
    pub fn confirmation_overflow_hints(&self) -> Vec<String> {
        let Some(session) = self.session() else {
            return Vec::new();
        };
        let handles = self.confirmation_scrolls.borrow();
        let mut out = Vec::new();
        for (i, p) in session.permissions().iter().enumerate() {
            for (j, sec) in p.sections().iter().enumerate() {
                if let Some(handle) = handles.get(&(i, j))
                    && let Some(h) = section_overflow_hint(&sec.text, sec.code, handle)
                {
                    out.push(h);
                }
            }
        }
        out
    }

    /// The header title text of the oldest confirmation card as drawn.
    pub fn confirmation_header_text(&self) -> Option<String> {
        self.session()
            .and_then(|s| s.permissions().first())
            .map(|p| header_title_text(&p.title))
    }

    /// The labels on the oldest confirmation's buttons, in order.
    pub fn confirmation_labels(&self) -> Vec<String> {
        self.session()
            .and_then(|s| s.permissions().first())
            .map(|p| {
                confirmation_buttons(p)
                    .into_iter()
                    .map(|(_, name, _, _)| name)
                    .collect()
            })
            .unwrap_or_default()
    }
}

fn icon_button(
    id: impl Into<ElementId>,
    selector: String,
    glyph: char,
    color: Hsla,
    hover: Hsla,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .size(px(20.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(m::RADIUS_SMALL))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(codicon::glyph(glyph, px(m::ICON), color))
}

fn counts(added: usize, removed: usize, c: &crate::ChatColors) -> gpui::Div {
    div()
        .flex()
        .gap(px(4.))
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(div().text_color(c.lines_added).child(format!("+{added}")))
        .child(
            div()
                .text_color(c.lines_removed)
                .child(format!("-{removed}")),
        )
}

impl AgentPanel {
    pub(crate) fn changed_files(&self) -> Vec<ChangedFile> {
        self.session()
            .map(|s| working_set::changed_files(s.review(), self.cwd()))
            .unwrap_or_default()
    }

    /// The user moved `from` (a file or folder) to `to`: the files the agent changed there
    /// are reviewed at their new path.
    pub fn path_moved(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        let Some(session) = self.session_mut() else {
            return;
        };
        session.path_moved(from, to);
        cx.notify();
    }

    /// Carry out a Keep or Undo; files it rewrote on disk reload in their editors.
    pub fn review(&mut self, decision: ReviewDecision, cx: &mut Context<Self>) {
        let docs = self.docs();
        let (result, decided) = {
            let Some(session) = self.session_mut() else {
                return;
            };
            let before: Vec<PathBuf> = session
                .review()
                .files
                .iter()
                .map(|f| f.path.clone())
                .collect();
            let result = session.review_decision(decision, &mut crate::panel::delegate(&*docs, cx));
            let decided: Vec<PathBuf> = before
                .into_iter()
                .filter(|p| session.review().file(p).is_none())
                .collect();
            (result, decided)
        };
        if !decided.is_empty() {
            docs.settled(&decided, cx);
        }
        match result {
            Ok(changed) => {
                if !changed.is_empty() {
                    docs.reload(&changed, cx);
                }
            }
            Err(e) => self.notices.push(crate::panel::PanelNotice {
                level: nv_threads::NoticeLevel::Error,
                text: e,
            }),
        }
        self.sync_review_guards();
        cx.emit(crate::panel::AgentPanelEvent::ContextChanged);
        cx.notify();
    }

    /// `chatEditing.discardAllFiles`: after VS Code's confirmation.
    pub fn undo_all(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let files = self.changed_files();
        let detail = match files.as_slice() {
            [] => return,
            [one] => format!(
                "This will undo changes made in {}. Do you want to proceed?",
                one.name
            ),
            many => format!(
                "This will undo changes made in {} files. Do you want to proceed?",
                many.len()
            ),
        };
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            "Undo all edits?",
            Some(&detail),
            &["Yes", "Cancel"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await.ok() == Some(0) {
                crate::panel::update_panel(&this, cx, |this, cx| {
                    this.review(ReviewDecision::UndoAll, cx)
                })
                .await;
            }
        })
        .detach();
    }

    pub(crate) fn render_working_set(
        &self,
        top: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let files = self.changed_files();
        if files.is_empty() {
            return None;
        }
        let c = self.colors;
        let (added, removed) = working_set::totals(&files);
        let expanded = self.working_set_expanded;
        let overview = div()
            .id("chat-working-set-toggle")
            .debug_selector(|| "chat-working-set-toggle".into())
            .h(px(m::CONTROL_HEIGHT))
            .flex()
            .items_center()
            .gap(px(6.))
            .pr(px(2.))
            .cursor_pointer()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(codicon::glyph(
                        if expanded {
                            codicon::CHEVRON_DOWN
                        } else {
                            codicon::CHEVRON_RIGHT
                        },
                        px(m::ICON),
                        c.icon,
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(m::LABEL_FONT_SIZE))
                            .text_color(c.description)
                            .child(working_set::title(files.len())),
                    )
                    .child(counts(added, removed, &c).ml(px(6.))),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.working_set_expanded = !this.working_set_expanded;
                cx.notify();
            }));
        let actions = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                text_button(self, "chat-keep-all", "chat-keep-all", "Keep", true)
                    .h(px(20.))
                    .min_w(px(0.))
                    .on_click(
                        cx.listener(|this, _, _, cx| this.review(ReviewDecision::KeepAll, cx)),
                    ),
            )
            .child(
                text_button(self, "chat-undo-all", "chat-undo-all", "Undo", false)
                    .h(px(20.))
                    .min_w(px(0.))
                    .on_click(cx.listener(|this, _, window, cx| this.undo_all(window, cx))),
            );
        let mut widget = div()
            .debug_selector(|| "chat-working-set".into())
            .w_full()
            .p(px(4.))
            .border_1()
            .border_b_0()
            .border_color(c.input_border)
            .when(top, |d| d.rounded_t(px(m::INPUT_RADIUS)))
            .bg(c.editor_background)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .child(overview)
                    .child(actions),
            );
        if expanded {
            let mut list = div().mt(px(4.)).flex().flex_col();
            for (i, f) in files.iter().enumerate() {
                list = list.child(self.render_changed_file(i, f, cx));
            }
            widget = widget.child(list);
        }
        Some(widget.into_any_element())
    }

    fn render_changed_file(&self, i: usize, f: &ChangedFile, cx: &mut Context<Self>) -> AnyElement {
        let c = self.colors;
        let open = self.hunks_open.contains(&f.path);
        let (path, path2, path3, path4) = (
            f.path.clone(),
            f.path.clone(),
            f.path.clone(),
            f.path.clone(),
        );
        let row = div()
            .id(ElementId::NamedInteger(
                "chat-changed-file".into(),
                i as u64,
            ))
            .debug_selector(move || format!("chat-changed-file-{i}"))
            .group("changed-file")
            .h(px(m::CONTROL_HEIGHT))
            .px(px(3.))
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded(px(m::RADIUS_SMALL))
            .hover(move |s| s.bg(c.hover))
            .cursor_pointer()
            .child(
                icon_button(
                    ElementId::NamedInteger("chat-file-hunks".into(), i as u64),
                    format!("chat-file-hunks-{i}"),
                    if open {
                        codicon::CHEVRON_DOWN
                    } else {
                        codicon::CHEVRON_RIGHT
                    },
                    c.icon,
                    c.hover,
                )
                .size(px(16.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.hunks_open.remove(&path) {
                        this.hunks_open.insert(path.clone());
                    }
                    cx.stop_propagation();
                    cx.notify();
                })),
            )
            .child(codicon::glyph(codicon::FILE, px(m::ICON), c.icon))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .gap(px(6.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(
                        div()
                            .flex_none()
                            .text_color(c.foreground)
                            .when(f.deleted, |d| d.line_through())
                            .child(SharedString::from(f.name.clone())),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_ellipsis()
                            .overflow_hidden()
                            .text_size(px(m::LABEL_FONT_SIZE))
                            .text_color(c.description)
                            .child(SharedString::from(f.folder.clone())),
                    ),
            )
            .child(counts(f.added, f.removed, &c).mx(px(6.)))
            .child(
                div()
                    .flex()
                    .invisible()
                    .group_hover("changed-file", |s| s.visible())
                    .child(
                        icon_button(
                            ElementId::NamedInteger("chat-keep-file".into(), i as u64),
                            format!("chat-keep-file-{i}"),
                            codicon::CHECK,
                            c.icon,
                            c.hover,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.review(ReviewDecision::KeepFile(path2.clone()), cx)
                        })),
                    )
                    .child(
                        icon_button(
                            ElementId::NamedInteger("chat-undo-file".into(), i as u64),
                            format!("chat-undo-file-{i}"),
                            codicon::DISCARD,
                            c.icon,
                            c.hover,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.review(ReviewDecision::UndoFile(path3.clone()), cx)
                        })),
                    ),
            )
            .on_click(
                cx.listener(move |this, _, window, cx| {
                    this.open_location(&path4, None, window, cx)
                }),
            );
        let mut col = div().flex().flex_col().child(row);
        if open {
            col = col.child(self.render_hunks(i, &f.path, cx));
        }
        col.into_any_element()
    }

    fn render_hunks(&self, file: usize, path: &Path, cx: &mut Context<Self>) -> AnyElement {
        let c = self.colors;
        let Some(review) = self.session().and_then(|s| s.review().file(path)) else {
            return div().into_any_element();
        };
        let old = review.baseline.clone().unwrap_or_default();
        let new = review.current.clone().unwrap_or_default();
        let mut col = div().ml(px(20.)).mb(px(4.)).flex().flex_col().gap(px(4.));
        for (h, hunk) in review.hunks().iter().enumerate() {
            let removed: Vec<&str> = hunk.removed(&old).lines().collect();
            let added: Vec<&str> = hunk.added(&new).lines().collect();
            let mut lines = div()
                .font_family(m::CODE_FONT)
                .text_size(px(m::CODE_FONT_SIZE - 1.))
                .line_height(px(16.))
                .flex()
                .flex_col()
                .overflow_hidden();
            for (shown, (text, bg, sign)) in removed
                .iter()
                .map(|l| (l, c.diff_removed, '-'))
                .chain(added.iter().map(|l| (l, c.diff_inserted, '+')))
                .enumerate()
            {
                if shown == HUNK_LINES {
                    lines = lines.child(div().px(px(6.)).text_color(c.description).child(format!(
                        "… {} more lines",
                        removed.len() + added.len() - HUNK_LINES
                    )));
                    break;
                }
                lines = lines.child(
                    div()
                        .px(px(6.))
                        .bg(bg)
                        .whitespace_nowrap()
                        .text_color(c.foreground)
                        .child(format!("{sign} {text}")),
                );
            }
            let (p1, p2) = (path.to_path_buf(), path.to_path_buf());
            let key = (file * 1000 + h) as u64;
            col = col.child(
                div()
                    .debug_selector(move || format!("chat-hunk-{file}-{h}"))
                    .border_1()
                    .border_color(c.input_border)
                    .rounded(px(m::RADIUS_SMALL))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .h(px(22.))
                            .px(px(6.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(px(11.))
                            .text_color(c.description)
                            .child(format!(
                                "Lines {}–{}",
                                hunk.new_lines.start + 1,
                                hunk.new_lines.end.max(hunk.new_lines.start + 1)
                            ))
                            .child(
                                div()
                                    .flex()
                                    .child(
                                        icon_button(
                                            ElementId::NamedInteger("chat-keep-hunk".into(), key),
                                            format!("chat-keep-hunk-{file}-{h}"),
                                            codicon::CHECK,
                                            c.icon,
                                            c.hover,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.review(
                                                    ReviewDecision::KeepHunk(p1.clone(), h),
                                                    cx,
                                                )
                                            }),
                                        ),
                                    )
                                    .child(
                                        icon_button(
                                            ElementId::NamedInteger("chat-undo-hunk".into(), key),
                                            format!("chat-undo-hunk-{file}-{h}"),
                                            codicon::DISCARD,
                                            c.icon,
                                            c.hover,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.review(
                                                    ReviewDecision::UndoHunk(p2.clone(), h),
                                                    cx,
                                                )
                                            }),
                                        ),
                                    ),
                            ),
                    )
                    .child(lines),
            );
        }
        col.into_any_element()
    }

    pub(crate) fn render_confirmation(
        &self,
        i: usize,
        prompt: &PermissionPrompt,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = self.colors;
        let revision = prompt.revision();
        if i == 0 {
            *self.drawn_permission.borrow_mut() = Some((prompt.tool_call_id.clone(), revision));
        }
        let buttons = confirmation_buttons(prompt).into_iter().enumerate().map(
            |(n, (selector, label, option, primary))| {
                let tool = prompt.tool_call_id.clone();
                let option = option.to_string();
                text_button(
                    self,
                    ElementId::NamedInteger(format!("chat-permission-{i}").into(), n as u64),
                    selector,
                    label,
                    primary,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.answer_permission_option_shown(&tool, &option, revision, cx)
                }))
            },
        );
        let mut card = div()
            .debug_selector(|| "chat-confirmation".into())
            .w_full()
            .mt(px(8.))
            .border_1()
            .border_color(c.input_border)
            .rounded(px(m::INPUT_RADIUS))
            .flex()
            .flex_col()
            .child(
                div()
                    .id("chat-confirmation-header")
                    .debug_selector(|| "chat-confirmation-header".into())
                    .px(px(8.))
                    .py(px(4.))
                    .border_b_1()
                    .border_color(c.request_border)
                    .text_color(c.foreground)
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_height(px(18.))
                    .max_h(px(64.))
                    .min_w_0()
                    .overflow_y_scroll()
                    .child(SharedString::from(header_title_text(&prompt.title))),
            );
        for (j, sec) in prompt.sections().into_iter().enumerate() {
            let selector = sec.selector;
            let handle = {
                let mut handles = self.confirmation_scrolls.borrow_mut();
                handles.entry((i, j)).or_default().clone()
            };
            let hint = section_overflow_hint(&sec.text, sec.code, &handle);
            let mut body = div()
                .id(ElementId::Name(
                    format!("chat-confirmation-sec-{i}-{j}").into(),
                ))
                .debug_selector(move || selector.into())
                .flex_1()
                .border_1()
                .border_color(c.input_border)
                .rounded(px(m::RADIUS_SMALL))
                .bg(c.editor_background)
                .px(px(6.))
                .py(px(4.))
                .text_size(px(m::CODE_FONT_SIZE - 1.))
                .line_height(px(16.))
                .text_color(c.foreground)
                .max_h(px(SECTION_MAX_H))
                .min_w_0()
                .overflow_y_scroll()
                .track_scroll(&handle)
                .when(sec.code, |d| d.font_family(m::CODE_FONT))
                .child(SharedString::from(sec.text.clone()));
            if !sec.code {
                body = body.text_size(px(m::LABEL_FONT_SIZE));
            }
            let mut block = div().px(px(8.)).pt(px(4.)).flex().flex_col().gap(px(2.));
            if !sec.label.is_empty() {
                block = block.child(
                    div()
                        .text_size(px(11.))
                        .text_color(c.description)
                        .child(SharedString::from(sec.label)),
                );
            }
            let mut row = div()
                .flex()
                .w_full()
                .min_w_0()
                .items_stretch()
                .gap(px(4.))
                .child(body);
            if hint.is_some() {
                let outer_h = f32::from(handle.bounds().size.height);
                let track_h = if outer_h > 20. {
                    outer_h.min(SECTION_MAX_H)
                } else {
                    SECTION_MAX_H
                };
                let viewport_h = (track_h - 10.).max(16.);
                let max_off = f32::from(handle.max_offset().y).max(1.);
                let thumb_h = (viewport_h / (viewport_h + max_off) * track_h).clamp(14., track_h);
                let progress = (-f32::from(handle.offset().y) / max_off).clamp(0., 1.);
                let thumb_top = (track_h - thumb_h) * progress;
                let scroll_for_click = handle.clone();
                row = row.child(
                    div()
                        .w(px(8.))
                        .flex_none()
                        .cursor_pointer()
                        .debug_selector(|| "chat-confirmation-scrollbar".into())
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            move |ev: &gpui::MouseDownEvent, window, _| {
                                let b = scroll_for_click.bounds();
                                let th = f32::from(b.size.height).max(1.);
                                let y =
                                    (f32::from(ev.position.y) - f32::from(b.top())).clamp(0., th);
                                let target = -(y / th * f32::from(scroll_for_click.max_offset().y));
                                scroll_for_click.set_offset(gpui::point(px(0.), px(target)));
                                window.refresh();
                            },
                        )
                        .child(
                            div()
                                .mt(px(thumb_top))
                                .mx_auto()
                                .w(px(6.))
                                .h(px(thumb_h))
                                .rounded(px(3.))
                                .bg(c.description)
                                .debug_selector(|| "chat-confirmation-scrollbar-thumb".into()),
                        ),
                );
            }
            block = block.child(row);
            if let Some(hint) = hint {
                block = block.child(
                    div()
                        .debug_selector(|| "chat-confirmation-more".into())
                        .text_size(px(11.))
                        .text_color(c.description)
                        .child(SharedString::from(hint)),
                );
            }
            card = card.child(block);
        }
        card.child(
            div()
                .px(px(8.))
                .py(px(4.))
                .flex()
                .flex_wrap()
                .gap(px(4.))
                .children(buttons),
        )
        .into_any_element()
    }
}
