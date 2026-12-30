//! The editor area as a 2D grid: every group is placed absolutely from `EditorGroups`' grid
//! (nested rows and columns), a sash sits on every boundary and a maximized group fills the
//! card. The geometry is read from the grid once per change (`Grid::revision`), not rebuilt
//! per frame.
use crate::centered_layout::Side;
use crate::{
    globals::ThemeExt,
    layout::{CARD_MARGIN, TITLE_BAR_HEIGHT},
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{
    AnyElement, Context, DragMoveEvent, ElementId, SharedString, Window, div, prelude::*, px,
};
use nv_widgets::sash::{SashAxis, SashDrag, sash};
use nv_workspace::grid::{Axis, Rect, SashSpec};
use std::rc::Rc;

/// The card's 1 px border on each side.
const CARD_BORDER: f32 = 1.;

/// The grid as drawn: each group's index and rectangle, and the sashes.
pub(crate) struct GridGeometry {
    pub groups: Vec<(usize, Rect)>,
    pub sashes: Vec<SashView>,
}

/// A sash with what drawing it needs, built once per grid change rather than per frame.
pub(crate) struct SashView {
    pub spec: SashSpec,
    /// Names the sash by what it is (its branch path and index), not by its position in the
    /// list: a drag finds the same sash even when the list was rebuilt meanwhile.
    pub id: SharedString,
    pub path: Rc<[usize]>,
}

const SASH_ID_PREFIX: &str = "grid-sash:";
/// The margin sashes' ids and test selectors, spelled once so a frame builds no string.
const MARGIN_SASH_IDS: [&str; 2] = ["margin-sash:0", "margin-sash:1"];
const MARGIN_SASH_SELECTORS: [&str; 2] = ["margin-sash-0", "margin-sash-1"];
const MARGIN_SELECTORS: [&str; 2] = ["margin-0", "margin-1"];

/// The element id of the sash after child `index` of the branch at `path`.
pub fn sash_id(path: &[usize], index: usize) -> String {
    let path: Vec<String> = path.iter().map(usize::to_string).collect();
    format!("{SASH_ID_PREFIX}{}:{index}", path.join("."))
}

/// The `(path, index)` a [`sash_id`] names.
pub fn parse_sash_id(id: &str) -> Option<(Vec<usize>, usize)> {
    let rest = id.strip_prefix(SASH_ID_PREFIX)?;
    let (path, index) = rest.split_once(':')?;
    let path = if path.is_empty() {
        Vec::new()
    } else {
        path.split('.')
            .map(|p| p.parse().ok())
            .collect::<Option<Vec<usize>>>()?
    };
    Some((path, index.parse().ok()?))
}

/// `editorGroup.border` is drawn on the left edge of every group that has a neighbour there
/// and on the top edge of every group that has one above.
pub fn group_border_sides(rect: Rect) -> (bool, bool) {
    (rect.x > 0.5, rect.y > 0.5)
}

/// How far the sash must move for the pointer to be on it: the pointer's position along the
/// sash's axis minus the line the sash sits on, in px.
pub fn sash_target_delta(spec: &SashSpec, pointer_along_axis: f32) -> f32 {
    let line = match spec.axis {
        Axis::Horizontal => spec.rect.x,
        Axis::Vertical => spec.rect.y,
    };
    pointer_along_axis - line
}

impl Workbench {
    /// The size of the area the groups share (the editor card inside its border), from the
    /// window size and the parts shown. The single source for laying out the grid.
    pub fn editor_extent(&self, window: &Window) -> (f32, f32) {
        let vp = window.viewport_size();
        let status = self.status_bar_height();
        let aux = if self.aux_drawn() {
            self.eff_sizes.aux + CARD_MARGIN
        } else {
            0.
        };
        // A panel at the top or bottom takes height from the editor, one beside it width.
        let panel = if self.panel_visible {
            self.eff_sizes.panel + CARD_MARGIN
        } else {
            0.
        };
        let (beside, above) = if self.panel_position.is_vertical() {
            (self.vertical_panel_width(), 0.)
        } else {
            (0., panel)
        };
        let width = vp.width.as_f32()
            - 2. * CARD_MARGIN
            - self.left_card_slot()
            - aux
            - beside
            - 2. * CARD_BORDER;
        let height = vp.height.as_f32()
            - self.banner_height
            - TITLE_BAR_HEIGHT
            - status
            - CARD_MARGIN
            - above
            - 2. * CARD_BORDER;
        (width.max(0.), height.max(0.))
    }

    /// Lay the groups out for this frame (a no-op when the size did not change) and give
    /// back the geometry, rebuilt only when the grid changed.
    fn grid_geometry(&mut self, window: &Window) -> Rc<GridGeometry> {
        let (w, h) = self.editor_extent(window);
        let (left, right) = self.centered_margins_for(w);
        self.groups.layout((w - left - right).max(0.), h);
        let revision = self.groups.grid().revision();
        if let Some((seen, geometry)) = &*self.grid_geometry.borrow()
            && *seen == revision
        {
            return geometry.clone();
        }
        let geometry = Rc::new(GridGeometry {
            groups: self
                .groups
                .grid()
                .rects()
                .into_iter()
                .filter_map(|(id, rect)| Some((self.groups.index_of_group(id)?, rect)))
                .collect(),
            sashes: self
                .groups
                .grid()
                .sashes()
                .into_iter()
                .map(|spec| SashView {
                    id: sash_id(&spec.path, spec.index).into(),
                    path: spec.path.as_slice().into(),
                    spec,
                })
                .collect(),
        });
        *self.grid_geometry.borrow_mut() = Some((revision, geometry.clone()));
        geometry
    }

    /// The children of the editor card: the groups placed from the grid, and a sash per
    /// boundary. A group hidden by maximize is not drawn and has no sash.
    pub(crate) fn render_grid(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let geometry = self.grid_geometry(window);
        let t = cx.theme();
        let border = color(t, "editorGroup.border");
        let sash_style = self.sash_style(cx);
        let sash_size = self.sash_sizes().0;
        let (margin_left, margin_right) = self.centered_margins(window);
        let mut container = div()
            .id("editor-grid")
            .relative()
            .size_full()
            .overflow_hidden()
            .on_drag_move(cx.listener(|wb, ev: &DragMoveEvent<SashDrag>, _, cx| {
                wb.drag_grid_sash(ev, cx);
            }));
        for (gi, rect) in geometry.groups.iter().copied() {
            let (left, top) = group_border_sides(rect);
            container = container.child(
                div()
                    .absolute()
                    .left(px(rect.x))
                    .top(px(rect.y))
                    .w(px(rect.w))
                    .h(px(rect.h))
                    .child(self.render_group(gi, rect.w, cx))
                    .when(left, |d| d.child(border_line(true, border, gi)))
                    .when(top, |d| d.child(border_line(false, border, gi))),
            );
        }
        for (n, view) in geometry.sashes.iter().enumerate() {
            let spec = &view.spec;
            let workbench = cx.entity().downgrade();
            let path = view.path.clone();
            let side_by_side = spec.axis == Axis::Horizontal;
            let strip = sash(
                ElementId::Name(view.id.clone()),
                if side_by_side {
                    SashAxis::Vertical
                } else {
                    SashAxis::Horizontal
                },
                sash_style,
                move |_, cx| {
                    workbench
                        .update(cx, |wb, cx| {
                            wb.groups.reset_sash(&path);
                            cx.notify();
                        })
                        .ok();
                },
                window,
                cx,
            )
            .debug_selector(move || format!("sash-{n}"))
            .absolute();
            container = container.child(if side_by_side {
                strip
                    .left(px(spec.rect.x - sash_size / 2.))
                    .top(px(spec.rect.y))
                    .w(px(sash_size))
                    .h(px(spec.rect.h))
            } else {
                strip
                    .top(px(spec.rect.y - sash_size / 2.))
                    .left(px(spec.rect.x))
                    .h(px(sash_size))
                    .w(px(spec.rect.w))
            });
        }
        if margin_left == 0. && margin_right == 0. && !self.is_centered() {
            return container.into_any_element();
        }
        self.centered_frame(container, margin_left, margin_right, window, cx)
    }

    /// The grid between its two margins (Centered Layout): the margins are painted with
    /// `editorPane.background` (nothing when the theme has none) and each carries a sash.
    fn centered_frame(
        &self,
        grid: gpui::Stateful<gpui::Div>,
        left: f32,
        right: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let fill = cx
            .theme()
            .color("editorPane.background")
            .map(crate::theme_ext::hsla_of);
        let (sash_size, _) = self.sash_sizes();
        let style = self.sash_style(cx);
        let margin_sash = |n: usize, window: &mut Window, cx: &mut Context<Self>| {
            let workbench = cx.entity().downgrade();
            sash(
                ElementId::Name(MARGIN_SASH_IDS[n].into()),
                SashAxis::Vertical,
                style,
                move |_, cx| {
                    workbench.update(cx, |wb, cx| wb.reset_margins(cx)).ok();
                },
                window,
                cx,
            )
            .debug_selector(move || MARGIN_SASH_SELECTORS[n].into())
            .absolute()
            .top_0()
            .h_full()
            .w(px(sash_size))
        };
        let margin = |n: usize| {
            div()
                .debug_selector(move || MARGIN_SELECTORS[n].into())
                .absolute()
                .top_0()
                .h_full()
                .when_some(fill, |d, c| d.bg(c))
        };
        div()
            .id("centered-layout")
            .relative()
            .size_full()
            .overflow_hidden()
            .on_drag_move(cx.listener(|wb, ev: &DragMoveEvent<SashDrag>, _, cx| {
                let ElementId::Name(name) = &ev.drag(cx).id else {
                    return;
                };
                let side = match name.as_ref() {
                    id if id == MARGIN_SASH_IDS[0] => Side::Left,
                    id if id == MARGIN_SASH_IDS[1] => Side::Right,
                    _ => return,
                };
                let pointer = (ev.event.position.x - ev.bounds.origin.x).as_f32();
                let width = ev.bounds.size.width.as_f32();
                wb.drag_margin(side, pointer, width, ev.event.modifiers.alt, cx);
            }))
            .child(margin(0).left_0().w(px(left)))
            .child(margin(1).right_0().w(px(right)))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .h_full()
                    .left(px(left))
                    .right(px(right))
                    .child(grid),
            )
            .child(margin_sash(0, window, cx).left(px(left - sash_size / 2.)))
            .child(margin_sash(1, window, cx).right(px(right - sash_size / 2.)))
            .into_any_element()
    }

    /// A drag of a grid sash: the pointer is at `ev`'s position inside the grid `ev.bounds`.
    /// The sash is the one the drag's id names (its branch path and index), looked up in the
    /// grid as it is now.
    fn drag_grid_sash(&mut self, ev: &DragMoveEvent<SashDrag>, cx: &mut Context<Self>) {
        let drag = ev.drag(cx);
        let ElementId::Name(name) = &drag.id else {
            return;
        };
        let Some((path, index)) = parse_sash_id(name) else {
            return;
        };
        let axis = drag.axis;
        // The drag outlives the layout it started in: a sash that is gone, or now on another
        // axis, is ignored.
        let Some(spec) = self
            .groups
            .grid()
            .sashes()
            .into_iter()
            .find(|s| s.path == path && s.index == index)
        else {
            return;
        };
        let expected = if spec.axis == Axis::Horizontal {
            SashAxis::Vertical
        } else {
            SashAxis::Horizontal
        };
        if axis != expected {
            return;
        }
        let pointer = match spec.axis {
            Axis::Horizontal => (ev.event.position.x - ev.bounds.origin.x).as_f32(),
            Axis::Vertical => (ev.event.position.y - ev.bounds.origin.y).as_f32(),
        };
        let delta = sash_target_delta(&spec, pointer);
        if self.groups.drag_sash(&spec.path, spec.index, delta) != 0. {
            cx.notify();
        }
    }
}
/// A 1 px `editorGroup.border` line on the left or top edge of a group.
fn border_line(vertical: bool, color: gpui::Hsla, group: usize) -> impl IntoElement {
    div()
        .debug_selector(move || {
            let side = if vertical { "left" } else { "top" };
            format!("group-{group}-border-{side}")
        })
        .absolute()
        .when(vertical, |d| d.left_0().top_0().bottom_0().w(px(1.)))
        .when(!vertical, |d| d.top_0().left_0().right_0().h(px(1.)))
        .bg(color)
}
