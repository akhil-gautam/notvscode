//! The peek widget (VS Code `ReferenceWidget`: Peek Definition, Go to References): a zone
//! under the cursor's line with the current location's file in its title, a read-only
//! preview of it (70%) and the locations by file (30%). Clicking or arrowing through the
//! list previews a location; enter or a double click opens it and closes the peek; F4 and
//! shift+F4 move the editor through them; escape closes.
use crate::{
    documents::DocId, file_icons::file_icon, folder, globals::ThemeExt, layout as l,
    layout::tokens, theme_ext::color, workbench::Workbench,
};
use gpui::{
    AnyView, BoxShadow, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, Hsla,
    KeyDownEvent, Pixels, Render, SharedString, Subscription, UniformListScrollHandle, Window, div,
    point, prelude::*, px, rgba, uniform_list,
};
use nv_editor::{Editor, EditorOptions, ZoneId};
use nv_editor_view::EditorView;
use nv_icons::{Icon, icon};
use nv_lsp::{ReferencesModel, lsp};
use nv_syntax::Language;
use nv_text::{Buffer, Rope};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

/// `layoutData.heightInLines`.
const HEIGHT_IN_LINES: f32 = 18.0;
/// `.ref-tree` rows (`getHeight`).
const ROW_HEIGHT: f32 = 23.0;
/// The preview's share of the width (`layoutData.ratio`).
const PREVIEW_RATIO: f32 = 0.7;

/// The largest file read for a preview; a bigger one has none.
pub const MAX_PREVIEW_BYTES: u64 = 10 * 1024 * 1024;

/// The most one peek reads in all, over every file it previews.
pub const MAX_PEEK_BYTES: u64 = 32 * 1024 * 1024;

/// What the preview shows for a file that was not read.
pub const TOO_LARGE: &str = "This file is too large to preview.";

/// A file's text, read for a preview: `None` when it is missing, unreadable, not text or
/// over [`MAX_PREVIEW_BYTES`]. Blocks on the disk, so only from a background task.
pub(crate) fn read_preview_text(path: &Path) -> Option<Rope> {
    match read_preview(path, &AtomicU64::new(u64::MAX)) {
        Preview::Text(rope) => Some(rope),
        _ => None,
    }
}

/// A file read for a preview.
pub(crate) enum Preview {
    Text(Rope),
    /// Over [`MAX_PREVIEW_BYTES`], or over what the peek has left to read.
    TooLarge,
    /// Missing, unreadable or not text.
    Unreadable,
}

/// Like [`read_preview_text`], taking the file's size from `budget` (what the peek may
/// still read in all).
pub(crate) fn read_preview(path: &Path, budget: &AtomicU64) -> Preview {
    let Ok(len) = std::fs::metadata(path).map(|m| m.len()) else {
        return Preview::Unreadable;
    };
    if len > MAX_PREVIEW_BYTES
        || budget
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                left.checked_sub(len)
            })
            .is_err()
    {
        return Preview::TooLarge;
    }
    match std::fs::read_to_string(path) {
        Ok(t) => Preview::Text(Rope::from_str(&t)),
        Err(_) => Preview::Unreadable,
    }
}

/// A file's text for the preview and the list, and its language.
#[derive(Clone)]
pub struct Source {
    pub rope: Rope,
    pub language: Option<Arc<Language>>,
}

/// One row of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeekRow {
    /// A file (its group index).
    File(usize),
    /// A location (its index in the model).
    Reference(usize),
}

/// The most of a line a row's preview reads on each side of the location (bytes), and of
/// the location itself: a minified file is one line of megabytes.
const PREVIEW_AROUND: usize = 400;

/// `FilePreview.preview`: the location's line from up to 8 chars (a word start) before it
/// to the line's end, trimmed, and where the location is in it. Only the text around the
/// location is read: the word walk back and the rest of the line stop at
/// [`PREVIEW_AROUND`] bytes, and so does a location that spans more.
pub fn preview_text(rope: &Rope, range: &lsp::Range) -> (String, Range<usize>) {
    let start = nv_lsp::to_offset(rope, range.start);
    let end = nv_lsp::to_offset(rope, range.end).max(start);
    let row = rope.byte_to_line(start);
    let line = rope.line_range(row);
    // `getWordUntilPosition(column - 8)`: back 8 chars, then to that word's start.
    let window = rope.clip(
        start.saturating_sub(PREVIEW_AROUND).max(line.start),
        nv_text::Bias::Right,
    );
    let text = rope.slice(window..start).into_owned();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut from = chars.len().saturating_sub(8);
    while from > 0 && is_word(chars[from - 1].1) && chars.get(from).is_some_and(|c| is_word(c.1)) {
        from -= 1;
    }
    let from = chars.get(from).map_or(text.len(), |c| c.0);
    let before = text[from..].trim_start().to_string();
    let inside_end = rope.clip(end.min(start + PREVIEW_AROUND), nv_text::Bias::Left);
    let inside = rope.slice(start..inside_end).into_owned();
    let end_line = rope.line_range(rope.byte_to_line(end));
    let after_start = end.min(end_line.end);
    let after_end = rope.clip(
        end_line.end.min(after_start + PREVIEW_AROUND),
        nv_text::Bias::Left,
    );
    let after = rope.slice(after_start..after_end).trim_end().to_string();
    let highlight = before.len()..before.len() + inside.len();
    (format!("{before}{inside}{after}"), highlight)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeekEvent {
    /// Open this location in the editor and close the peek (`pinned` from the list).
    Open {
        reference: usize,
        pinned: bool,
    },
    Close,
}

pub struct PeekWidget {
    model: ReferencesModel,
    /// `Definitions`, `References`, …
    title: &'static str,
    sources: HashMap<PathBuf, Source>,
    /// Files left unread for their size ([`TOO_LARGE`] shows in their place).
    too_large: HashSet<PathBuf>,
    collapsed: HashSet<usize>,
    selected: Option<usize>,
    preview: Entity<EditorView>,
    preview_path: Option<PathBuf>,
    folder: Option<PathBuf>,
    line_height: Pixels,
    focus_handle: FocusHandle,
    scroll: UniformListScrollHandle,
    /// Rows' preview text, worked out when first drawn and kept until a file's text changes.
    previews: RefCell<HashMap<usize, (String, Range<usize>)>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PeekEvent> for PeekWidget {}

impl Focusable for PeekWidget {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl PeekWidget {
    pub fn new(
        model: ReferencesModel,
        title: &'static str,
        sources: HashMap<PathBuf, Source>,
        preview: Entity<EditorView>,
        folder: Option<PathBuf>,
        line_height: Pixels,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        PeekWidget {
            model,
            title,
            sources,
            too_large: HashSet::new(),
            collapsed: HashSet::new(),
            selected: None,
            preview,
            preview_path: None,
            folder,
            line_height,
            focus_handle,
            scroll: UniformListScrollHandle::new(),
            previews: RefCell::default(),
            _subscriptions: Vec::new(),
        }
    }

    pub fn model(&self) -> &ReferencesModel {
        &self.model
    }

    /// A file's text arrived (it was not open): its rows and, if it is the one previewed,
    /// the preview show it.
    pub fn set_source_text(&mut self, path: &Path, rope: Rope, cx: &mut Context<Self>) {
        let Some(source) = self.sources.get_mut(path) else {
            return;
        };
        source.rope = rope;
        self.previews.borrow_mut().clear();
        self.refresh_preview(path, cx);
        cx.notify();
    }

    /// A file was not read for its size: the preview says so.
    pub fn set_source_too_large(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.too_large.insert(path.to_path_buf());
        self.set_source_text(path, Rope::from_str(TOO_LARGE), cx);
    }

    /// Location `reference`'s row text and where the location is in it; empty for a file
    /// that was not read.
    pub fn row_preview(&self, reference: usize) -> (String, Range<usize>) {
        if let Some(cached) = self.previews.borrow().get(&reference) {
            return cached.clone();
        }
        let Some(r) = self.model.references.get(reference) else {
            return Default::default();
        };
        let preview = if self.too_large.contains(&r.path) {
            Default::default()
        } else {
            self.sources
                .get(&r.path)
                .map(|s| preview_text(&s.rope, &r.range))
                .unwrap_or_default()
        };
        self.previews
            .borrow_mut()
            .insert(reference, preview.clone());
        preview
    }

    /// How many files were left unread for their size.
    pub fn too_large_files(&self) -> usize {
        self.too_large.len()
    }

    /// The previewed file's text changed: show it again, leaving the list as the user has it.
    fn refresh_preview(&mut self, path: &Path, cx: &mut Context<Self>) {
        if self.preview_path.as_deref() == Some(path) {
            self.preview_path = None;
            if let Some(selected) = self.selected {
                self.show_preview(selected, cx);
            }
        }
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn preview(&self) -> &Entity<EditorView> {
        &self.preview
    }

    /// The meta title: `{0} ({1})` (`Definitions (2)`), none without results.
    pub fn meta(&self) -> String {
        if self.model.is_empty() {
            String::new()
        } else {
            format!("{} ({})", self.title, self.model.references.len())
        }
    }

    /// The list's rows: a single file's locations alone, else each file and (expanded) its
    /// locations.
    pub fn rows(&self) -> Vec<PeekRow> {
        let groups = self.model.group_ranges();
        if groups.len() == 1 {
            return groups[0].clone().map(PeekRow::Reference).collect();
        }
        let mut rows = Vec::new();
        for (g, range) in groups.into_iter().enumerate() {
            rows.push(PeekRow::File(g));
            if !self.collapsed.contains(&g) {
                rows.extend(range.map(PeekRow::Reference));
            }
        }
        rows
    }

    /// Show location `reference`: selected in the list and in the preview, its file's
    /// locations highlighted (VS Code `setSelection` / `_revealReference`).
    pub fn select(&mut self, reference: usize, cx: &mut Context<Self>) {
        if self.model.references.get(reference).is_none() {
            return;
        }
        self.selected = Some(reference);
        if let Some(g) = self
            .model
            .group_ranges()
            .iter()
            .position(|g| g.contains(&reference))
        {
            self.collapsed.remove(&g);
        }
        if let Some(ix) = self
            .rows()
            .iter()
            .position(|row| *row == PeekRow::Reference(reference))
        {
            self.scroll.scroll_to_item(ix, gpui::ScrollStrategy::Top);
        }
        self.show_preview(reference, cx);
    }

    /// The preview of location `reference`: its file's text, the file's locations marked.
    fn show_preview(&mut self, reference: usize, cx: &mut Context<Self>) {
        let Some(r) = self.model.references.get(reference).cloned() else {
            return;
        };
        let source = self.sources.get(&r.path).cloned();
        let ranges: Vec<lsp::Range> = self
            .model
            .references
            .iter()
            .filter(|x| x.path == r.path)
            .map(|x| x.range)
            .collect();
        let same = self.preview_path.as_deref() == Some(r.path.as_path());
        self.preview_path = Some(r.path.clone());
        self.preview.update(cx, |v, cx| {
            if !same {
                let (rope, language) = match source {
                    Some(s) => (s.rope, s.language),
                    None => (Rope::from_str(""), None),
                };
                // The preview follows the editor options configured when peek opened.
                let mut options = v.editor().options.clone();
                options.read_only = true;
                v.set_editor(Editor::new(Buffer::from_rope(rope), language, options), cx);
            }
            let (start, highlights) = {
                let rope = v.editor().rope();
                (
                    nv_lsp::to_offset(&rope, r.range.start),
                    ranges
                        .iter()
                        .map(|x| nv_lsp::to_byte_range(&rope, x))
                        .collect::<Vec<_>>(),
                )
            };
            v.set_highlights(highlights, cx);
            v.update_editor(cx, |e| {
                e.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(
                    start,
                )));
                e.reveal_offset_center(start);
            });
        });
        cx.notify();
    }

    /// Collapse or expand a file's locations.
    #[doc(hidden)]
    pub fn toggle_file(&mut self, group: usize, cx: &mut Context<Self>) {
        if !self.collapsed.remove(&group) {
            self.collapsed.insert(group);
        }
        cx.notify();
    }

    fn select_row(&mut self, ix: usize, cx: &mut Context<Self>) {
        match self.rows().get(ix) {
            Some(PeekRow::Reference(r)) => self.select(*r, cx),
            Some(PeekRow::File(g)) => self.toggle_file(*g, cx),
            None => {}
        }
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let rows = self.rows();
        let at = self
            .selected
            .and_then(|s| rows.iter().position(|r| *r == PeekRow::Reference(s)));
        let references: Vec<usize> = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| matches!(r, PeekRow::Reference(_)))
            .map(|(i, _)| i)
            .collect();
        let key = ev.keystroke.key.as_str();
        let m = &ev.keystroke.modifiers;
        let target = match key {
            "down" if !m.modified() => {
                at.map_or(Some(0), |a| (a + 1 < rows.len()).then_some(a + 1))
            }
            "up" if !m.modified() => at.and_then(|a| a.checked_sub(1)),
            "home" => Some(0),
            "end" => rows.len().checked_sub(1),
            "enter" => {
                if let Some(reference) = self.selected {
                    cx.emit(PeekEvent::Open {
                        reference,
                        pinned: true,
                    });
                }
                cx.stop_propagation();
                return;
            }
            _ => return,
        };
        cx.stop_propagation();
        let Some(target) = target else { return };
        // Arrowing over a file row previews nothing; it only moves on to its locations.
        let target = match rows.get(target) {
            Some(PeekRow::File(_)) => references
                .iter()
                .copied()
                .find(|&i| if key == "up" { false } else { i > target })
                .or_else(|| references.iter().rev().copied().find(|&i| i < target)),
            _ => Some(target),
        };
        if let Some(target) = target {
            self.select_row(target, cx);
        }
    }

    fn render_row(
        &self,
        ix: usize,
        row: PeekRow,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let t = cx.theme();
        let selected = matches!(row, PeekRow::Reference(r) if Some(r) == self.selected);
        let base = div()
            .id(("peek-row", ix))
            .debug_selector(move || format!("peek-row-{ix}"))
            .h(px(ROW_HEIGHT))
            .flex()
            .items_center()
            .whitespace_nowrap()
            .overflow_hidden()
            .when(selected, |d| {
                d.bg(color(t, "peekViewResult.selectionBackground"))
                    .text_color(color(t, "peekViewResult.selectionForeground"))
            })
            .when(!selected, |d| {
                d.hover(|d| d.bg(color(t, "list.hoverBackground")))
            })
            // `.monaco-list:focus .monaco-list-row.focused`: a 1px inset outline.
            .when(selected && focused, |d| {
                d.border_1().border_color(color(t, "list.focusOutline"))
            })
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.select_row(ix, cx);
                if ev.click_count() >= 2
                    && let PeekRow::Reference(reference) = row
                {
                    cx.emit(PeekEvent::Open {
                        reference,
                        pinned: true,
                    });
                }
            }));
        let groups = self.model.group_ranges();
        let single = groups.len() == 1;
        match row {
            PeekRow::File(g) => {
                let Some(range) = groups.get(g) else {
                    return base;
                };
                let path = self.model.references[range.start].path.clone();
                let fg = color(t, "peekViewResult.fileForeground");
                let collapsed = self.collapsed.contains(&g);
                base.child(
                    // The twistie: `8px` of indent, 16px wide, 6px after.
                    div()
                        .flex_none()
                        .pl(px(l::TREE_INDENT))
                        .w(px(l::TREE_INDENT + l::TREE_TWISTIE_WIDTH))
                        .mr(px(l::TREE_TWISTIE_PADDING))
                        .flex()
                        .justify_center()
                        .child(icon(
                            if collapsed {
                                Icon::ChevronRight
                            } else {
                                Icon::ChevronDown
                            },
                            px(16.),
                            color(t, "icon.foreground"),
                        )),
                )
                .child(file_icon(&path, 13., fg, cx))
                .child(
                    div()
                        .flex_none()
                        .text_color(fg)
                        .when(selected, |d| {
                            d.text_color(color(t, "peekViewResult.selectionForeground"))
                        })
                        .child(folder::folder_name(&path)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .ml(px(13. * 0.9 * 0.5))
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_size(px(13. * 0.9))
                        .opacity(0.95)
                        .text_color(color(t, "descriptionForeground"))
                        .child(self.dir_label(&path)),
                )
                .child(
                    div()
                        .flex_none()
                        .mr(px(12.))
                        .ml(px(6.))
                        .min_w(px(l::BADGE_MIN_WIDTH))
                        .h(px(l::BADGE_HEIGHT))
                        .px(px(5.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(11.))
                        .bg(color(t, "badge.background"))
                        .text_color(color(t, "badge.foreground"))
                        .text_size(px(11.))
                        .child(range.len().to_string()),
                )
            }
            PeekRow::Reference(r) => {
                let (text, hl) = self.row_preview(r);
                let depth = if single { 1.0 } else { 2.0 };
                let indent =
                    l::TREE_INDENT * depth + l::TREE_TWISTIE_WIDTH + l::TREE_TWISTIE_PADDING;
                let clamp = |i: usize| {
                    let mut i = i.min(text.len());
                    while !text.is_char_boundary(i) {
                        i -= 1;
                    }
                    i
                };
                let (a, b) = (clamp(hl.start), clamp(hl.end));
                base.child(div().flex_none().w(px(indent))).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .overflow_hidden()
                        .child(text[..a].to_string())
                        .child(
                            div()
                                .debug_selector(move || format!("peek-match-{r}"))
                                .bg(color(t, "peekViewResult.matchHighlightBackground"))
                                .text_color(color(t, "peekViewResult.fileForeground"))
                                .child(text[a..b].to_string()),
                        )
                        .child(text[b..].to_string()),
                )
            }
        }
    }

    /// The file's folder as the Explorer labels it: relative to the open folder, else `~/…`.
    fn dir_label(&self, path: &Path) -> String {
        let Some(dir) = path.parent() else {
            return String::new();
        };
        match &self.folder {
            Some(root) => match dir.strip_prefix(root) {
                Ok(rel) => rel.display().to_string(),
                Err(_) => folder::tildify(dir),
            },
            None => folder::tildify(dir),
        }
    }
}

impl Render for PeekWidget {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let close = div()
            .id("peek-close")
            .debug_selector(|| "peek-close".into())
            .size(px(20.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(tokens::RADIUS_MEDIUM))
            .hover(|d| d.bg(color(cx.theme(), "toolbar.hoverBackground")))
            .child(icon(
                Icon::Close,
                px(16.),
                color(cx.theme(), "icon.foreground"),
            ))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(PeekEvent::Close)));
        let rows = self.rows();
        let list = uniform_list(
            "peek-rows",
            rows.len(),
            cx.processor(
                move |this: &mut PeekWidget, range: Range<usize>, window, cx| {
                    let rows = this.rows();
                    let focused = this.focus_handle.contains_focused(window, cx);
                    range
                        .filter_map(|ix| {
                            Some(crate::parts::list_item(this.render_row(
                                ix,
                                *rows.get(ix)?,
                                focused,
                                cx,
                            )))
                        })
                        .collect()
                },
            ),
        )
        .track_scroll(&self.scroll)
        .size_full();
        let t = cx.theme();
        let lh = self.line_height.as_f32();
        let arrow = (lh / 3.0).round();
        let head = (lh * 1.2).ceil();
        let border = color(t, "peekView.border");
        let reference = self.selected.and_then(|s| self.model.references.get(s));
        let (name, dir) = reference
            .map(|r| (folder::folder_name(&r.path), self.dir_label(&r.path)))
            .unwrap_or_default();
        let meta = self.meta();
        let description = color(t, "peekViewTitleDescription.foreground");
        let title = div()
            .debug_selector(|| "peek-title".into())
            .flex()
            .items_baseline()
            .text_size(px(13.))
            .ml(px(20.))
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .child(
                div()
                    .text_color(color(t, "peekViewTitleLabel.foreground"))
                    .child(if reference.is_some() {
                        SharedString::from(name)
                    } else if self.model.is_empty() {
                        SharedString::from("")
                    } else {
                        SharedString::from("Loading...")
                    }),
            )
            .when(!dir.is_empty(), |d| {
                d.child(
                    div()
                        .ml(px(13. * 0.9 * 0.5))
                        .text_size(px(13. * 0.9))
                        .text_color(description)
                        .child(dir),
                )
            })
            .when(!meta.is_empty(), |d| {
                // `.meta:before { content: "-"; padding: 0 .3em }`.
                d.child(
                    div()
                        .text_color(description)
                        .child(format!("\u{2009}-\u{2009}{meta}")),
                )
            });
        // `showFrame: false`: the container is the zone less both arrows' room, and its 1px
        // borders come on top, so 2px of the bottom room goes.
        div()
            .debug_selector(|| "peek-widget".into())
            .size_full()
            .pt(px(arrow))
            .pb(px((arrow - 2.0).max(0.0)))
            .child(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .border_t_1()
                    .border_b_1()
                    .border_color(border)
                    .shadow(vec![BoxShadow {
                        color: Hsla::from(rgba(0x00000024)),
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(12.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .child(
                        div()
                            .flex_none()
                            .h(px(head))
                            .flex()
                            .items_center()
                            .bg(color(t, "peekViewTitle.background"))
                            .child(title)
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .justify_end()
                                    .items_center()
                                    .pr(px(2.))
                                    .child(close),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .border_t_1()
                            .border_color(border)
                            .when(self.model.is_empty(), |d| {
                                d.justify_center().pt(px(13. * 3.)).child("No results")
                            })
                            .when(!self.model.is_empty(), |d| {
                                d.child(
                                    div()
                                        .debug_selector(|| "peek-preview".into())
                                        .h_full()
                                        .flex_basis(gpui::relative(PREVIEW_RATIO))
                                        .flex_none()
                                        .overflow_hidden()
                                        .child(AnyView::from(self.preview.clone())),
                                )
                                .child(
                                    div()
                                        .id("peek-tree")
                                        .debug_selector(|| "peek-tree".into())
                                        // The list always takes the wheel
                                        // (`alwaysConsumeMouseWheel`): the editor under the
                                        // peek does not follow it, overflowing or not.
                                        .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                                        .track_focus(&self.focus_handle)
                                        .on_key_down(cx.listener(Self::on_key_down))
                                        .h_full()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(13.))
                                        .line_height(px(ROW_HEIGHT))
                                        .bg(color(t, "peekViewResult.background"))
                                        .text_color(color(t, "peekViewResult.lineForeground"))
                                        .child(list),
                                )
                            }),
                    ),
            )
    }
}

/// The peek of a window: VS Code has one per editor; here the window has one.
pub struct PeekSession {
    pub(crate) doc: DocId,
    zone: ZoneId,
    pub(crate) widget: Entity<PeekWidget>,
    /// The editor the peek is a zone of: its keys hold while the focus is in there.
    view: Entity<EditorView>,
    /// The peek's list has the focus.
    list_focused: bool,
    /// Where the peek points (VS Code `widget.position`).
    position: usize,
    _subscriptions: [Subscription; 3],
}

impl Workbench {
    /// Open the peek for `model` at `offset` in document `id` (VS Code `toggleWidget`: a
    /// peek already open at the same place closes instead).
    pub(crate) fn peek_locations(
        &mut self,
        id: DocId,
        at: Range<usize>,
        model: ReferencesModel,
        title: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old = self
            .peek
            .as_ref()
            .filter(|p| p.doc == id)
            .map(|p| p.position);
        self.close_peek(false, window, cx);
        if old.is_some_and(|p| at.start <= p && p <= at.end) {
            return;
        }
        let Some(doc) = self.doc(id) else { return };
        let view = doc.cursor_view().clone();
        let Some(path) = doc.path.clone() else { return };
        // Each file's text: an open editor's; the others arrive from the disk below.
        let mut sources = HashMap::new();
        let mut unopened = Vec::new();
        for (p, _) in model.groups() {
            let open = self
                .documents
                .iter()
                .find(|d| !d.loading && d.path.as_deref() == Some(p))
                .map(|d| {
                    let e = d.cursor_view().read(cx).editor();
                    e.rope().clone()
                });
            if open.is_none() {
                unopened.push(p.to_path_buf());
            }
            sources.insert(
                p.to_path_buf(),
                Source {
                    rope: open.unwrap_or_default(),
                    language: self.language_for(p),
                },
            );
        }
        let settings = self
            .settings
            .for_language(view.read(cx).editor().language().id);
        let mut style = crate::settings::editor_style(&settings, cx);
        let theme = cx.theme();
        style.background = color(theme, "peekViewEditor.background");
        style.gutter_background = Some(color(theme, "peekViewEditorGutter.background"));
        style.minimap = None;
        style.match_highlight = color(theme, "peekViewEditor.matchHighlightBackground");
        style.match_highlight_border = theme
            .color("peekViewEditor.matchHighlightBorder")
            .map(crate::theme_ext::hsla_of);
        let arrow = color(theme, "peekView.border");
        let line_height = view.read(cx).effective_font(cx).1;
        let preview = cx.new(|cx| {
            let mut preview_editor = Editor::new(
                Buffer::from_rope(Rope::from_str("")),
                None,
                EditorOptions {
                    large_file_optimizations: settings.editor.display.large_file_optimizations,
                    ..EditorOptions::default()
                },
            );
            crate::settings::apply_editor_options(&mut preview_editor, &settings);
            EditorView::new(preview_editor, style, window, cx)
        });
        let folder = self.folder.clone();
        let nearest = {
            let rope = view.read(cx).editor().rope().clone();
            model.nearest_reference(&path, nv_lsp::to_position(&rope, at.start))
        };
        let widget =
            cx.new(|cx| PeekWidget::new(model, title, sources, preview, folder, line_height, cx));
        let subscription =
            cx.subscribe_in(
                &widget,
                window,
                |wb, _, ev: &PeekEvent, window, cx| match *ev {
                    PeekEvent::Open { reference, pinned } => {
                        wb.open_peek_reference(reference, pinned, window, cx)
                    }
                    PeekEvent::Close => wb.close_peek(true, window, cx),
                },
            );
        let zone = view.update(cx, |v, cx| {
            let max = v
                .last_bounds()
                .map(|b| b.size.height.as_f32() / v.effective_font(cx).1.as_f32() * 0.8)
                .unwrap_or(f32::INFINITY)
                .max(12.0);
            v.add_zone_widget(
                at.start,
                HEIGHT_IN_LINES.min(max),
                widget.clone().into(),
                Some(arrow),
                cx,
            )
        });
        let list = widget.read(cx).focus_handle.clone();
        let set_list_focused = |focused: bool| {
            move |wb: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                if let Some(p) = &mut wb.peek {
                    p.list_focused = focused;
                    cx.notify();
                }
            }
        };
        self.peek = Some(PeekSession {
            doc: id,
            zone,
            widget: widget.clone(),
            view: view.clone(),
            list_focused: false,
            position: at.start,
            _subscriptions: [
                subscription,
                cx.on_focus(&list, window, set_list_focused(true)),
                cx.on_blur(&list, window, set_list_focused(false)),
            ],
        });
        widget.update(cx, |w, cx| {
            if let Some(n) = nearest {
                w.select(n, cx);
            }
        });
        // The files that are not open are read in the background; the rows fill in. All
        // together they may take [`MAX_PEEK_BYTES`].
        let budget = Arc::new(AtomicU64::new(MAX_PEEK_BYTES));
        for path in unopened {
            let weak = widget.downgrade();
            let budget = budget.clone();
            cx.spawn_in(window, async move |_, cx| {
                let reading = path.clone();
                let read = cx
                    .background_spawn(async move { read_preview(&reading, &budget) })
                    .await;
                // A busy app fills the row a frame later.
                let window = cx.window_handle();
                match read {
                    Preview::Text(rope) => {
                        nv_widgets::busy::update_when_free(window, &weak, cx, |w, cx| {
                            w.set_source_text(&path, rope, cx)
                        })
                        .await;
                    }
                    Preview::TooLarge => {
                        nv_widgets::busy::update_when_free(window, &weak, cx, |w, cx| {
                            w.set_source_too_large(&path, cx)
                        })
                        .await;
                    }
                    Preview::Unreadable => {}
                }
            })
            .detach();
        }
        // `focusOnReferenceTree`.
        let focus = widget.read(cx).focus_handle.clone();
        window.focus(&focus, cx);
        cx.notify();
    }

    /// `closeReferenceSearch`; the editor takes the focus back (`closeWidget(focusEditor)`).
    pub fn close_peek(&mut self, focus_editor: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.peek.take() else {
            return;
        };
        // The zone is in the editor the session stored, not in whichever split has the focus.
        let view = session.view;
        view.update(cx, |v, cx| v.remove_zone_widget(session.zone, cx));
        if focus_editor {
            let handle = view.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        cx.notify();
    }

    /// Enter or a double click: open the location, closing the peek (`openReference`).
    fn open_peek_reference(
        &mut self,
        reference: usize,
        pinned: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(r) = self
            .peek
            .as_ref()
            .and_then(|p| p.widget.read(cx).model().references.get(reference).cloned())
        else {
            return;
        };
        self.close_peek(true, window, cx);
        let start = lsp::Range::new(r.range.start, r.range.start);
        self.reveal_lsp_range_as(
            r.path,
            start,
            pinned,
            crate::navigation::SelectionSource::Jump,
            window,
            cx,
        );
    }

    /// `goToNextReference` / `goToPreviousReference` (F4, shift+F4): the editor goes to the
    /// next location and the peek follows it there.
    pub fn peek_next_reference(&mut self, next: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = &self.peek else { return };
        let Some(doc) = self.doc(session.doc) else {
            return;
        };
        let Some(path) = doc.path.clone() else { return };
        let widget = session.widget.clone();
        let position = {
            let rope = doc.cursor_view().read(cx).editor().rope().clone();
            nv_lsp::to_position(&rope, session.position)
        };
        let model = widget.read(cx).model().clone();
        let Some(current) = model.nearest_reference(&path, position) else {
            return;
        };
        let Some(target) = model.next_or_previous(current, next) else {
            return;
        };
        let r = model.references[target].clone();
        let title = widget.read(cx).title;
        let id = session.doc;
        self.close_peek(false, window, cx);
        let start = lsp::Range::new(r.range.start, r.range.start);
        if r.path == path {
            // The same editor: the peek shows again at the location.
            if let Some(doc) = self.doc(id) {
                let view = doc.cursor_view().clone();
                let offset = view.update(cx, |v, cx| {
                    let offset = nv_lsp::to_offset(&v.editor().rope(), r.range.start);
                    v.update_editor(cx, |e| {
                        e.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(
                            offset,
                        )));
                        e.reveal_offset_center_if_outside(offset);
                    });
                    offset
                });
                self.peek_locations(id, offset..offset, model, title, window, cx);
            }
        } else {
            self.pending_peek = Some((r.path.clone(), model, title));
            self.reveal_lsp_range_as(
                r.path,
                start,
                false,
                crate::navigation::SelectionSource::Jump,
                window,
                cx,
            );
            self.apply_pending_peek(window, cx);
        }
    }

    /// After F4 opened another file: the peek opens there at the cursor.
    pub(crate) fn apply_pending_peek(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, path, head)) = self.active_document().filter(|d| !d.loading).and_then(|d| {
            Some((
                d.id,
                d.path.clone()?,
                d.cursor_view()
                    .read(cx)
                    .editor()
                    .selections()
                    .primary()
                    .head,
            ))
        }) else {
            return;
        };
        if self
            .pending_peek
            .as_ref()
            .is_none_or(|(p, _, _)| *p != path)
        {
            return;
        }
        if let Some((_, model, title)) = self.pending_peek.take() {
            self.peek_locations(id, head..head, model, title, window, cx);
        }
    }

    /// `revealReference` (enter in the list).
    pub fn reveal_peek_reference(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(selected) = self
            .peek
            .as_ref()
            .and_then(|p| p.widget.read(cx).selected())
        else {
            return;
        };
        self.open_peek_reference(selected, true, window, cx);
    }

    /// The peek's widget while it is open (tests read it).
    pub fn peek_widget(&self) -> Option<Entity<PeekWidget>> {
        self.peek.as_ref().map(|p| p.widget.clone())
    }

    /// `referenceSearchVisible`. VS Code binds it in the peek's editor's scoped context
    /// (`this._referenceSearchVisible=zwe.bindTo(t)` in the references controller), so it
    /// holds only while the focus is in that editor or in the peek, which is a zone of it
    /// (its list or its preview).
    pub(crate) fn write_peek_context(
        &self,
        keys: &mut nv_keymap::ContextKeys,
        window: Option<&gpui::Window>,
        cx: &gpui::App,
    ) {
        use crate::workbench::editor_focused;
        let inside = self.peek.as_ref().is_some_and(|p| {
            // The list's focus read as the editors' is: live with a window (F3-m3).
            let list = match window {
                Some(window) => {
                    window.is_window_active() && p.widget.read(cx).focus_handle.is_focused(window)
                }
                None => p.list_focused,
            };
            list || editor_focused(window, &p.view, cx)
                || editor_focused(window, p.widget.read(cx).preview(), cx)
        });
        keys.set_bool("referenceSearchVisible", inside);
    }
}

pub(crate) fn register_peek_commands(reg: &mut nv_command::Registry<crate::globals::AppHandler>) {
    type Run = fn(&mut Workbench, &mut Window, &mut Context<Workbench>);
    let commands: [(&'static str, &'static str, Run); 4] = [
        ("closeReferenceSearch", "Close", |wb, window, cx| {
            wb.close_peek(true, window, cx)
        }),
        (
            "goToNextReference",
            "Go to Next Reference",
            |wb, window, cx| wb.peek_next_reference(true, window, cx),
        ),
        (
            "goToPreviousReference",
            "Go to Previous Reference",
            |wb, window, cx| wb.peek_next_reference(false, window, cx),
        ),
        ("revealReference", "Reveal Reference", |wb, window, cx| {
            wb.reveal_peek_reference(window, cx)
        }),
    ];
    for (id, title, run) in commands {
        reg.register(
            nv_command::CommandMeta {
                id: nv_command::CommandId(id),
                title,
                category: None,
            },
            std::rc::Rc::new(move |_, _window, cx| Workbench::update_active(cx, run)),
        )
        .expect("unique");
    }
}
