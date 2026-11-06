//! A sash (VS Code `Sash`): a thin strip on the boundary between two parts that is dragged to
//! resize them. The widget draws the strip, shows `sash.hoverBorder` once the pointer has
//! rested on it for `workbench.sash.hoverDelay` (and while it is dragged), and runs a reset on
//! double click. The owner positions it and listens for the drags
//! (`on_drag_move::<SashDrag>` on the container, which gets the pointer's position).
use gpui::{
    Animation, AnimationExt, App, Context, Div, ElementId, Empty, Hsla, Stateful, Window, div,
    prelude::*, px,
};
use std::time::Duration;

/// `workbench.sash.size`'s default: the strip is 4px.
pub const SASH_SIZE: f32 = 4.0;
/// How long the hover paint takes to fade in.
const HOVER_FADE: Duration = Duration::from_millis(100);
/// `workbench.sash.hoverDelay`'s default, in milliseconds.
pub const SASH_HOVER_DELAY_MS: u64 = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SashAxis {
    /// A vertical strip that resizes widths (`col-resize`).
    Vertical,
    /// A horizontal strip that resizes heights (`row-resize`).
    Horizontal,
}

/// The drag payload: which sash is being dragged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SashDrag {
    pub id: ElementId,
    pub axis: SashAxis,
}

/// How a sash looks and waits.
#[derive(Clone, Copy, Debug)]
pub struct SashStyle {
    /// `sash.hoverBorder`.
    pub hover: Hsla,
    /// The width of the hover paint, centred on the strip (`--vscode-sash-hover-size`).
    pub hover_size: f32,
    /// How long the pointer rests before the paint shows (`workbench.sash.hoverDelay`).
    pub hover_delay: Duration,
}

/// The strip's thickness and its hover paint's, from `workbench.sash.size`: the bundle clamps
/// the setting to 4 to 20 for the strip and 1 to 8 for the paint.
pub fn sizes_from_setting(setting: Option<f64>) -> (f32, f32) {
    let value = setting
        .filter(|v| v.is_finite())
        .unwrap_or(SASH_SIZE as f64);
    (value.clamp(4.0, 20.0) as f32, value.clamp(1.0, 8.0) as f32)
}

/// The cursor over a sash: a vertical strip resizes columns (`ew-resize`), a horizontal one
/// rows (`ns-resize`).
pub fn resize_cursor(axis: SashAxis) -> gpui::CursorStyle {
    match axis {
        SashAxis::Vertical => gpui::CursorStyle::ResizeColumn,
        SashAxis::Horizontal => gpui::CursorStyle::ResizeRow,
    }
}

#[derive(Default)]
struct SashState {
    hovered: bool,
    dragging: bool,
    /// Numbers the hover waits: a later pointer move makes an earlier one do nothing.
    epoch: u64,
}

/// The sash `id`: place it absolutely on the boundary (`.absolute()` and its offsets). The
/// strip's selector for tests is `sash-hover-{id}` on its hover paint (present while shown).
pub fn sash(
    id: impl Into<ElementId>,
    axis: SashAxis,
    style: SashStyle,
    on_reset: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let id: ElementId = id.into();
    let state = window.use_keyed_state(
        ElementId::NamedChild(std::sync::Arc::new(id.clone()), "sash-state".into()),
        cx,
        |_, _| SashState::default(),
    );
    let shown = {
        let s = state.read(cx);
        s.hovered || (s.dragging && cx.has_active_drag())
    };
    // The test selector is formatted only if a test asks for it, and only while painted.
    let selector_id = shown.then(|| id.clone());
    let hover_state = state.clone();
    let drag_state = state.clone();
    let drag = SashDrag {
        id: id.clone(),
        axis,
    };
    let hover_delay = style.hover_delay;
    let strip = div()
        .id(id)
        .flex()
        .when(axis == SashAxis::Vertical, |d| d.justify_center())
        .when(axis == SashAxis::Horizontal, |d| {
            d.flex_col().justify_center()
        })
        .cursor(resize_cursor(axis))
        .on_hover(move |hovered, window, cx| {
            let window = window.window_handle();
            hover_state.update(cx, |s, cx| {
                s.epoch += 1;
                if !*hovered {
                    if s.hovered {
                        s.hovered = false;
                        cx.notify();
                    }
                    return;
                }
                let epoch = s.epoch;
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(hover_delay).await;
                    // A busy app shows the border a frame later.
                    crate::busy::update_when_free(window, &this, cx, |s, cx| {
                        if s.epoch == epoch {
                            s.hovered = true;
                            cx.notify();
                        }
                    })
                    .await;
                })
                .detach();
            });
        })
        .on_drag(drag, move |_, _, _, cx| {
            drag_state.update(cx, |s, _: &mut Context<SashState>| s.dragging = true);
            // The drag's view goes when the drag ends, wherever the button is let go.
            let marker = cx.new(|_| Empty);
            let ended = drag_state.clone();
            cx.observe_release(&marker, move |_, cx| {
                ended.update(cx, |s, cx| {
                    s.dragging = false;
                    cx.notify();
                });
            })
            .detach();
            marker
        })
        .on_click(move |ev, window, cx| {
            if ev.click_count() >= 2 {
                on_reset(window, cx);
            }
        });
    strip.when(shown, |d| {
        d.child(
            div()
                .debug_selector(move || {
                    selector_id
                        .as_ref()
                        .map_or_else(String::new, |id| format!("sash-hover-{id}"))
                })
                .flex_none()
                .when(axis == SashAxis::Vertical, |d| {
                    d.w(px(style.hover_size)).h_full()
                })
                .when(axis == SashAxis::Horizontal, |d| {
                    d.h(px(style.hover_size)).w_full()
                })
                .bg(style.hover)
                // `.monaco-sash:before { transition: background-color .1s ease-out }`.
                .with_animation("sash-hover-fade", Animation::new(HOVER_FADE), |d, delta| {
                    d.opacity(delta)
                }),
        )
    })
}
