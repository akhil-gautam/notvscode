//! The Markdown preview (`shift+cmd+v`): the tab of a Markdown file shows it rendered instead
//! of its source, and back. It is VS Code's `vscode.markdown.preview.editor`, whose styles
//! (`media/markdown.css` of markdown-language-features 1.143.0) it draws natively.
//!
//! The preview belongs to one group's view of the document ([`crate::documents`]), so the
//! source can stand beside it. It reads the live text, unsaved edits included.
pub mod parse;

use crate::{
    documents::{DocId, Document},
    globals::{ThemeExt, ThemeGlobal},
    markdown_view::{self, MarkdownStyle, Node},
    theme_ext::color,
    theming,
    workbench::{Workbench, editor_focused},
};
use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable, FontStyle,
    FontWeight, Hsla, InteractiveText, IntoElement, KeyDownEvent, ListAlignment, ListOffset,
    ListState, MouseButton, MouseDownEvent, Pixels, Render, SharedString, StrikethroughStyle,
    StyledText, TextRun, WeakEntity, Window, div, font, img, list, prelude::*, px,
};
use nv_editor_view::EditorView;
use nv_icons::{Icon, icon};
use nv_settings::SettingsStore;
use nv_workspace::{GroupId, OpenMode, grid::Direction};
use parse::{Align, Block, FrontMatter, Image, Item, ParseOptions, Parsed, Piece, Run};
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

/// The custom editor's id (`activeCustomEditorId`).
pub const EDITOR_ID: &str = "vscode.markdown.preview.editor";
/// The pane that shows a custom editor (`activeEditor`).
pub const PANE_ID: &str = "WebviewEditor";

pub mod strings {
    pub const OPEN: &str = "Open Preview";
    pub const OPEN_TO_SIDE: &str = "Open Preview to the Side";
    pub const SOURCE: &str = "Reopen as source file";
    pub const TOGGLE: &str = "Toggle Preview";
}

/// `media/markdown.css`, in pixels or in ems of the preview's font size.
mod metrics {
    pub const PADDING_X: f32 = 26.;
    pub const PADDING_TOP_EM: f32 = 1.;
    pub const PADDING_BOTTOM: f32 = 48.;
    pub const PARAGRAPH_BOTTOM: f32 = 16.;
    pub const HEADING_TOP: f32 = 24.;
    pub const HEADING_BOTTOM: f32 = 16.;
    pub const HEADING_LINE: f32 = 1.25;
    /// `h1` to `h6`.
    pub const HEADING_EM: [f32; 6] = [2., 1.5, 1.25, 1., 0.875, 0.85];
    pub const LIST_BOTTOM_EM: f32 = 0.7;
    /// Chromium's `padding-inline-start` of a list.
    pub const LIST_INDENT: f32 = 40.;
    pub const CODE_PADDING: f32 = 16.;
    pub const CODE_LINE_EM: f32 = 1.357;
    pub const CELL_PADDING: (f32, f32) = (10., 5.);
    /// Past this a table's column wraps.
    pub const COLUMN_MAX: f32 = 480.;
    /// A column keeps its longest word whole, up to this.
    pub const WORD_MAX: f32 = 240.;
}

/// Text longer than this is parsed again a moment after an edit, in the background.
const LARGE: usize = 256 * 1024;
const LARGE_DEBOUNCE: Duration = Duration::from_millis(300);
/// Code blocks longer than this are not colored.
const MAX_HIGHLIGHTED: usize = 100 * 1024;

/// The `markdown.preview.*` settings the preview draws by.
#[derive(Clone, Debug, PartialEq)]
struct Look {
    font_family: SharedString,
    font_size: f32,
    line_height: f32,
    parse: ParseOptions,
}

impl Look {
    fn of(store: &SettingsStore) -> Look {
        let number = |key, or: f32| {
            let v = store.value(key).and_then(|v| v.as_f64());
            v.map_or(or, |v| v as f32)
        };
        let family = theming::string_setting(store, "markdown.preview.fontFamily");
        let first = family.split(',').next().unwrap_or_default();
        let first = first.trim().trim_matches(['\'', '"']);
        let font_size = number("markdown.preview.fontSize", 14.).clamp(6., 100.);
        Look {
            font_family: match first {
                "" | "-apple-system" | "BlinkMacSystemFont" | "system-ui" => ".SystemUIFont".into(),
                name => name.to_string().into(),
            },
            font_size,
            line_height: font_size * number("markdown.preview.lineHeight", 1.6).clamp(1., 5.),
            parse: ParseOptions {
                breaks: theming::bool_setting(store, "markdown.preview.breaks"),
                linkify: theming::bool_setting(store, "markdown.preview.linkify"),
                front_matter: match theming::string_setting(store, "markdown.preview.frontMatter")
                    .as_str()
                {
                    "hide" => FrontMatter::Hide,
                    "codeBlock" => FrontMatter::CodeBlock,
                    _ => FrontMatter::Table,
                },
            },
        }
    }
}

/// The colors of one frame.
struct Paint {
    text: Hsla,
    link: Hsla,
    code: Hsla,
    code_background: Hsla,
    block_background: Hsla,
    block_border: Hsla,
    quote_background: Hsla,
    quote_border: Hsla,
    /// Lines under headings and between rows, and the stronger one under a table's header.
    line: Hsla,
    strong_line: Hsla,
}

impl Paint {
    fn of(cx: &App) -> Paint {
        let t = cx.theme();
        let ink = |alpha| match t.kind {
            nv_theme::ThemeKind::Light | nv_theme::ThemeKind::HighContrastLight => {
                gpui::black().opacity(alpha)
            }
            _ => gpui::white().opacity(alpha),
        };
        Paint {
            text: color(t, "editor.foreground"),
            link: color(t, "textLink.foreground"),
            code: color(t, "textPreformat.foreground"),
            code_background: color(t, "textPreformat.background"),
            block_background: color(t, "textCodeBlock.background"),
            block_border: color(t, "widget.border"),
            quote_background: color(t, "textBlockQuote.background"),
            quote_border: color(t, "textBlockQuote.border"),
            line: ink(0.18),
            strong_line: ink(0.69),
        }
    }
}

/// How the text of a block is set.
#[derive(Clone, Copy)]
struct Type {
    size: f32,
    line: f32,
    bold: bool,
}

/// What was parsed: the document's text at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seen {
    version: u64,
    len: usize,
}

pub struct MarkdownPreview {
    wb: WeakEntity<Workbench>,
    doc: DocId,
    /// Where the pictures of a text that is no document are.
    beside: Option<PathBuf>,
    source: Entity<EditorView>,
    focus: FocusHandle,
    list: ListState,
    parsed: Rc<Parsed>,
    seen: Option<Seen>,
    look: Look,
    reparse: Option<gpui::Task<()>>,
    /// Colored code, by what it is.
    code: HashMap<u64, Rc<Vec<TextRun>>>,
    /// Where each image is, once it was looked for.
    images: HashMap<String, Option<PathBuf>>,
    /// The line to show at the top once there are blocks, or the heading.
    go_to_line: Option<u32>,
    go_to_heading: Option<String>,
    /// The user scrolled here, so the source follows when it is shown again.
    scrolled: bool,
    next_id: usize,
}

impl MarkdownPreview {
    fn new(
        wb: WeakEntity<Workbench>,
        doc: DocId,
        source: Entity<EditorView>,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_global::<ThemeGlobal>(|p, cx| {
            p.code.clear();
            cx.notify();
        })
        .detach();
        let line = source.read(cx).visible_lines().start;
        let list = ListState::new(0, ListAlignment::Top, px(600.));
        let this = cx.weak_entity();
        list.set_scroll_handler(move |_, _, cx| {
            this.update(cx, |p, _| p.scrolled = true).ok();
        });
        MarkdownPreview {
            wb,
            doc,
            beside: None,
            source,
            focus: cx.focus_handle(),
            list,
            parsed: Rc::default(),
            seen: None,
            look,
            reparse: None,
            code: HashMap::new(),
            images: HashMap::new(),
            go_to_line: (line > 0).then_some(line),
            go_to_heading: None,
            scrolled: false,
            next_id: 0,
        }
    }

    /// The blocks shown now. For tests.
    #[doc(hidden)]
    pub fn parsed(&self) -> &Parsed {
        &self.parsed
    }

    /// The line of the source at the top of the preview.
    pub fn top_line(&self) -> u32 {
        let top = self.list.logical_scroll_top();
        let lines = &self.parsed.lines;
        let Some(&start) = lines.get(top.item_ix) else {
            return lines.last().copied().unwrap_or(0);
        };
        let height = self.list.bounds_for_item(top.item_ix);
        let height = height.map_or(0., |b| f32::from(b.size.height));
        let next = lines.get(top.item_ix + 1).copied().unwrap_or(start);
        if height <= 0. {
            return start;
        }
        let into = (f32::from(top.offset_in_item) / height).clamp(0., 1.);
        start + (into * (next - start) as f32) as u32
    }

    /// Show line `line` of the source at the top.
    pub fn show_line(&mut self, line: u32, cx: &mut Context<Self>) {
        if line == 0 {
            self.list.scroll_to(ListOffset::default());
        } else {
            let (item_ix, into) = self.parsed.at_line(line);
            let height = self.list.bounds_for_item(item_ix);
            let height = height.map_or(px(0.), |b| b.size.height);
            self.list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: height * into,
            });
        }
        cx.notify();
    }

    fn show_heading(&mut self, slug: &str, cx: &mut Context<Self>) -> bool {
        let slug = slug.to_lowercase();
        let Some(item_ix) = self.parsed.heading(&slug) else {
            return false;
        };
        self.scrolled = true;
        self.list.scroll_to(ListOffset {
            item_ix,
            offset_in_item: px(0.),
        });
        cx.notify();
        true
    }

    /// Follow the document and the settings.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wb) = self.wb.upgrade() else { return };
        let look = Look::of(&wb.read(cx).settings);
        let restyled = look != self.look;
        if restyled {
            self.look = look;
            self.code.clear();
            self.list.remeasure();
        }
        let editor = self.source.read(cx).editor();
        let rope = editor.rope();
        let seen = Seen {
            version: editor.version(),
            len: rope.len_bytes(),
        };
        if self.seen == Some(seen) && !restyled {
            return;
        }
        let first = self.seen.replace(seen).is_none();
        let options = self.look.parse;
        if first || rope.len_bytes() <= LARGE {
            self.reparse = None;
            let parsed = parse::parse(&rope.to_string(), options);
            return self.show(parsed, cx);
        }
        let handle = window.window_handle();
        self.reparse = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LARGE_DEBOUNCE).await;
            let parsed = cx
                .background_executor()
                .spawn(async move { parse::parse(&rope.to_string(), options) })
                .await;
            nv_widgets::busy::update_when_free(handle, &this, cx, |p, cx| p.show(parsed, cx)).await;
        }));
    }

    /// Show `parsed`. Blocks that stay keep their place and their measured height.
    fn show(&mut self, parsed: Parsed, cx: &mut Context<Self>) {
        let (old, new) = (&self.parsed.blocks, &parsed.blocks);
        let same = |a: &[Block], b: &[Block]| a.iter().zip(b).take_while(|(a, b)| a == b).count();
        let head = same(old, new);
        let tail = old[head..]
            .iter()
            .rev()
            .zip(new[head..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        // The space above a block depends on the one before it.
        let to = (old.len() - tail + 1).min(old.len());
        let grown = new.len() + to - old.len();
        self.list.splice(head..to, grown - head);
        self.parsed = Rc::new(parsed);
        self.images.clear();
        if !self.parsed.blocks.is_empty() {
            if let Some(line) = self.go_to_line.take() {
                self.show_line(line, cx);
            }
            if let Some(slug) = self.go_to_heading.take() {
                self.show_heading(&slug, cx);
            }
        }
        cx.notify();
    }

    fn id(&mut self) -> SharedString {
        self.next_id += 1;
        SharedString::from(format!("md-{}", self.next_id))
    }

    fn body(&self) -> Type {
        Type {
            size: self.look.font_size,
            line: self.look.line_height,
            bold: false,
        }
    }

    fn code_font(&self, cx: &App) -> SharedString {
        self.source.read(cx).zoomed_style(cx).font_family.clone()
    }

    /// `(above, below)` margins of a block.
    fn margins(&self, block: &Block) -> (f32, f32) {
        let em = self.look.font_size;
        match block {
            Block::Paragraph(_) | Block::Quote(_) | Block::FrontMatter(_) => {
                (0., metrics::PARAGRAPH_BOTTOM)
            }
            Block::Heading { level: 1, .. } => (0., metrics::HEADING_BOTTOM),
            Block::Heading { .. } => (metrics::HEADING_TOP, metrics::HEADING_BOTTOM),
            Block::Code { .. } => (0., em),
            Block::List { .. } | Block::Table { .. } => (0., metrics::LIST_BOTTOM_EM * em),
            Block::Rule => (0.5 * em, 0.5 * em),
        }
    }

    fn gap(&self, before: Option<&Block>, block: &Block) -> f32 {
        before.map_or(0., |b| self.margins(b).1.max(self.margins(block).0))
    }

    fn render_item(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let parsed = self.parsed.clone();
        let Some(block) = parsed.blocks.get(ix) else {
            return div().into_any_element();
        };
        let paint = Paint::of(cx);
        let before = ix.checked_sub(1).and_then(|i| parsed.blocks.get(i));
        let top = match before {
            None => metrics::PADDING_TOP_EM * self.look.font_size,
            before => self.gap(before, block),
        };
        // Element ids stay the same from frame to frame, whatever else is drawn.
        self.next_id = ix << 20;
        let last = ix + 1 == parsed.blocks.len();
        div()
            .w_full()
            .px(px(metrics::PADDING_X))
            .pt(px(top))
            .when(last, |d| d.pb(px(metrics::PADDING_BOTTOM)))
            .child(self.render_block(block, &paint, window, cx))
            .into_any_element()
    }

    fn render_blocks(
        &mut self,
        blocks: &[Block],
        tight: bool,
        paint: &Paint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut col = div().w_full().min_w_0().flex().flex_col();
        for (ix, block) in blocks.iter().enumerate() {
            let before = ix.checked_sub(1).map(|i| &blocks[i]);
            let gap = if tight { 0. } else { self.gap(before, block) };
            let child = self.render_block(block, paint, window, cx);
            col = col.child(div().w_full().min_w_0().pt(px(gap)).child(child));
        }
        col
    }

    fn render_block(
        &mut self,
        block: &Block,
        paint: &Paint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match block {
            Block::Paragraph(pieces) => self.render_pieces(pieces, self.body(), paint, cx),
            Block::Heading { level, pieces, .. } => {
                let em = metrics::HEADING_EM[(*level as usize).clamp(1, 6) - 1];
                let size = self.look.font_size * em;
                let kind = Type {
                    size,
                    line: size * metrics::HEADING_LINE,
                    bold: true,
                };
                let text = self.render_pieces(pieces, kind, paint, cx);
                div()
                    .w_full()
                    .when(*level <= 2, |d| {
                        d.pb(px(0.3 * size)).border_b_1().border_color(paint.line)
                    })
                    .child(text)
                    .into_any_element()
            }
            Block::Code { lang, text } => {
                self.render_code(lang.as_deref(), text, paint, window, cx)
            }
            Block::List {
                start,
                items,
                loose,
            } => {
                let mut col = div().w_full().flex().flex_col();
                for (n, item) in items.iter().enumerate() {
                    let number = start.map(|s| s.saturating_add(n as u64));
                    let gap = if *loose && n > 0 {
                        metrics::LIST_BOTTOM_EM * self.look.font_size
                    } else {
                        0.
                    };
                    let row = self.render_list_item(item, number, !loose, paint, window, cx);
                    col = col.child(div().w_full().pt(px(gap)).child(row));
                }
                col.into_any_element()
            }
            Block::Quote(blocks) => div()
                .w_full()
                .pl(px(10.))
                .pr(px(16.))
                .border_l(px(5.))
                .border_color(paint.quote_border)
                .rounded(px(2.))
                .bg(paint.quote_background)
                .child(self.render_blocks(blocks, false, paint, window, cx))
                .into_any_element(),
            Block::Rule => div().w_full().h(px(1.)).bg(paint.line).into_any_element(),
            Block::Table {
                align,
                header,
                rows,
            } => self.render_table(align, header, rows, paint, window, cx),
            Block::FrontMatter(rows) => {
                let border = paint.block_border;
                let cell = || div().px(px(13.)).py(px(6.)).border_color(border);
                let mut table = div()
                    .flex()
                    .flex_col()
                    .max_w_full()
                    .border_1()
                    .border_color(border);
                for (n, (key, value)) in rows.iter().enumerate() {
                    table = table.child(
                        div()
                            .flex()
                            .when(n > 0, |d| d.border_t_1().border_color(border))
                            .child(
                                cell()
                                    .w(px(140.))
                                    .flex_none()
                                    .border_r_1()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(key.clone()),
                            )
                            .child(cell().flex_1().min_w_0().child(value.clone())),
                    );
                }
                table.into_any_element()
            }
        }
    }

    fn render_list_item(
        &mut self,
        item: &Item,
        number: Option<u64>,
        tight: bool,
        paint: &Paint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let line = self.look.line_height;
        let marker = match (item.checked, number) {
            (Some(done), _) => {
                let t = cx.theme();
                let size = self.look.font_size;
                div()
                    .size(px(size))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.))
                    .border_1()
                    .border_color(color(t, "checkbox.border"))
                    .bg(color(t, "checkbox.background"))
                    .when(done, |d| {
                        let fg = color(t, "checkbox.foreground");
                        d.child(icon(Icon::Check, px(size - 2.), fg))
                    })
                    .into_any_element()
            }
            (None, Some(n)) => format!("{n}.").into_any_element(),
            (None, None) => "•".into_any_element(),
        };
        div()
            .w_full()
            .flex()
            .child(
                div()
                    .w(px(metrics::LIST_INDENT))
                    .flex_none()
                    .h(px(line))
                    .pr(px(8.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .child(marker),
            )
            .child(div().flex_1().min_w_0().child(self.render_blocks(
                &item.blocks,
                tight,
                paint,
                window,
                cx,
            )))
    }

    fn runs(
        &self,
        runs: &[&Run],
        kind: Type,
        paint: &Paint,
        cx: &App,
    ) -> (SharedString, Vec<TextRun>, Vec<Link>) {
        let code_font = self.code_font(cx);
        let mut text = String::new();
        let mut out = Vec::with_capacity(runs.len());
        let mut links = Vec::new();
        for run in runs {
            let start = text.len();
            text.push_str(&run.text);
            let mut f = font(if run.code {
                code_font.clone()
            } else {
                self.look.font_family.clone()
            });
            f.weight = match (run.bold, kind.bold) {
                (true, false) => FontWeight::BOLD,
                (_, true) => FontWeight::SEMIBOLD,
                _ => FontWeight::NORMAL,
            };
            if run.italic {
                f.style = FontStyle::Italic;
            }
            let ink = match (&run.link, run.code) {
                (Some(_), _) => paint.link,
                (None, true) => paint.code,
                (None, false) => paint.text,
            };
            out.push(TextRun {
                len: run.text.len(),
                font: f,
                color: ink,
                background_color: run.code.then_some(paint.code_background),
                underline: None,
                strikethrough: run.strike.then_some(StrikethroughStyle {
                    thickness: px(1.),
                    color: Some(ink),
                }),
            });
            if let Some(link) = &run.link {
                links.push((start..text.len(), link.clone()));
            }
        }
        (text.into(), out, links)
    }

    fn render_text(
        &mut self,
        runs: &[&Run],
        kind: Type,
        paint: &Paint,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (text, runs, links) = self.runs(runs, kind, paint, cx);
        let id = self.id();
        let styled = StyledText::new(text).with_runs(runs);
        let body = if links.is_empty() {
            styled.into_any_element()
        } else {
            let (ranges, targets): (Vec<_>, Vec<_>) = links.into_iter().unzip();
            let this = cx.weak_entity();
            InteractiveText::new(id, styled)
                .on_click(ranges, move |ix, window, cx| {
                    let target = targets[ix].clone();
                    this.update(cx, |p, cx| p.follow(&target, window, cx)).ok();
                })
                .into_any_element()
        };
        div()
            .min_w_0()
            .text_size(px(kind.size))
            .line_height(px(kind.line))
            .child(body)
            .into_any_element()
    }

    /// Text, or text and images on lines that wrap.
    fn render_pieces(
        &mut self,
        pieces: &[Piece],
        kind: Type,
        paint: &Paint,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut parts: Vec<AnyElement> = Vec::new();
        let mut text: Vec<&Run> = Vec::new();
        let mut images = false;
        for piece in pieces {
            match piece {
                Piece::Text(run) => text.push(run),
                Piece::Image(image) => {
                    images = true;
                    if text.iter().any(|r| !r.text.trim().is_empty()) {
                        parts.push(self.render_text(&text, kind, paint, cx));
                    }
                    text.clear();
                    parts.push(self.render_image(image, paint, cx));
                }
            }
        }
        if !images {
            return self.render_text(&text, kind, paint, cx);
        }
        if text.iter().any(|r| !r.text.trim().is_empty()) {
            parts.push(self.render_text(&text, kind, paint, cx));
        }
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .children(parts)
            .into_any_element()
    }

    fn render_image(&mut self, image: &Image, paint: &Paint, cx: &mut Context<Self>) -> AnyElement {
        let id = self.id();
        let link = image.link.clone();
        let path = self.image_path(&image.src, cx);
        let name = match image.alt.trim() {
            "" => image.src.rsplit('/').next().unwrap_or_default(),
            alt => alt,
        };
        let border = paint.block_border;
        let shown = SharedString::from(name.to_string());
        let ink = if link.is_some() || path.is_none() {
            paint.link
        } else {
            paint.text
        };
        // An image that cannot be drawn is its description, in a frame.
        let described = move || {
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .px(px(6.))
                .border_1()
                .border_color(border)
                .rounded(px(3.))
                .text_color(ink)
                .child(icon(Icon::FileMedia, px(14.), ink))
                .child(shown.clone())
                .into_any_element()
        };
        // An image from the web is not fetched: a click opens it, unless it links elsewhere.
        let target = link.or_else(|| path.is_none().then(|| image.src.clone()));
        let picture = match path {
            Some(path) => {
                let picture = img(path).max_w_full().with_fallback(described);
                let picture = match image.width {
                    Some(w) => picture.w(px(w)),
                    None => picture,
                };
                match image.height {
                    Some(h) => picture.h(px(h)),
                    None => picture,
                }
                .into_any_element()
            }
            None => described(),
        };
        div()
            .id(id)
            .max_w_full()
            .child(picture)
            .when_some(target, |d, target| {
                d.cursor_pointer()
                    .on_click(cx.listener(move |p, _, window, cx| p.follow(&target, window, cx)))
            })
            .into_any_element()
    }

    fn render_code(
        &mut self,
        lang: Option<&str>,
        text: &str,
        paint: &Paint,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let runs = self.code_runs(lang, text, paint, cx);
        let id = self.id();
        let size = self.look.font_size;
        let shown = SharedString::from(text.trim_end_matches('\n').to_string());
        let runs = clip(&runs, shown.len());
        let copy = text.to_string();
        let group = SharedString::from(format!("{id}-code"));
        let (hover, fg) = (
            color(cx.theme(), "toolbar.hoverBackground"),
            color(cx.theme(), "icon.foreground"),
        );
        div()
            .group(group.clone())
            .relative()
            .w_full()
            .rounded(px(3.))
            .border_1()
            .border_color(paint.block_border)
            .bg(paint.block_background)
            .child(
                div()
                    .id(id.clone())
                    .w_full()
                    .overflow_x_scroll()
                    .p(px(metrics::CODE_PADDING))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_size(px(size))
                            .line_height(px(size * metrics::CODE_LINE_EM))
                            .child(StyledText::new(shown).with_runs(runs)),
                    ),
            )
            .child(
                div()
                    .id(SharedString::from(format!("{id}-copy")))
                    .absolute()
                    .top(px(8.))
                    .right(px(8.))
                    .size(px(26.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .bg(paint.block_background)
                    .invisible()
                    .group_hover(group, |s| s.visible())
                    .hover(move |s| s.bg(hover))
                    .cursor_pointer()
                    .child(icon(Icon::Copy, px(16.), fg))
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                    }),
            )
            .into_any_element()
    }

    fn code_runs(
        &mut self,
        lang: Option<&str>,
        text: &str,
        paint: &Paint,
        cx: &App,
    ) -> Rc<Vec<TextRun>> {
        let mut hasher = DefaultHasher::new();
        (lang, text).hash(&mut hasher);
        let key = hasher.finish();
        if let Some(runs) = self.code.get(&key) {
            return runs.clone();
        }
        let style = self.source.read(cx).zoomed_style(cx);
        let style = MarkdownStyle {
            ui_font: self.look.font_family.clone(),
            code_font: style.font_family.clone(),
            font_size: self.look.font_size,
            line_height: self.look.line_height,
            foreground: paint.text,
            link: paint.link,
            code_background: paint.block_background,
            tokens: style.tokens.clone(),
        };
        let lang = lang
            .filter(|_| text.len() <= MAX_HIGHLIGHTED)
            .and_then(nv_syntax::fence_language);
        let runs = match self.wb.upgrade() {
            Some(wb) => {
                match markdown_view::code_node(lang, text, &style, &wb.read(cx).languages) {
                    Node::Code { runs, .. } => runs,
                    _ => Vec::new(),
                }
            }
            None => Vec::new(),
        };
        if self.code.len() > 256 {
            self.code.clear();
        }
        let runs = Rc::new(runs);
        self.code.insert(key, runs.clone());
        runs
    }

    fn render_table(
        &mut self,
        align: &[Align],
        header: &[Vec<Piece>],
        rows: &[Vec<Vec<Piece>>],
        paint: &Paint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let head = Type {
            bold: true,
            ..self.body()
        };
        let (pad_x, pad_y) = metrics::CELL_PADDING;
        // A column is as wide as its widest cell, up to a point. A table wider than the
        // preview narrows its columns, each down to its longest word, and then scrolls.
        let mut widths = vec![(0f32, 0f32); header.len()];
        let all = std::iter::once((header, head))
            .chain(rows.iter().take(200).map(|r| (r.as_slice(), self.body())));
        for (cells, kind) in all {
            for (cell, (width, least)) in cells.iter().zip(&mut widths) {
                let around = 2. * pad_x + 1.;
                let wide = self.width_of(cell, kind, paint, window, cx);
                *width = width.max(wide.min(metrics::COLUMN_MAX) + around);
                let word = self.word_width_of(cell, kind, paint, window, cx);
                *least = least.max(word.min(metrics::WORD_MAX) + around);
            }
        }
        let (full, narrow) = widths.iter().fold((0., 0.), |(a, b), (w, least)| {
            (a + w.max(*least), b + least)
        });
        let mut table = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(full))
            .max_w_full()
            .min_w(px(narrow));
        let lines = std::iter::once((header, head))
            .chain(rows.iter().map(|r| (r.as_slice(), self.body())))
            .collect::<Vec<_>>();
        for (n, (cells, kind)) in lines.into_iter().enumerate() {
            let mut row = div().flex().w_full();
            row = match n {
                0 => row.border_b_1().border_color(paint.strong_line),
                1 => row,
                _ => row.border_t_1().border_color(paint.line),
            };
            for (col, (width, least)) in widths.iter().enumerate() {
                let empty = Vec::new();
                let cell = cells.get(col).unwrap_or(&empty);
                let content = self.render_pieces(cell, kind, paint, cx);
                row = row.child(
                    div()
                        .flex_basis(px(*width))
                        .flex_grow(0.)
                        .flex_shrink(1.)
                        .min_w(px(*least))
                        .px(px(pad_x))
                        .py(px(pad_y))
                        .map(|d| match align.get(col) {
                            Some(Align::Center) => d.text_center(),
                            Some(Align::Right) => d.text_right(),
                            _ => d,
                        })
                        .child(content),
                );
            }
            table = table.child(row);
        }
        div()
            .id(self.id())
            .w_full()
            .flex()
            .overflow_x_scroll()
            .child(table)
            .into_any_element()
    }

    /// The width of the longest word of a cell, which a narrow column does not break.
    fn word_width_of(
        &self,
        cell: &[Piece],
        kind: Type,
        paint: &Paint,
        window: &Window,
        cx: &App,
    ) -> f32 {
        cell.iter()
            .map(|piece| match piece {
                Piece::Image(i) => i.width.unwrap_or(120.),
                Piece::Text(run) => {
                    let words = run.text.split_whitespace();
                    let Some(word) = words.max_by_key(|w| w.chars().count()) else {
                        return 0.;
                    };
                    let word = Piece::Text(Run {
                        text: word.to_string(),
                        ..run.clone()
                    });
                    self.width_of(&[word], kind, paint, window, cx)
                }
            })
            .fold(0., f32::max)
    }

    fn width_of(
        &self,
        cell: &[Piece],
        kind: Type,
        paint: &Paint,
        window: &Window,
        cx: &App,
    ) -> f32 {
        let images: f32 = cell
            .iter()
            .filter_map(|p| match p {
                Piece::Image(i) => Some(i.width.unwrap_or(120.)),
                Piece::Text(_) => None,
            })
            .sum();
        let text: Vec<&Run> = cell
            .iter()
            .filter_map(|p| match p {
                Piece::Text(r) => Some(r),
                Piece::Image(_) => None,
            })
            .collect();
        let (text, runs, _) = self.runs(&text, kind, paint, cx);
        if text.is_empty() {
            return images;
        }
        let one_line = SharedString::from(text.replace('\n', " "));
        let shaped = window
            .text_system()
            .shape_line(one_line, px(kind.size), &runs, None);
        images + f32::from(shaped.width).ceil()
    }

    /// The file of the image `src`: one in the open folder or beside the document. Nothing
    /// else is read, and nothing is fetched.
    fn image_path(&mut self, src: &str, cx: &App) -> Option<PathBuf> {
        if let Some(known) = self.images.get(src) {
            return known.clone();
        }
        let path = self.wb.upgrade().and_then(|wb| {
            let wb = wb.read(cx);
            let doc = wb.doc(self.doc).and_then(|d| d.path.as_deref()?.parent());
            let dir = self.beside.as_deref().or(doc)?;
            let (path, _) = local_target(src, dir, wb.folder.as_deref())?;
            let real = path.canonicalize().ok().filter(|p| p.is_file())?;
            let inside = |root: &Path| root.canonicalize().is_ok_and(|r| real.starts_with(r));
            (inside(dir) || wb.folder.as_deref().is_some_and(inside)).then_some(real)
        });
        self.images.insert(src.to_string(), path.clone());
        path
    }

    /// A click on a link.
    pub fn follow(&mut self, target: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(slug) = target.strip_prefix('#') {
            let slug = nv_lsp::document_link::decode(slug).unwrap_or_else(|| slug.to_string());
            if slug.is_empty() || !self.show_heading(&slug, cx) {
                self.list.scroll_to(ListOffset::default());
                cx.notify();
            }
            return;
        }
        if nv_agent_panel::open_web_link(target, cx) {
            return;
        }
        let (doc, target, wb) = (self.doc, target.to_string(), self.wb.clone());
        window.defer(cx, move |window, cx| {
            if let Some(wb) = wb.upgrade() {
                wb.update(cx, |wb, cx| {
                    wb.follow_markdown_link(doc, &target, window, cx)
                });
            }
        });
    }

    fn key_down(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let m = &ev.keystroke.modifiers;
        if m.control || m.alt || m.function {
            return;
        }
        let page = self.list.viewport_bounds().size.height * 0.9;
        let by: Pixels = match (ev.keystroke.key.as_str(), m.platform) {
            ("up", false) => px(-40.),
            ("down", false) => px(40.),
            ("pageup", false) => -page,
            ("pagedown", false) => page,
            ("space", false) => {
                if m.shift {
                    -page
                } else {
                    page
                }
            }
            ("home", false) | ("up", true) => {
                self.list.scroll_to(ListOffset::default());
                px(0.)
            }
            ("end", false) | ("down", true) => {
                self.list.scroll_to_end();
                px(0.)
            }
            _ => return,
        };
        self.list.scroll_by(by);
        self.scrolled = true;
        cx.stop_propagation();
        cx.notify();
    }
}

type Link = (std::ops::Range<usize>, String);

/// `runs` for the first `len` bytes of their text.
fn clip(runs: &[TextRun], len: usize) -> Vec<TextRun> {
    let mut left = len;
    let mut out = Vec::with_capacity(runs.len());
    for run in runs {
        if left == 0 {
            break;
        }
        let mut run = run.clone();
        run.len = run.len.min(left);
        left -= run.len;
        out.push(run);
    }
    out
}

/// The file a link or an image names, and the heading after its `#`. `/…` is from the open
/// folder. `None` for anything that is not a path.
fn local_target(target: &str, dir: &Path, folder: Option<&Path>) -> Option<(PathBuf, String)> {
    let (path, heading) = target.split_once('#').unwrap_or((target, ""));
    let path = path.split('?').next().unwrap_or_default();
    let scheme = path.split_once(':').is_some_and(|(s, _)| {
        s.len() > 1
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    });
    if path.is_empty() || scheme || path.starts_with("//") {
        return None;
    }
    let decode = |s: &str| nv_lsp::document_link::decode(s).unwrap_or_else(|| s.to_string());
    let path = decode(path);
    let full = match path.strip_prefix('/') {
        Some(rest) => folder.unwrap_or(dir).join(rest),
        None => dir.join(&path),
    };
    // `..` is taken out by name: a symlink on the way stays as the user opened it.
    let mut plain = PathBuf::new();
    for part in full.components() {
        match part {
            std::path::Component::ParentDir => {
                plain.pop();
            }
            std::path::Component::CurDir => {}
            other => plain.push(other),
        }
    }
    Some((plain, decode(heading)))
}

impl Focusable for MarkdownPreview {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for MarkdownPreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync(window, cx);
        let t = cx.theme();
        let (bg, fg) = (color(t, "editor.background"), color(t, "editor.foreground"));
        div()
            .id("markdown-preview")
            .debug_selector(|| "markdown-preview".into())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|p, ev: &MouseDownEvent, window, cx| {
                    window.focus(&p.focus, cx);
                    let wb = p.wb.clone();
                    if ev.click_count == 2 {
                        window.defer(cx, move |window, cx| {
                            if let Some(wb) = wb.upgrade() {
                                wb.update(cx, |wb, cx| wb.markdown_double_click(window, cx));
                            }
                        });
                    }
                }),
            )
            .size_full()
            .bg(bg)
            .text_color(fg)
            .font_family(self.look.font_family.clone())
            .text_size(px(self.look.font_size))
            .line_height(px(self.look.line_height))
            .child(list(self.list.clone(), cx.processor(Self::render_item)).size_full())
    }
}

impl Document {
    /// A Markdown file or draft, shown as text.
    pub fn is_markdown(&self, cx: &App) -> bool {
        // The language is known once the file is read; until then its name tells.
        let named = || {
            let name = self.path.as_deref().and_then(Path::extension);
            name.is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"))
        };
        self.pane.is_none()
            && self.diff.is_none()
            && self.large_file_prompt.is_none()
            && (self.primary_view().read(cx).editor().language().id == "markdown"
                || self.loading && named())
    }
}

impl Workbench {
    /// The preview the active group shows, if it shows one.
    pub fn active_markdown_preview(&self) -> Option<Entity<MarkdownPreview>> {
        let group = self.groups.active_group().id;
        self.active_document()?.preview_in(group).cloned()
    }

    /// `text` as a preview that belongs to no document; its pictures are in `beside`.
    pub(crate) fn markdown_of(
        &mut self,
        text: &str,
        beside: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<MarkdownPreview> {
        let editor = nv_editor::Editor::new(
            nv_text::Buffer::new(text),
            None,
            nv_editor::EditorOptions {
                read_only: true,
                ..Default::default()
            },
        );
        let style = self.editor_style_for(&self.settings.for_language("markdown"), cx);
        let source = cx.new(|cx| EditorView::new(editor, style, window, cx));
        let (wb, look) = (cx.entity().downgrade(), Look::of(&self.settings));
        cx.new(|cx| {
            let mut preview = MarkdownPreview::new(wb, 0, source, look, cx);
            preview.beside = beside;
            preview
        })
    }

    /// Show `doc` in `group` as a preview, or as its source again.
    fn set_markdown_preview(
        &mut self,
        doc: DocId,
        group: GroupId,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_views(window, cx);
        let Some(d) = self.doc(doc) else { return };
        let shown = d.preview_in(group).cloned();
        let Some(source) = d.view_in(group).cloned() else {
            return;
        };
        match (shown, on) {
            (None, true) if d.is_markdown(cx) => {
                let (wb, look) = (cx.entity().downgrade(), Look::of(&self.settings));
                let preview = cx.new(|cx| MarkdownPreview::new(wb, doc, source, look, cx));
                if let Some(d) = self.doc_mut(doc) {
                    d.set_preview(group, Some(preview));
                }
            }
            (Some(preview), false) => {
                // The source shows what the preview showed.
                let line = {
                    let p = preview.read(cx);
                    p.scrolled.then(|| p.top_line())
                };
                if let Some(line) = line {
                    source.update(cx, |v, cx| {
                        let row = {
                            let editor = v.editor();
                            let rope = editor.rope();
                            let last = rope.len_lines().saturating_sub(1);
                            let line = (line as usize).min(last);
                            editor.display_row(rope.line_range(line).start)
                        };
                        let x = v.scroll_position().1;
                        v.set_scroll_position((row as f32, x), cx);
                    });
                }
                if let Some(d) = self.doc_mut(doc) {
                    d.set_preview(group, None);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    /// `markdown.togglePreview`, `markdown.showPreview` and `markdown.reopenAsSource`: `on` is
    /// what to show, `None` for the other one.
    pub fn show_markdown_preview(
        &mut self,
        on: Option<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let group = self.groups.active_group().id;
        let Some((id, shown)) = self
            .active_document()
            .map(|d| (d.id, d.preview_in(group).is_some()))
        else {
            return;
        };
        let on = on.unwrap_or(!shown);
        if on != shown {
            self.set_markdown_preview(id, group, on, window, cx);
            self.focus_active_editor(window, cx);
        }
    }

    /// `markdown.showPreviewToSide`: the preview in the next group, the keyboard still in the
    /// source.
    pub fn show_markdown_preview_to_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.groups.active_index();
        let source = self.groups.active_group().id;
        let Some(id) = self
            .active_document()
            .filter(|d| d.is_markdown(cx))
            .map(|d| d.id)
        else {
            return;
        };
        match self.groups.find_group(from, Direction::Right, false) {
            Some(next) if next != from => {
                let replaced = self.groups.open(id, OpenMode::Pinned, Some(next));
                self.drop_unshown(replaced);
            }
            _ => {
                self.sync_split_sizing();
                self.groups
                    .split(from, Direction::Right, self.split_sizing(), Some(id));
            }
        }
        let side = self.groups.active_group().id;
        self.set_markdown_preview(id, side, true, window, cx);
        if let Some(back) = self.groups.index_of_group(source) {
            self.groups.focus_group(back);
        }
        self.focus_active_editor(window, cx);
    }

    /// `markdown.preview.doubleClickToSwitchToEditor`.
    fn markdown_double_click(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = "markdown.preview.doubleClickToSwitchToEditor";
        if theming::bool_setting(&self.settings, key) {
            self.show_markdown_preview(Some(false), window, cx);
        }
    }

    /// Before a frame: something that asked for the source of a tab that shows its preview
    /// (Find, a search result, a problem) gets the source.
    pub(crate) fn sync_markdown_previews(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asked: Vec<_> = self
            .documents
            .iter()
            .flat_map(|d| d.views().map(move |(g, v)| (d, g, v)))
            .filter(|(d, g, v)| {
                d.preview_in(*g).is_some()
                    && (editor_focused(Some(window), v, cx) || !d.is_markdown(cx))
            })
            .map(|(d, g, _)| (d.id, g))
            .collect();
        for (doc, group) in asked {
            if let Some(d) = self.doc_mut(doc) {
                d.set_preview(group, None);
            }
        }
    }

    /// The active tab's file is being opened at a place in its text (a search result, a
    /// definition, a problem): that is in the source.
    pub(crate) fn leave_preview_for_a_place(&mut self, cx: &mut Context<Self>) {
        let group = self.groups.active_group().id;
        let Some((id, path)) = self
            .active_document()
            .filter(|d| d.preview_in(group).is_some())
            .and_then(|d| Some((d.id, d.path.clone()?)))
        else {
            return;
        };
        let place = self.pending_goto.as_ref().is_some_and(|g| g.path == path)
            || self.pending_selection.as_ref().is_some_and(|p| p.0 == path)
            || (self.pending_lsp_selection.as_ref()).is_some_and(|p| p.0 == path)
            || self
                .pending_marker_nav
                .as_ref()
                .is_some_and(|p| p.0 == path);
        if place && let Some(d) = self.doc_mut(id) {
            d.set_preview(group, None);
            cx.notify();
        }
    }

    /// `markdown.preview.scrollPreviewWithEditor`: the previews of `doc` in other groups follow
    /// the view `from`.
    pub(crate) fn scroll_markdown_previews(
        &mut self,
        doc: DocId,
        from: gpui::EntityId,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = self.doc(doc) else { return };
        let previews = d.previews();
        if previews.is_empty()
            || !theming::bool_setting(&self.settings, "markdown.preview.scrollPreviewWithEditor")
        {
            return;
        }
        let Some(view) = d.view_by_id(from) else {
            return;
        };
        let line = view.read(cx).visible_lines().start;
        for preview in previews {
            preview.update(cx, |p, cx| {
                if p.source.entity_id() != from {
                    p.show_line(line, cx);
                }
            });
        }
    }

    /// A link of the preview of `doc` to a file: another Markdown file shows as a preview too
    /// (`markdown.preview.openMarkdownLinks`), anything else as itself.
    fn follow_markdown_link(
        &mut self,
        doc: DocId,
        target: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = self.doc(doc).and_then(|d| {
            let dir = d.path.as_deref()?.parent()?;
            local_target(target, dir, self.folder.as_deref())
        });
        let Some((mut path, heading)) = found else {
            return;
        };
        if !path.exists() {
            // `[guide](guide)` is guide.md.
            let named = PathBuf::from(format!("{}.md", path.display()));
            if !named.exists() {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                self.notify_warning(format!("“{name}” does not exist."), cx);
                return;
            }
            path = named;
        }
        if path.is_dir() {
            self.reveal_in_explorer(path, window, cx);
            return;
        }
        self.open_path(path, window, cx);
        let in_preview =
            theming::string_setting(&self.settings, "markdown.preview.openMarkdownLinks")
                != "inEditor";
        if in_preview {
            self.show_markdown_preview(Some(true), window, cx);
            if let Some(preview) = self.active_markdown_preview()
                && !heading.is_empty()
            {
                preview.update(cx, |p, cx| {
                    if !p.show_heading(&heading, cx) {
                        p.go_to_heading = Some(heading);
                    }
                });
            }
        }
    }
}

pub(crate) fn register_markdown_commands(
    reg: &mut nv_command::Registry<crate::globals::AppHandler>,
) {
    use crate::commands::register_on_workbench as register;
    let category = Some("Markdown");
    register(
        reg,
        "markdown.togglePreview",
        strings::TOGGLE,
        category,
        |wb, window, cx| wb.show_markdown_preview(None, window, cx),
    );
    register(
        reg,
        "markdown.showPreview",
        strings::OPEN,
        category,
        |wb, window, cx| wb.show_markdown_preview(Some(true), window, cx),
    );
    register(
        reg,
        "markdown.showPreviewToSide",
        strings::OPEN_TO_SIDE,
        category,
        |wb, window, cx| wb.show_markdown_preview_to_side(window, cx),
    );
    register(
        reg,
        "markdown.reopenAsSource",
        strings::SOURCE,
        category,
        |wb, window, cx| wb.show_markdown_preview(Some(false), window, cx),
    );
}
