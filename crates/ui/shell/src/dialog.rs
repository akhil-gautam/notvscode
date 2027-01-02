//! VS Code's custom modal dialog (`.monaco-dialog-box` in `.monaco-dialog-modal-block`).
//!
//! The Workspace Trust prompts use it even though `window.dialogStyle` is `native`: each passes
//! `custom: { icon, markdownDetails, buttonDetails, disableCloseAction }`, and the dialog
//! handler picks the custom implementation when `prompt.custom` is set. The shell's native
//! `window.prompt` cannot show Markdown, a shield or a button's sub-label. Other dialogs (save
//! changes, delete) stay native, as they are in VS Code on macOS.
//!
//! One dialog shows at a time; a second request queues. While one is up the workbench behind
//! it takes no mouse or key input: the block occludes the window, and the key interceptor
//! hands every keystroke to the dialog ([`Workbench::dialog_keystroke`]).
use crate::{
    globals::ThemeExt,
    markdown_view::{self, MarkdownStyle, Node},
    theme_ext::color,
    workbench::Workbench,
};
use futures::channel::oneshot;
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Hsla,
    Keystroke, Render, Task, Window, div, prelude::*, px, rgba,
};
use nv_icons::{Icon, icon};
use std::collections::VecDeque;

/// `.monaco-dialog-box { min-width: 480px }` (350px when the buttons stack vertically).
pub const MIN_WIDTH: f32 = 480.0;
pub const MIN_WIDTH_VERTICAL: f32 = 350.0;
/// `max-width: 90vw; max-height: 90vh`.
pub const MAX_WIDTH_VW: f32 = 0.9;
pub const MAX_HEIGHT_VH: f32 = 0.9;
pub const MIN_HEIGHT: f32 = 75.0;
pub const PADDING: f32 = 8.0;
/// The shield (`.dialog-icon.codicon`): 24px.
pub const ICON_SIZE: f32 = 24.0;
/// `.dialog-message`: 14px, 600, `min-height: 22px; margin-bottom: 4px`.
pub const MESSAGE_FONT_SIZE: f32 = 14.0;
pub const MESSAGE_MIN_HEIGHT: f32 = 22.0;
pub const MESSAGE_MARGIN_BOTTOM: f32 = 4.0;
/// `.dialog-message-detail { line-height: 20px }`.
pub const DETAIL_LINE_HEIGHT: f32 = 20.0;
/// `.dialog-buttons-row { padding: 20px 0 0 }`, `.dialog-buttons { margin-left: 67px }`, each
/// button `margin: 4px`.
pub const BUTTONS_PAD_TOP: f32 = 20.0;
pub const BUTTONS_MARGIN_LEFT: f32 = 67.0;
pub const BUTTON_MARGIN: f32 = 4.0;
/// `.dialog-checkbox-row { padding: 15px 0 0 }`.
pub const CHECKBOX_PAD_TOP: f32 = 15.0;
/// `.dialog-message-row { padding: 0 8px 0 12px }` as (top, right, bottom, left).
pub const ROW_PADDING: (f32, f32, f32, f32) = (0.0, 8.0, 0.0, 12.0);
/// The message container's left padding beside the icon.
pub const CONTAINER_PAD_LEFT: f32 = 12.0;
/// `.monaco-dialog-modal-block.dimmed`: `#00000080`.
pub const DIM: u32 = 0x0000_0080;
/// The colors the box asks the theme for (`defaultDialogStyles`).
pub const COLOR_KEYS: [&str; 5] = [
    "editorWidget.background",
    "editorWidget.foreground",
    "widget.shadow",
    "widget.border",
    "textLink.foreground",
];
/// The checkbox's colors and the buttons' (`checkbox.*`, `button.*`).
pub const CHECKBOX_COLOR_KEYS: [&str; 3] = [
    "checkbox.background",
    "checkbox.border",
    "checkbox.foreground",
];

/// Debug selectors of the first buttons (a test clicks them).
const BUTTON_SELECTORS: [&str; 6] = [
    "dialog-button-0",
    "dialog-button-1",
    "dialog-button-2",
    "dialog-button-3",
    "dialog-button-4",
    "dialog-button-5",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogIcon {
    Shield,
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DialogButton {
    /// With `&&` marking a mnemonic (macOS shows none: [`strip_mnemonic`]).
    pub label: String,
    /// Shown under the label (`buttonDetails`).
    pub sublabel: Option<String>,
    pub id: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DialogSpec {
    pub message: String,
    /// Markdown blocks, rendered with [`markdown_view`].
    pub details: Vec<String>,
    pub icon: Option<DialogIcon>,
    pub buttons: Vec<DialogButton>,
    /// Answered by Escape (unless `disable_close`) and by its own button, which comes last when
    /// `buttons` does not list it.
    pub cancel: Option<DialogButton>,
    /// A checkbox: its label and whether it starts checked.
    pub checkbox: Option<(String, bool)>,
    /// Escape and the close affordance do nothing; only a button answers.
    pub disable_close: bool,
}

/// What the dialog answered: the button's id (`None`: dismissed) and the checkbox state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DialogAnswer {
    pub button: Option<u32>,
    pub checkbox: bool,
}

impl DialogAnswer {
    /// The answer of a dialog nobody could answer (its window went away).
    pub fn dismissed() -> Self {
        Self {
            button: None,
            checkbox: false,
        }
    }
}

/// `&&Yes` is a mnemonic, which macOS shows as plain text: `&&` goes, a single `&` stays.
pub fn strip_mnemonic(label: &str) -> String {
    label.replace("&&", "")
}

/// Sent by the dialog when it is answered.
pub struct Answered(pub DialogAnswer);

/// One focusable element, in tab order: the checkbox (if any), then the buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    Checkbox,
    Button(usize),
}

pub struct Dialog {
    spec: DialogSpec,
    details: Vec<Vec<Node>>,
    style: MarkdownStyle,
    checkbox: bool,
    focus: Focus,
    focus_handle: FocusHandle,
    answered: bool,
}

impl EventEmitter<Answered> for Dialog {}

impl Focusable for Dialog {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Dialog {
    fn new(
        spec: DialogSpec,
        details: Vec<Vec<Node>>,
        style: MarkdownStyle,
        cx: &mut Context<Self>,
    ) -> Self {
        let checkbox = spec.checkbox.as_ref().is_some_and(|(_, on)| *on);
        Self {
            spec,
            details,
            style,
            checkbox,
            focus: Focus::Button(0),
            focus_handle: cx.focus_handle(),
            answered: false,
        }
    }

    /// The elements Tab visits, in order.
    fn order(&self) -> Vec<Focus> {
        let mut order = Vec::new();
        if self.spec.checkbox.is_some() {
            order.push(Focus::Checkbox);
        }
        order.extend((0..self.spec.buttons.len()).map(Focus::Button));
        order
    }

    fn move_focus(&mut self, backwards: bool) {
        let order = self.order();
        let Some(at) = order.iter().position(|f| *f == self.focus) else {
            return;
        };
        let next = if backwards {
            (at + order.len() - 1) % order.len()
        } else {
            (at + 1) % order.len()
        };
        self.focus = order[next];
    }

    fn answer(&mut self, button: Option<u32>, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.answered, true) {
            return;
        }
        cx.emit(Answered(DialogAnswer {
            button,
            checkbox: self.checkbox,
        }));
    }

    fn press(&mut self, focus: Focus, cx: &mut Context<Self>) {
        match focus {
            Focus::Checkbox => {
                self.checkbox = !self.checkbox;
                cx.notify();
            }
            Focus::Button(i) => {
                let id = self.spec.buttons.get(i).map(|b| b.id);
                self.answer(id, cx);
            }
        }
    }

    /// Escape: the cancel button's answer, or a dismissal; nothing when close is disabled.
    fn escape(&mut self, cx: &mut Context<Self>) {
        if !self.spec.disable_close {
            let id = self.spec.cancel.as_ref().map(|b| b.id);
            self.answer(id, cx);
        }
    }

    /// A keystroke while the dialog is up. Every key is the dialog's: Enter and Space press
    /// the focused element, Tab and Shift+Tab move between the checkbox and the buttons,
    /// Escape cancels.
    fn key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) {
        let m = ks.modifiers;
        if m.platform || m.control || m.alt {
            return;
        }
        match ks.key.as_str() {
            "enter" | "space" => {
                let focus = self.focus;
                self.press(focus, cx);
            }
            "tab" => {
                self.move_focus(m.shift);
                cx.notify();
            }
            "escape" => self.escape(cx),
            _ => {}
        }
    }
}

/// A dialog being shown, and what the workbench needs to hand control back.
pub(crate) struct ActiveDialog {
    entity: Entity<Dialog>,
    reply: Option<oneshot::Sender<DialogAnswer>>,
    previous_focus: Option<FocusHandle>,
    _subscription: gpui::Subscription,
}

/// The dialogs waiting for the one on screen.
pub(crate) type DialogQueue = VecDeque<(DialogSpec, oneshot::Sender<DialogAnswer>)>;

impl Workbench {
    /// Shows `spec` modally; one dialog at a time (a second call queues). Resolves when
    /// answered; a dialog that cannot be answered any more (its window closed) resolves
    /// dismissed.
    pub fn show_dialog(
        &mut self,
        spec: DialogSpec,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<DialogAnswer> {
        let (reply, answer) = oneshot::channel();
        if self.dialog.is_some() {
            self.dialog_queue.push_back((spec, reply));
        } else {
            self.open_dialog(spec, reply, window, cx);
        }
        cx.spawn(async move |_, _| answer.await.unwrap_or_else(|_| DialogAnswer::dismissed()))
    }

    /// A dialog is on screen.
    pub fn dialog_open(&self) -> bool {
        self.dialog.is_some()
    }

    /// The message of the dialog on screen.
    pub(crate) fn dialog_message(&self, cx: &App) -> Option<String> {
        let active = self.dialog.as_ref()?;
        Some(active.entity.read(cx).spec.message.clone())
    }

    /// The message of the dialog on screen. For tests.
    #[doc(hidden)]
    pub fn dialog_message_for_test(&self, cx: &App) -> Option<String> {
        self.dialog_message(cx)
    }

    /// Closes the dialog on screen without an answer: its work is over (the waiter sees a
    /// dismissal).
    pub(crate) fn dismiss_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_dialog(DialogAnswer::dismissed(), window, cx);
    }

    /// The Markdown details of the dialog on screen. For tests.
    #[doc(hidden)]
    pub fn dialog_details(&self, cx: &App) -> Option<Vec<String>> {
        let active = self.dialog.as_ref()?;
        Some(active.entity.read(cx).spec.details.clone())
    }

    fn open_dialog(
        &mut self,
        mut spec: DialogSpec,
        reply: oneshot::Sender<DialogAnswer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Cancel is a button too, the last one, where the caller does not list it.
        if let Some(cancel) = spec.cancel.clone()
            && spec.buttons.iter().all(|b| b.id != cancel.id)
        {
            spec.buttons.push(cancel);
        }
        let theme = cx.theme();
        let style = MarkdownStyle {
            ui_font: ".SystemUIFont".into(),
            code_font: "Menlo".into(),
            font_size: 13.0,
            line_height: DETAIL_LINE_HEIGHT,
            foreground: color(theme, COLOR_KEYS[1]),
            link: color(theme, COLOR_KEYS[4]),
            code_background: color(theme, "textCodeBlock.background"),
            tokens: Vec::new(),
        };
        let details = spec
            .details
            .iter()
            .map(|text| {
                markdown_view::build(&nv_lsp::markdown::parse(text), &style, &self.languages)
            })
            .collect();
        let entity = cx.new(|cx| Dialog::new(spec, details, style, cx));
        let subscription =
            cx.subscribe_in(&entity, window, |wb, _, Answered(answer), window, cx| {
                wb.finish_dialog(answer.clone(), window, cx)
            });
        let previous_focus = window.focused(cx);
        let focus_handle = entity.read(cx).focus_handle.clone();
        window.focus(&focus_handle, cx);
        self.dialog = Some(ActiveDialog {
            entity,
            reply: Some(reply),
            previous_focus,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// The dialog was answered: reply, give the focus back, show the next one.
    fn finish_dialog(&mut self, answer: DialogAnswer, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut active) = self.dialog.take() else {
            return;
        };
        if let Some(reply) = active.reply.take() {
            // The waiter may be gone (it dropped the task): nobody to tell.
            reply.send(answer).ok();
        }
        if let Some(handle) = &active.previous_focus {
            window.focus(handle, cx);
        }
        if let Some((spec, reply)) = self.dialog_queue.pop_front() {
            self.open_dialog(spec, reply, window, cx);
        }
        cx.notify();
    }

    /// A keystroke while a dialog is up (the key interceptor calls this and stops the key
    /// reaching the workbench).
    pub(crate) fn dialog_keystroke(&mut self, ks: &Keystroke, cx: &mut Context<Self>) {
        if let Some(active) = &self.dialog {
            active.entity.update(cx, |dialog, cx| dialog.key(ks, cx));
        }
    }

    /// The dialog's element, drawn over everything by the root `render`.
    pub(crate) fn render_dialog(&self) -> Option<AnyElement> {
        self.dialog
            .as_ref()
            .map(|d| d.entity.clone().into_any_element())
    }
}

impl Render for Dialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let [background, foreground, shadow, border, _link] = COLOR_KEYS.map(|k| color(theme, k));
        let viewport = window.viewport_size();
        let focus = self.focus;
        let focus_ring: Hsla = color(theme, "focusBorder");
        let [cb_bg, cb_border, cb_fg] = CHECKBOX_COLOR_KEYS.map(|k| color(theme, k));

        let icon_el = self.spec.icon.map(|i| {
            let (glyph, key) = match i {
                DialogIcon::Shield => (Icon::Shield, "editorWarning.foreground"),
                DialogIcon::Info => (Icon::Info, "editorInfo.foreground"),
                DialogIcon::Warning => (Icon::Warning, "editorWarning.foreground"),
                DialogIcon::Error => (Icon::Error, "editorError.foreground"),
            };
            div()
                .flex_none()
                .w(px(ICON_SIZE))
                .h(px(ICON_SIZE))
                .child(icon(glyph, px(ICON_SIZE), color(theme, key)))
        });

        let details = self.details.iter().enumerate().map(|(i, nodes)| {
            div()
                .line_height(px(DETAIL_LINE_HEIGHT))
                .child(markdown_view::render(
                    nodes,
                    &self.style,
                    &format!("dialog-detail-{i}"),
                ))
        });

        let checkbox = self.spec.checkbox.as_ref().map(|(label, _)| {
            let checked = self.checkbox;
            let focused = focus == Focus::Checkbox;
            div()
                .id("dialog-checkbox")
                .debug_selector(|| "dialog-checkbox".into())
                .pt(px(CHECKBOX_PAD_TOP))
                .flex()
                .items_center()
                .gap(px(8.))
                .cursor_pointer()
                .on_click(cx.listener(|d, _, _, cx| d.press(Focus::Checkbox, cx)))
                .child(
                    div()
                        .flex_none()
                        .w(px(18.))
                        .h(px(18.))
                        .rounded(px(3.))
                        .border_1()
                        .border_color(if focused { focus_ring } else { cb_border })
                        .bg(cb_bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(checked, |d| d.child(icon(Icon::Check, px(14.), cb_fg))),
                )
                .child(label.clone())
        });

        let buttons = self.spec.buttons.iter().enumerate().map(|(i, b)| {
            let primary = i == 0;
            let focused = focus == Focus::Button(i);
            let (bg, fg) = if primary {
                (
                    color(theme, "button.background"),
                    color(theme, "button.foreground"),
                )
            } else {
                (
                    color(theme, "button.secondaryBackground"),
                    color(theme, "button.secondaryForeground"),
                )
            };
            let selector = BUTTON_SELECTORS[i.min(BUTTON_SELECTORS.len() - 1)];
            div()
                .id(("dialog-button", i))
                .debug_selector(move || selector.into())
                .m(px(BUTTON_MARGIN))
                .px(px(12.))
                .py(px(4.))
                .rounded(px(4.))
                .bg(bg)
                .text_color(fg)
                .cursor_pointer()
                .flex()
                .flex_col()
                .items_center()
                .when(focused, |d| d.border_1().border_color(focus_ring))
                .on_click(cx.listener(move |d, _, _, cx| d.press(Focus::Button(i), cx)))
                .child(strip_mnemonic(&b.label))
                .when_some(b.sublabel.clone(), |d, sub| {
                    d.child(
                        div()
                            .text_size(px(11.))
                            .font_weight(FontWeight::NORMAL)
                            .child(sub),
                    )
                })
        });

        // The block covers the window and swallows the mouse; the box sits in its middle.
        div()
            .id("dialog-block")
            .debug_selector(|| "dialog-block".into())
            .track_focus(&self.focus_handle)
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(DIM))
            .occlude()
            .child(
                div()
                    .id("dialog-box")
                    .debug_selector(|| "dialog-box".into())
                    .flex()
                    .flex_col()
                    .min_w(px(MIN_WIDTH))
                    .max_w(px(viewport.width.as_f32() * MAX_WIDTH_VW))
                    .max_h(px(viewport.height.as_f32() * MAX_HEIGHT_VH))
                    .min_h(px(MIN_HEIGHT))
                    .p(px(PADDING))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(border)
                    .bg(background)
                    .text_color(foreground)
                    .shadow(vec![gpui::BoxShadow {
                        color: shadow,
                        offset: gpui::point(px(0.), px(0.)),
                        blur_radius: px(20.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .child(
                        div()
                            .flex()
                            .pt(px(ROW_PADDING.0))
                            .pr(px(ROW_PADDING.1))
                            .pb(px(ROW_PADDING.2))
                            .pl(px(ROW_PADDING.3))
                            .children(icon_el)
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .pl(px(CONTAINER_PAD_LEFT))
                                    .child(
                                        div()
                                            .min_h(px(MESSAGE_MIN_HEIGHT))
                                            .mb(px(MESSAGE_MARGIN_BOTTOM))
                                            .text_size(px(MESSAGE_FONT_SIZE))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(self.spec.message.clone()),
                                    )
                                    .children(details)
                                    .children(checkbox),
                            ),
                    )
                    .child(
                        div()
                            .pt(px(BUTTONS_PAD_TOP))
                            .flex()
                            .justify_end()
                            .ml(px(BUTTONS_MARGIN_LEFT))
                            .children(buttons),
                    ),
            )
    }
}
