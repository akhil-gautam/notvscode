//! IntelliSense suggestions (VS Code `suggestController.ts`, `suggestModel.ts` and
//! `suggestWidget.ts`). Ctrl+Space (or Cmd+I) asks the document's server for completions
//! at the cursor, as do typing a word (`editor.quickSuggestions`, once
//! `editor.quickSuggestionsDelay` passes) and typing a trigger character. The suggest
//! widget lists the items that match the word before the cursor, filtered again as it
//! changes. It closes when the cursor leaves the line or moves before where it was asked
//! (unless still in a word, which asks again), the line's indentation changes, the editor
//! loses focus, on Escape, or when typing leaves nothing matching. Up, Down, Page Up and
//! Page Down select, wrapping around.
use crate::{
    documents::{DocId, update_workbench},
    globals::ThemeExt,
    suggest_details::{ListRect, SUGGEST_DETAILS_WIDGET, SuggestDetails},
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{
    AnyElement, App, BoxShadow, Context, Entity, FontWeight, HighlightStyle, Hsla, MouseButton,
    Render, ScrollWheelEvent, SharedString, StyledText, WeakEntity, Window, div, point, prelude::*,
    px,
};
use nv_editor::{
    Editor,
    snippet_files::{SnippetCompletion, snippet_completions},
};
use nv_editor_view::{ContentWidget, EditorView, Placement};
use nv_icons::{Icon, icon};
use nv_keymap::ContextKeys;
use nv_lsp::completion::{CompletionRequest, Match, SnippetOrder, parse_response};
use nv_lsp::lsp::{
    CompletionContext, CompletionItem, CompletionItemKind, CompletionItemLabelDetails,
    CompletionParams, CompletionTriggerKind, Documentation, InsertTextFormat, MarkupContent,
    MarkupKind, TextDocumentIdentifier, TextDocumentPositionParams,
};
use nv_lsp::{CompletionModel, FuzzyOptions, Suggestion};
use nv_settings::SnippetSuggestions;
use std::{ops::Range, time::Duration};

/// The suggest widget's content widget id.
pub(crate) const SUGGEST_WIDGET: &str = "editor.widget.suggestWidget";
/// `maxVisibleSuggestions`.
const MAX_VISIBLE: usize = 12;
/// `defaultSize.width`; the loading and empty messages take half.
const WIDTH: f32 = 430.0;
/// `.suggest-widget` border.
const BORDER: f32 = 1.0;
/// `cornerRadius.large`.
const RADIUS: f32 = 8.0;
/// `.suggest-widget>.message{padding-left:22px}`.
const MESSAGE_PADDING: f32 = 22.0;
/// An explicit request shows "Loading..." if its reply takes longer than this
/// (`showTriggered(auto, 50)`).
const LOADING_DELAY: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WidgetState {
    /// Waiting for the server, not yet showing.
    Pending,
    Loading,
    /// "No suggestions." (an explicit request with none).
    Empty,
    Open,
}

/// The suggest widget: the matching items, the selected one, and the rows in view.
pub struct SuggestWidget {
    pub(crate) model: Option<CompletionModel>,
    pub(crate) state: WidgetState,
    selected: usize,
    top: usize,
    /// Rows the widget shows at once (its height).
    visible: usize,
    item_height: f32,
    font_family: SharedString,
    font_size: f32,
    /// The list sits above the cursor's line.
    pub(crate) above: bool,
    workbench: WeakEntity<Workbench>,
}

impl SuggestWidget {
    fn new(view: &EditorView, workbench: WeakEntity<Workbench>, cx: &App) -> Self {
        let style = view.zoomed_style(cx);
        SuggestWidget {
            model: None,
            state: WidgetState::Pending,
            selected: 0,
            top: 0,
            visible: 0,
            item_height: style.line_height.as_f32(),
            font_family: style.font_family.clone(),
            font_size: style.font_size.as_f32(),
            above: false,
            workbench,
        }
    }

    pub fn state(&self) -> WidgetState {
        self.state
    }

    pub fn matches(&self) -> &[Match] {
        self.model.as_ref().map_or(&[], |m| m.matches())
    }

    pub fn selected(&self) -> Option<usize> {
        (self.state == WidgetState::Open && !self.matches().is_empty()).then_some(self.selected)
    }

    /// The selected match's suggestion.
    pub fn selected_suggestion(&self) -> Option<&Suggestion> {
        let m = self.matches().get(self.selected()?)?;
        self.model.as_ref()?.items().get(m.index)
    }

    /// The labels listed, best first.
    pub fn labels(&self) -> Vec<String> {
        let Some(model) = &self.model else {
            return Vec::new();
        };
        model
            .matches()
            .iter()
            .map(|m| model.items()[m.index].item.label.clone())
            .collect()
    }

    /// Select `ix`, scrolled into view.
    fn select(&mut self, ix: usize) {
        let len = self.matches().len();
        if len == 0 {
            return;
        }
        self.selected = ix.min(len - 1);
        let visible = self.visible.max(1);
        if self.selected < self.top {
            self.top = self.selected;
        } else if self.selected >= self.top + visible {
            self.top = self.selected + 1 - visible;
        }
    }

    /// `focusNext`/`focusPrevious` (by one, wrapping) and `focusNextPage`/`focusPreviousPage`
    /// (by the rows in view, stopping at the ends).
    fn move_selection(&mut self, delta: isize, page: bool) {
        let len = self.matches().len() as isize;
        if len == 0 {
            return;
        }
        let cur = self.selected as isize;
        let next = if page {
            let step = self.visible.max(1) as isize - 1;
            (cur + delta * step.max(1)).clamp(0, len - 1)
        } else {
            (cur + delta).rem_euclid(len)
        };
        self.select(next as usize);
    }

    /// The widget's outer size for its state.
    fn size(&self, rows: usize) -> (f32, f32) {
        let ih = self.item_height;
        match self.state {
            WidgetState::Loading | WidgetState::Empty => {
                (WIDTH / 2.0 + 2.0 * BORDER, ih + 4.0 * BORDER)
            }
            // `_layout`: the list's content height and the border, at most 12 rows.
            _ => (
                WIDTH + 2.0 * BORDER,
                (MAX_VISIBLE as f32 * ih).min(rows as f32 * ih + 2.0 * BORDER) + 2.0 * BORDER,
            ),
        }
    }

    fn render_row(&self, ix: usize, m: &Match, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.model.as_ref()?.items().get(m.index)?;
        let t = cx.theme();
        let focused = ix == self.selected;
        let item = &s.item;
        let (name, key) = kind_icon(s.kind());
        let icon_color = if focused {
            color(t, "editorSuggestWidget.selectedIconForeground")
        } else {
            color(t, key)
        };
        let highlight = if focused {
            color(t, "editorSuggestWidget.focusHighlightForeground")
        } else {
            color(t, "editorSuggestWidget.highlightForeground")
        };
        let foreground = if focused {
            color(t, "editorSuggestWidget.selectedForeground")
        } else {
            color(t, "editorSuggestWidget.foreground")
        };
        let label = one_line(&item.label);
        let label = highlighted(&label, &char_ranges(&label, &m.highlights()), highlight);
        let deprecated = item.deprecated == Some(true)
            || item
                .tags
                .as_ref()
                .is_some_and(|t| t.contains(&nv_lsp::lsp::CompletionItemTag::DEPRECATED));
        // A string label shows its detail when focused; `labelDetails` show on every row.
        let (parameters, details) = match &item.label_details {
            Some(d) => (
                parameters_label(&one_line(d.detail.as_deref().unwrap_or(""))),
                one_line(d.description.as_deref().unwrap_or("")),
            ),
            None if focused => (
                String::new(),
                one_line(item.detail.as_deref().unwrap_or("")),
            ),
            None => (String::new(), String::new()),
        };
        let small = self.font_size * 0.85;
        let ih = self.item_height;
        let workbench = self.workbench.clone();
        Some(
            div()
                .id(("suggest-row", ix))
                .debug_selector(move || format!("suggest-row-{ix}"))
                .flex()
                .h(px(ih))
                .pr(px(10.))
                .whitespace_nowrap()
                .cursor_pointer()
                .text_color(foreground)
                .when(focused, |d| {
                    d.bg(color(t, "editorSuggestWidget.selectedBackground"))
                })
                .when(!focused, |d| {
                    d.hover(|d| d.bg(color(t, "list.hoverBackground")))
                })
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    if let Some(wb) = workbench.upgrade() {
                        wb.update(cx, |wb, cx| wb.suggest_click(ix, window, cx));
                    }
                })
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .h_full()
                        .pl(px(2.))
                        .overflow_hidden()
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .mr(px(4.))
                                .child(icon(
                                    Icon::by_name(name).unwrap_or(Icon::SymbolMisc),
                                    px(16.),
                                    icon_color,
                                )),
                        )
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .overflow_hidden()
                                .when(deprecated, |d| d.opacity(0.66).line_through())
                                .child(div().flex_none().child(label))
                                .when(!parameters.is_empty(), |d| {
                                    d.child(div().overflow_hidden().opacity(0.6).child(parameters))
                                }),
                        )
                        .when(!details.is_empty(), |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .max_w(gpui::relative(0.7))
                                    .overflow_hidden()
                                    .ml(px(small * 1.1))
                                    .text_size(px(small))
                                    .child(details),
                            )
                        }),
                )
                .into_any_element(),
        )
    }
}

impl Render for SuggestWidget {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let base = div()
            .debug_selector(|| "suggest-widget".into())
            .size_full()
            .overflow_hidden()
            .border(px(BORDER))
            .border_color(color(t, "editorSuggestWidget.border"))
            .rounded(px(RADIUS))
            .bg(color(t, "editorSuggestWidget.background"))
            .text_color(color(t, "editorSuggestWidget.foreground"))
            .shadow(vec![BoxShadow {
                color: color(t, "widget.shadow"),
                offset: point(px(0.), px(2.)),
                blur_radius: px(8.),
                spread_radius: px(0.),
                inset: false,
            }])
            .font_family(self.font_family.clone())
            .text_size(px(self.font_size))
            .line_height(px(self.item_height));
        let message = match self.state {
            WidgetState::Loading => Some("Loading..."),
            WidgetState::Empty => Some("No suggestions."),
            _ => None,
        };
        if let Some(message) = message {
            return base
                .flex()
                .items_center()
                .pl(px(MESSAGE_PADDING))
                .child(message)
                .into_any_element();
        }
        let matches: Vec<Match> = self
            .matches()
            .iter()
            .skip(self.top)
            .take(self.visible)
            .cloned()
            .collect();
        let rows: Vec<AnyElement> = matches
            .iter()
            .enumerate()
            .filter_map(|(i, m)| self.render_row(self.top + i, m, cx))
            .collect();
        base.id("suggest-list")
            .on_scroll_wheel(cx.listener(|this, ev: &ScrollWheelEvent, _, cx| {
                let lines =
                    ev.delta.pixel_delta(px(this.item_height)).y.as_f32() / this.item_height;
                let max = this.matches().len().saturating_sub(this.visible);
                let top = (this.top as f32 - lines.round()).clamp(0.0, max as f32);
                this.top = top as usize;
                cx.stop_propagation();
                cx.notify();
            }))
            .children(rows)
            .into_any_element()
    }
}

/// The codicon and its colour for a completion kind in VS Code's numbering
/// (`CompletionItemKinds.toIcon`, `symbolIcons.css`).
pub fn kind_icon(kind: u8) -> (&'static str, &'static str) {
    match kind {
        0 => ("symbol-method", "symbolIcon.methodForeground"),
        1 => ("symbol-function", "symbolIcon.functionForeground"),
        2 => ("symbol-constructor", "symbolIcon.constructorForeground"),
        3 => ("symbol-field", "symbolIcon.fieldForeground"),
        4 => ("symbol-variable", "symbolIcon.variableForeground"),
        5 => ("symbol-class", "symbolIcon.classForeground"),
        6 => ("symbol-struct", "symbolIcon.structForeground"),
        7 => ("symbol-interface", "symbolIcon.interfaceForeground"),
        8 => ("symbol-module", "symbolIcon.moduleForeground"),
        10 => ("symbol-event", "symbolIcon.eventForeground"),
        11 => ("symbol-operator", "symbolIcon.operatorForeground"),
        12 => ("symbol-unit", "symbolIcon.unitForeground"),
        13 => ("symbol-value", "symbolIcon.enumeratorForeground"),
        14 => ("symbol-constant", "symbolIcon.constantForeground"),
        15 => ("symbol-enum", "symbolIcon.enumeratorForeground"),
        16 => (
            "symbol-enum-member",
            "symbolIcon.enumeratorMemberForeground",
        ),
        17 => ("symbol-keyword", "symbolIcon.keywordForeground"),
        18 => ("symbol-text", "symbolIcon.textForeground"),
        19 => ("symbol-color", "symbolIcon.colorForeground"),
        20 => ("symbol-file", "symbolIcon.fileForeground"),
        21 => ("symbol-reference", "symbolIcon.referenceForeground"),
        23 => ("symbol-folder", "symbolIcon.folderForeground"),
        24 => (
            "symbol-type-parameter",
            "symbolIcon.typeParameterForeground",
        ),
        28 => ("symbol-snippet", "symbolIcon.snippetForeground"),
        _ => ("symbol-property", "symbolIcon.propertyForeground"),
    }
}

/// `labelEscapeNewLines` / `kSo`: a label on one line.
fn one_line(s: &str) -> String {
    s.replace(['\r', '\n'], "")
}

/// `Djr`: a label detail that does not start with punctuation gets a space before it.
fn parameters_label(s: &str) -> String {
    let punctuation = "()[]{}<>\"'`~!@#$%^&*+=,.:;?/\\|-";
    match s.chars().next() {
        None => String::new(),
        Some(c) if c.is_whitespace() || punctuation.contains(c) => s.to_string(),
        Some(_) => format!(" {s}"),
    }
}

/// Char ranges of `text` as byte ranges.
fn char_ranges(text: &str, ranges: &[Range<usize>]) -> Vec<Range<usize>> {
    let byte = |c: usize| text.char_indices().nth(c).map_or(text.len(), |(b, _)| b);
    ranges.iter().map(|r| byte(r.start)..byte(r.end)).collect()
}

fn highlighted(text: &str, ranges: &[Range<usize>], color: Hsla) -> StyledText {
    let highlights = ranges
        .iter()
        .filter(|r| r.start < r.end && r.end <= text.len())
        .map(|r| {
            (
                r.clone(),
                HighlightStyle {
                    color: Some(color),
                    font_weight: Some(FontWeight::BOLD),
                    ..HighlightStyle::default()
                },
            )
        })
        .collect::<Vec<_>>();
    StyledText::new(text.to_string()).with_highlights(highlights)
}

/// Bounded slice around `offset` within its line for word lookup (avoids copying multi-MB lines).
const WORD_WINDOW_BYTES: usize = 4096;

fn word_window(rope: &nv_text::Rope, offset: usize) -> (usize, std::borrow::Cow<'_, str>) {
    let line = rope.line_range(rope.byte_to_line(offset));
    let at = offset.clamp(line.start, line.end);
    let start = rope.clip(
        at.saturating_sub(WORD_WINDOW_BYTES).max(line.start),
        nv_text::Bias::Left,
    );
    let end = rope.clip(
        at.saturating_add(WORD_WINDOW_BYTES).min(line.end),
        nv_text::Bias::Right,
    );
    (start, rope.slice(start..end))
}

/// The start of the word the cursor is in or ends (`getWordUntilPosition`'s `startColumn`),
/// else the cursor.
fn word_start(editor: &Editor, offset: usize) -> usize {
    let rope = editor.rope();
    let (base, text) = word_window(&rope, offset);
    let col = offset.saturating_sub(base).min(text.len());
    nv_editor::word_definition::word_at(&text, col, editor.language().id)
        .map_or(offset, |w| base + w.start)
}

/// The word around the cursor (`getWordAtPosition`), as the default replace range.
fn word_range(editor: &Editor, offset: usize) -> Range<usize> {
    let rope = editor.rope();
    let (base, text) = word_window(&rope, offset);
    let col = offset.saturating_sub(base).min(text.len());
    nv_editor::word_definition::word_at(&text, col, editor.language().id)
        .map_or(offset..offset, |w| base + w.start..base + w.end)
}

/// The line's bytes after `offset`.
fn line_suffix(editor: &Editor, offset: usize) -> usize {
    let rope = editor.rope();
    rope.line_range(rope.byte_to_line(offset))
        .end
        .saturating_sub(offset)
}

/// `suggestionMakesTextEdit`: true, except that with `editor.acceptSuggestionOnEnter:
/// "smart"`, in an automatic session, an item that is a plain insertion with no additional
/// edits and is already the word before the cursor makes none (Enter then types a newline).
fn makes_text_edit(s: &Suggestion, editor: &Editor, smart_auto: bool) -> bool {
    if !smart_auto || s.is_snippet || s.item.additional_text_edits.is_some() {
        return true;
    }
    let head = editor.selections().primary().head;
    let rope = editor.rope();
    if s.insert.start > head || head > rope.len_bytes() || !rope.is_boundary(s.insert.start) {
        return true;
    }
    rope.slice(s.insert.start..head) != s.text.as_str()
}

fn leading_whitespace(editor: &Editor, offset: usize) -> String {
    let rope = editor.rope();
    let line = rope.line_range(rope.byte_to_line(offset));
    rope.chunks_in(line)
        .flat_map(str::chars)
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect()
}

/// What asked for completions (`CompletionTriggerKind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Trigger {
    Invoked,
    Character(char),
    /// Typing on in an incomplete list asks again.
    Incomplete,
}

/// Whether typing `c` asks a server for completions (`supportsByTriggerCharacter`): keyed by
/// the whole trigger, so only one-char triggers ever match the char typed.
fn server_starts(provider: &nv_lsp::lsp::CompletionOptions, c: char) -> bool {
    let all = provider.trigger_characters.iter().flatten();
    all.into_iter().any(|t| t.chars().eq([c]))
}

/// Hide the list and its details panel.
pub(crate) fn hide_widgets(v: &mut EditorView, cx: &mut Context<EditorView>) {
    v.set_content_widget(SUGGEST_WIDGET, None, cx);
    v.set_content_widget(SUGGEST_DETAILS_WIDGET, None, cx);
}

/// A request for suggestions and the widget showing them.
pub(crate) struct SuggestSession {
    pub doc: DocId,
    pub view: Entity<EditorView>,
    pub widget: Entity<SuggestWidget>,
    /// Where it was asked: the cursor, the word start before it, the line and its
    /// indentation (`LineContext`).
    pub cursor: usize,
    pub word_start: usize,
    pub line: usize,
    pub indentation: String,
    /// The line's text after the cursor, in bytes (VS Code's `LineSuffix`): what typing
    /// inserted after the cursor since (a closing bracket) is replaced on accept too.
    pub suffix: usize,
    pub auto: bool,
    pub epoch: u64,
    /// The options of a snippet choice (no server was asked).
    pub choice: bool,
    /// The details panel beside the list, and the list's box once placed.
    pub details: Entity<SuggestDetails>,
    pub list_rect: Option<ListRect>,
}

impl Workbench {
    /// Bytes sliced from the current line in the last snippet completion request (R3).
    pub fn last_snippet_window_bytes(&self) -> usize {
        self.last_snippet_window_bytes
    }
    /// A details panel styled for `view`'s editor (`.suggest-details`).
    fn suggest_details_entity(
        &self,
        view: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) -> Entity<SuggestDetails> {
        let editor_style = view.read(cx).zoomed_style(cx);
        let t = cx.theme();
        let style = crate::markdown_view::MarkdownStyle {
            ui_font: ".SystemUIFont".into(),
            code_font: editor_style.font_family.clone(),
            font_size: editor_style.font_size.as_f32(),
            line_height: editor_style.line_height.as_f32(),
            foreground: color(t, "editorSuggestWidget.foreground"),
            link: color(t, "textLink.foreground"),
            code_background: color(t, "textCodeBlock.background"),
            tokens: editor_style.tokens.clone(),
        };
        cx.new(|_| SuggestDetails::new(style))
    }

    /// `editor.action.triggerSuggest`.
    pub fn trigger_suggest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.active_document().map(|d| d.id) {
            self.suggest_request(id, false, Trigger::Invoked, window, cx);
        }
    }

    /// Ask the server (if any) and the snippet store for completions at the cursor.
    pub(crate) fn suggest_request(
        &mut self,
        id: DocId,
        auto: bool,
        trigger: Trigger,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The server must have the text typed so far (a trigger character is announced
        // before its change).
        self.lsp_changed(id, cx);
        let Some(doc) = self.doc(id).filter(|d| !d.loading) else {
            return;
        };
        let path = doc.path.clone();
        let view = doc.cursor_view().clone();
        let (cursor, rope, word, start, indentation, language, suffix, brackets) = {
            let editor = view.read(cx).editor();
            if editor.options.read_only {
                return;
            }
            let cursor = editor.selections().primary().head;
            (
                cursor,
                editor.rope().clone(),
                word_range(editor, cursor),
                word_start(editor, cursor),
                leading_whitespace(editor, cursor),
                editor.language().id,
                line_suffix(editor, cursor),
                editor.language().brackets,
            )
        };
        let settings = self.settings.for_language(language).editor.suggest.clone();
        let allow_snippets =
            settings.snippet_suggestions != SnippetSuggestions::None && settings.show_snippets;
        let snippet_order = match settings.snippet_suggestions {
            SnippetSuggestions::Top => SnippetOrder::Top,
            SnippetSuggestions::Bottom => SnippetOrder::Bottom,
            SnippetSuggestions::Inline | SnippetSuggestions::None => SnippetOrder::Inline,
        };
        let trigger_char = match trigger {
            Trigger::Character(c) => Some(c),
            Trigger::Incomplete | Trigger::Invoked => None,
        };
        let snippet_items = if allow_snippets {
            let snips = crate::snippets::snippets_for_language_and_path(
                cx,
                language,
                self.folder.as_deref(),
                path.as_deref(),
                false,
            );
            // R3 / I2: slice only the bounded window around `cursor` that `snippet_completions`
            // can read, never copying the whole line per request.
            const WORD_RADIUS: usize = 2048;
            let line_ix = rope.byte_to_line(cursor);
            let line_range = rope.line_range(line_ix);
            let cursor_in_line = cursor.clamp(line_range.start, line_range.end);
            let max_prefix_chars = snips
                .iter()
                .map(|s| s.prefix_low.chars().count())
                .max()
                .unwrap_or(0);
            let before_bytes = max_prefix_chars
                .saturating_mul(4)
                .saturating_add(WORD_RADIUS * 2);
            let after_bytes = (max_prefix_chars + 1).saturating_mul(4).max(WORD_RADIUS);
            let win_start = rope.clip(
                cursor_in_line
                    .saturating_sub(before_bytes)
                    .max(line_range.start),
                nv_text::Bias::Left,
            );
            let win_end = rope.clip(
                cursor_in_line
                    .saturating_add(after_bytes)
                    .min(line_range.end),
                nv_text::Bias::Right,
            );
            let win_text = rope.slice(win_start..win_end);
            self.last_snippet_window_bytes = win_text.len();
            let col = cursor_in_line - win_start;
            let completions =
                snippet_completions(&snips, &win_text, col, trigger_char, language, brackets);
            completions
                .iter()
                .map(|c| snippet_suggestion(c, win_start))
                .collect()
        } else {
            Vec::new()
        };

        let server_with_completion = path.as_ref().and_then(|p| {
            self.server_for(id)
                .filter(|s| {
                    let provider = s.capabilities.completion_provider.as_ref();
                    // `supportsByTriggerCharacter`: typed in, only who waits for it is asked.
                    provider.is_some_and(|p| trigger_char.is_none_or(|c| server_starts(p, c)))
                })
                .map(|s| (p.clone(), s))
        });
        let position = nv_lsp::to_position(&rope, cursor);
        let extensions = self.exthost_completions(id, position, trigger, cx);

        let options = FuzzyOptions {
            first_match_can_be_weak: !settings.match_on_word_start_only,
            ..FuzzyOptions::default()
        };

        // Nobody to ask: fill synchronously with snippets.
        if server_with_completion.is_none() && extensions.is_none() {
            if snippet_items.is_empty() && auto {
                return;
            }
            self.suggest_epoch += 1;
            let epoch = self.suggest_epoch;
            let widget = SuggestWidget::new(view.read(cx), cx.entity().downgrade(), cx);
            let session = SuggestSession {
                doc: id,
                widget: cx.new(|_| widget),
                view: view.clone(),
                cursor,
                word_start: start,
                line: rope.byte_to_line(cursor),
                indentation,
                suffix,
                auto,
                epoch,
                choice: false,
                details: self.suggest_details_entity(&view, cx),
                list_rect: None,
            };
            match self.suggest.take() {
                Some(old) if old.doc == id && old.widget.read(cx).state != WidgetState::Pending => {
                    self.suggest = Some(SuggestSession {
                        widget: old.widget,
                        ..session
                    });
                }
                old => {
                    if let Some(old) = old {
                        old.view.update(cx, hide_widgets);
                    }
                    self.suggest = Some(session);
                }
            }
            self.suggest_task = None;
            let mut model = CompletionModel::new(snippet_items, false, options);
            model.graceful = settings.filter_graceful;
            model.snippet_order = snippet_order;
            if let Some(s) = &self.suggest {
                let widget = s.widget.clone();
                widget.update(cx, |w, _| {
                    w.model = Some(model);
                    w.selected = 0;
                    w.top = 0;
                });
            }
            self.suggest_refilter(cx);
            self.suggest_resolve_selected(cx);
            return;
        }

        let (trigger_kind, trigger_character) = match trigger {
            Trigger::Character(c) => (
                CompletionTriggerKind::TRIGGER_CHARACTER,
                Some(c.to_string()),
            ),
            Trigger::Incomplete => (
                CompletionTriggerKind::TRIGGER_FOR_INCOMPLETE_COMPLETIONS,
                None,
            ),
            Trigger::Invoked => (CompletionTriggerKind::INVOKED, None),
        };
        let request = server_with_completion.map(|(path, server)| {
            server
                .server
                .request::<CompletionRequest>(CompletionParams {
                    text_document_position: TextDocumentPositionParams {
                        text_document: TextDocumentIdentifier {
                            uri: nv_lsp::path_to_uri(&path),
                        },
                        position,
                    },
                    work_done_progress_params: Default::default(),
                    partial_result_params: Default::default(),
                    context: Some(CompletionContext {
                        trigger_kind,
                        trigger_character,
                    }),
                })
        });
        self.suggest_epoch += 1;
        let epoch = self.suggest_epoch;
        let widget = SuggestWidget::new(view.read(cx), cx.entity().downgrade(), cx);
        let session = SuggestSession {
            doc: id,
            widget: cx.new(|_| widget),
            view: view.clone(),
            cursor,
            word_start: start,
            line: rope.byte_to_line(cursor),
            indentation,
            suffix,
            auto,
            epoch,
            choice: false,
            details: self.suggest_details_entity(&view, cx),
            list_rect: None,
        };
        // A session already showing keeps its widget until the reply replaces it.
        match self.suggest.take() {
            Some(old) if old.doc == id && old.widget.read(cx).state != WidgetState::Pending => {
                self.suggest = Some(SuggestSession {
                    widget: old.widget,
                    ..session
                });
            }
            old => {
                if let Some(old) = old {
                    old.view.update(cx, hide_widgets);
                }
                self.suggest = Some(session);
            }
        }
        if !auto {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(LOADING_DELAY).await;
                update_workbench(&this, cx, move |wb, _, cx| {
                    let Some(s) = wb.suggest.as_ref().filter(|s| s.epoch == epoch) else {
                        return;
                    };
                    let widget = s.widget.clone();
                    if widget.read(cx).state == WidgetState::Pending {
                        widget.update(cx, |w, _| w.state = WidgetState::Loading);
                        wb.suggest_layout(cx);
                    }
                })
                .await;
            })
            .detach();
        }
        // A new request replaces the one in flight, which the server is told to cancel.
        self.suggest_task = Some(cx.spawn_in(window, async move |this, cx| {
            let extensions = futures::future::OptionFuture::from(extensions);
            let request = futures::future::OptionFuture::from(request);
            let (reply, extensions) = futures::future::join(request, extensions).await;
            update_workbench(&this, cx, move |wb, _, cx| {
                let Some(s) = wb.suggest.as_ref().filter(|s| s.epoch == epoch) else {
                    return;
                };
                let response = match reply {
                    Some(Ok(value)) => value.and_then(parse_response),
                    None => None,
                    Some(Err(err)) => {
                        if !err.is_cancelled() {
                            tracing::warn!(%err, "completion failed");
                        }
                        None
                    }
                };
                let (mut items, mut incomplete) = match response {
                    Some(r) => Suggestion::from_response(r, &rope, cursor, word.clone()),
                    None => (Vec::new(), false),
                };
                let (more, more_later) = extensions.unwrap_or_default();
                let of = |i| Suggestion::from_lsp(i, &rope, cursor, word.clone());
                items.extend(more.into_iter().filter_map(of));
                incomplete |= more_later;
                // T17-02 (`createSuggestFilter`, 1.143.0 WB 3281590): `snippetSuggestions === "none"`
                // or `!showSnippets` adds kind 28 (Snippet) to `itemKind`, dropping server
                // Snippet-kind items too.
                if !allow_snippets {
                    items.retain(|s| s.item.kind != Some(CompletionItemKind::SNIPPET));
                }
                items.extend(snippet_items);
                let mut model = CompletionModel::new(items, incomplete, options);
                model.graceful = settings.filter_graceful;
                model.snippet_order = snippet_order;
                let widget = s.widget.clone();
                widget.update(cx, |w, _| {
                    w.model = Some(model);
                    w.selected = 0;
                    w.top = 0;
                });
                wb.suggest_refilter(cx);
                wb.suggest_resolve_selected(cx);
            })
            .await;
        }));
    }

    /// Filter for the cursor now and show what matches, the first (or preselected) item
    /// selected (`onDidSuggest`); close when an automatic session has nothing left.
    fn suggest_refilter(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &self.suggest else { return };
        let (widget, view, auto) = (s.widget.clone(), s.view.clone(), s.auto);
        let editor = view.read(cx).editor();
        let (rope, head) = (editor.rope().clone(), editor.selections().primary().head);
        let filtered = widget.update(cx, |w, _| {
            let model = w.model.as_mut()?;
            let count = model.filter(&rope, head).len();
            Some((count, model.selection()))
        });
        let Some((count, selection)) = filtered else {
            return;
        };
        if count == 0 && auto {
            self.suggest_cancel(cx);
            return;
        }
        widget.update(cx, |w, cx| {
            w.state = if count == 0 {
                WidgetState::Empty
            } else {
                WidgetState::Open
            };
            w.top = 0;
            w.visible = count.min(MAX_VISIBLE);
            w.select(selection);
            cx.notify();
        });
        self.suggest_layout(cx);
    }

    /// Size the widget and put it below the cursor's line, or above when there is more
    /// room there and not enough below (`SuggestWidget._layout`).
    fn suggest_layout(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &self.suggest else { return };
        let (widget, view) = (s.widget.clone(), s.view.clone());
        let head = view.read(cx).editor().selections().primary().head;
        // Before the editor's first frame there is no line to measure from.
        let b = view.read(cx).line_box(head);
        let (width, height, above) = widget.update(cx, |w, cx| {
            let rows = w.matches().len();
            let (width, wanted) = w.size(rows);
            let (below, above_room) = match b {
                Some(b) => ((b.editor_height - b.bottom).min(wanted), b.top.min(wanted)),
                None => (wanted, 0.0),
            };
            let above = wanted > below && above_room > below;
            let height = wanted.min(if above { above_room } else { below }).max(0.0);
            if w.state == WidgetState::Open {
                let inner = (height - 4.0 * BORDER).max(w.item_height);
                w.visible = ((inner / w.item_height).floor() as usize).clamp(1, rows.max(1));
                let selected = w.selected;
                w.select(selected);
            }
            cx.notify();
            (width, height, above)
        });
        if widget.read(cx).state == WidgetState::Pending {
            return;
        }
        widget.update(cx, |w, _| w.above = above);
        // Where the details panel goes beside it.
        let rect = b.map(|b| {
            let left = b.x.min(b.editor_width - width).max(0.0);
            ListRect {
                left,
                top: if above { b.top - height } else { b.bottom },
                width,
                height,
                editor_width: b.editor_width,
                editor_height: b.editor_height,
            }
        });
        if let Some(s) = &mut self.suggest {
            s.list_rect = rect;
        }
        view.update(cx, |v, cx| {
            v.set_content_widget(
                SUGGEST_WIDGET,
                Some(ContentWidget {
                    view: widget.into(),
                    offset: head,
                    placement: if above {
                        Placement::Above
                    } else {
                        Placement::Below
                    },
                    width,
                    height,
                    measure: false,
                }),
                cx,
            )
        });
        self.suggest_update_details(cx);
    }

    /// `hideSuggestWidget` and every other way the session ends.
    pub fn suggest_cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(ed) = self.keybindings_when_editing_view(cx)
            && ed.update(cx, |e, cx| e.when_hide_suggestions(cx))
        {
            return;
        }
        self.suggest_task = None;
        if let Some(s) = self.suggest.take() {
            s.view.update(cx, hide_widgets);
            cx.notify();
        }
    }

    /// Document `id` closed (its editor, and the widget in it, go with it).
    pub(crate) fn suggest_document_closed(&mut self, id: DocId) {
        if self.suggest.as_ref().is_some_and(|s| s.doc == id) {
            self.suggest = None;
            self.suggest_task = None;
            self.suggest_epoch += 1;
        }
    }

    /// The editor of document `id` changed (`SuggestModel._onCursorChange` and
    /// `_onNewContext`).
    pub(crate) fn suggest_changed(
        &mut self,
        id: DocId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = &self.suggest else { return };
        if s.doc != id {
            return;
        }
        if s.choice {
            return self.suggest_refilter(cx);
        }
        let editor = s.view.read(cx).editor();
        let head = editor.selections().primary().head;
        let rope = editor.rope();
        if rope.byte_to_line(head) != s.line || leading_whitespace(editor, head) != s.indentation {
            self.suggest_cancel(cx);
            return;
        }
        let start = word_start(editor, head);
        if head < s.cursor {
            // Back before where it was asked: ask again in a word, else close.
            let auto = s.auto;
            if start < head {
                self.suggest_request(id, auto, Trigger::Invoked, window, cx);
            } else {
                self.suggest_cancel(cx);
            }
            return;
        }
        if start > s.word_start && self.quick_suggest_allowed(id, head, cx) {
            // A new word started while suggestions showed.
            let auto = s.auto;
            self.suggest_request(id, auto, Trigger::Invoked, window, cx);
            return;
        }
        let incomplete = s
            .widget
            .read(cx)
            .model
            .as_ref()
            .is_some_and(|m| m.incomplete);
        if head > s.cursor && incomplete && start < head {
            let auto = s.auto;
            self.suggest_request(id, auto, Trigger::Incomplete, window, cx);
            return;
        }
        self.suggest_refilter(cx);
    }

    /// The cursor of document `id` moved or its text changed: a snippet choice tabstop
    /// lists its options (`SnippetController2._handleChoice`), and leaving it closes them.
    pub(crate) fn suggest_choice_changed(&mut self, id: DocId, cx: &mut Context<Self>) {
        let Some(view) = self.doc(id).map(|d| d.cursor_view().clone()) else {
            return;
        };
        let choice = view.read(cx).editor().snippet_choice();
        let showing = self
            .suggest
            .as_ref()
            .is_some_and(|s| s.doc == id && s.choice);
        let Some((options, range)) = choice else {
            self.choice_listed = None;
            if showing {
                self.suggest_cancel(cx);
            }
            return;
        };
        if self.choice_listed == Some((id, range.start)) {
            return;
        }
        self.choice_listed = Some((id, range.start));
        self.suggest_show_choice(id, &options, range, cx);
    }

    /// List the `options` of a choice over `range`, the placeholder (`ChoiceCompletionItem`s
    /// sorted as given).
    fn suggest_show_choice(
        &mut self,
        id: DocId,
        options: &[String],
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) {
        use nv_lsp::lsp::{CompletionItem, CompletionItemKind, CompletionTextEdit, TextEdit};
        let Some(view) = self.doc(id).map(|d| d.cursor_view().clone()) else {
            return;
        };
        let editor = view.read(cx).editor();
        let rope = editor.rope().clone();
        let head = editor.selections().primary().head;
        let current = rope.slice(range.clone()).to_string();
        // The bundle (`ChoiceCompletionItem`): when the placeholder holds one of the options,
        // each is filtered as `{placeholder}_{option}` (the `_` makes the option's first
        // letter a word start); otherwise by its label.
        let is_option = options.contains(&current);
        let lsp_range = nv_lsp::to_range(&rope, range.clone());
        let items: Vec<Suggestion> = options
            .iter()
            .enumerate()
            .filter_map(|(i, option)| {
                Suggestion::from_lsp(
                    CompletionItem {
                        label: option.clone(),
                        kind: Some(CompletionItemKind::VALUE),
                        sort_text: Some("a".repeat(i + 1)),
                        filter_text: is_option.then(|| format!("{current}_{option}")),
                        text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                            range: lsp_range,
                            new_text: option.clone(),
                        })),
                        ..Default::default()
                    },
                    &rope,
                    head,
                    range.clone(),
                )
            })
            .collect();
        if items.is_empty() {
            return;
        }
        let language = editor.language().id;
        let settings = self.settings.for_language(language).editor.suggest.clone();
        let fuzzy = FuzzyOptions {
            first_match_can_be_weak: !settings.match_on_word_start_only,
            ..FuzzyOptions::default()
        };
        let mut model = CompletionModel::new(items, false, fuzzy);
        model.graceful = settings.filter_graceful;
        let mut widget = SuggestWidget::new(view.read(cx), cx.entity().downgrade(), cx);
        widget.model = Some(model);
        let details = self.suggest_details_entity(&view, cx);
        let (line, indentation, suffix) = (
            rope.byte_to_line(head),
            leading_whitespace(view.read(cx).editor(), head),
            line_suffix(view.read(cx).editor(), head),
        );
        self.suggest_epoch += 1;
        if let Some(old) = self.suggest.take() {
            old.view.update(cx, hide_widgets);
        }
        self.suggest_task = None;
        self.suggest = Some(SuggestSession {
            doc: id,
            widget: cx.new(|_| widget),
            view,
            cursor: head,
            word_start: range.start,
            line,
            indentation,
            suffix,
            auto: true,
            epoch: self.suggest_epoch,
            choice: true,
            details,
            list_rect: None,
        });
        self.suggest_refilter(cx);
    }

    /// Text was typed in document `id`: a trigger character asks now, a word being typed
    /// asks after `editor.quickSuggestionsDelay`.
    pub(crate) fn suggest_typed(&mut self, id: DocId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.doc(id) else { return };
        let editor = doc.cursor_view().read(cx).editor();
        let settings = self
            .settings
            .for_language(editor.language().id)
            .editor
            .suggest
            .clone();
        let head = editor.selections().primary().head;
        let version = editor.version();
        let rope = editor.rope();
        let line_start = rope.line_to_byte(rope.byte_to_line(head));
        let typed = rope.slice(line_start..head).chars().next_back();
        let provider = self
            .server_for(id)
            .and_then(|s| s.capabilities.completion_provider.clone());
        if settings.accept_on_commit_character
            && let Some(c) = typed
            && self.suggest_commit_character(id, c, provider.as_ref(), window, cx)
        {
            return;
        }
        if settings.on_trigger_characters
            && let Some(c) = typed
            && (provider.as_ref().is_some_and(|p| server_starts(p, c))
                || self.exthost_suggests_at(id, c))
        {
            self.suggest_request(id, true, Trigger::Character(c), window, cx);
            return;
        }
        if self.suggest.is_some() || !self.quick_suggest_allowed(id, head, cx) {
            return;
        }
        let delay = Duration::from_millis(settings.quick_delay);
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            update_workbench(&this, cx, move |wb, window, cx| {
                let Some(doc) = wb.doc(id) else { return };
                let editor = doc.cursor_view().read(cx).editor();
                // Typing on (or moving) since starts its own wait.
                if editor.version() != version
                    || editor.selections().primary().head != head
                    || wb.suggest.is_some()
                {
                    return;
                }
                wb.suggest_request(id, true, Trigger::Invoked, window, cx);
            })
            .await;
        })
        .detach();
    }

    /// `LineContext.shouldAutoTrigger` and `editor.quickSuggestions`: a single cursor ending
    /// a word, in code (or a comment or string, as the setting allows).
    fn quick_suggest_allowed(&self, id: DocId, head: usize, cx: &mut Context<Self>) -> bool {
        let Some(doc) = self.doc(id) else {
            return false;
        };
        let view = doc.cursor_view().clone();
        let settings = {
            let editor = view.read(cx).editor();
            if editor.selections().len() != 1 || !editor.selections().primary().is_empty() {
                return false;
            }
            let suggest = self
                .settings
                .for_language(editor.language().id)
                .editor
                .suggest
                .clone();
            // T17-03 (`_doTriggerQuickSuggest`, WB 3270674): when true, active snippet mode
            // suppresses quick suggestions (explicit Ctrl+Space and trigger chars unaffected).
            if suggest.snippets_prevent_quick_suggestions && editor.in_snippet_mode() {
                return false;
            }
            let word = word_range(editor, head);
            if word.is_empty() || word.end != head {
                return false;
            }
            suggest
        };
        // The token type before the cursor (VS Code's `StandardTokenType`), from the
        // highlight captures.
        let token = view.update(cx, |v, cx| {
            v.update_editor(cx, |editor| {
                let line = editor.rope().line_range(editor.rope().byte_to_line(head));
                editor
                    .highlights(line.start..head)
                    .into_iter()
                    .rev()
                    .find(|(r, _)| r.start < head && head <= r.end)
                    .map(|(_, h)| h.name())
            })
        });
        match token {
            Some(n) if n.starts_with("comment") => settings.quick_comments,
            Some(n) if n.starts_with("string") => settings.quick_strings,
            _ => settings.quick_other,
        }
    }

    /// A click on row `ix` accepts it (`onDidSelect`).
    pub(crate) fn suggest_click(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.suggest_accept_at(ix, false, None, window, cx);
    }

    /// `selectNextSuggestion`, `selectPrevSuggestion`, `selectNextPageSuggestion` and
    /// `selectPrevPageSuggestion`.
    pub fn suggest_select(&mut self, delta: isize, page: bool, cx: &mut Context<Self>) {
        if let Some(ed) = self.keybindings_when_editing_view(cx)
            && ed.update(cx, |e, cx| e.when_select(delta, cx))
        {
            return;
        }
        if let Some(s) = &self.suggest {
            s.widget.update(cx, |w, cx| {
                w.move_selection(delta, page);
                cx.notify();
            });
            self.suggest_resolve_selected(cx);
            self.suggest_update_details(cx);
        }
    }

    /// The widget, while a session shows one.
    pub fn suggest_widget(&self) -> Option<Entity<SuggestWidget>> {
        self.suggest.as_ref().map(|s| s.widget.clone())
    }

    /// `suggestWidgetVisible` and the keys its bindings use, for `view` of document `id`
    /// (VS Code: `this._ctxSuggestWidgetVisible=Wr.Visible.bindTo(t)`, the editor's scoped
    /// context).
    pub(crate) fn write_suggest_context(
        &self,
        id: DocId,
        view: &Entity<EditorView>,
        keys: &mut ContextKeys,
        cx: &App,
    ) {
        let session = self.suggest.as_ref().filter(|s| s.view == *view);
        let widget = session.map(|s| s.widget.read(cx));
        let state = widget.map(|w| w.state);
        let visible = state.is_some_and(|s| s != WidgetState::Pending);
        let count = widget.map_or(0, |w| w.matches().len());
        let focused = visible && state == Some(WidgetState::Open) && count > 0;
        keys.set_bool("suggestWidgetVisible", visible);
        self.write_suggest_details_context(session.is_some(), keys, cx);
        keys.set_bool("suggestWidgetMultipleSuggestions", visible && count > 1);
        keys.set_bool("suggestWidgetHasFocusedSuggestion", focused);
        let accept_on_enter = self
            .doc(id)
            .map(|d| {
                self.settings
                    .for_language(d.cursor_view().read(cx).editor().language().id)
                    .editor
                    .suggest
                    .accept_on_enter
            })
            .unwrap_or(nv_settings::AcceptOnEnter::On);
        let makes_edit = session.is_some_and(|s| {
            let editor = s.view.read(cx).editor();
            let smart_auto = accept_on_enter == nv_settings::AcceptOnEnter::Smart && s.auto;
            s.widget
                .read(cx)
                .selected_suggestion()
                .is_some_and(|x| makes_text_edit(x, editor, smart_auto))
        });
        keys.set_bool("suggestionMakesTextEdit", focused && makes_edit);
        keys.set_bool(
            "acceptSuggestionOnEnter",
            accept_on_enter != nv_settings::AcceptOnEnter::Off,
        );
    }
}

pub(crate) fn register_suggest_commands(
    reg: &mut nv_command::Registry<crate::globals::AppHandler>,
) {
    type Run = fn(&mut Workbench, &mut Window, &mut Context<Workbench>);
    let commands: [(&'static str, &'static str, Run); 9] = [
        (
            "editor.action.triggerSuggest",
            "Trigger Suggest",
            |wb, window, cx| wb.trigger_suggest(window, cx),
        ),
        ("hideSuggestWidget", "Hide Suggest Widget", |wb, _, cx| {
            wb.suggest_cancel(cx)
        }),
        (
            "selectNextSuggestion",
            "Select Next Suggestion",
            |wb, _, cx| wb.suggest_select(1, false, cx),
        ),
        (
            "selectPrevSuggestion",
            "Select Previous Suggestion",
            |wb, _, cx| wb.suggest_select(-1, false, cx),
        ),
        (
            "acceptSelectedSuggestion",
            "Accept Selected Suggestion",
            |wb, window, cx| wb.suggest_accept(false, window, cx),
        ),
        (
            "acceptAlternativeSelectedSuggestion",
            "Accept Alternative Selected Suggestion",
            |wb, window, cx| wb.suggest_accept(true, window, cx),
        ),
        (
            "toggleSuggestionDetails",
            "Toggle Suggestion Details",
            |wb, _, cx| wb.suggest_toggle_details(cx),
        ),
        (
            "selectNextPageSuggestion",
            "Select Next Page Suggestion",
            |wb, _, cx| wb.suggest_select(1, true, cx),
        ),
        (
            "selectPrevPageSuggestion",
            "Select Previous Page Suggestion",
            |wb, _, cx| wb.suggest_select(-1, true, cx),
        ),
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

/// A snippet completion as a suggestion on the line starting at `line_start`.
fn snippet_suggestion(c: &SnippetCompletion, line_start: usize) -> Suggestion {
    let documentation = if c.documentation.is_empty() {
        None
    } else {
        Some(Documentation::MarkupContent(MarkupContent {
            kind: MarkupKind::Markdown,
            value: format!("```\n{}\n```", c.documentation),
        }))
    };
    let item = CompletionItem {
        label: c.label.clone(),
        label_details: Some(CompletionItemLabelDetails {
            detail: None,
            description: Some(c.name.clone()),
        }),
        kind: Some(CompletionItemKind::SNIPPET),
        detail: Some(c.detail.clone()),
        documentation,
        sort_text: Some(c.sort_text.clone()),
        insert_text: Some(c.body.clone()),
        insert_text_format: Some(InsertTextFormat::SNIPPET),
        ..Default::default()
    };
    Suggestion {
        item,
        insert: (line_start + c.insert.start)..(line_start + c.insert.end),
        replace: (line_start + c.replace.start)..(line_start + c.replace.end),
        text: c.body.clone(),
        is_snippet: true,
        resolved: true,
    }
}

#[cfg(test)]
mod tests {
    use nv_editor::{Editor, EditorOptions};
    use nv_text::Buffer;

    fn editor_in(src: &str, lang: &str) -> Editor {
        let language = nv_syntax::LanguageRegistry::builtin().by_id(lang).unwrap();
        Editor::new(Buffer::new(src), Some(language), EditorOptions::default())
    }

    #[test]
    fn completion_ranges_use_the_language_word_pattern() {
        // CSS `-` is part of a word in CSS's `wordPattern` (not in `wordSeparators`).
        let css = editor_in("margin-top: 1px;\n", "css");
        assert_eq!(super::word_range(&css, 2), 0..10);
        assert_eq!(super::word_start(&css, 9), 0);
        assert_eq!(super::word_start(&css, 10), 0);
        assert_eq!(super::word_start(&css, 2), 0);
        // Shared helper used by rename's fallback and hover's range fallback.
        assert_eq!(crate::definition::word_at(&css, 2), Some(0..10));

        // `$` is a word character in C and JS `wordPattern`s, a separator in `wordSeparators`.
        let js = editor_in("const foo$bar = 1;\n", "javascript");
        assert_eq!(super::word_range(&js, 8), 6..13);
        assert_eq!(super::word_start(&js, 8), 6);
        assert_eq!(
            super::word_range(&editor_in("foo$bar = 1;\n", "c"), 3),
            0..7
        );
    }
}
