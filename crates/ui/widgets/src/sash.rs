//! A sash (VS Code `Sash`): a thin strip on the boundary between two parts that is dragged to
//! resize them. The widget draws the strip, shows `sash.hoverBorder` once the pointer has
//! rested on it for `workbench.sash.hoverDelay` (and while it is dragged), and runs a reset on
//! double click. The owner positions it and listens for the drags
//! (`on_drag_move::<SashDrag>` on the container, which gets the pointer's position).
use gpui::{App, Context, Div, ElementId, Empty, Hsla, Stateful, Window, div, prelude::*, px};
use std::time::Duration;

/// `workbench.sash.size`'s default: the strip is 4px.
pub const SASH_SIZE: f32 = 4.0;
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

#[derive(Clone, Copy, Debug)]
pub struct SashColors {
    /// `sash.hoverBorder`.
    pub hover: Hsla,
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
    colors: SashColors,
    hover_delay: Duration,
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
    let hover_selector = format!("sash-hover-{id}");
    let hover_state = state.clone();
    let drag_state = state.clone();
    let drag = SashDrag {
        id: id.clone(),
        axis,
    };
    let strip = div()
        .id(id)
        .when(axis == SashAxis::Vertical, |d| d.cursor_col_resize())
        .when(axis == SashAxis::Horizontal, |d| d.cursor_row_resize())
        .on_hover(move |hovered, _, cx| {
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
                    this.update(cx, |s, cx| {
                        if s.epoch == epoch {
                            s.hovered = true;
                            cx.notify();
                        }
                    })
                    .ok();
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
                .debug_selector(move || hover_selector)
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .bg(colors.hover),
        )
    })
}

/// The strip's thickness as a pixel length.
pub fn thickness() -> gpui::Pixels {
    px(SASH_SIZE)
}
