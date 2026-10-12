//! Inline decorations: text a feature shows in the editor that the buffer does not have
//! (inlay hints). A feature replaces everything it shows as a whole
//! ([`EditorView::set_inline_decorations`]); edits move the items. A hint can have a tooltip
//! (hover) and a click action.
use crate::{EditorEvent, EditorView};
use gpui::{App, Context, Modifiers, Pixels, Point, SharedString, Window};
use nv_display::Injection;
pub use nv_display::{InjectSide, InjectStyle, InlayKind};
pub use nv_editor::InjectOwner as DecorationOwner;
use std::rc::Rc;

/// What a press on a hint carries: the modifier keys held and the click count (1, 2, ...).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InlineClick {
    pub modifiers: Modifiers,
    pub click_count: usize,
}

/// Returns whether it took the press (`false`: the editor handles it as a press on the text).
pub type OnClick = Rc<dyn Fn(InlineClick, &mut Window, &mut App) -> bool>;

#[derive(Clone)]
pub struct InlineDecoration {
    /// Buffer byte offset; tracked through edits.
    pub offset: usize,
    pub side: InjectSide,
    pub text: SharedString,
    pub style: InjectStyle,
    pub tooltip: Option<SharedString>,
    pub on_click: Option<OnClick>,
}

/// What the view keeps about an item: its tooltip and click action. The key is the id the
/// item's injection carries, the owner in its high half.
#[derive(Clone)]
pub(crate) struct InlineItem {
    pub tooltip: Option<SharedString>,
    pub on_click: Option<OnClick>,
}

fn owner_of(id: u64) -> u32 {
    (id >> 32) as u32
}

impl EditorView {
    /// Replace everything `owner` shows. Offsets are buffer bytes, tracked through edits.
    pub fn set_inline_decorations(
        &mut self,
        owner: DecorationOwner,
        items: Vec<InlineDecoration>,
        cx: &mut Context<Self>,
    ) {
        self.inline_items.retain(|id, _| owner_of(*id) != owner.0);
        let mut injections = Vec::with_capacity(items.len());
        for (ix, item) in items.into_iter().enumerate() {
            let id = (u64::from(owner.0) << 32) | ix as u64;
            if item.tooltip.is_some() || item.on_click.is_some() {
                self.inline_items.insert(
                    id,
                    InlineItem {
                        tooltip: item.tooltip,
                        on_click: item.on_click,
                    },
                );
            }
            injections.push(Injection {
                offset: item.offset,
                text: item.text.as_ref().into(),
                side: item.side,
                style: item.style,
                id,
            });
        }
        self.editor.set_injections(owner, injections);
        // The hovered item may be gone or have moved.
        self.inline_hover = None;
        cx.notify();
    }

    /// Underline one part of what `owner` shows (`index` is its place in the items given to
    /// [`EditorView::set_inline_decorations`]), in the link colour when `link`; `None` takes
    /// the underline away. Only the rows with that item are laid out again.
    pub fn set_inline_active(
        &mut self,
        owner: DecorationOwner,
        index: Option<usize>,
        link: bool,
        cx: &mut Context<Self>,
    ) {
        let active = index.map(|ix| ((u64::from(owner.0) << 32) | ix as u64, link));
        if self.inline_active != active {
            self.inline_active = active;
            cx.notify();
        }
    }

    /// The id of the injected span under a window position, if the view has an item for it.
    pub(crate) fn inline_at(&self, position: Point<Pixels>) -> Option<u64> {
        if self.inline_items.is_empty() {
            return None;
        }
        let l = self.layout.as_ref()?;
        let x = (position.x - l.bounds.origin.x).as_f32();
        let y = (position.y - l.bounds.origin.y).as_f32();
        if x < l.text_x || y < 0.0 || y >= l.metrics.height {
            return None;
        }
        let row_f = self.editor.scroll_row() + y / l.metrics.line_height;
        let last = self.editor.display_row_count().saturating_sub(1);
        if row_f >= self.editor.layout_row(last) + 1.0 {
            return None;
        }
        let row = self.editor.row_at_layout(row_f);
        let (line, shaped) = l.rows.iter().find(|(line, _)| line.row == row)?;
        let text_x = gpui::px(x - l.text_x + self.scroll_x);
        line.injected
            .iter()
            .find(|span| {
                shaped.x_for_index(span.text_range.start) <= text_x
                    && text_x < shaped.x_for_index(span.text_range.end)
            })
            .map(|span| span.id)
            .filter(|id| self.inline_items.contains_key(id))
    }

    /// The pointer moved: report the tooltip of the hint under it, or that there is none.
    pub(crate) fn inline_mouse_move(
        &mut self,
        position: Point<Pixels>,
        pressed: bool,
        cx: &mut Context<Self>,
    ) {
        if self.inline_items.is_empty() && self.inline_hover.is_none() {
            return;
        }
        let over = if pressed {
            None
        } else {
            self.inline_at(position)
        };
        if over != self.inline_hover {
            self.inline_hover = over;
            let offset = over
                .and_then(|id| {
                    self.editor
                        .injections()
                        .find(|(_, i)| i.id == id)
                        .map(|(_, i)| i.offset)
                })
                .unwrap_or(0);
            cx.emit(EditorEvent::InlineHover {
                tooltip: over.and_then(|id| self.inline_items[&id].tooltip.clone()),
                position,
                offset,
                item: over.map(|id| (DecorationOwner(owner_of(id)), (id & 0xffff_ffff) as usize)),
            });
        }
    }

    /// The pointer left the editor.
    pub(crate) fn inline_mouse_leave(&mut self, cx: &mut Context<Self>) {
        if self.inline_hover.take().is_some() {
            cx.emit(EditorEvent::InlineHover {
                tooltip: None,
                position: Point::default(),
                offset: 0,
                item: None,
            });
        }
    }

    /// A left press on a hint with a click action runs it; when the action takes the press
    /// it goes no further (the cursor stays). Returns whether it did.
    pub(crate) fn inline_click(
        &mut self,
        position: Point<Pixels>,
        click: InlineClick,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(on_click) = self
            .inline_at(position)
            .and_then(|id| self.inline_items[&id].on_click.clone())
        else {
            return false;
        };
        on_click(click, window, cx)
    }
}
