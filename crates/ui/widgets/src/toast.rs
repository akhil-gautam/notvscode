//! A notification row (VS Code `NotificationsListItemRenderer`, modern-layout CSS
//! `.modern-ui-notifications-dialogs`): a severity icon, the message with its links, a
//! toolbar (expand or collapse, close) that shows on hover and while expanded, and, once
//! expanded, a details row with the source and the action buttons. The widget does not know
//! the notification model: the shell maps `nv_workspace::notifications` onto these mirrors
//! and passes every colour in, so the crate holds no colour keys.
use gpui::{
    Animation, AnimationExt, AnyView, App, Corners, ElementId, Hsla, InteractiveText, IntoElement,
    ParentElement, Pixels, RenderOnce, SharedString, Styled, StyledText, Window, div, prelude::*,
    px, relative,
};
use nv_icons::{Icon, icon};
use std::{ops::Range, rc::Rc, time::Duration};

/// `MAX_WIDTH` of `NotificationsToasts`.
pub const TOAST_MAX_WIDTH: f32 = 450.;
/// Item padding `spacing.size60 spacing.size20`.
const PAD_Y: f32 = 6.;
const PAD_X: f32 = 2.;
/// Message line height.
const LINE: f32 = 22.;
/// Severity icon column: 16 px wide, margin `0 8px 0 6px`.
const ICON: f32 = 16.;
const ICON_MARGIN_LEFT: f32 = 6.;
const ICON_MARGIN_RIGHT: f32 = 8.;
/// Source line: 12 px, margin-left 24 (`spacing.size240`).
const SOURCE_SIZE: f32 = 12.;
const SOURCE_MARGIN_LEFT: f32 = 24.;
/// Buttons: margin `0 4px 0 0` (`spacing.size40`); `.monaco-text-button` padding `4px 8px`,
/// radius 4, line height 16, font size 12.
const BUTTON_MARGIN_RIGHT: f32 = 4.;
/// Toolbar items: `margin-right: 4px`, the first `margin-left: 4px`.
const ACTION_GAP: f32 = 4.;
/// The progress bar is 2 px high.
const PROGRESS_HEIGHT: f32 = 2.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastSeverity {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToastSegment {
    Text(String),
    Link { label: String, target: String },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ToastProgress {
    Infinite,
    Fraction(f32),
}

pub struct ToastProps {
    pub severity: ToastSeverity,
    pub segments: Vec<ToastSegment>,
    pub source: Option<String>,
    pub expanded: bool,
    pub can_collapse: bool,
    pub primary: Vec<String>,
    pub has_secondary: bool,
    pub progress: Option<ToastProgress>,
    pub width: f32,
}

/// A handler with no argument.
pub type PlainHandler = Box<dyn Fn(&mut Window, &mut App)>;
/// A handler that gets a link target.
pub type LinkHandler = Box<dyn Fn(&str, &mut Window, &mut App)>;
/// A handler that gets the index of the button clicked.
pub type IndexHandler = Box<dyn Fn(usize, &mut Window, &mut App)>;

pub struct ToastHandlers {
    pub on_toggle: PlainHandler,
    pub on_close: PlainHandler,
    pub on_link: LinkHandler,
    pub on_action: IndexHandler,
    pub on_more: PlainHandler,
}

#[derive(Clone, Copy, Debug)]
pub struct ToastColors {
    pub background: Hsla,
    pub foreground: Hsla,
    pub border: Hsla,
    pub link: Hsla,
    pub description: Hsla,
    pub error: Hsla,
    pub warning: Hsla,
    pub info: Hsla,
    pub button_background: Hsla,
    pub button_foreground: Hsla,
    /// `progressBar.background`.
    pub progress_bar: Hsla,
}

/// Builds a tooltip view for a toolbar item's title.
pub type TooltipBuilder = Rc<dyn Fn(&str, &mut Window, &mut App) -> AnyView>;

/// The width a row is drawn at: the requested one, never over 450 and never negative.
pub fn clamp_width(width: f32) -> f32 {
    if width.is_nan() {
        return 0.;
    }
    width.clamp(0., TOAST_MAX_WIDTH)
}

/// The message as plain text and the byte ranges of its links, in order, with their targets.
pub fn flatten(segments: &[ToastSegment]) -> (String, Vec<(Range<usize>, String)>) {
    let mut text = String::new();
    let mut links = Vec::new();
    for segment in segments {
        match segment {
            ToastSegment::Text(t) => text.push_str(t),
            ToastSegment::Link { label, target } => {
                let start = text.len();
                text.push_str(label);
                links.push((start..text.len(), target.clone()));
            }
        }
    }
    (text, links)
}

#[derive(IntoElement)]
pub struct ToastRow {
    key: u64,
    props: ToastProps,
    handlers: Rc<ToastHandlers>,
    colors: ToastColors,
    tooltip: Option<TooltipBuilder>,
    corner_radii: Corners<Pixels>,
}

impl ToastRow {
    pub fn new(props: ToastProps, handlers: ToastHandlers, colors: ToastColors) -> Self {
        Self {
            key: 0,
            props,
            handlers: Rc::new(handlers),
            colors,
            tooltip: None,
            corner_radii: Corners::default(),
        }
    }

    /// Tells rows apart when several are on screen: element ids are `(name, key)`.
    pub fn key(mut self, key: u64) -> Self {
        self.key = key;
        self
    }

    /// Titles on the toolbar items.
    pub fn tooltips(mut self, builder: TooltipBuilder) -> Self {
        self.tooltip = Some(builder);
        self
    }

    /// Rounds the row's own fill and border: gpui clips children to rectangles, so a row
    /// inside a rounded container rounds itself.
    pub fn corner_radii(mut self, radii: Corners<Pixels>) -> Self {
        self.corner_radii = radii;
        self
    }
}

impl RenderOnce for ToastRow {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let Self {
            key,
            props,
            handlers,
            colors,
            tooltip,
            corner_radii,
        } = self;
        let width = clamp_width(props.width);
        let expanded = props.expanded;
        let (severity_icon, severity_color) = match props.severity {
            ToastSeverity::Info => (Icon::Info, colors.info),
            ToastSeverity::Warning => (Icon::Warning, colors.warning),
            ToastSeverity::Error => (Icon::Error, colors.error),
        };

        // The message: one line with an ellipsis while collapsed, wrapped while expanded.
        let (text, links) = flatten(&props.segments);
        let highlight = gpui::HighlightStyle {
            color: Some(colors.link),
            underline: Some(gpui::UnderlineStyle {
                thickness: px(1.),
                color: Some(colors.link),
                wavy: false,
            }),
            ..Default::default()
        };
        let styled = StyledText::new(text)
            .with_highlights(links.iter().map(|(range, _)| (range.clone(), highlight)));
        let ranges: Vec<Range<usize>> = links.iter().map(|(r, _)| r.clone()).collect();
        let targets: Vec<String> = links.into_iter().map(|(_, t)| t).collect();
        let on_link = handlers.clone();
        let message_text = InteractiveText::new(("toast-message-text", key), styled).on_click(
            ranges,
            move |at, window, cx| {
                if let Some(target) = targets.get(at) {
                    (on_link.on_link)(target, window, cx);
                }
            },
        );
        let message = div()
            .debug_selector(|| "toast-message".into())
            .flex_1()
            .min_w_0()
            .line_height(px(LINE))
            .overflow_hidden()
            .when(!expanded, |d| d.whitespace_nowrap().text_ellipsis())
            .child(message_text);

        let title_tip = |d: gpui::Stateful<gpui::Div>, title: &'static str| match &tooltip {
            Some(builder) => {
                let builder = builder.clone();
                d.tooltip(move |window, cx| builder(title, window, cx))
            }
            None => d,
        };
        let tool = |id: &'static str, glyph: Icon, title: &'static str| {
            title_tip(
                div()
                    .id((id, key))
                    .debug_selector(move || id.into())
                    .h(px(LINE))
                    .flex()
                    .items_center()
                    .ml(px(ACTION_GAP))
                    .cursor_pointer()
                    .child(icon(glyph, px(ICON), colors.foreground)),
                title,
            )
        };
        let toggle_handlers = handlers.clone();
        let close_handlers = handlers.clone();
        let toolbar = div()
            .flex_none()
            .h(px(LINE))
            .items_center()
            .mr(px(ACTION_GAP))
            .flex()
            // Collapsed: laid over the end of the line and shown on hover, so the text keeps
            // its full width (VS Code lays the toolbar out only while it shows).
            .when(!expanded, |d| {
                d.absolute()
                    .top(px(0.))
                    .right(px(0.))
                    .bg(colors.background)
                    .invisible()
                    .group_hover("toast", |s| s.visible())
            })
            .when(props.can_collapse, |d| {
                d.child(
                    tool(
                        "toast-toggle",
                        if expanded {
                            Icon::ChevronDown
                        } else {
                            Icon::ChevronUp
                        },
                        if expanded {
                            "Collapse Notification"
                        } else {
                            "Expand Notification"
                        },
                    )
                    .on_click(move |_, window, cx| (toggle_handlers.on_toggle)(window, cx)),
                )
            })
            .child(
                tool("toast-close", Icon::Close, "Clear Notification")
                    .on_click(move |_, window, cx| (close_handlers.on_close)(window, cx)),
            );

        let main_row = div()
            .relative()
            .flex()
            .items_start()
            .child(
                div()
                    .flex_none()
                    .h(px(LINE))
                    .flex()
                    .items_center()
                    .ml(px(ICON_MARGIN_LEFT))
                    .mr(px(ICON_MARGIN_RIGHT))
                    .debug_selector(|| "toast-severity".into())
                    .child(icon(severity_icon, px(ICON), severity_color)),
            )
            .child(message)
            .child(toolbar);

        let button = |id: ElementId, label: SharedString, name: String| {
            div()
                .id(id)
                .debug_selector(move || name.clone())
                .flex()
                .items_center()
                .justify_center()
                .flex_none()
                .px(px(8.))
                .py(px(4.))
                .mr(px(BUTTON_MARGIN_RIGHT))
                .rounded(px(4.))
                .bg(colors.button_background)
                .text_color(colors.button_foreground)
                .text_size(px(12.))
                .line_height(px(16.))
                .cursor_pointer()
                .child(label)
        };
        let has_buttons = !props.primary.is_empty() || props.has_secondary;
        let details = (expanded && (props.source.is_some() || has_buttons)).then(|| {
            let buttons = div()
                .flex()
                .flex_none()
                .overflow_hidden()
                .children(props.primary.iter().enumerate().map(|(i, label)| {
                    let h = handlers.clone();
                    button(
                        ElementId::from(("toast-action", key * 64 + i as u64)),
                        label.clone().into(),
                        format!("toast-action-{i}"),
                    )
                    .on_click(move |_, window, cx| (h.on_action)(i, window, cx))
                }))
                .when(props.has_secondary, |d| {
                    let h = handlers.clone();
                    d.child(
                        button(
                            ElementId::from(("toast-more", key)),
                            "More Actions...".into(),
                            "toast-more".to_string(),
                        )
                        .on_click(move |_, window, cx| (h.on_more)(window, cx)),
                    )
                });
            div()
                .flex()
                .items_center()
                .pl(px(5.))
                .overflow_hidden()
                .child(
                    div()
                        .debug_selector(|| "toast-source".into())
                        .flex_1()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .ml(px(SOURCE_MARGIN_LEFT))
                        .text_size(px(SOURCE_SIZE))
                        .text_color(colors.description)
                        .children(props.source.as_ref().map(|s| format!("Source: {s}"))),
                )
                .child(buttons)
        });

        let progress = props.progress.map(|p| {
            let track = div()
                .absolute()
                .left_0()
                .bottom_0()
                .w_full()
                .h(px(PROGRESS_HEIGHT))
                .overflow_hidden()
                .debug_selector(|| "toast-progress".into());
            match p {
                ToastProgress::Fraction(f) => {
                    let f = if f.is_nan() { 0. } else { f.clamp(0., 1.) };
                    track.child(
                        div()
                            .h_full()
                            .w(relative(f))
                            .bg(colors.progress_bar)
                            .debug_selector(|| "toast-progress-bar".into()),
                    )
                }
                ToastProgress::Infinite => track.child(
                    div()
                        .absolute()
                        .h_full()
                        .w(relative(0.2))
                        .bg(colors.progress_bar)
                        .debug_selector(|| "toast-progress-bar".into())
                        .with_animation(
                            ("toast-progress-run", key),
                            Animation::new(Duration::from_millis(2400)).repeat(),
                            |bar, delta| bar.left(relative(delta * 1.2 - 0.2)),
                        ),
                ),
            }
        });

        div()
            .id(("toast", key))
            .group("toast")
            .debug_selector(|| "toast".into())
            .relative()
            .flex()
            .flex_col()
            .w(px(width))
            .py(px(PAD_Y))
            .px(px(PAD_X))
            .bg(colors.background)
            .rounded_tl(corner_radii.top_left)
            .rounded_tr(corner_radii.top_right)
            .rounded_br(corner_radii.bottom_right)
            .rounded_bl(corner_radii.bottom_left)
            .text_color(colors.foreground)
            .text_size(px(13.))
            .overflow_hidden()
            .child(main_row)
            .children(details)
            .children(progress)
            .when(colors.border.a > 0., |d| {
                d.border_1().border_color(colors.border)
            })
    }
}
