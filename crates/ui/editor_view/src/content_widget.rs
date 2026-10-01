//! Content widgets (VS Code `IContentWidget`): views shown at a text position, below its
//! line or above it, such as the suggest widget and the hover. Each has an id; showing one
//! replaces the one with its id. A widget of fixed size is placed where its owner says (who
//! sizes it and picks the side from [`EditorView::line_box`]); a measured one sizes itself,
//! is drawn hidden for a frame to measure it, and is then placed on its preferred side if
//! it fits there, else the other if it fits, else the roomier one (VS Code
//! `_layoutBoxInViewport`). Either way the editor keeps it at the position's x (clamped into
//! the editor) as the text scrolls.
use crate::EditorView;
use gpui::{AnyElement, AnyView, Context, div, prelude::*, px};
use std::{cell::Cell, rc::Rc};

#[derive(Clone)]
pub struct ContentWidget {
    pub view: AnyView,
    /// The buffer offset it is anchored at.
    pub offset: usize,
    pub placement: Placement,
    /// Its outer size, borders included; with `measure`, the most it may take.
    pub width: f32,
    pub height: f32,
    /// The view sizes itself (within `width` × `height`) and the editor measures it.
    pub measure: bool,
}

/// Where a content widget goes (`ContentWidgetPositionPreference`); a measured widget
/// takes the other side when its own does not fit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Placement {
    Above,
    Below,
    /// On the line itself, `dx` pixels right of the position (`EXACT`).
    Exact {
        dx: f32,
    },
    /// At `left`, `top` pixels from the editor's top-left (a widget placed beside another).
    At {
        left: f32,
        top: f32,
    },
    /// On the line, in the glyph margin at the editor's left edge (a glyph margin
    /// decoration).
    Gutter,
}

pub(crate) struct Slot {
    id: &'static str,
    widget: ContentWidget,
    /// A measured widget's size in the last frame (`None` before its first).
    measured: Rc<Cell<Option<(f32, f32)>>>,
}

/// Where a line is in the editor, from the last frame, in pixels from the editor's
/// top-left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineBox {
    pub top: f32,
    pub bottom: f32,
    /// The position's x.
    pub x: f32,
    pub editor_width: f32,
    pub editor_height: f32,
}

/// Where a content widget is drawn, in pixels from the editor's top-left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WidgetPlacement {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub above: bool,
}

impl EditorView {
    /// Show `widget` as `id` (or hide `id`'s).
    pub fn set_content_widget(
        &mut self,
        id: &'static str,
        widget: Option<ContentWidget>,
        cx: &mut Context<Self>,
    ) {
        let ix = self.content_widgets.iter().position(|s| s.id == id);
        match (ix, widget) {
            (Some(ix), Some(widget)) => {
                let slot = &mut self.content_widgets[ix];
                // Another view is measured again.
                if slot.widget.view.entity_id() != widget.view.entity_id() {
                    slot.measured.set(None);
                }
                slot.widget = widget;
            }
            (None, Some(widget)) => self.content_widgets.push(Slot {
                id,
                widget,
                measured: Rc::default(),
            }),
            (Some(ix), None) => {
                self.content_widgets.remove(ix);
            }
            (None, None) => return,
        }
        cx.notify();
    }

    pub fn content_widget(&self, id: &str) -> Option<&ContentWidget> {
        self.content_widgets
            .iter()
            .find(|s| s.id == id)
            .map(|s| &s.widget)
    }

    /// Where `id` was placed in the last frame; `None` when hidden, out of view, or not yet
    /// measured.
    pub fn content_widget_placement(&self, id: &str) -> Option<WidgetPlacement> {
        self.placement(self.content_widgets.iter().find(|s| s.id == id)?)
    }

    /// `offset`'s line and x in the last frame; `None` before one, or when the line is out
    /// of view.
    pub fn line_box(&self, offset: usize) -> Option<LineBox> {
        let l = self.layout.as_ref()?;
        let offset = offset.min(self.editor.rope().len_bytes());
        let row = self.editor.display_point(offset).row;
        let (line, shaped) = l.rows.iter().find(|(line, _)| line.row == row)?;
        let lh = l.metrics.line_height;
        let top = (self.editor.layout_row(row) - self.editor.scroll_row()) * lh;
        let col = offset
            .saturating_sub(line.buffer_start)
            .min(line.buffer_len);
        let x = l.text_x + shaped.x_for_index(line.text_index(col)).as_f32() - self.scroll_x;
        Some(LineBox {
            top,
            bottom: top + lh,
            x,
            editor_width: l.bounds.size.width.as_f32(),
            editor_height: l.bounds.size.height.as_f32(),
        })
    }

    fn placement(&self, slot: &Slot) -> Option<WidgetPlacement> {
        let w = &slot.widget;
        let b = self.line_box(w.offset)?;
        let (width, height) = if w.measure {
            slot.measured.get()?
        } else {
            (w.width, w.height)
        };
        if let Placement::At { left, top } = w.placement {
            return Some(WidgetPlacement {
                left,
                top,
                width,
                height,
                above: false,
            });
        }
        let on_line = match w.placement {
            Placement::Exact { dx } => Some((b.x + dx).min(b.editor_width - width).max(0.0)),
            Placement::Gutter => Some(0.0),
            Placement::Above | Placement::Below | Placement::At { .. } => None,
        };
        if let Some(left) = on_line {
            return Some(WidgetPlacement {
                left,
                top: b.top,
                width,
                height,
                above: false,
            });
        }
        let prefer_above = w.placement == Placement::Above;
        let (height, above) = if w.measure {
            let space_above = b.top;
            let space_below = b.editor_height - b.bottom;
            let fits_above = height <= space_above;
            let fits_below = height <= space_below;
            let above = if prefer_above {
                fits_above || (!fits_below && space_above >= space_below)
            } else {
                !fits_below && (fits_above || space_above > space_below)
            };
            let space = if above { space_above } else { space_below };
            (height.min(space.max(0.0)), above)
        } else {
            (height, prefer_above)
        };
        let left = b.x.min(b.editor_width - width).max(0.0);
        let top = if above { b.top - height } else { b.bottom };
        Some(WidgetPlacement {
            left,
            top,
            width,
            height,
            above,
        })
    }

    /// The content widgets, in the order they were first shown.
    pub(crate) fn render_content_widgets(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let editor = cx.entity_id();
        self.content_widgets
            .iter()
            .filter_map(|slot| {
                let w = &slot.widget;
                if !w.measure {
                    let p = self.placement(slot)?;
                    return Some(
                        div()
                            .id(slot.id)
                            .absolute()
                            .left(px(p.left))
                            .top(px(p.top))
                            .w(px(p.width))
                            .h(px(p.height))
                            .occlude()
                            .child(w.view.clone())
                            .into_any_element(),
                    );
                }
                self.line_box(w.offset)?;
                let measured = slot.measured.clone();
                let frame = div()
                    .on_children_prepainted(move |bounds, _, cx| {
                        let size = bounds
                            .first()
                            .map(|b| (b.size.width.as_f32(), b.size.height.as_f32()));
                        if size.is_some() && measured.get() != size {
                            measured.set(size);
                            cx.notify(editor);
                        }
                    })
                    .id(slot.id)
                    .absolute()
                    .max_w(px(w.width))
                    .max_h(px(w.height))
                    .items_start()
                    .overflow_hidden()
                    .child(w.view.clone());
                Some(match self.placement(slot) {
                    Some(p) => frame
                        .left(px(p.left))
                        .top(px(p.top))
                        .max_h(px(p.height))
                        .occlude()
                        .into_any_element(),
                    // Not measured yet: drawn out of sight at the top-left.
                    None => frame
                        .left(px(0.0))
                        .top(px(0.0))
                        .invisible()
                        .into_any_element(),
                })
            })
            .collect()
    }
}
