//! Folding in the view: clicks on the gutter's controls and on a folded line's placeholder
//! (VS Code `FoldingController.onEditorMouseDown` / `onEditorMouseUp`), their tooltips, the
//! pointer over the gutter, and the two 200ms schedulers (reveal the cursor, refresh the
//! provider).
use crate::{EditorView, plan};
use gpui::{
    AnyElement, AppContext, Context, InteractiveElement, IntoElement, Modifiers, MouseButton,
    ParentElement, Pixels, Point, Render, SharedString, StatefulInteractiveElement, Styled, Window,
    div, px,
};
use nv_editor::folding::{FoldingModel, FoldingOptions};
use nv_settings::ShowFoldingControls;
use nv_widgets::busy;
use std::time::Duration;

/// `cursorChangedScheduler` (200ms) and the update scheduler's minimum delay.
pub(crate) const FOLD_DELAY: Duration = Duration::from_millis(200);
/// VS Code ignores a press in the first pixels of the lane: `offsetX - offsetLeft < 4`.
const LANE_DEAD_ZONE: f32 = 4.0;

/// The press a release is matched against: its buffer row and whether it hit a control.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FoldPress {
    row: u32,
    icon: bool,
}

/// Where the pointer rests over a fold control, in view coordinates: the lane's cell of that
/// row, which shows the control's tooltip (the bundle's `title` on the control's cell).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FoldTooltip {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    text: SharedString,
}

/// The tooltip's view.
struct FoldTip {
    text: SharedString,
    style: crate::style::MessageStyle,
}

impl Render for FoldTip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.))
            .py(px(4.))
            .text_size(px(12.))
            .border_1()
            .border_color(self.style.foreground.opacity(0.3))
            .bg(self.style.background)
            .text_color(self.style.foreground)
            .child(self.text.clone())
    }
}

/// What a window position is, for folding.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Target {
    /// The line decorations lane, `x` pixels from its left edge.
    Lane {
        row: u32,
        x: f32,
    },
    /// The text area. `at_end`: the position is the row's max column (on the placeholder or
    /// at the end of the text); `after_text`: right of everything the row shows.
    Text {
        row: u32,
        at_end: bool,
        after_text: bool,
    },
    Other,
}

impl EditorView {
    /// The folding options the style asks for.
    pub(crate) fn folding_options(&self) -> FoldingOptions {
        let d = &self.style.display;
        FoldingOptions {
            enabled: d.folding && self.style.folding,
            strategy: d.folding_strategy,
            maximum_regions: d.folding_maximum_regions,
            imports_by_default: d.folding_imports_by_default,
        }
    }

    /// Give the editor the style's folding options (and run the provider once).
    pub(crate) fn sync_folding_options(&mut self) {
        self.editor.set_folding_options(self.folding_options());
    }

    fn fold_target(&self, position: Point<Pixels>) -> Target {
        let Some(l) = &self.layout else {
            return Target::Other;
        };
        let x = (position.x - l.bounds.origin.x).as_f32();
        let y = (position.y - l.bounds.origin.y).as_f32();
        if x < 0.0 || y < 0.0 || y >= l.metrics.height {
            return Target::Other;
        }
        let row_f = self.editor.scroll_row() + y / l.metrics.line_height;
        let last = self.editor.display_row_count().saturating_sub(1);
        if row_f >= self.editor.layout_row(last) + 1.0 {
            return Target::Other;
        }
        let display_row = self.editor.row_at_layout(row_f);
        let rope = self.editor.rope();
        let row = self.editor.display_map().buffer_row_of(&rope, display_row);
        let gutter = l.metrics.gutter(plan::line_count(&self.editor));
        if l.metrics.folding
            && x >= gutter.decorations_left
            && x < gutter.decorations_left + gutter.decorations_width
        {
            return Target::Lane {
                row,
                x: x - gutter.decorations_left,
            };
        }
        if x < l.text_x {
            return Target::Other;
        }
        let local = x - l.text_x + self.scroll_x;
        let after_text = l
            .rows
            .iter()
            .find(|(line, _)| line.row == display_row)
            .is_some_and(|(_, shaped)| local > shaped.width().as_f32());
        let offset = self.offset_for_position(position);
        let at_end = after_text || offset == rope.line_range(row as usize).end;
        Target::Text {
            row,
            at_end,
            after_text,
        }
    }

    /// A press: a control in the lane (at least 4px in) is held for the release and takes the
    /// press, so the cursor stays; a press on a folded line's end is held and goes on to
    /// place the cursor. Returns whether the press is used up.
    pub(crate) fn fold_mouse_down(&mut self, position: Point<Pixels>) -> bool {
        self.fold_press = None;
        if !self.editor.folding_enabled() {
            return false;
        }
        match self.fold_target(position) {
            Target::Lane { row, x } if x >= LANE_DEAD_ZONE => {
                self.fold_press = Some(FoldPress { row, icon: true });
                true
            }
            Target::Text {
                row,
                at_end,
                after_text,
            } if !self.editor.display_map().hidden().is_empty() => {
                let counts = if after_text {
                    self.style.display.unfold_on_click_after_end_of_line
                } else {
                    at_end
                };
                if counts {
                    self.fold_press = Some(FoldPress { row, icon: false });
                }
                false
            }
            _ => false,
        }
    }

    /// The release: on the same row (and on a control, or at the end of the line), toggle.
    pub(crate) fn fold_mouse_up(
        &mut self,
        position: Point<Pixels>,
        button: MouseButton,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        let Some(press) = self.fold_press.take() else {
            return;
        };
        let same = match self.fold_target(position) {
            Target::Lane { row, .. } => press.icon && row == press.row,
            Target::Text { row, at_end, .. } => !press.icon && row == press.row && at_end,
            Target::Other => false,
        };
        if !same {
            return;
        }
        let model = self.editor.folding();
        let Some(i) = model
            .region_at_line(press.row)
            .filter(|&i| model.regions()[i].start == press.row)
        else {
            return;
        };
        let collapsed = model.regions()[i].collapsed;
        if !(press.icon || collapsed) {
            return;
        }
        let toggled = click_regions(
            model,
            i,
            modifiers.alt,
            modifiers.shift || button == MouseButton::Middle,
        );
        let at = self.editor.rope().line_to_byte(press.row as usize);
        self.update_editor(cx, |ed| {
            ed.fold_toggle(&toggled);
            ed.reveal_offset_center_if_outside(at);
        });
    }

    /// The tooltip of the control under a window position.
    pub fn fold_tooltip_at(&self, position: Point<Pixels>) -> Option<SharedString> {
        let Target::Lane { row, .. } = self.fold_target(position) else {
            return None;
        };
        let model = self.editor.folding();
        let i = model.region_at_line(row)?;
        let r = &model.regions()[i];
        (r.start == row && self.editor.folding_enabled()).then(|| {
            if r.collapsed {
                "Click to expand the range.".into()
            } else {
                "Click to collapse the range.".into()
            }
        })
    }

    /// The tooltip target under the pointer (`None` when it is not on a control).
    pub(crate) fn update_fold_tooltip(&mut self, position: Option<Point<Pixels>>) -> bool {
        let target = position.and_then(|p| {
            let text = self.fold_tooltip_at(p)?;
            let l = self.layout.as_ref()?;
            let gutter = l.metrics.gutter(plan::line_count(&self.editor));
            let y = (p.y - l.bounds.origin.y).as_f32();
            let row = self
                .editor
                .row_at_layout(self.editor.scroll_row() + y / l.metrics.line_height);
            Some(FoldTooltip {
                left: gutter.decorations_left,
                top: (self.editor.layout_row(row) - self.editor.scroll_row())
                    * l.metrics.line_height,
                width: gutter.decorations_width,
                height: l.metrics.line_height,
                text,
            })
        });
        let changed = self.fold_tooltip != target;
        self.fold_tooltip = target;
        changed
    }

    /// An empty box over the hovered control's cell that carries its tooltip. It takes no
    /// presses: the editor's own handlers see them as they do under the other overlays.
    pub(crate) fn render_fold_tooltip(&self) -> Option<AnyElement> {
        let t = self.fold_tooltip.as_ref()?;
        let (text, style) = (t.text.clone(), self.style.message.clone());
        Some(
            div()
                .id("fold-tooltip")
                .debug_selector(|| "fold-tooltip".into())
                .absolute()
                .left(px(t.left))
                .top(px(t.top))
                .w(px(t.width))
                .h(px(t.height))
                .tooltip(move |_, cx| {
                    cx.new(|_| FoldTip {
                        text: text.clone(),
                        style: style.clone(),
                    })
                    .into()
                })
                .into_any_element(),
        )
    }

    /// The pointer over the gutter shows the expanded controls (`mouseover`).
    pub(crate) fn fold_pointer_moved(&mut self, position: Option<Point<Pixels>>) -> bool {
        let over = position.is_some_and(|p| {
            self.layout.as_ref().is_some_and(|l| {
                let x = (p.x - l.bounds.origin.x).as_f32();
                let y = (p.y - l.bounds.origin.y).as_f32();
                // A left-hand minimap's columns are before the gutter, but not part of it.
                (0.0..l.text_x).contains(&x) && (0.0..l.metrics.height).contains(&y)
            })
        }) && position.is_some_and(|p| self.minimap_at(p).is_none())
            && self.style.display.show_folding_controls == ShowFoldingControls::Mouseover;
        std::mem::replace(&mut self.fold_hover, over) != over
    }

    /// Reveal the cursor in 200ms: a selection that starts in hidden rows unfolds what hides it.
    pub(crate) fn schedule_fold_reveal(&mut self, cx: &mut Context<Self>) {
        if !self.editor.folding_enabled() || self.editor.display_map().hidden().is_empty() {
            return;
        }
        self.fold_reveal_epoch += 1;
        let (epoch, window) = (self.fold_reveal_epoch, self.window);
        self.fold_reveal_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FOLD_DELAY).await;
            // A busy app delays the fold by a frame, no more.
            busy::update_when_free(window, &this, cx, |this, cx| {
                if this.fold_reveal_epoch == epoch {
                    this.update_editor(cx, |ed| ed.reveal_cursor_folds());
                }
            })
            .await;
        }));
    }

    /// Run the provider again 200ms after the last text change.
    pub(crate) fn schedule_fold_refresh(&mut self, cx: &mut Context<Self>) {
        if !self.editor.folding_enabled() {
            return;
        }
        self.fold_refresh_epoch += 1;
        let (epoch, window) = (self.fold_refresh_epoch, self.window);
        self.fold_refresh_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FOLD_DELAY).await;
            // A busy app delays the fold by a frame, no more.
            busy::update_when_free(window, &this, cx, |this, cx| {
                if this.fold_refresh_epoch == epoch {
                    this.update_editor(cx, |ed| ed.refresh_folding());
                }
            })
            .await;
        }));
    }
}

/// The regions a click on the control of region `i` toggles: alt, every region unrelated to
/// it (the collapsed ones if any are, else all); shift or middle, its descendants in its own
/// state, and the region itself when it is collapsed or nothing else changes; a plain click,
/// the region.
fn click_regions(model: &FoldingModel, i: usize, alt: bool, descendants: bool) -> Vec<usize> {
    let regions = model.regions();
    let a = &regions[i];
    if alt {
        let unrelated =
            model.regions_inside(None, &|g, _| !g.contained_by(a) && !a.contained_by(g));
        let collapsed: Vec<usize> = unrelated
            .iter()
            .copied()
            .filter(|&g| regions[g].collapsed)
            .collect();
        return if collapsed.is_empty() {
            unrelated
        } else {
            collapsed
        };
    }
    let mut out = Vec::new();
    if descendants {
        out.extend(model.regions_inside(Some(i), &|c, _| c.collapsed == a.collapsed));
    }
    if a.collapsed || !descendants || out.is_empty() {
        out.push(i);
    }
    out
}
