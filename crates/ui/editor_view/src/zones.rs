//! View zone widgets (VS Code `ZoneWidget`): a view shown in a zone of blank lines below a
//! line, as wide as the text area left of the minimap and the vertical scrollbar.
use crate::{EditorView, plan};
use gpui::{AnyElement, AnyView, Context, Hsla, div, prelude::*, px};
use nv_editor::ZoneId;

impl EditorView {
    /// Open a zone `rows` lines tall below the line of `offset` showing `view`, and scroll
    /// it into view with the line above it (VS Code `ZoneWidget.show` reveals the zone).
    /// With `arrow`, an arrow of that colour points from the zone's top at `offset`.
    pub fn add_zone_widget(
        &mut self,
        offset: usize,
        rows: f32,
        view: AnyView,
        arrow: Option<Hsla>,
        cx: &mut Context<Self>,
    ) -> ZoneId {
        self.add_zone_widget_with_reveal(offset, rows, view, arrow, true, cx)
    }

    /// Like [`Self::add_zone_widget`], without scrolling the viewport to reveal the new zone
    /// (pre-audit T20-03: inline review zones must not jump the editor while the agent edits).
    pub fn add_zone_widget_silent(
        &mut self,
        offset: usize,
        rows: f32,
        view: AnyView,
        arrow: Option<Hsla>,
        cx: &mut Context<Self>,
    ) -> ZoneId {
        self.add_zone_widget_with_reveal(offset, rows, view, arrow, false, cx)
    }

    fn add_zone_widget_with_reveal(
        &mut self,
        offset: usize,
        rows: f32,
        view: AnyView,
        arrow: Option<Hsla>,
        reveal: bool,
        cx: &mut Context<Self>,
    ) -> ZoneId {
        let id = self.update_editor(cx, |ed| {
            let id = ed.add_zone(offset, rows);
            if arrow.is_some() {
                ed.set_zone_arrow(id, Some(offset));
            }
            if reveal && let Some(z) = ed.zones().into_iter().find(|z| z.id == id) {
                ed.reveal_layout_rows(z.top - 1.0, z.top + z.rows);
            }
            id
        });
        self.zone_views.push((id, view));
        if let Some(color) = arrow {
            self.zone_arrows.push((id, color));
        }
        cx.notify();
        id
    }

    /// Recolour a zone's arrow (a theme change, another severity).
    pub fn set_zone_arrow_color(&mut self, id: ZoneId, color: Hsla, cx: &mut Context<Self>) {
        for a in self.zone_arrows.iter_mut().filter(|a| a.0 == id) {
            a.1 = color;
        }
        cx.notify();
    }

    /// Resize a zone (a widget that grew or shrank).
    pub fn set_zone_rows(&mut self, id: ZoneId, rows: f32, cx: &mut Context<Self>) {
        self.update_editor(cx, |ed| ed.set_zone_rows(id, rows));
        cx.notify();
    }

    /// Close a zone and drop its view; `false` when it was not open.
    pub fn remove_zone_widget(&mut self, id: ZoneId, cx: &mut Context<Self>) -> bool {
        self.zone_views.retain(|(z, _)| *z != id);
        self.zone_arrows.retain(|a| a.0 != id);
        let removed = self.update_editor(cx, |ed| ed.remove_zone(id));
        cx.notify();
        removed
    }

    /// The open zone widgets, in the order they were added.
    pub fn zone_widgets(&self) -> Vec<ZoneId> {
        self.zone_views.iter().map(|(id, _)| *id).collect()
    }

    /// Each visible zone's view, placed over its zone.
    pub(crate) fn render_zones(&self) -> Vec<AnyElement> {
        if self.zone_views.is_empty() {
            return Vec::new();
        }
        let lh = self.font_at(self.zoom_applied).1.as_f32();
        let scroll = self.editor.scroll_row();
        let (width, height) = match &self.layout {
            Some(l) => (
                (l.metrics.width - l.metrics.minimap_width - plan::SCROLLBAR_WIDTH).max(0.0),
                l.metrics.height,
            ),
            None => return Vec::new(),
        };
        self.editor
            .zones_between(scroll, scroll + height / lh)
            .into_iter()
            .filter_map(|z| {
                let (_, view) = self.zone_views.iter().find(|(id, _)| *id == z.id)?;
                let y = (z.top - scroll) * lh;
                let h = z.rows * lh;
                (y < height && y + h > 0.0).then(|| {
                    div()
                        .id(("zone", z.id.0 as usize))
                        .absolute()
                        .left_0()
                        .top(px(y))
                        .w(px(width))
                        .h(px(h))
                        // Clicks stay on the zone; the wheel still scrolls the editor.
                        .block_mouse_except_scroll()
                        .child(view.clone())
                        .into_any_element()
                })
            })
            .collect()
    }
}
