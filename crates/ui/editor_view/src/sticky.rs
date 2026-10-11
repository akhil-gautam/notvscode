//! The sticky scroll widget as plain data (VS Code's `B4t` widget and `dqi` line): the lines
//! `Editor::sticky_state` says stick, where each goes, what its number and fold icon show.
//! Coordinates are pixels from the editor's top-left corner.
use crate::{
    EditorStyle,
    plan::{
        Metrics, Rect, RectKind, RenderPlan, Run, SCROLLBAR_WIDTH, ViewState, line_count,
        line_inline, runs_with,
    },
};
use nv_editor::Editor;
use nv_settings::{LineNumbers, ShowFoldingControls};

/// The pointer and focus part of the widget's state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StickyViewState {
    /// The focused line (`editor.action.focusStickyScroll` and its arrows).
    pub focused: Option<usize>,
    /// Shift is held over this line: it shows its scope's closing row (`showEndForLine`).
    pub show_end_for: Option<usize>,
    /// The pointer is over the numbers panel: expanded fold icons show.
    pub hover_numbers: bool,
    /// An edit is less than 50 ms old: the widget keeps the scope tree of the text before it.
    pub stale: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StickyFoldMark {
    pub collapsed: bool,
    pub visible: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StickyLinePlan {
    pub index: usize,
    /// The buffer row the line stands for, and the scope's closing row.
    pub buffer_row: u32,
    pub end_row: u32,
    /// Pixels from the editor top, the last line's push-up offset included.
    pub top: f32,
    /// The last line, painted below the others.
    pub under: bool,
    pub number: Option<String>,
    pub text: String,
    pub runs: Vec<Run>,
    pub fold: Option<StickyFoldMark>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StickyPlan {
    pub height: f32,
    pub width: f32,
    /// The line numbers panel is as wide as the editor's `contentLeft`.
    pub numbers_width: f32,
    /// The right edge of the numbers, and the left of the fold icon.
    pub number_right: f32,
    /// The fold icon's box: from `number_right`, this wide; the glyph is centred in it.
    pub fold_width: f32,
    pub fold_x_center: f32,
    pub fold_size: f32,
    pub lines: Vec<StickyLinePlan>,
    /// Where x 0 of the text is: the text start, less the horizontal scroll with
    /// `scrollWithEditor`.
    pub text_left: f32,
}

/// The number a line shows for `editor.lineNumbers` (`dqi`: on, relative to the cursor's line,
/// every tenth line; none when off).
pub fn line_number(mode: LineNumbers, line: u32, cursor_line: u32) -> Option<String> {
    match mode {
        LineNumbers::On => Some(line.to_string()),
        LineNumbers::Relative => Some(line.abs_diff(cursor_line).to_string()),
        LineNumbers::Interval => line.is_multiple_of(10).then(|| line.to_string()),
        LineNumbers::Off => None,
    }
}

/// Put the widget into `plan`: its data and the rects of its border and shadow (only when
/// there are lines).
pub fn attach_sticky(
    plan: &mut RenderPlan,
    editor: &mut Editor,
    style: &EditorStyle,
    m: &Metrics,
    state: &ViewState,
) {
    plan.sticky = build_sticky(editor, style, m, state);
    let Some(s) = &plan.sticky else {
        return;
    };
    plan.rects.push(Rect::new(
        RectKind::StickyShadow,
        0.0,
        0.0,
        s.width,
        s.height,
    ));
    if style.sticky.border.is_some() {
        plan.rects.push(Rect::new(
            RectKind::StickyBorder,
            0.0,
            (s.height - 1.0).max(0.0),
            s.width,
            1.0,
        ));
    }
}

/// The widget for the editor's current scroll position, `None` when sticky scroll is off or
/// nothing sticks.
pub fn build_sticky(
    editor: &mut Editor,
    style: &EditorStyle,
    m: &Metrics,
    state: &ViewState,
) -> Option<StickyPlan> {
    let settings = &style.display.sticky_scroll;
    if !settings.enabled {
        return None;
    }
    let sticky = if state.sticky.stale {
        editor.sticky_state_stale(settings.default_model, settings.max_line_count)
    } else {
        editor.sticky_state(settings.default_model, settings.max_line_count)
    };
    if sticky.start_rows.is_empty() {
        return None;
    }
    let rope = editor.rope();
    let lines_total = line_count(editor);
    let gutter = m.gutter(lines_total);
    let cursor_line = rope.byte_to_line(editor.selections().primary().head) as u32 + 1;
    let controls = style.display.show_folding_controls;
    let last = sticky.start_rows.len() - 1;
    let mut lines = Vec::with_capacity(sticky.start_rows.len());
    for (i, (&start, &end)) in sticky.start_rows.iter().zip(&sticky.end_rows).enumerate() {
        // `showEndForLine`: the closing row stands in for the header while shift is held.
        let shown = if state.sticky.show_end_for == Some(i) {
            end
        } else {
            start
        };
        let row = editor.display_map().first_row_of(&rope, shown);
        let line = editor.display_lines(row..row + 1).pop();
        let (text, runs) = match &line {
            Some(l) => {
                // The line's bracket-pair colours, read from the text around it.
                let brackets = if style.brackets.enabled {
                    editor
                        .bracket_marks_in_rows(row..row + 1, style.brackets.independent_color_pool)
                } else {
                    Vec::new()
                };
                let inline = line_inline(
                    l,
                    editor.diagnostics(),
                    editor.semantic_tokens(),
                    &brackets,
                    None,
                    &[],
                );
                (l.text.clone(), runs_with(l, None, &inline))
            }
            None => (String::new(), Vec::new()),
        };
        let mut top = i as f32 * m.line_height;
        let under = i == last;
        let region = editor
            .folding()
            .regions()
            .iter()
            .find(|r| r.start == start)
            .map(|r| r.collapsed);
        let fold = region
            .filter(|_| m.folding && controls != ShowFoldingControls::Never)
            .map(|collapsed| StickyFoldMark {
                collapsed,
                visible: state.sticky.hover_numbers
                    || collapsed
                    || controls == ShowFoldingControls::Always,
            });
        if under {
            top += sticky.last_line_relative_position * m.line_height
                + if fold.is_some_and(|f| f.collapsed) {
                    1.0
                } else {
                    0.0
                };
        }
        lines.push(StickyLinePlan {
            index: i,
            buffer_row: start,
            end_row: end,
            top,
            under,
            number: line_number(style.display.line_numbers, shown + 1, cursor_line),
            text,
            runs,
            fold,
        });
    }
    let height = (lines.len() as f32 * m.line_height
        + sticky.last_line_relative_position * m.line_height)
        .max(0.0);
    let scroll = if settings.scroll_with_editor {
        state.scroll_x
    } else {
        0.0
    };
    Some(StickyPlan {
        height,
        width: (m.width - SCROLLBAR_WIDTH).max(0.0),
        numbers_width: gutter.content_left,
        number_right: gutter.decorations_left,
        fold_width: gutter.decorations_width,
        fold_x_center: gutter.decorations_left + 2.0 + gutter.decorations_width / 2.0,
        fold_size: 1.4
            * if state.font_size > 0.0 {
                state.font_size
            } else {
                m.line_height / 1.5
            },
        lines,
        text_left: gutter.content_left - scroll,
    })
}
