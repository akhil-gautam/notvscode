//! CodeLens zones (VS Code's `CodeLensContribution`): one zone above each line that has
//! lenses, with the lens text drawn at the line's first non-whitespace column. The zones are
//! the editor's own (they push the lines below them down); what they show is not a widget
//! but cells this view draws, so a reload that keeps the same lines keeps the same zones and
//! the text does not jump.
use crate::EditorView;
use gpui::{
    AnyElement, App, Context, Hsla, MouseButton, SharedString, Window, div, prelude::*, px,
};
use nv_editor::ZoneId;
use nv_icons::Icon;
use std::{collections::HashMap, rc::Rc};

/// A piece of a cell: text, or a codicon.
#[derive(Clone, Debug, PartialEq)]
pub enum LensPiece {
    Text(SharedString),
    Icon(Icon),
}

/// One title (a link when it has an `action`) or a separator.
#[derive(Clone, Debug, PartialEq)]
pub struct LensCell {
    pub pieces: Vec<LensPiece>,
    /// What a click reports: the shell's index of the command.
    pub action: Option<usize>,
}

/// The cells of one line.
#[derive(Clone, Debug, PartialEq)]
pub struct LensLine {
    /// The buffer row the zone is above.
    pub line: u32,
    /// What a click on this line's cells reports first, so a click that lands after the
    /// shell replaced its lenses still finds the lens it was drawn from.
    pub tag: u64,
    pub cells: Vec<LensCell>,
}

#[derive(Clone, Debug)]
pub struct LensStyle {
    pub font_size: f32,
    pub font_family: Option<SharedString>,
    /// The zone's height in pixels.
    pub height: f32,
    pub color: Hsla,
}

/// `(tag, action)` of the clicked cell.
pub type OnLensClick = Rc<dyn Fn(u64, usize, &mut Window, &mut App)>;

#[derive(Default)]
pub(crate) struct LensState {
    cells: HashMap<ZoneId, (u64, Vec<LensCell>)>,
    style: Option<LensStyle>,
    on_click: Option<OnLensClick>,
}

impl LensState {
    pub(crate) fn clear(&mut self) {
        *self = LensState::default();
    }
}

impl EditorView {
    /// Show `lines` as lens zones: a zone that is already above one of the lines is kept
    /// (and resized), the rest are removed and the missing ones added.
    pub fn set_lens_lines(
        &mut self,
        lines: Vec<LensLine>,
        style: LensStyle,
        on_click: Option<OnLensClick>,
        cx: &mut Context<Self>,
    ) {
        let lh = self.font_at(self.zoom_applied).1.as_f32().max(1.0);
        let rows = style.height / lh;
        let existing: Vec<(ZoneId, u32)> = self.lens_zone_lines();
        let mut next: HashMap<ZoneId, (u64, Vec<LensCell>)> = HashMap::new();
        // The zones above each line (more than one when edits joined lines): a line takes
        // one of them, the rest are dropped. A map, so a reply costs O(lines), not O(L^2).
        let mut free: HashMap<u32, Vec<ZoneId>> = HashMap::new();
        for (id, line) in existing {
            free.entry(line).or_default().push(id);
        }
        let mut add: Vec<LensLine> = Vec::new();
        for l in lines {
            match free.get_mut(&l.line).and_then(Vec::pop) {
                Some(id) => {
                    next.insert(id, (l.tag, l.cells));
                }
                None => add.push(l),
            }
        }
        let drop: Vec<ZoneId> = free.into_values().flatten().collect();
        let keep: Vec<ZoneId> = next.keys().copied().collect();
        // One pass over the editor: each change on its own would settle the scroll position
        // against every zone again.
        let added: Vec<(u64, Vec<LensCell>, ZoneId)> = self.update_editor(cx, |ed| {
            for id in &drop {
                ed.remove_zone_unsettled(*id);
            }
            for id in keep {
                ed.set_zone_rows_unsettled(id, rows);
            }
            let out = add
                .into_iter()
                .map(|l| {
                    let at = ed.rope().line_to_byte(l.line as usize);
                    (l.tag, l.cells, ed.add_zone_above(at, rows))
                })
                .collect();
            ed.settle_zones();
            out
        });
        for (tag, cells, id) in added {
            next.insert(id, (tag, cells));
        }
        self.lens.cells = next;
        self.lens.style = Some(style);
        self.lens.on_click = on_click;
        cx.notify();
    }

    /// Edits left lens zones that VS Code disposes while the model changes (WB 2499306): in
    /// order, a zone whose line lost all its text, and one above the same line as the zone
    /// kept before it. So when lines are joined the zone of the line that survives stays.
    pub fn dispose_collapsed_lens_zones(&mut self, cx: &mut Context<Self>) {
        let mut prev: Option<u32> = None;
        let mut drop: Vec<ZoneId> = Vec::new();
        for (id, line) in self.lens_zone_lines() {
            if self.editor.zone_collapsed(id) || prev == Some(line) {
                drop.push(id);
            } else {
                prev = Some(line);
            }
        }
        if drop.is_empty() {
            return;
        }
        self.update_editor(cx, |ed| {
            for id in &drop {
                ed.remove_zone_unsettled(*id);
            }
            ed.settle_zones();
        });
        for id in drop {
            self.lens.cells.remove(&id);
        }
        cx.notify();
    }

    /// Remove every lens zone.
    pub fn clear_lens_lines(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<ZoneId> = self.lens.cells.keys().copied().collect();
        self.update_editor(cx, |ed| {
            for id in ids {
                ed.remove_zone_unsettled(id);
            }
            ed.settle_zones();
        });
        self.lens.clear();
        cx.notify();
    }

    /// The lens zones and the buffer row each is above now (zones move with edits).
    pub fn lens_zone_lines(&self) -> Vec<(ZoneId, u32)> {
        self.editor
            .zones()
            .into_iter()
            .filter(|z| self.lens.cells.contains_key(&z.id))
            .map(|z| (z.id, if z.above_first { 0 } else { z.after_row + 1 }))
            .collect()
    }

    /// The text each lens zone shows, with the buffer row it is above (an icon is `$(name)`).
    pub fn lens_texts(&self) -> Vec<(u32, String)> {
        let mut out: Vec<(u32, String)> = self
            .lens_zone_lines()
            .into_iter()
            .filter_map(|(id, line)| {
                let (_, cells) = self.lens.cells.get(&id)?;
                let text = cells
                    .iter()
                    .flat_map(|c| &c.pieces)
                    .map(|p| match p {
                        LensPiece::Text(t) => t.to_string(),
                        LensPiece::Icon(i) => format!("$({})", i.name()),
                    })
                    .collect();
                Some((line, text))
            })
            .collect();
        out.sort();
        out
    }

    /// How many lens zones are showing.
    pub fn lens_zone_count(&self) -> usize {
        self.lens.cells.len()
    }

    /// How many injected texts (inlay hints, blame) the view's editor holds (a test counter).
    #[doc(hidden)]
    pub fn injection_count(&self) -> usize {
        self.editor().injections().len()
    }

    /// Each visible lens zone's text, drawn over the zone.
    pub(crate) fn render_lenses(&self) -> Vec<AnyElement> {
        let (Some(style), Some(l)) = (&self.lens.style, &self.layout) else {
            return Vec::new();
        };
        if self.lens.cells.is_empty() {
            return Vec::new();
        }
        let lh = self.font_at(self.zoom_applied).1.as_f32();
        let scroll = self.editor.scroll_row();
        let height = l.metrics.height;
        let rope = self.editor.rope();
        // The laid-out row of each buffer row's first segment, built once per frame.
        let rows: HashMap<u32, usize> = l
            .rows
            .iter()
            .enumerate()
            .filter(|(_, (d, _))| d.wrap_index == 0)
            .filter_map(|(i, (d, _))| Some((d.buffer_row?, i)))
            .collect();
        let mut out = Vec::new();
        // Only the zones the frame shows: found by bisection, not by walking every lens.
        for z in self.editor.zones_between(scroll, scroll + height / lh) {
            let Some((tag, cells)) = self.lens.cells.get(&z.id) else {
                continue;
            };
            let y = (z.top - scroll) * lh;
            let h = z.rows * lh;
            if !(y < height && y + h > 0.0) {
                continue;
            }
            let row = if z.above_first { 0 } else { z.after_row + 1 };
            let x = l.text_x - self.scroll_x + self.first_text_x(row as usize, &rope, &rows);
            let color = style.color;
            let on_click = self.lens.on_click.clone();
            let tag = *tag;
            let mut line = div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .h(px(h))
                .flex()
                .items_center()
                .whitespace_nowrap()
                .text_size(px(style.font_size))
                .text_color(color)
                .id(("lens", z.id.0 as usize))
                .debug_selector(|| format!("lens-line-{row}"));
            if let Some(f) = &style.font_family {
                line = line.font_family(f.clone());
            }
            let cells = cells.iter().enumerate().map(|(i, c)| {
                let mut cell = div()
                    .id(("lens-cell", z.id.0 as usize * 1024 + i))
                    .debug_selector(|| format!("lens-cell-{row}-{i}"))
                    .flex()
                    .items_center();
                for p in &c.pieces {
                    cell = match p {
                        LensPiece::Text(t) => cell.child(t.clone()),
                        LensPiece::Icon(i) => {
                            cell.child(nv_icons::icon(*i, px(style.font_size), color))
                        }
                    };
                }
                match (c.action, &on_click) {
                    (Some(action), Some(on_click)) => {
                        let on_click = on_click.clone();
                        cell.cursor_pointer()
                            .hover(|d| d.underline())
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                cx.stop_propagation();
                                on_click(tag, action, window, cx);
                            })
                    }
                    _ => cell,
                }
            });
            out.push(line.children(cells).into_any_element());
        }
        out
    }

    /// The x, from the text origin, of the first non-whitespace character of buffer row
    /// `row` (`getLineFirstNonWhitespaceColumn`): measured on the shaped row when it is
    /// laid out, else by the digit advance.
    fn first_text_x(&self, row: usize, rope: &nv_text::Rope, rows: &HashMap<u32, usize>) -> f32 {
        let Some(l) = &self.layout else { return 0.0 };
        let range = rope.line_range(row.min(rope.len_lines().saturating_sub(1)));
        // The indent is at the start of the line: a bounded prefix is enough to measure it.
        let end = rope.clip(range.end.min(range.start + 512), nv_text::Bias::Left);
        let prefix = rope.slice(range.start..end);
        let skip = prefix.len() - prefix.trim_start_matches([' ', '\t']).len();
        if let Some((d, s)) = rows.get(&(row as u32)).map(|&i| &l.rows[i]) {
            return s.x_for_index(d.text_index(skip)).as_f32();
        }
        let tab = self.editor.options.tab_size.max(1) as f32;
        let cols = prefix[..skip].chars().fold(0.0, |c, ch| {
            if ch == '\t' {
                (c / tab).floor() * tab + tab
            } else {
                c + 1.0
            }
        });
        cols * l.metrics.digit_width
    }
}
