//! The suggest widget's details panel (VS Code `suggestWidgetDetails.ts`): the focused
//! item's `detail` and documentation beside the list. `toggleSuggestionDetails` (ctrl+space
//! while the list shows) opens and closes it; the choice is remembered across sessions and
//! restarts (`expandSuggestionDocs`). It sits to the right of the list, to the left when
//! that does not fit, else below or above (`SuggestDetailsOverlay._placeAtAnchor`).
use crate::{
    globals::ThemeExt,
    markdown_view::MarkdownStyle,
    parameter_hints::Doc,
    suggest::{SuggestWidget, WidgetState},
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{Context, Render, SharedString, Window, div, prelude::*, px};
use nv_editor_view::{ContentWidget, Placement};
use nv_keymap::ContextKeys;

/// The details panel's content widget id.
pub(crate) const SUGGEST_DETAILS_WIDGET: &str = "suggest-details-widget";
/// `SuggestDetailsWidget._size`: 330 wide.
const WIDTH: f32 = 330.0;
/// `SuggestDetailsOverlay`: the panel's smallest width, the space kept from the editor's
/// sides and bottom, and the widget border.
const MIN_WIDTH: f32 = 220.0;
const HORIZONTAL_PADDING: f32 = 14.0;
const VERTICAL_PADDING: f32 = 22.0;
const BORDER: f32 = 1.0;
/// `cornerRadius.large`.
const RADIUS: f32 = 8.0;

/// The list's box in the editor, from where the panel is placed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ListRect {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub editor_width: f32,
    pub editor_height: f32,
}

/// What the panel's content was built from: the session, the item, whether its
/// documentation had arrived and the length of its detail.
type Built = (u64, usize, bool, usize);

pub struct SuggestDetails {
    detail: String,
    docs: Option<Doc>,
    /// Nothing worth a panel (`isEmpty`: no documentation, and no detail unless it differs
    /// from the label).
    empty: bool,
    built: Option<Built>,
    style: MarkdownStyle,
    width: f32,
    max_height: f32,
}

impl SuggestDetails {
    pub(crate) fn new(style: MarkdownStyle) -> Self {
        SuggestDetails {
            detail: String::new(),
            docs: None,
            empty: true,
            built: None,
            style,
            width: WIDTH,
            max_height: 0.0,
        }
    }

    /// The item's `detail` line.
    pub fn detail(&self) -> &str {
        &self.detail
    }

    /// The documentation as text.
    pub fn docs(&self) -> String {
        self.docs.as_ref().map(Doc::text).unwrap_or_default()
    }

    /// `isEmpty`: nothing to show for the item, so the panel is not either.
    pub fn is_empty(&self) -> bool {
        self.empty
    }
}

impl Render for SuggestDetails {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let s = &self.style;
        let docs = self.docs.as_ref().map(|doc| match doc {
            // `.docs{padding:4px 5px;white-space:pre-wrap}`
            Doc::Plain(text) => div().px(px(5.0)).py(px(4.0)).child(text.clone()),
            // `.markdown-docs>div{padding:4px 5px}`
            Doc::Markdown(nodes) => div()
                .px(px(5.0))
                .py(px(4.0))
                .child(crate::markdown_view::render(nodes, s, "suggest-doc")),
        });
        // `.header>.type{opacity:.7;margin:0 24px 0 0;padding:4px 0 4px 5px}`, 12px more
        // below it with documentation (`detail-and-doc`).
        let detail = (!self.detail.trim().is_empty()).then(|| {
            div()
                .debug_selector(|| "suggest-details-type".into())
                .opacity(0.7)
                .mr(px(24.0))
                .pl(px(5.0))
                .pt(px(4.0))
                .pb(px(if docs.is_some() { 12.0 } else { 4.0 }))
                .font_family(s.code_font.clone())
                .child(SharedString::from(self.detail.clone()))
        });
        div()
            .id("suggest-details-scroll")
            .debug_selector(|| "suggest-details".into())
            .w(px(self.width))
            .max_h(px(self.max_height))
            .overflow_y_scroll()
            .border(px(BORDER))
            .border_color(color(t, "editorSuggestWidget.border"))
            .rounded(px(RADIUS))
            .bg(color(t, "editorSuggestWidget.background"))
            .text_color(color(t, "editorSuggestWidget.foreground"))
            .font_family(s.ui_font.clone())
            .text_size(px(s.font_size))
            .line_height(px(s.line_height))
            .flex()
            .flex_col()
            .children(detail)
            .children(docs)
    }
}

/// Where the panel goes beside the list at `list` and how much room it has: `left`, `top`,
/// `width` and the tallest it may be. The first of right, left and below or above that
/// fits `WIDTH` wins; otherwise the roomiest.
pub(crate) fn place(list: ListRect, prefer_below: bool) -> (f32, f32, f32, f32) {
    let right_room = list.editor_width - (list.left + list.width + BORDER + HORIZONTAL_PADDING);
    let left_room = list.left - BORDER - HORIZONTAL_PADDING;
    let side_height =
        |top: f32| (list.editor_height - top - 2.0 * BORDER - VERTICAL_PADDING).max(0.0);
    let width_in = |room: f32| WIDTH.min(room.max(0.0)).max(MIN_WIDTH.min(room.max(0.0)));
    let below_room = list.editor_height - (list.top + list.height) - VERTICAL_PADDING;
    let above_room = list.top - VERTICAL_PADDING;
    let (vertical_room, vertical_top) = if prefer_below {
        (below_room, list.top + list.height - BORDER)
    } else {
        (above_room, VERTICAL_PADDING.max(list.top - above_room))
    };
    // (fit, left, top, width, max height)
    let right = (
        right_room - WIDTH,
        list.left + list.width - BORDER,
        list.top,
        width_in(right_room),
        side_height(list.top),
    );
    let left = (
        left_room - WIDTH,
        (list.left - width_in(left_room) - BORDER).max(HORIZONTAL_PADDING),
        list.top,
        width_in(left_room),
        side_height(list.top),
    );
    let vertical = (
        vertical_room - 2.0 * 16.0,
        list.left,
        vertical_top,
        (list.width - 2.0 * BORDER).max(0.0),
        vertical_room.max(0.0),
    );
    let mut options = [right, left, vertical];
    let best = options
        .iter()
        .find(|o| o.0 >= 0.0)
        .copied()
        .unwrap_or_else(|| {
            options.sort_by(|a, b| b.0.total_cmp(&a.0));
            options[0]
        });
    (best.1, best.2, best.3, best.4)
}

/// `mht`: documentation, or a detail that is not just the label.
fn has_content(item: &nv_lsp::lsp::CompletionItem) -> bool {
    use nv_lsp::lsp::Documentation;
    let docs = match &item.documentation {
        Some(Documentation::String(s)) => !s.trim().is_empty(),
        Some(Documentation::MarkupContent(m)) => !m.value.trim().is_empty(),
        None => false,
    };
    docs || item
        .detail
        .as_deref()
        .is_some_and(|d| !d.trim().is_empty() && d != item.label)
}

impl Workbench {
    /// How many times the panel's content was built. For tests.
    #[doc(hidden)]
    pub fn suggest_details_builds(&self) -> usize {
        self.suggest_details_builds
    }

    /// `expandSuggestionDocs`: whether the panel opens beside the list.
    pub fn suggest_details_visible(&self, cx: &gpui::App) -> bool {
        crate::folder::storage(cx).is_some_and(|s| s.expand_suggestion_docs)
    }

    /// `toggleSuggestionDetails`: open or close the panel, remembering the choice.
    pub fn suggest_toggle_details(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.suggest.as_ref().and_then(|s| {
            let w = s.widget.read(cx);
            w.selected()?;
            w.selected_suggestion().map(|s| s.item.clone())
        }) else {
            return;
        };
        // `mht`: it turns on only for an item with something to show.
        if !self.suggest_details_visible(cx) && !has_content(&item) {
            return;
        }
        let visible = !self.suggest_details_visible(cx);
        crate::folder::update_storage(cx, |s| s.expand_suggestion_docs = visible);
        self.suggest_update_details(cx);
        cx.notify();
    }

    /// The panel for the focused item, shown or hidden: after the list moved, another item
    /// was focused, or its documentation arrived.
    pub(crate) fn suggest_update_details(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &self.suggest else { return };
        let (widget, view, details, rect) = (
            s.widget.clone(),
            s.view.clone(),
            s.details.clone(),
            s.list_rect,
        );
        let hide = |view: &gpui::Entity<nv_editor_view::EditorView>, cx: &mut Context<Self>| {
            view.update(cx, |v, cx| {
                v.set_content_widget(SUGGEST_DETAILS_WIDGET, None, cx)
            });
        };
        let focused = {
            let w = widget.read(cx);
            (w.state() == WidgetState::Open)
                .then(|| {
                    let index = w.matches().get(w.selected()?)?.index;
                    Some((index, w.selected_suggestion()?.clone()))
                })
                .flatten()
        };
        let (Some((index, suggestion)), Some(rect), true) =
            (focused, rect, self.suggest_details_visible(cx))
        else {
            return hide(&view, cx);
        };
        let item = &suggestion.item;
        // The same item in the same state shows what was built for it already.
        let key: Built = (
            self.suggest.as_ref().map_or(0, |s| s.epoch),
            index,
            item.documentation.is_some(),
            item.detail.as_ref().map_or(0, String::len),
        );
        if details.read(cx).built != Some(key) {
            let docs = item
                .documentation
                .as_ref()
                .and_then(|d| Doc::new(d, &details.read(cx).style, self));
            let detail = crate::parameter_hints::capped(item.detail.as_deref().unwrap_or_default());
            let same_as_label = detail == item.label;
            self.suggest_details_builds += 1;
            details.update(cx, |d, cx| {
                d.empty = docs.is_none() && (detail.trim().is_empty() || same_as_label);
                d.detail = detail;
                d.docs = docs;
                d.built = Some(key);
                cx.notify();
            });
        }
        if details.read(cx).is_empty() {
            return hide(&view, cx);
        }
        let head = view.read(cx).editor().selections().primary().head;
        let prefer_below = widget.read(cx).placed_below();
        let (left, top, width, max_height) = place(rect, prefer_below);
        details.update(cx, |d, _| {
            d.width = width;
            d.max_height = max_height;
        });
        view.update(cx, |v, cx| {
            v.set_content_widget(
                SUGGEST_DETAILS_WIDGET,
                Some(ContentWidget {
                    view: details.into(),
                    offset: head,
                    placement: Placement::At { left, top },
                    width,
                    height: max_height,
                    measure: true,
                }),
                cx,
            )
        });
    }

    /// The panel while it shows beside the list.
    pub fn suggest_details_panel(&self, cx: &gpui::App) -> Option<gpui::Entity<SuggestDetails>> {
        let s = self.suggest.as_ref()?;
        s.view
            .read(cx)
            .content_widget(SUGGEST_DETAILS_WIDGET)
            .map(|_| s.details.clone())
    }

    /// `suggestWidgetDetailsVisible`.
    /// `here`: the suggest widget belongs to the focused editor.
    pub(crate) fn write_suggest_details_context(
        &self,
        here: bool,
        keys: &mut ContextKeys,
        cx: &gpui::App,
    ) {
        keys.set_bool(
            "suggestWidgetDetailsVisible",
            here && self.suggest_details_visible(cx),
        );
    }
}

/// The panel as the list's `SuggestWidget` is placed.
impl SuggestWidget {
    pub(crate) fn placed_below(&self) -> bool {
        !self.above
    }
}
