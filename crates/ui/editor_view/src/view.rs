use crate::{
    EditorElement, EditorStyle,
    cache::{LayoutKey, LineLayoutCache},
    plan::{self, Decorations, Metrics, RectKind},
    scrollbars::{ScrollbarVisibility, SliderState},
    zoom::{EditorZoom, WheelZoom, wheel_modifier, zoomed},
};
use gpui::{
    AnyWindowHandle, App, Bounds, ClipboardItem, Context, CursorStyle, EventEmitter, FocusHandle,
    Focusable, HoverListenerMode, KeyDownEvent, KeyUpEvent, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, Point, Render, ScrollWheelEvent, ShapedLine, Subscription, Window, div,
    point, prelude::*, px,
};
use nv_command::Args;
use nv_display::{DisplayLine, DisplayPoint};
use nv_editor::{ClickKind, ClipboardPayload, Editor};
use nv_keymap::ContextKeys;
use nv_text::{Affinity, Bias, SelRange, Selections};
use nv_widgets::busy::{self, Unavailable};
use std::{
    ops::Range,
    rc::Rc,
    time::{Duration, Instant},
};

/// VS Code's cursor blink interval.
pub const BLINK_INTERVAL: Duration = Duration::from_millis(500);
/// While a background syntax parse runs the view asks for its result this often (no
/// cross-thread wake-up is needed). A first guess the perf harness (7E) tunes.
pub const SYNTAX_POLL_INTERVAL: Duration = Duration::from_millis(30);
/// Drag autoscroll tick (VS Code steps on each animation frame).
const AUTOSCROLL_TICK: Duration = Duration::from_millis(16);
/// VS Code `editor.fastScrollSensitivity` (default 5): the wheel multiplier while alt is held.
const FAST_SCROLL_SENSITIVITY: f32 = 5.0;
/// VS Code `HORIZONTAL_EXTRA_PX` and `revealHorizontalRightPadding`: room kept left and
/// right of a revealed cursor.
const REVEAL_LEFT_PADDING: f32 = 30.0;
const REVEAL_RIGHT_PADDING: f32 = 15.0;

/// Context keys an editor owns; the shell clears them all when no editor has focus.
pub const CONTEXT_KEYS: [&str; 20] = [
    "editorTextFocus",
    "editorFocus",
    "textInputFocus",
    "editorHasSelection",
    "editorHasMultipleSelections",
    "editorLangId",
    "editorReadonly",
    "editorColumnSelection",
    "selectionAnchorSet",
    "foldingEnabled",
    "editorWordWrap",
    "canToggleWordWrap",
    "isWordWrapMinified",
    "isDominatedByLongLines",
    "findWidgetVisible",
    "findInputFocussed",
    "replaceInputFocussed",
    "messageVisible",
    "stickyScrollFocused",
    "stickyScrollVisible",
];

#[derive(Clone, Debug, PartialEq)]
pub enum EditorEvent {
    Focused,
    Blurred,
    /// A right click on the text (the cursor already moved there unless it was inside a
    /// selection): the host shows the editor's context menu at this window position.
    ContextMenu(gpui::Point<gpui::Pixels>),
    /// Text or selections changed (status bar, dirty dot, context keys). Scrolling alone
    /// only repaints.
    Changed,
    /// Focus moved between the text and the find widget's inputs: the context keys
    /// (`findInputFocussed`, ...) are out of date, nothing else.
    WidgetFocusMoved,
    /// With cmd held, the pointer is over this buffer offset (`None`: cmd went up or the
    /// pointer left the text).
    LinkHover(Option<usize>),
    /// A cmd+click at this offset.
    LinkClick(usize),
    /// Text was typed or a composition committed (not pasted or run by a command). It
    /// comes before that edit's [`EditorEvent::Changed`]; the text is already in, so the
    /// shell's suggest and signature help look at the character before the cursor.
    Typed,
    /// One text was pasted at one cursor and now occupies these buffer bytes (after the
    /// edit's [`EditorEvent::Changed`]); the shell's format on paste formats them.
    Pasted(Range<usize>),
    /// The pointer rests over this buffer offset with no button down (`None`: it left the
    /// text or a button went down), for the hover.
    MouseHover(Option<usize>),
    /// The buffer lines the viewport shows changed (scrolled, resized, or the text moved
    /// them); read them with [`EditorView::visible_lines`].
    Scrolled,
    /// The pointer moved onto or off an inline decoration that has a tooltip or a click action.
    InlineHover {
        tooltip: Option<gpui::SharedString>,
        position: Point<Pixels>,
        /// The buffer offset the item is attached to (0 when none).
        offset: usize,
        /// The item under the pointer: its owner and its place in what the owner set. Any item
        /// with a tooltip or a click action is reported, not only those with a tooltip.
        item: Option<(crate::DecorationOwner, usize)>,
    },
    /// `editor.action.toggleStickyScroll`: the host writes `editor.stickyScroll.enabled`.
    StickyScrollToggleRequested,
    /// A right click on the minimap or a scrollbar (shown or not): the host shows the
    /// scrollbar's context menu (Minimap, Render Characters, Vertical size, ...) at this
    /// window position. The cursor does not move.
    ScrollbarContextMenu(gpui::Point<gpui::Pixels>),
    /// A right click on the sticky scroll widget (`MenuId.StickyScrollContext`: Sticky Scroll
    /// and Breadcrumbs toggles) at this window position. The cursor does not move.
    StickyScrollContextMenu(gpui::Point<gpui::Pixels>),
    /// An editor with a large file (`editor.largeFileOptimizations`: over 20 MiB or 300 000
    /// lines) was attached to the view: the host warns once that the display features are
    /// off (VS Code's `largeFileOptimizationsWarner` runs on every model change).
    LargeFileNotice,
    /// `editor.action.replaceAll` was refused because the model is too large for heap
    /// operations (`isTooLargeForHeapOperation`): the host warns with nls 1150.
    ReplaceAllTooLarge,
    /// A background parse finished: the outline of the same text may be another one.
    SyntaxParsed,
    /// The number of rows the content takes changed (an edit, or a new wrapping width), as
    /// [`EditorView::content_rows`] tells: a host sizing the view to its content lays it
    /// out again (VS Code `onDidContentSizeChange` with `contentHeightChanged`).
    ContentHeightChanged,
}

/// What the rows of a frame depend on: a frame with the same key reuses the last one's rows
/// (text, highlights and shaped lines) instead of building them again. Style changes and a
/// new editor clear it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RowsKey {
    pub version: u64,
    pub rows: Range<u32>,
    pub tab_size: u32,
    pub marked: Option<Range<usize>>,
    pub diagnostics: u64,
    pub semantic: u64,
    pub painted: u64,
    pub link: Option<Range<usize>>,
    /// The hint part under the pointer that is underlined ([`EditorView::set_inline_active`]).
    pub inline_active: Option<(u64, bool)>,
    /// Inline decorations changed or moved.
    pub injections: u64,
    /// Folds changed the rows without a text change.
    pub display: u64,
    /// The matched brackets, when the theme colours their characters.
    pub bracket_match: Option<Rc<[nv_editor::BracketHighlight]>>,
    /// Find match generation and current match, when find text colours apply.
    pub find_text: Option<(u64, Option<Range<usize>>)>,
}

/// What a frame's minimap rows were gathered from (its rows follow the scroll, its columns
/// the width). Its position is not in it: runs are placed at paint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MinimapKey {
    pub version: u64,
    pub rows: Range<u32>,
    pub tab_size: u32,
    pub columns: u32,
    /// The minimap shows every n-th display row of `total` rows (`sampling`).
    pub sampled: bool,
    pub total: u32,
    /// Folds and wrapping move the display rows without an edit.
    pub display: u64,
}

/// The minimap rows a frame draws, from its first row down.
pub(crate) type MinimapFrame = std::rc::Rc<Vec<std::rc::Rc<[nv_display::ColumnRun]>>>;

/// What the last paint drew, for hit-testing and IME bounds.
pub(crate) struct LayoutSnapshot {
    pub bounds: Bounds<Pixels>,
    pub metrics: Metrics,
    pub text_x: f32,
    pub scroll_row: f32,
    pub scroll_x: f32,
    pub rows: Vec<(DisplayLine, ShapedLine)>,
    /// The bracket colours of `rows`.
    pub brackets: std::rc::Rc<[nv_editor::BracketMark]>,
    pub rows_key: Option<RowsKey>,
    pub plan: std::rc::Rc<crate::plan::RenderPlan>,
    /// The sticky widget's lines, shaped, for clicks.
    pub(crate) sticky_shaped: Option<Rc<crate::sticky::StickyShaped>>,
    pub minimap: (Option<MinimapKey>, MinimapFrame),
}

/// Where a drag left the text area (VS Code `outsidePosition`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edge {
    Above,
    Below,
    /// Over the gutter or left of the editor.
    Left,
    /// Over the vertical scrollbar or right of the editor.
    Right,
}

/// A drag held outside the text area (VS Code `TopBottomDragScrolling` and
/// `LeftRightDragScrolling`).
struct Autoscroll {
    edge: Edge,
    /// How far past the edge the pointer is.
    distance: f32,
    position: Point<Pixels>,
    last_tick: Instant,
}

/// One of the editor's scrollbars along its axis (VS Code `ScrollbarState`), in pixels.
#[derive(Clone, Copy, Debug)]
struct Bar {
    vertical: bool,
    /// Where the track starts, from the element's top (vertical) or left (horizontal).
    origin: f32,
    visible: f32,
    opposite: f32,
    scroll_size: f32,
    position: f32,
}

impl Bar {
    /// The slider's `(size, position)` on the track; `None` when the content fits.
    fn slider(&self) -> Option<(f32, f32)> {
        plan::slider(self.visible, self.opposite, self.scroll_size, self.position)
    }

    fn scroll_for_slider(&self, slider_position: f32) -> f32 {
        plan::scroll_for_slider(
            self.visible,
            self.opposite,
            self.scroll_size,
            slider_position,
        )
    }
}

/// What VS Code's `Scrollable.onScroll` compares: it fires (and reveals the scrollbars) when
/// the scroll position or any scroll dimension changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ScrollState {
    pub top: f32,
    pub left: f32,
    pub height: f32,
    pub scroll_height: f32,
    pub width: f32,
    pub scroll_width: f32,
}

/// A scrollbar slider being dragged (VS Code `_sliderPointerDown`): the scrollbar's state
/// when the drag started, and where the pointer and the slider were along the track.
struct SliderDrag {
    bar: Bar,
    pointer: f32,
    slider: f32,
}

pub struct EditorView {
    pub(crate) editor: Editor,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) style: Rc<EditorStyle>,
    pub(crate) marked: Option<Range<usize>>,
    /// Whole lines highlighted for a preview (`rangeHighlight`).
    pub(crate) range_highlight: Option<Range<usize>>,
    pub(crate) layout: Option<LayoutSnapshot>,
    /// How many frames built their rows (the others reused the last frame's).
    pub(crate) row_builds: usize,
    pub(crate) shaped_rows: usize,
    /// Frames that gathered the minimap's rows (tests check blink frames reuse them).
    pub(crate) minimap_builds: usize,
    /// What the last frame's `fit` layout leaves for the next one (see `StableFit`).
    pub(crate) minimap_stable: crate::minimap::StableFit,
    /// The minimap's rows, kept across scrolls.
    pub(crate) minimap_rows: crate::cache::MinimapRows,
    pub(crate) cache: LineLayoutCache<LayoutKey, ShapedLine>,
    pub(crate) digit_width: Option<Pixels>,
    /// The advance of a space, for the indent guides.
    pub(crate) space_width: Option<Pixels>,
    /// The advance of `n`, VS Code's `typicalHalfwidthCharacterWidth`.
    pub(crate) char_width: Option<Pixels>,
    /// The zoom level the shaped rows and widths were made at.
    pub(crate) zoom_applied: f64,
    /// The window zoom factor (`WindowZoom`) the rows were last shaped at.
    pub(crate) window_scale: f32,
    /// The window this view is drawn in: whose zoom it follows.
    window_id: gpui::WindowId,
    wheel_zoom: WheelZoom,
    zoom_clock: std::time::Instant,
    pub(crate) focused: bool,
    /// Focus is in the text or the find widget, as last reported by [`EditorEvent::Focused`]
    /// and [`EditorEvent::Blurred`].
    pub(crate) widget_focused: bool,
    pub(crate) cursor_visible: bool,
    /// Horizontal scroll offset of the text (whole pixels, like VS Code's scroll state).
    pub(crate) scroll_x: f32,
    /// VS Code `_maxLineWidth`: the widest line painted since the last full view.
    pub(crate) max_line_width: f32,
    /// The last frame wrapped at the viewport's edge (`on` or `bounded`): no horizontal scroll.
    pub(crate) viewport_wrapping: bool,
    /// The selections changed: scroll the primary into view horizontally at the next frame.
    pub(crate) reveal_x: bool,
    autoscroll: Option<Autoscroll>,
    slider_drag: Option<SliderDrag>,
    pub(crate) dnd: Option<crate::dnd::DndDrag>,
    /// When the scrollbars show and how opaque they are.
    scrollbars: ScrollbarVisibility,
    /// The last frame's scroll position and dimensions.
    scroll_state: Option<ScrollState>,
    /// The deadline the running hide timer waits for.
    hide_timer: Option<Instant>,
    /// The pointer over the editor (for the slider's hover colour).
    pub(crate) pointer: Option<Point<Pixels>>,
    autoscroll_epoch: usize,
    /// `editor.cursorBlinking` is not `solid`.
    blinking: bool,
    blink_epoch: usize,
    /// The window this view lives in, for its timers' updates ([`nv_widgets::busy`]).
    pub(crate) window: AnyWindowHandle,
    pub(crate) find_widget: crate::find_widget::FindWidget,
    /// The pointer is over the minimap (its slider shows).
    pub(crate) minimap_hover: bool,
    /// Dragging the minimap slider: where in the slider it was grabbed.
    pub(crate) minimap_drag: Option<f32>,
    /// `autohide: scroll`: the document scrolled less than [`MINIMAP_HIDE_DELAY`] ago (the
    /// minimap's `active` class).
    pub(crate) minimap_active: bool,
    /// When a scroll-shown minimap hides; every scroll moves it. One task waits for it.
    pub(crate) minimap_hide_deadline: std::time::Instant,
    pub(crate) minimap_hide_running: bool,
    pub(crate) minimap_hide_tasks_spawned: usize,
    pub(crate) decorations: Rc<Decorations>,
    /// The views shown in the editor's view zones.
    pub(crate) zone_views: Vec<(nv_editor::ZoneId, gpui::AnyView)>,
    /// The cmd+hover link ([`EditorView::set_link`]).
    pub(crate) link: Option<Range<usize>>,
    /// The offset reported by the last [`EditorEvent::LinkHover`].
    pub(crate) link_hover: Option<usize>,
    /// A cmd+press at this offset (a link click if the button comes up there).
    pub(crate) link_down: Option<usize>,
    pub(crate) message: Option<crate::message::OverlayMessage>,
    /// [`EditorView::set_content_widget`].
    pub(crate) content_widgets: Vec<crate::content_widget::Slot>,
    /// The offset reported by the last [`EditorEvent::MouseHover`].
    pub(crate) mouse_hover: Option<usize>,
    /// [`EditorView::set_highlights`].
    pub(crate) highlights: Rc<[Range<usize>]>,
    pub(crate) highlights_deep_copies: u64,
    pub(crate) style_deep_copies: u64,
    /// [`EditorView::set_word_highlights`].
    pub(crate) word_highlights: Rc<[(Range<usize>, crate::plan::WordHighlight)]>,
    pub(crate) words_epoch: u64,
    /// [`EditorView::set_inline_decorations`]: tooltips and click actions by injection id.
    pub(crate) inline_items: std::collections::HashMap<u64, crate::inline::InlineItem>,
    /// The item whose tooltip the last [`EditorEvent::InlineHover`] reported.
    pub(crate) inline_hover: Option<u64>,
    /// The item underlined, with whether the cmd key is held (the link colour).
    pub(crate) inline_active: Option<(u64, bool)>,
    /// The buffer lines the last layout showed (partly visible ones included).
    pub(crate) visible_lines: std::ops::Range<u32>,
    /// The display rows the last layout showed (partly visible ones included).
    pub(crate) visible_rows: std::ops::Range<u32>,
    /// The pointer is over the gutter: expanded folding controls show.
    pub(crate) fold_hover: bool,
    /// The fold control under the pointer, whose cell has a tooltip.
    pub(crate) fold_tooltip: Option<crate::fold::FoldTooltip>,
    /// The press a release may complete into a fold toggle.
    pub(crate) fold_press: Option<crate::fold::FoldPress>,
    /// Bumped by every change the 200ms schedulers wait out; a timer that finds its number
    /// stale does nothing.
    pub(crate) fold_reveal_epoch: u64,
    pub(crate) fold_refresh_epoch: u64,
    /// The pending fold reveal and fold refresh debounce tasks: replacing one drops
    /// (cancels) the old task, so a superseded wait never wakes.
    pub(crate) fold_reveal_task: Option<gpui::Task<()>>,
    pub(crate) fold_refresh_task: Option<gpui::Task<()>>,
    /// A task is polling the editor for a finished background parse.
    syntax_poll_active: bool,
    /// The paints the editor's semantic tokens' style numbers index.
    pub(crate) semantic_palette: Vec<crate::style::SemanticPaint>,
    /// [`EditorView::set_paints`].
    pub(crate) paints: Rc<[crate::style::Paint]>,
    /// The colour of each zone's arrow.
    pub(crate) zone_arrows: Vec<(nv_editor::ZoneId, gpui::Hsla)>,
    /// The code lens zones and what they show.
    pub(crate) lens: crate::lens::LensState,
    /// The sticky scroll widget's focus, pointer and delay state.
    pub(crate) sticky: crate::sticky::StickyViewState,
    /// Bumped by every change the 50 ms sticky refresh waits out.
    pub(crate) sticky_epoch: u64,
    pub(crate) sticky_task: Option<gpui::Task<()>>,
    /// The overview ruler's marks of the last frame, with what they were made for.
    /// The last frame's render-whitespace marks.
    pub(crate) whitespace_cache: Rc<crate::whitespace::WhitespaceCache>,
    /// The last frame's minimap tints and decorations.
    pub(crate) minimap_cache: Rc<crate::plan::MinimapCache>,
    /// The last frame's sticky scroll widget and its shaped lines.
    pub(crate) sticky_cache: crate::sticky::StickyCache,
    /// The last frame's planned row text and runs.
    pub(crate) row_text_cache: Rc<crate::plan::RowTextCache>,
    pub(crate) overview_cache: Option<(
        crate::overview::OverviewKey,
        Rc<[crate::overview::OverviewMark]>,
    )>,
    /// The matching-bracket and selection highlight lists and what they were made for.
    pub(crate) highlight: crate::highlights::HighlightFrame,
    /// [`EditorView::set_document_highlights_active`].
    pub(crate) document_highlights_active: bool,
    /// The display rows the last frame laid out (see [`EditorEvent::ContentHeightChanged`]).
    pub(crate) content_rows: Option<u32>,
    _subscriptions: Vec<Subscription>,
}

/// See [`EditorView::decoration_state`].
#[derive(Clone)]
pub struct DecorationState {
    palette: Vec<crate::style::SemanticPaint>,
    decorations: Rc<Decorations>,
    paints: Rc<[crate::style::Paint]>,
}

impl EventEmitter<EditorEvent> for EditorView {}

impl EditorView {
    pub fn new(
        editor: Editor,
        style: EditorStyle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let zoom_level = cx.default_global::<EditorZoom>().level();
        let subs = vec![
            // Every open editor follows the window's zoom.
            cx.observe_global::<EditorZoom>(|_, cx| cx.notify()),
            cx.observe_global::<crate::zoom::WindowZoom>(|_, cx| cx.notify()),
            cx.on_focus(&focus_handle, window, |this, window, cx| {
                this.focused = true;
                this.restart_blink(cx);
                this.track_widget_focus(window, cx);
                cx.notify();
            }),
            // gpui blurs on window deactivation too, so an inactive window paints unfocused.
            cx.on_blur(&focus_handle, window, |this, window, cx| {
                this.focused = false;
                // `onDidBlur` disposes the focus store (`_disposeFocusStickyScrollStore`).
                this.sticky.focused = None;
                this.cursor_visible = false;
                this.close_message(cx);
                this.track_widget_focus(window, cx);
                this.cancel_dnd(cx);
                cx.notify();
            }),
        ];
        let find_widget = crate::find_widget::FindWidget::new(&style.find, window, cx);
        let mut this = Self {
            editor,
            focus_handle,
            find_widget,
            minimap_hover: false,
            minimap_drag: None,
            minimap_active: false,
            minimap_hide_deadline: std::time::Instant::now(),
            minimap_hide_running: false,
            minimap_hide_tasks_spawned: 0,
            decorations: Rc::default(),
            zone_views: Vec::new(),
            zone_arrows: Vec::new(),
            lens: Default::default(),
            link: None,
            link_hover: None,
            link_down: None,
            message: None,
            content_widgets: Vec::new(),
            mouse_hover: None,
            inline_items: Default::default(),
            inline_hover: None,
            inline_active: None,
            visible_lines: 0..0,
            visible_rows: 0..0,
            fold_hover: false,
            fold_tooltip: None,
            fold_press: None,
            fold_reveal_epoch: 0,
            fold_refresh_epoch: 0,
            fold_reveal_task: None,
            fold_refresh_task: None,
            syntax_poll_active: false,
            sticky: Default::default(),
            sticky_epoch: 0,
            sticky_task: None,
            whitespace_cache: Rc::default(),
            sticky_cache: Default::default(),
            minimap_cache: Rc::default(),
            row_text_cache: Rc::default(),
            overview_cache: None,
            highlight: Default::default(),
            document_highlights_active: false,
            content_rows: None,
            highlights: Rc::from([]),
            highlights_deep_copies: 0,
            style_deep_copies: 0,
            word_highlights: Rc::from([]),
            words_epoch: 0,
            semantic_palette: Vec::new(),
            paints: Rc::from([]),
            style: Rc::new(style),
            marked: None,
            range_highlight: None,
            layout: None,
            cache: LineLayoutCache::new(),
            digit_width: None,
            space_width: None,
            char_width: None,
            zoom_applied: zoom_level,
            window_scale: cx
                .try_global::<crate::zoom::WindowZoom>()
                .map_or(1.0, |z| z.factor(window.window_handle().window_id())),
            window_id: window.window_handle().window_id(),
            wheel_zoom: WheelZoom::default(),
            zoom_clock: std::time::Instant::now(),
            focused: false,
            widget_focused: false,
            cursor_visible: true,
            scroll_x: 0.0,
            max_line_width: 0.0,
            viewport_wrapping: false,
            reveal_x: false,
            autoscroll: None,
            slider_drag: None,
            dnd: None,
            scrollbars: ScrollbarVisibility::default(),
            scroll_state: None,
            hide_timer: None,
            pointer: None,
            window: window.window_handle(),
            row_builds: 0,
            shaped_rows: 0,
            minimap_builds: 0,
            minimap_stable: Default::default(),
            minimap_rows: Default::default(),
            autoscroll_epoch: 0,
            blinking: true,
            blink_epoch: 0,
            _subscriptions: subs,
        };
        this.sync_folding_options();
        this.sync_display_options();
        this.start_syntax_poll(cx);
        if this.editor.is_large_file() {
            // Nobody has subscribed yet: say it once the creating update is over (a frame
            // later when that finds the app busy).
            let window = this.window;
            cx.spawn(async move |this, cx| {
                busy::update_when_free(window, &this, cx, |_, cx| {
                    cx.emit(EditorEvent::LargeFileNotice)
                })
                .await;
            })
            .detach();
        }
        this
    }

    /// The settings the editor itself consumes: `editor.indentSize` (a number of columns, or
    /// the tab size) and `editor.scrollBeyondLastLine`.
    fn sync_display_options(&mut self) {
        let d = &self.style.display;
        let indent_size = match d.indent_size {
            nv_settings::IndentSize::TabSize => None,
            nv_settings::IndentSize::Columns(n) => Some(n),
        };
        let beyond = d.scroll_beyond_last_line;
        self.editor
            .set_render_control_characters(d.render_control_characters);
        self.editor
            .set_word_wrap_setting(self.style.word_wrap != nv_settings::WordWrap::Off);
        if self.editor.options.indent_size != indent_size
            || self.editor.options.scroll_beyond_last_line != beyond
        {
            self.editor.options.indent_size = indent_size;
            self.editor.options.scroll_beyond_last_line = beyond;
            let row = self.editor.scroll_row();
            self.editor.set_scroll_row(row);
        }
    }

    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    pub fn style(&self) -> &EditorStyle {
        &self.style
    }

    /// The font size and line height in use: the style's, zoomed (a simple widget's are
    /// never zoomed).
    pub fn effective_font(&self, cx: &App) -> (Pixels, Pixels) {
        let level = cx.try_global::<EditorZoom>().map_or(0.0, EditorZoom::level);
        self.font_scaled(level, self.window_factor(cx))
    }

    /// The display rows the content takes now: the wrapped rows of the text, at least one
    /// (VS Code `getContentHeight` is this times the line height, plus the padding). O(1):
    /// the display map keeps the count. After the width changes it is right once the next
    /// frame has wrapped the text again, which [`EditorEvent::ContentHeightChanged`] tells.
    pub fn content_rows(&self) -> u32 {
        self.editor.display_row_count().max(1)
    }

    /// The primary cursor is at the first view position (view line 1, column 1) and at the
    /// last one (the last view line, after its last character): VS Code's
    /// `scmInputIsInFirstPosition` / `scmInputIsInLastPosition`, computed on every cursor
    /// change in view coordinates. A model position converts to view line 1 column 1 only
    /// from offset 0, and to the end of the last view line only from the end of the text,
    /// so both are O(1) offset checks (a caret at the start of a wrapped continuation row is
    /// not first).
    pub fn cursor_at_view_edges(&self) -> (bool, bool) {
        let head = self.editor.selections().primary().head;
        (head == 0, head >= self.editor.rope().len_bytes())
    }

    /// The style with the zoomed font size and line height: what popups sized to the editor's
    /// text (hover, suggest, rename, code actions) are built from.
    pub fn zoomed_style(&self, cx: &App) -> EditorStyle {
        let mut style = self.style.as_ref().clone();
        (style.font_size, style.line_height) = self.effective_font(cx);
        style
    }

    /// The zoomed font size and line height at `level`.
    pub(crate) fn font_at(&self, level: f64) -> (Pixels, Pixels) {
        self.font_scaled(level, self.window_scale)
    }

    /// The zoom factor (1.2^level) of this view's window now.
    pub(crate) fn window_factor(&self, cx: &App) -> f32 {
        cx.try_global::<crate::zoom::WindowZoom>()
            .map_or(1.0, |z| z.factor(self.window_id))
    }

    /// [`font_at`](Self::font_at) with the window zoom `scale` (1.2^level) on top.
    fn font_scaled(&self, level: f64, scale: f32) -> (Pixels, Pixels) {
        if self.style.simple.is_some() {
            return (self.style.font_size, self.style.line_height);
        }
        let (f, l) = zoomed(
            self.style.font_size.as_f32(),
            self.style.line_height.as_f32(),
            level,
        );
        if scale == 1.0 {
            return (px(f), px(l));
        }
        (px(f * scale), px(l * scale))
    }

    /// The window's zoom changed since the last paint: shaped rows and measured widths are
    /// at the old size.
    pub(crate) fn apply_zoom(&mut self, level: f64, scale: f32) {
        if self.zoom_applied == level && self.window_scale == scale {
            return;
        }
        self.zoom_applied = level;
        self.window_scale = scale;
        self.cache.clear();
        self.forget_rows();
        self.digit_width = None;
        self.space_width = None;
        self.char_width = None;
        self.max_line_width = 0.0;
    }

    /// A new font or theme: shaped rows and measured widths are stale (VS Code also resets
    /// its max line width when the font changes), and the find widget's inputs restyle.
    pub fn set_style(&mut self, style: EditorStyle, cx: &mut Context<Self>) {
        self.find_widget.set_style(&style.find, cx);
        self.style = Rc::new(style);
        // The marks hold the old style's colours.
        self.overview_cache = None;
        self.whitespace_cache.clear();
        self.row_text_cache.clear();
        self.sticky_cache.clear();
        self.minimap_cache.clear();
        if self.editor.folding_options() != self.folding_options() {
            self.sync_folding_options();
        }
        self.sync_display_options();
        self.cache.clear();
        self.forget_rows();
        self.digit_width = None;
        self.space_width = None;
        self.char_width = None;
        self.max_line_width = 0.0;
        cx.notify();
    }

    /// Show a server's latest diagnostics (squiggles, faded and struck-through text).
    pub fn set_diagnostics(
        &mut self,
        diagnostics: &[nv_editor::Diagnostic],
        cx: &mut Context<Self>,
    ) {
        self.editor.set_diagnostics(diagnostics);
        cx.notify();
    }

    /// A server's semantic tokens, whose style numbers index `palette`; edits move them.
    pub fn set_semantic_tokens(
        &mut self,
        tokens: Vec<nv_editor::SemanticToken>,
        palette: Vec<crate::style::SemanticPaint>,
        cx: &mut Context<Self>,
    ) {
        self.apply_semantic_palette(palette);
        self.editor.set_semantic_tokens(tokens);
        cx.notify();
    }

    /// Repaint shared semantic tokens with a new (or this view's) palette: the tokens
    /// themselves live on the document and are already visible to every split.
    pub fn set_semantic_palette(
        &mut self,
        palette: Vec<crate::style::SemanticPaint>,
        cx: &mut Context<Self>,
    ) {
        self.apply_semantic_palette(palette);
        cx.notify();
    }

    fn apply_semantic_palette(&mut self, palette: Vec<crate::style::SemanticPaint>) {
        if palette != self.semantic_palette {
            // A shaped row keyed by a style number would keep the number's old paint.
            self.semantic_palette = palette;
            self.sticky_cache.clear();
            self.minimap_cache.clear();
            self.cache.clear();
        }
    }

    /// What this view shows of its text beyond the editor's state: the paints its semantic
    /// tokens index and its gutter decorations. A new view of a document starts like the
    /// views the document's owners already decorated ([`EditorView::set_decoration_state`]).
    pub fn decoration_state(&self) -> DecorationState {
        DecorationState {
            palette: self.semantic_palette.clone(),
            decorations: self.decorations.clone(),
            paints: self.paints.clone(),
        }
    }

    pub fn set_decoration_state(&mut self, state: DecorationState, cx: &mut Context<Self>) {
        self.semantic_palette = state.palette;
        self.decorations = state.decorations;
        self.paints = state.paints;
        self.sticky_cache.clear();
        self.minimap_cache.clear();
        self.cache.clear();
        cx.notify();
    }

    /// Replace the painted ranges, which are all splits' ([`nv_editor::Painted`]).
    pub fn set_painted(&mut self, painted: Vec<nv_editor::Painted>, cx: &mut Context<Self>) {
        self.editor.set_painted(painted);
        cx.notify();
    }

    /// How painted ranges look, by their numbers ([`nv_editor::Painted::paint`]).
    pub fn set_paints(&mut self, paints: Rc<[crate::style::Paint]>, cx: &mut Context<Self>) {
        if *self.paints != *paints {
            self.paints = paints;
            self.cache.clear();
            self.sticky_cache.clear();
            self.forget_rows();
            cx.notify();
        }
    }

    pub fn paints(&self) -> &[crate::style::Paint] {
        &self.paints
    }

    pub fn semantic_palette(&self) -> &[crate::style::SemanticPaint] {
        &self.semantic_palette
    }

    /// Ranges to highlight (a peek preview's references); they are not moved by edits.
    pub fn set_highlights(&mut self, ranges: Vec<Range<usize>>, cx: &mut Context<Self>) {
        self.highlights = ranges.into();
        cx.notify();
    }

    /// Peek-highlight range lists deep-copied into frame state (tests count it).
    pub fn highlights_deep_copies(&self) -> u64 {
        self.highlights_deep_copies
    }

    /// Editor styles deep-cloned to lay out frames (tests count it).
    pub fn style_deep_copies(&self) -> u64 {
        self.style_deep_copies
    }

    /// The occurrences of the word at the cursor (VS Code's word highlighter); an edit
    /// does not move them, so the owner clears them on one.
    pub fn set_word_highlights(
        &mut self,
        highlights: Vec<(Range<usize>, crate::plan::WordHighlight)>,
        cx: &mut Context<Self>,
    ) {
        self.word_highlights = highlights.into();
        self.words_epoch += 1;
        cx.notify();
    }

    pub fn word_highlights(&self) -> &[(Range<usize>, crate::plan::WordHighlight)] {
        &self.word_highlights
    }

    /// Replace the whole editor (a file finished loading into its placeholder): the view's
    /// scroll, IME state and shaped lines start over. Both editors can be at the same buffer
    /// version, so a shaped row of the old one would otherwise be reused.
    pub fn set_editor(&mut self, editor: Editor, cx: &mut Context<Self>) {
        self.swap_editor(editor, cx);
    }

    /// Replaces the editor for a streamed head without announcing an edit or a large-file
    /// notice: the document is still loading (`Document::loading`).
    pub fn set_stream_head(&mut self, editor: Editor, cx: &mut Context<Self>) {
        self.editor = editor;
        self.overview_cache = None;
        self.whitespace_cache.clear();
        self.row_text_cache.clear();
        self.sticky_cache.clear();
        self.minimap_cache.clear();
        self.fold_press = None;
        self.dnd = None;
        self.sync_folding_options();
        self.sync_display_options();
        self.inline_items.clear();
        self.inline_hover = None;
        self.zone_views.clear();
        self.zone_arrows.clear();
        self.lens.clear();
        self.link = None;
        self.link_hover = None;
        self.message = None;
        self.cache.clear();
        self.forget_rows();
        self.highlight = Default::default();
        self.marked = None;
        self.autoscroll = None;
        self.start_syntax_poll(cx);
        cx.notify();
    }

    /// Gives the shared model the longer text of a file that is still loading and follows it,
    /// keeping scroll, selection and find state. Emits no `EditorEvent`: this is not a user
    /// edit of a loaded document.
    pub fn grow_stream(&mut self, grown: nv_text::Rope, cx: &mut Context<Self>) {
        if self.editor.grow_buffer_to(grown).is_ok() {
            self.catch_up(cx);
        }
    }

    /// [`Self::set_editor`], handing back the editor that was shown (with its text, undo
    /// stack and selections) so it can be shown again later: the SCM input keeps one per
    /// repository, as VS Code keeps one text model.
    pub fn swap_editor(&mut self, editor: Editor, cx: &mut Context<Self>) -> Editor {
        let old = std::mem::replace(&mut self.editor, editor);
        self.overview_cache = None;
        self.whitespace_cache.clear();
        self.row_text_cache.clear();
        self.sticky_cache.clear();
        self.minimap_cache.clear();
        self.fold_press = None;
        self.dnd = None;
        self.sync_folding_options();
        self.sync_display_options();
        // The zones, link and message were the old editor's.
        self.inline_items.clear();
        self.inline_hover = None;
        self.zone_views.clear();
        self.zone_arrows.clear();
        self.lens.clear();
        self.link = None;
        self.link_hover = None;
        self.message = None;
        self.cache.clear();
        self.forget_rows();
        self.highlight = Default::default();
        self.marked = None;
        self.scroll_x = 0.0;
        self.max_line_width = 0.0;
        self.reveal_x = false;
        self.autoscroll = None;
        self.start_syntax_poll(cx);
        cx.emit(EditorEvent::Changed);
        if self.editor.is_large_file() {
            cx.emit(EditorEvent::LargeFileNotice);
        }
        cx.notify();
        old
    }

    /// New text for the view, `map` taking an offset of the old text to the new one: the
    /// selections and the top line move with it (clipped to the new text), and the
    /// horizontal scroll and the widest line seen stay. VS Code updates a diff side's model
    /// with edits, which move its view state.
    pub fn replace_editor_keeping_view(
        &mut self,
        mut editor: Editor,
        map: impl Fn(usize) -> usize,
        cx: &mut Context<Self>,
    ) {
        // The top line is a text position: the replacement wraps and folds as this editor
        // does (a diff pane's text is wrapped and folded like any other) before it is placed.
        let mut top = self.editor.view_top();
        top.offset = map(top.offset);
        // The folds are lines of the old text: the ones the change left alone move with it.
        let mut carry = self.editor.display_carry();
        let lines = nv_editor::LineMap::between(&self.editor.rope(), &editor.rope());
        carry.map_folds(|l| lines.map(l));
        editor.apply_display_carry(&carry);
        editor.set_view_top(top);
        let selections = self.editor.selections();
        let ranges = selections
            .ranges()
            .iter()
            .map(|r| SelRange::new(map(r.anchor), map(r.head)))
            .collect();
        editor.set_selections(Selections::from_ranges(ranges, selections.primary_index()));
        // Alt+Z belongs to the document, whichever editor holds it.
        editor.set_word_wrap_override(self.editor.word_wrap_override());
        self.editor = editor;
        self.overview_cache = None;
        self.whitespace_cache.clear();
        self.row_text_cache.clear();
        self.sticky_cache.clear();
        self.minimap_cache.clear();
        self.cache.clear();
        self.forget_rows();
        self.highlight = Default::default();
        self.marked = None;
        self.autoscroll = None;
        // A big text parses in the background: poll for its tree, as `set_editor` does.
        self.start_syntax_poll(cx);
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    /// The buffer lines the last layout showed, partly visible ones included.
    pub fn visible_lines(&self) -> std::ops::Range<u32> {
        self.visible_lines.clone()
    }

    /// The buffer lines the last layout showed, split at collapsed regions (VS Code
    /// `getVisibleRanges` through `_toModelVisibleRanges`, WB 1753004): what a feature that
    /// works on the lines in view asks for. Empty before a layout.
    pub fn visible_ranges(&self) -> Vec<std::ops::Range<u32>> {
        self.buffer_ranges(self.visible_rows.clone())
    }

    /// [`Self::visible_ranges`] with a viewport's rows (at least 20) above and below, as
    /// `getVisibleRangesPlusViewportAboveBelow` (WB 1752589), which the inlay hints ask for:
    /// a page up or down finds its hints already there. The lines collapsed regions hide are
    /// split out. The padding starts from the partly visible rows; the bundle starts from the
    /// completely visible lines, one line less at each end.
    pub fn visible_ranges_plus_viewport(&self) -> Vec<std::ops::Range<u32>> {
        let rows = &self.visible_rows;
        if rows.is_empty() {
            return Vec::new();
        }
        let extra = self.editor.viewport_rows().max(20);
        let total = self.editor.display_row_count();
        self.buffer_ranges(
            rows.start.saturating_sub(extra)..rows.end.saturating_add(extra).min(total),
        )
    }

    /// The buffer lines of display rows `rows`, without the lines collapsed regions hide.
    fn buffer_ranges(&self, rows: std::ops::Range<u32>) -> Vec<std::ops::Range<u32>> {
        if rows.is_empty() {
            return Vec::new();
        }
        let map = self.editor.display_map();
        let rope = self.editor.rope();
        let (mut start, end) = (
            map.buffer_row_of(&rope, rows.start),
            map.buffer_row_of(&rope, rows.end - 1) + 1,
        );
        let mut out = Vec::new();
        for hidden in map.hidden() {
            if hidden.end <= start {
                continue;
            }
            if hidden.start >= end {
                break;
            }
            if start < hidden.start {
                out.push(start..hidden.start);
            }
            start = hidden.end;
        }
        if start < end {
            out.push(start..end);
        }
        out
    }

    /// Rows scrolled from the top (fractional while pixel-scrolling) and pixels from the left.
    pub fn scroll_position(&self) -> (f32, f32) {
        (self.editor.scroll_row(), self.scroll_x)
    }

    /// How far the text scrolls right, as of the last frame (0 before one).
    pub fn max_scroll_x(&self) -> f32 {
        self.layout
            .as_ref()
            .map_or(0.0, |l| self.max_scroll_x_in(&l.metrics))
    }

    /// [`Self::max_scroll_x`] for `m`: none while the text wraps at the viewport's edge.
    pub(crate) fn max_scroll_x_in(&self, m: &Metrics) -> f32 {
        if self.viewport_wrapping {
            return 0.0;
        }
        m.max_scroll_x(plan::line_count(&self.editor), self.max_line_width)
    }

    /// Scroll to `row` (clamped to the rows) and `x` (whole pixels up to
    /// [`Self::max_scroll_x`]); returns where it landed.
    pub fn set_scroll_position(
        &mut self,
        (row, x): (f32, f32),
        cx: &mut Context<Self>,
    ) -> (f32, f32) {
        self.editor.set_scroll_row(row);
        self.scroll_x = x.trunc().clamp(0.0, self.max_scroll_x());
        cx.notify();
        self.scroll_position()
    }

    /// Quick diff marks, or a diff pane's backgrounds and numbers.
    pub fn set_decorations(&mut self, decorations: Decorations, cx: &mut Context<Self>) {
        if *self.decorations != decorations {
            self.decorations = Rc::new(decorations);
            cx.notify();
        }
    }

    pub fn decorations(&self) -> &Decorations {
        &self.decorations
    }

    /// `editor.cursorBlinking`: `false` (`solid`) keeps the cursor on; every other mode
    /// blinks at [`BLINK_INTERVAL`] (VS Code's smooth/phase/expand animations are not drawn).
    pub fn set_cursor_blinking(&mut self, blinking: bool, cx: &mut Context<Self>) {
        if self.blinking != blinking {
            self.blinking = blinking;
            self.restart_blink(cx);
            cx.notify();
        }
    }

    pub fn is_focused(&self) -> bool {
        self.focused
    }

    /// [`Self::is_focused`] read from `window` now (false while the window is inactive).
    pub fn text_focused_in(&self, window: &Window, cx: &App) -> bool {
        self.focus_parts_in(window, cx).text
    }

    /// Emit [`EditorEvent::Focused`] / [`EditorEvent::Blurred`] when focus enters or leaves
    /// the editor widget: the text and its find widget together, like VS Code's
    /// `onDidFocusEditorWidget` / `onDidBlurEditorWidget`, so moving between them is not a
    /// focus change. Reads the window's focus as it is now, so the order in which the
    /// handles' own focus and blur listeners run does not matter.
    pub(crate) fn track_widget_focus(&mut self, window: &Window, cx: &mut Context<Self>) {
        let handles = [
            self.focus_handle.clone(),
            self.find_widget.find.focus_handle(cx),
            self.find_widget.replace.focus_handle(cx),
        ];
        let in_controls = self
            .find_widget
            .controls()
            .iter()
            .any(|(_, h)| h.is_focused(window));
        let now = window.is_window_active()
            && (in_controls || handles.iter().any(|h| h.is_focused(window)));
        if now != self.widget_focused {
            self.widget_focused = now;
            cx.emit(if now {
                EditorEvent::Focused
            } else {
                EditorEvent::Blurred
            });
        }
    }

    pub fn cursor_visible(&self) -> bool {
        self.cursor_visible
    }

    /// Highlight the whole lines of `range` (VS Code's `rangeHighlight` decoration, as the
    /// outline's symbol preview adds it), or clear the highlight.
    pub fn set_range_highlight(&mut self, range: Option<Range<usize>>, cx: &mut Context<Self>) {
        if self.range_highlight != range {
            self.range_highlight = range;
            cx.notify();
        }
    }

    pub fn range_highlight(&self) -> Option<Range<usize>> {
        self.range_highlight.clone()
    }

    /// Horizontal scroll offset of the text, pixels.
    pub fn scroll_x(&self) -> f32 {
        self.scroll_x
    }

    /// Scroll horizontally, clamped to what the widest painted line allows.
    pub fn set_scroll_x(&mut self, x: f32, cx: &mut Context<Self>) {
        let max = self.max_scroll_x();
        let x = x.trunc().clamp(0.0, max);
        if x != self.scroll_x {
            self.scroll_x = x;
            cx.notify();
        }
    }

    /// Where the editor was drawn in the last frame.
    pub fn last_bounds(&self) -> Option<Bounds<Pixels>> {
        self.layout.as_ref().map(|l| l.bounds)
    }

    /// The minimap's width in the last frame (0 without one).
    pub fn minimap_width(&self) -> f32 {
        self.layout
            .as_ref()
            .and_then(|l| l.plan.minimap)
            .map_or(0.0, |m| m.width)
    }

    /// What the last frame painted.
    pub fn last_plan(&self) -> Option<&crate::plan::RenderPlan> {
        self.layout.as_ref().map(|l| &*l.plan)
    }

    /// How many frames built their rows; frames that change nothing the rows depend on (a
    /// cursor blink, a repaint) reuse the last frame's.
    pub fn row_builds(&self) -> usize {
        self.row_builds
    }

    /// How many rows were shaped (a row found in the line cache is not).
    pub fn shaped_rows(&self) -> usize {
        self.shaped_rows
    }

    /// How many frames gathered the minimap's rows; like the rows, blink and unchanged
    /// frames reuse the last frame's.
    pub fn minimap_builds(&self) -> usize {
        self.minimap_builds
    }

    /// How many times the minimap's tints and decorations were built: not while it is hidden,
    /// and not for frames that change nothing they read.
    pub fn minimap_overlay_builds(&self) -> usize {
        self.minimap_cache.builds()
    }

    /// How many times the sticky scroll widget was built: frames that scroll to the same
    /// place over the same text reuse it, and its shaped lines.
    pub fn sticky_builds(&self) -> usize {
        self.sticky_cache.builds()
    }

    /// How many planned rows had their text and style runs derived: frames that reuse the
    /// rows reuse these too.
    pub fn row_text_builds(&self) -> usize {
        self.row_text_cache.builds()
    }

    /// How many times the render-whitespace marks were built: frames with the same rows,
    /// text, selections (in `selection` mode) and sizes reuse the last ones.
    pub fn whitespace_builds(&self) -> usize {
        self.whitespace_cache.builds()
    }

    /// How many minimap rows were built: a scroll step builds only the rows it brings in.
    pub fn minimap_rows_built(&self) -> usize {
        self.minimap_rows.built()
    }

    /// The minimap slider's colour while it shows: dragged, hovered, or always with
    /// `editor.minimap.showSlider: always` (VS Code's `slider-mouseover` fade otherwise).
    pub fn minimap_slider_color(&self) -> Option<gpui::Hsla> {
        let ms = self.style.minimap.as_ref()?;
        // `display: none` when the document cannot scroll (`sliderNeeded`).
        if !self
            .layout
            .as_ref()
            .and_then(|l| l.plan.minimap)
            .is_none_or(|mm| mm.slider_needed)
        {
            return None;
        }
        if self.minimap_drag.is_some() {
            Some(ms.slider_active)
        } else if self.minimap_hover && self.pointer_on_minimap_slider() {
            Some(ms.slider_hover)
        } else if self.minimap_hover || ms.show_slider_always {
            Some(ms.slider)
        } else {
            None
        }
    }

    /// The pointer is over the slider itself (`.minimap-slider:hover`), not just the minimap.
    fn pointer_on_minimap_slider(&self) -> bool {
        let (Some(l), Some(p)) = (self.layout.as_ref(), self.pointer) else {
            return false;
        };
        let Some(mm) = l.plan.minimap else {
            return false;
        };
        let x = (p.x - l.bounds.origin.x).as_f32() - mm.x;
        let y = (p.y - l.bounds.origin.y).as_f32();
        (0.0..mm.width).contains(&x)
            && (mm.slider_top..mm.slider_top + mm.slider_height).contains(&y)
    }

    /// The minimap is painted and takes the pointer (`editor.minimap.autohide`): always with
    /// `none`; with `mouseover` while the pointer is over it (or it is dragged); with `scroll`
    /// for [`MINIMAP_HIDE_DELAY`] after the document scrolled.
    pub fn minimap_visible(&self) -> bool {
        use nv_settings::MinimapAutohide::{Mouseover, None, Scroll};
        let Some(ms) = self.style.minimap.as_ref() else {
            return false;
        };
        match ms.autohide {
            None => true,
            Mouseover => self.minimap_hover || self.minimap_drag.is_some(),
            Scroll => self.minimap_active,
        }
    }

    /// The shadow left of a right-side minimap shows while the text can still scroll right
    /// under it (`scrollLeft + viewportWidth < scrollWidth`).
    pub fn minimap_shadow_visible(&self) -> bool {
        let Some(l) = &self.layout else { return false };
        l.plan.minimap.is_some()
            && self.minimap_visible()
            && !l.metrics.minimap_left
            && self.scroll_x < self.max_scroll_x()
    }

    /// The slider is being dragged.
    pub fn minimap_dragging(&self) -> bool {
        self.minimap_drag.is_some()
    }

    /// `Minimap.onScrollChanged` with `autohide: scroll`: the minimap shows (`active`) and a
    /// timer hides it [`MINIMAP_HIDE_DELAY`] after the last scroll, or once the pointer has
    /// left it (`_hideImmediatelyIfMouseIsOutside` reschedules itself while it is over).
    fn minimap_scrolled(&mut self, cx: &mut Context<Self>) {
        if self
            .style
            .minimap
            .as_ref()
            .is_none_or(|m| m.autohide != nv_settings::MinimapAutohide::Scroll)
        {
            return;
        }
        self.minimap_active = true;
        self.minimap_hide_deadline =
            cx.background_executor().now() + crate::style::MINIMAP_HIDE_DELAY;
        self.ensure_minimap_hide_task(cx);
        cx.notify();
    }

    /// Hide tasks spawned since the view was created (tests count them).
    pub fn minimap_hide_tasks_spawned(&self) -> usize {
        self.minimap_hide_tasks_spawned
    }

    /// One hide task per minimap activation: later scrolls only push its deadline out,
    /// and the task re-sleeps until that deadline.
    fn ensure_minimap_hide_task(&mut self, cx: &mut Context<Self>) {
        if self.minimap_hide_running {
            return;
        }
        self.minimap_hide_running = true;
        self.minimap_hide_tasks_spawned += 1;
        let window = self.window;
        cx.spawn(async move |this, cx| {
            loop {
                let delay = busy::update_when_free(window, &this, cx, |this, cx| {
                    let now = cx.background_executor().now();
                    if !this.minimap_active {
                        this.minimap_hide_running = false;
                        return None;
                    }
                    if now < this.minimap_hide_deadline {
                        return Some(this.minimap_hide_deadline - now);
                    }
                    if this.minimap_hover {
                        this.minimap_hide_deadline = now + crate::style::MINIMAP_HIDE_DELAY;
                        return Some(crate::style::MINIMAP_HIDE_DELAY);
                    }
                    // A busy app hides the minimap a frame later.
                    this.minimap_active = false;
                    this.minimap_hide_running = false;
                    cx.notify();
                    None
                })
                .await;
                let Some(delay) = delay.flatten() else { return };
                cx.background_executor().timer(delay).await;
            }
        })
        .detach();
    }

    /// The minimap chars the last frame drew, in element coordinates.
    pub fn minimap_runs(&self) -> Vec<crate::plan::MinimapRun> {
        let Some(l) = &self.layout else {
            return Vec::new();
        };
        let (Some(mm), Some(_)) = (l.plan.minimap, &l.minimap.0) else {
            return Vec::new();
        };
        (mm.start_row..)
            .zip(l.minimap.1.iter())
            .flat_map(|(row, runs)| runs.iter().map(move |r| mm.place(row, r)))
            .collect()
    }

    /// While the editor's background parse runs (a big text), ask for its result every
    /// [`SYNTAX_POLL_INTERVAL`] and repaint when the tree changed. One task at a time; it
    /// ends when parsing does, so an idle view has no timer.
    pub(crate) fn start_syntax_poll(&mut self, cx: &mut Context<Self>) {
        if self.syntax_poll_active || !self.editor.syntax_parsing() {
            return;
        }
        self.syntax_poll_active = true;
        let window = self.window;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(SYNTAX_POLL_INTERVAL).await;
                // A busy app (a reparse runs while typing, when the window may be activating
                // or animating) delays this tick by a frame.
                let more = busy::update_when_free(window, &this, cx, |this, cx| {
                    this.poll_syntax_now(cx);
                    let more = this.editor.syntax_parsing();
                    this.syntax_poll_active = more;
                    more
                })
                .await
                .unwrap_or(false);
                if !more {
                    break;
                }
            }
        })
        .detach();
    }

    /// Painting stamps the document's syntax state as visible (for the memory budget and the
    /// parse queue), and every view of it polls for a finished parse. Called by `render`:
    /// the view is in the frame, whatever document or pane it shows.
    fn stamp_syntax_painted(&mut self, slot: u8, cx: &mut Context<Self>) {
        if self.editor.mark_painted(slot) {
            // The tree was dropped while no view showed the document: parse it again.
            if self.editor.poll_syntax() {
                self.schedule_sticky_refresh(cx);
            }
            self.forget_rows();
            self.cache.clear();
        }
        self.start_syntax_poll(cx);
    }

    /// Takes in a finished background parse, as the poll timer does.
    #[doc(hidden)]
    pub fn poll_syntax_now(&mut self, cx: &mut Context<Self>) {
        if self.editor.poll_syntax() {
            // The shaped rows carry the old tree's highlights. So does the minimap, which
            // follows with the sticky lines, once the text rests.
            if let Some(l) = &mut self.layout {
                l.rows_key = None;
            }
            self.cache.clear();
            self.schedule_sticky_refresh(cx);
            cx.emit(EditorEvent::SyntaxParsed);
            cx.notify();
        }
        // The sticky lines and the breadcrumbs follow the outline; the colours do not change.
        if self.editor.poll_outline() {
            cx.emit(EditorEvent::SyntaxParsed);
            cx.notify();
        }
    }

    /// A task is polling for a finished background parse (tests).
    pub fn syntax_poll_active(&self) -> bool {
        self.syntax_poll_active
    }

    /// The next frame builds its rows again.
    fn forget_rows(&mut self) {
        if let Some(l) = &mut self.layout {
            l.rows_key = None;
        }
        self.forget_minimap_rows();
    }

    /// The next frame builds the minimap's rows again, in the current colours.
    pub(crate) fn forget_minimap_rows(&mut self) {
        if let Some(l) = &mut self.layout {
            l.minimap.0 = None;
        }
        self.minimap_rows.clear();
    }

    /// The next frames build the minimap's rows again, some in each.
    pub(crate) fn recolour_minimap_rows(&mut self) {
        if let Some(l) = &mut self.layout {
            l.minimap.0 = None;
        }
        self.minimap_rows.recolour();
    }

    pub fn marked_range(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    /// Mutate the editor; any text, selection or scroll change is announced, repaints, and
    /// holds the cursor solid (no blink while typing).
    pub fn update_editor<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Editor) -> R,
    ) -> R {
        let before = (
            self.editor.version(),
            self.editor.selections().clone(),
            self.editor.scroll_row(),
            self.editor.display_generation(),
        );
        let result = f(&mut self.editor);
        let after = (
            self.editor.version(),
            self.editor.selections().clone(),
            self.editor.scroll_row(),
            self.editor.display_generation(),
        );
        if before != after {
            if before.0 != after.0 {
                self.dnd = None;
                self.schedule_fold_refresh(cx);
                self.schedule_sticky_refresh(cx);
                self.start_syntax_poll(cx);
            }
            if before.1 != after.1 {
                self.schedule_fold_reveal(cx);
            }
            if before.0 != after.0 && self.marked.is_some() {
                self.marked = None;
            }
            if before.0 != after.0 || before.1 != after.1 {
                self.reveal_x = true;
                self.message = None;
                cx.emit(EditorEvent::Changed);
            }
            self.restart_blink(cx);
            cx.notify();
        }
        // `f` may have asked for the outline of a big text.
        self.start_syntax_poll(cx);
        result
    }

    /// Another view of the same file edited the shared text: follow it (selections, folds,
    /// decorations) and repaint. Announces nothing: the editing view already did.
    pub fn catch_up(&mut self, cx: &mut Context<Self>) {
        let selections = self.editor.selections().clone();
        if self.editor.catch_up() {
            self.dnd = None;
            // Offsets of an IME composition belong to the text it started in.
            self.marked = None;
            // The folding contribution of every editor of a model re-runs on its content
            // changes, whoever made them.
            self.schedule_fold_refresh(cx);
            self.schedule_sticky_refresh(cx);
            self.start_syntax_poll(cx);
            if *self.editor.selections() != selections {
                self.schedule_fold_reveal(cx);
            }
        }
        cx.notify();
    }

    /// Run an editor command by VS Code id. False when `id` is not an editor command.
    pub fn run_command(&mut self, id: &str, args: &Args, cx: &mut Context<Self>) -> bool {
        self.marked = None;
        // FindReplaceController.replaceAll: warn and do not replace (`!0` = handled).
        if id == "editor.action.replaceAll" && self.editor.is_too_large_for_heap_operation() {
            cx.emit(EditorEvent::ReplaceAllTooLarge);
            return true;
        }
        if id == "editor.action.toggleStickyScroll" {
            cx.emit(EditorEvent::StickyScrollToggleRequested);
            return true;
        }
        if let Some(done) = self.sticky_command(id, cx) {
            return done;
        }
        // While the sticky widget has the focus it takes no text edits (VS Code's text
        // focus is off then); its own five commands already ran above. Undo and redo are
        // `MultiCommand`s whose fallback focuses the active editor and runs on it.
        if self.sticky.focused.is_some() {
            if matches!(id, "undo" | "redo") {
                self.sticky.focused = None;
                cx.notify();
            } else if nv_editor::find_command(id).is_some_and(|cmd| {
                matches!(
                    cmd.kind,
                    nv_editor::CommandKind::Edit | nv_editor::CommandKind::History
                )
            }) {
                return true;
            }
        }
        // A simple widget has no find contribution: its keys do nothing there.
        if self.style.simple.is_some() && nv_editor::find::FIND_COMMANDS.contains(&id) {
            return true;
        }
        self.flush_find_search(cx);
        self.update_editor(cx, |ed| match ed.run(id, args) {
            Ok(found) => found,
            Err(err) => {
                tracing::warn!(command = id, %err, "editor command failed");
                true
            }
        })
    }

    /// Context keys for the shell's `when` clauses, with the focus from the flags the last
    /// frame set (for what runs without a window, such as the app menu's state). In the find
    /// widget's inputs the editor has focus (`editorFocus`) but its text does not
    /// (`editorTextFocus`).
    pub fn write_context(&self, ctx: &mut ContextKeys) {
        self.write_context_from(self.focus_parts(), ctx);
    }

    /// [`Self::write_context`] with the focus read from `window` now: right for a menu built
    /// in a mouse handler that has just focused this view, before the frame that tells the
    /// view (VS Code's mousedown focuses the editor before `contextmenu` fires).
    pub fn write_context_in(&self, window: &Window, cx: &App, ctx: &mut ContextKeys) {
        self.write_context_from(self.focus_parts_in(window, cx), ctx);
    }

    /// [`Self::write_context_in`] for the view a click has just focused, read from
    /// `window.focus` even while the window is not active yet: gpui takes the click that
    /// activates a window (`acceptsFirstMouse`) before it marks the window active, which
    /// happens in a task spawned after the AppKit event.
    pub fn write_context_after_click(&self, window: &Window, cx: &App, ctx: &mut ContextKeys) {
        self.write_context_from(self.window_focus_parts(window, cx), ctx);
    }

    fn write_context_from(&self, parts: crate::find_widget::FocusParts, ctx: &mut ContextKeys) {
        let focused = parts.text;
        // The focused widget is its own DOM tree: the text has no focus while it has.
        let editor_text_focus = focused && self.sticky.focused.is_none();
        ctx.set_bool("editorTextFocus", editor_text_focus);
        ctx.set_bool("editorFocus", parts.any());
        ctx.set_bool(
            "textInputFocus",
            editor_text_focus || parts.find || parts.replace,
        );
        ctx.set_bool("findWidgetVisible", self.editor.find_state().revealed);
        ctx.set_bool("findInputFocussed", parts.find);
        ctx.set_bool("replaceInputFocussed", parts.replace);
        let sels = self.editor.selections();
        ctx.set_bool(
            "editorHasSelection",
            focused && sels.ranges().iter().any(|r| !r.is_empty()),
        );
        ctx.set_bool("editorHasMultipleSelections", focused && sels.len() > 1);
        ctx.set("editorLangId", self.editor.language().id);
        ctx.set_bool("editorReadonly", self.editor.options.read_only);
        ctx.set_bool(
            "editorColumnSelection",
            self.editor.options.column_selection,
        );
        ctx.set_bool(
            "selectionAnchorSet",
            self.editor.selection_anchor().is_some(),
        );
        ctx.set_bool("foldingEnabled", self.editor.folding_enabled());
        ctx.set_bool("editorWordWrap", self.editor.wrap_spec().is_some());
        // Only a focused editor writes its keys, and every editor here can toggle its wrap.
        ctx.set_bool("canToggleWordWrap", true);
        // The minified-file heuristics are not ported.
        ctx.set_bool("isWordWrapMinified", false);
        ctx.set_bool("isDominatedByLongLines", false);
        ctx.set_bool("messageVisible", self.message.is_some());
        ctx.set_bool("stickyScrollFocused", self.sticky.focused.is_some());
        ctx.set_bool("stickyScrollVisible", self.sticky_visible());
        let snippet = self.editor.in_snippet_mode();
        ctx.set_bool("inSnippetMode", snippet);
        ctx.set_bool("inSnippetChoice", self.editor.snippet_choice().is_some());
        ctx.set_bool("hasNextTabstop", snippet);
        ctx.set_bool("hasPrevTabstop", self.editor.has_prev_tabstop());
    }

    // ---- clipboard ------------------------------------------------------------------------

    pub fn copy(&mut self, cx: &mut Context<Self>) {
        let payload = self.editor.copy();
        cx.write_to_clipboard(clipboard_item(&payload));
    }

    pub fn cut(&mut self, cx: &mut Context<Self>) {
        if self.sticky.focused.is_some() {
            return;
        }
        let payload = self.update_editor(cx, |ed| ed.cut());
        match payload {
            Ok(p) => cx.write_to_clipboard(clipboard_item(&p)),
            Err(err) => tracing::warn!(%err, "cut failed"),
        }
    }

    /// Nothing happens without text on the clipboard (an image only), like VS Code's paste
    /// handler.
    pub fn paste(&mut self, cx: &mut Context<Self>) {
        if self.sticky.focused.is_some() {
            return;
        }
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let Some(text) = item.text().filter(|t| !t.is_empty()) else {
            return;
        };
        let payload = item
            .metadata()
            .and_then(|m| serde_json::from_str::<ClipboardPayload>(m).ok());
        let result = self.update_editor(cx, |ed| match payload {
            // Our own copy, unchanged since: paste with its multi-cursor / whole-line shape.
            Some(p) if p.text == text => ed.paste(&p),
            _ => ed.paste_text(&text),
        });
        if let Err(err) = result {
            tracing::warn!(%err, "paste failed");
        }
        if let Some(range) = self.update_editor(cx, |ed| ed.take_pasted()) {
            cx.emit(EditorEvent::Pasted(range));
        }
    }

    // ---- blink ----------------------------------------------------------------------------

    fn restart_blink(&mut self, cx: &mut Context<Self>) {
        self.cursor_visible = true;
        self.blink_epoch += 1;
        if !self.blinking {
            return;
        }
        let (epoch, window) = (self.blink_epoch, self.window);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(BLINK_INTERVAL).await;
                // A blink that finds the app busy is skipped; the next one comes on time.
                let keep = busy::try_update(window, &this, cx, |this, cx| {
                    if this.blink_epoch != epoch || !this.focused {
                        return false;
                    }
                    this.cursor_visible = !this.cursor_visible;
                    cx.notify();
                    true
                });
                if matches!(keep, Ok(false) | Err(Unavailable::Gone)) {
                    break;
                }
            }
        })
        .detach();
    }

    // ---- geometry -------------------------------------------------------------------------

    /// Buffer offset under a window position (clamped into the text area), at the current
    /// scroll position (which a drag autoscroll moves between frames).
    pub(crate) fn offset_for_position(&self, position: Point<Pixels>) -> usize {
        self.hit_test(position).0
    }

    /// The offset under a window position and which row a boundary offset belongs to: a
    /// pointer past the last char of a row that continues is on that row (`Before`), anywhere
    /// else the offset belongs to the row below it.
    pub(crate) fn hit_test(&self, position: Point<Pixels>) -> (usize, Affinity) {
        let Some(l) = &self.layout else {
            return (self.editor.selections().primary().head, Affinity::After);
        };
        let local_y = (position.y - l.bounds.origin.y).as_f32();
        let row_f = self.editor.scroll_row() + local_y / l.metrics.line_height;
        let last = self.editor.display_row_count().saturating_sub(1);
        if row_f < 0.0 {
            return (0, Affinity::After);
        }
        if row_f >= self.editor.layout_row(last) + 1.0 {
            return (self.editor.rope().len_bytes(), Affinity::After);
        }
        let row = self.editor.row_at_layout(row_f);
        let x = (position.x - l.bounds.origin.x).as_f32() - l.text_x + self.scroll_x;
        match crate::element::find_shaped_row(&l.rows, row) {
            Some((line, shaped)) => {
                let ix = closest_text_index(line, shaped, gpui::px(x.max(0.0)));
                let affinity = if line.continues && ix >= line.text.len() {
                    Affinity::Before
                } else {
                    Affinity::After
                };
                (
                    line.buffer_start + line.buffer_col(ix, Bias::Left),
                    affinity,
                )
            }
            None => {
                let col = (x.max(0.0) / l.metrics.digit_width).round() as u32;
                (
                    self.editor
                        .offset_at(DisplayPoint::new(row, col), Bias::Left),
                    Affinity::After,
                )
            }
        }
    }

    // ---- scrollbars -----------------------------------------------------------------------

    /// When the scrollbars show (VS Code hides them unless the pointer is over the editor,
    /// a slider is dragged, or it scrolled in the last 500ms).
    pub fn scrollbars(&self) -> &ScrollbarVisibility {
        &self.scrollbars
    }

    /// The pointer over a window position: the arrow over a shown scrollbar (VS Code's
    /// scrollbar has no cursor of its own; an invisible one lets the pointer through to the
    /// text) and over the minimap (only the text has `monaco-mouse-cursor-text`), else the
    /// I-beam. During a text drag it is the drag's `mouseStyle` (arrow / copy / I-beam).
    pub fn cursor_style_at(&self, position: Point<Pixels>) -> CursorStyle {
        if let Some(dnd) = &self.dnd {
            return dnd.cursor;
        }
        if self.arrow_regions().any(|r| r.contains(&position)) {
            CursorStyle::Arrow
        } else {
            CursorStyle::IBeam
        }
    }

    /// Window bounds where the pointer is the arrow: the shown scrollbars and the minimap.
    pub(crate) fn arrow_regions(&self) -> impl Iterator<Item = Bounds<Pixels>> {
        let minimap = self.layout.as_ref().and_then(|l| {
            let mm = l.plan.minimap?;
            Some(Bounds::new(
                point(l.bounds.origin.x + px(mm.x), l.bounds.origin.y),
                gpui::size(px(mm.width), px(l.metrics.height)),
            ))
        });
        self.scrollbar_regions()
            .into_iter()
            .flatten()
            .chain(minimap)
    }

    /// Window bounds of the vertical and horizontal scrollbars that are shown.
    pub(crate) fn scrollbar_regions(&self) -> [Option<Bounds<Pixels>>; 2] {
        let Some(l) = &self.layout else {
            return [None, None];
        };
        let m = &l.metrics;
        let o = l.bounds.origin;
        let has = |kind| l.plan.rects.iter().any(|r| r.kind == kind);
        let vertical = (self.scrollbars.vertical().is_visible() && has(RectKind::ScrollbarThumb))
            .then(|| {
                Bounds::new(
                    point(o.x + px(m.width - plan::SCROLLBAR_WIDTH), o.y),
                    gpui::size(px(plan::SCROLLBAR_WIDTH), px(m.height)),
                )
            });
        let total = plan::line_count(&self.editor);
        let horizontal = (self.scrollbars.horizontal().is_visible()
            && has(RectKind::HorizontalScrollbarThumb))
        .then(|| {
            let h = plan::HORIZONTAL_SCROLLBAR_HEIGHT;
            let w = (m.content_width(total) - plan::SCROLLBAR_WIDTH).max(0.0);
            Bounds::new(
                point(o.x + px(l.text_x), o.y + px(m.height - h)),
                gpui::size(px(w), px(h)),
            )
        });
        [vertical, horizontal]
    }

    /// How each slider is painted: hovered while the pointer is on it, active while dragged.
    pub fn slider_states(&self) -> [SliderState; 2] {
        let over = |kind: RectKind| {
            let (Some(l), Some(p)) = (&self.layout, self.pointer) else {
                return false;
            };
            l.plan.rects.iter().any(|r| {
                r.kind == kind
                    && Bounds::new(
                        point(l.bounds.origin.x + px(r.x), l.bounds.origin.y + px(r.y)),
                        gpui::size(px(r.w), px(r.h)),
                    )
                    .contains(&p)
            })
        };
        let dragged = |vertical: bool| {
            self.slider_drag
                .as_ref()
                .is_some_and(|d| d.bar.vertical == vertical)
        };
        [
            SliderState::new(
                self.scrollbars.vertical().is_visible() && over(RectKind::ScrollbarThumb),
                dragged(true),
            ),
            SliderState::new(
                self.scrollbars.horizontal().is_visible()
                    && over(RectKind::HorizontalScrollbarThumb),
                dragged(false),
            ),
        ]
    }

    /// A frame laid out the scrollbars: `ScrollbarState.isNeeded` for each, and a scroll
    /// event when the position or a dimension changed since the last frame.
    pub(crate) fn update_scrollbars(
        &mut self,
        state: ScrollState,
        needed: (bool, bool),
        now: Instant,
        cx: &mut Context<Self>,
    ) {
        self.scrollbars.set_needed(needed.0, needed.1, now);
        if let Some(prev) = self.scroll_state
            && (prev.top != state.top || prev.scroll_height != state.scroll_height)
        {
            self.minimap_scrolled(cx);
        }
        if self.scroll_state != Some(state) {
            self.scroll_state = Some(state);
            self.scrollbars.scrolled(now);
        }
        self.sync_hide_timer(cx);
    }

    /// Keep one timer running for the scrollbars' pending hide (`cancelAndSet`).
    fn sync_hide_timer(&mut self, cx: &mut Context<Self>) {
        let deadline = self.scrollbars.hide_deadline();
        if deadline == self.hide_timer {
            return;
        }
        self.hide_timer = deadline;
        let Some(at) = deadline else { return };
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let wait = at.saturating_duration_since(cx.background_executor().now());
            cx.background_executor().timer(wait).await;
            // The hide must happen: a busy app delays it by a frame, no more.
            busy::update_when_free(window, &this, cx, |this, cx| {
                if this.hide_timer != Some(at) {
                    return;
                }
                this.hide_timer = None;
                let now = cx.background_executor().now().max(at);
                this.scrollbars.fire_hide_timer(now);
                this.sync_hide_timer(cx);
                cx.notify();
            })
            .await;
        })
        .detach();
    }

    fn on_hover(&mut self, hovered: &bool, _: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if *hovered {
            self.scrollbars.mouse_over(now);
        } else {
            self.scrollbars.mouse_leave(now);
            self.pointer = None;
            self.fold_pointer_moved(None);
            self.update_fold_tooltip(None);
            self.sticky_pointer_moved(None, false);
            self.minimap_hover = false;
            self.inline_mouse_leave(cx);
            self.report_mouse_hover(None, cx);
        }
        self.sync_hide_timer(cx);
        cx.notify();
    }

    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.dnd.is_some() && ev.pressed_button != Some(MouseButton::Left) {
            self.cancel_dnd(cx);
        }
        let before = self.slider_states();
        let on_slider = self.pointer_on_minimap_slider();
        self.pointer = Some(ev.position);
        if self.sticky_pointer_moved(Some(ev.position), ev.modifiers.shift) {
            cx.notify();
        }
        // The widget covers the text under it: no hover for that (no link either).
        let over_sticky = self.sticky_hit(ev.position).is_some();
        self.link_mouse_move(ev, cx);
        // The text of a hint has its own hover (its tooltip); the text under it has none.
        let over_hint = self.inline_at(ev.position).is_some();
        let hover = if ev.pressed_button.is_some() || over_sticky || over_hint {
            None
        } else {
            self.text_offset_at(ev.position)
        };
        self.report_mouse_hover(hover, cx);
        self.inline_mouse_move(ev.position, ev.pressed_button.is_some(), cx);
        if self.fold_pointer_moved(Some(ev.position)) {
            cx.notify();
        }
        if self.update_fold_tooltip(Some(ev.position)) {
            cx.notify();
        }
        if self.message.is_some() {
            let row = self
                .editor
                .display_point(self.offset_for_position(ev.position))
                .row;
            self.message_pointer_row(row, cx);
        }
        // The pointer over the minimap shows its slider.
        let minimap_hover = self.minimap_at(ev.position).is_some();
        if self.slider_states() != before
            || minimap_hover != self.minimap_hover
            || on_slider != self.pointer_on_minimap_slider()
        {
            self.minimap_hover = minimap_hover;
            cx.notify();
        }
    }

    /// The scrollbar under a window position, if it is shown (an invisible scrollbar, or one
    /// that is not needed, has `pointer-events:none` in VS Code, so the text gets the click),
    /// and the pointer's
    /// position along its track. The vertical bar is full height and owns the corner; the
    /// horizontal one spans the text area less the vertical bar (`getRectangleLargeSize`).
    fn scrollbar_at(&self, position: Point<Pixels>) -> Option<(Bar, f32)> {
        if self.style.simple.is_some() {
            return None;
        }
        let l = self.layout.as_ref()?;
        let m = &l.metrics;
        let x = (position.x - l.bounds.left()).as_f32();
        let y = (position.y - l.bounds.top()).as_f32();
        if !(0.0..m.width).contains(&x) || !(0.0..m.height).contains(&y) {
            return None;
        }
        let total = plan::line_count(&self.editor);
        if x >= m.width - plan::SCROLLBAR_WIDTH {
            // Every row plus a viewport below the last (scrollBeyondLastLine), as painted.
            let bar = Bar {
                vertical: true,
                origin: 0.0,
                visible: m.height,
                opposite: 0.0,
                scroll_size: plan::scroll_height(&self.editor, m, self.max_line_width),
                position: self.editor.scroll_row() * m.line_height,
            };
            let shown = self.scrollbars.vertical().is_visible();
            return bar.slider().filter(|_| shown).map(|_| (bar, y));
        }
        let bar = Bar {
            vertical: false,
            origin: l.text_x,
            visible: m.content_width(total),
            opposite: plan::SCROLLBAR_WIDTH,
            scroll_size: m.scroll_width(total, self.max_line_width),
            position: self.scroll_x,
        };
        let along = x - bar.origin;
        let on_track = y >= m.height - plan::HORIZONTAL_SCROLLBAR_HEIGHT
            && (0.0..bar.visible - bar.opposite).contains(&along);
        let shown = self.scrollbars.horizontal().is_visible();
        (on_track && shown && bar.slider().is_some()).then_some((bar, along))
    }

    /// VS Code `AbstractScrollbar._onPointerDown` with `editor.scrollbar.scrollByPage` false
    /// (its default): a press on the track first centres the slider on the pointer
    /// (`getDesiredScrollPositionFromOffset`); either way the slider then drags.
    fn start_slider_drag(&mut self, bar: Bar, pointer: f32, cx: &mut Context<Self>) {
        let Some((size, at)) = bar.slider() else {
            return;
        };
        let bar = if (at..=at + size).contains(&pointer) {
            bar
        } else {
            let position = self.scroll_to(bar, bar.scroll_for_slider(pointer - size / 2.0), cx);
            Bar { position, ..bar }
        };
        let slider = bar.slider().map_or(0.0, |(_, at)| at);
        self.slider_drag = Some(SliderDrag {
            bar,
            pointer,
            slider,
        });
        self.scrollbars.drag_start(cx.background_executor().now());
        self.sync_hide_timer(cx);
        cx.notify();
    }

    /// Scroll along `bar`'s axis to `position` (clamped); returns the position reached.
    fn scroll_to(&mut self, bar: Bar, position: f32, cx: &mut Context<Self>) -> f32 {
        if bar.vertical {
            let lh = self.layout.as_ref().map_or(1.0, |l| l.metrics.line_height);
            self.update_editor(cx, |ed| ed.set_scroll_row(position / lh));
            self.editor.scroll_row() * lh
        } else {
            self.set_scroll_x(position, cx);
            self.scroll_x
        }
    }

    /// VS Code `getDesiredScrollPositionFromDelta` over the state cloned at the press.
    fn drag_slider(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let (Some(drag), Some(l)) = (&self.slider_drag, &self.layout) else {
            return;
        };
        let along = if drag.bar.vertical {
            (position.y - l.bounds.top()).as_f32()
        } else {
            (position.x - l.bounds.left()).as_f32() - drag.bar.origin
        };
        let bar = drag.bar;
        let target = bar.scroll_for_slider(drag.slider + along - drag.pointer);
        self.scroll_to(bar, target, cx);
    }

    // ---- drag -----------------------------------------------------------------------------

    /// A left-button move anywhere in the window (the element listens at window level, so a
    /// drag keeps going outside the editor). Past the top or bottom edge, or over the gutter
    /// or the vertical scrollbar, autoscroll takes over the selection until the pointer comes
    /// back or the button is released. A text drag-and-drop moves its drop indicator instead.
    pub(crate) fn drag_to(
        &mut self,
        position: Point<Pixels>,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        if self.dnd.is_some() {
            self.dnd_drag_to(position, modifiers.alt, cx);
            return;
        }
        if self.slider_drag.is_some() {
            self.drag_slider(position, cx);
            return;
        }
        if let Some(grab) = self.minimap_drag {
            if let Some(l) = &self.layout {
                let y = (position.y - l.bounds.origin.y).as_f32();
                self.drag_minimap_to(y - grab, cx);
            }
            return;
        }
        if !self.editor.is_dragging() {
            return;
        }
        let Some(l) = &self.layout else { return };
        let (top, bottom) = (l.bounds.top(), l.bounds.bottom());
        // VS Code `_getPositionOutsideEditor`: above and below first; then left of the text
        // (`relativePos.x <= contentLeft`) and right of it (`x >= minimapLeft`, or
        // `width - verticalScrollbarWidth` without a minimap).
        let x = (position.x - l.bounds.left()).as_f32();
        let right = l
            .plan
            .minimap
            .map_or(l.metrics.width - plan::SCROLLBAR_WIDTH, |mm| mm.x);
        let outside = if position.y < top {
            Some((Edge::Above, (top - position.y).as_f32()))
        } else if position.y > bottom {
            Some((Edge::Below, (position.y - bottom).as_f32()))
        } else if x <= l.text_x {
            Some((Edge::Left, l.text_x - x))
        } else if x >= right {
            Some((Edge::Right, x - right))
        } else {
            None
        };
        match outside {
            Some((edge, distance)) => {
                let last_tick = match &self.autoscroll {
                    Some(a) => a.last_tick,
                    None => cx.background_executor().now(),
                };
                let start = self.autoscroll.is_none();
                self.autoscroll = Some(Autoscroll {
                    edge,
                    distance,
                    position,
                    last_tick,
                });
                if start {
                    self.start_autoscroll(cx);
                }
            }
            None => {
                self.autoscroll = None;
                let (offset, affinity) = self.hit_test(position);
                self.update_editor(cx, |ed| {
                    ed.mouse_drag(offset);
                    ed.set_primary_affinity(affinity_at(ed, offset, affinity));
                });
            }
        }
    }

    /// The left button went up anywhere in the window.
    pub(crate) fn end_drag(
        &mut self,
        position: Point<Pixels>,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        if let Some(dnd) = self.dnd.take() {
            self.finish_dnd(dnd, position, modifiers, cx);
        }
        if self.minimap_drag.take().is_some() {
            cx.notify();
        }
        self.autoscroll = None;
        if self.slider_drag.take().is_some() {
            self.scrollbars.drag_end(cx.background_executor().now());
            self.sync_hide_timer(cx);
            cx.notify();
        }
        if self.editor.is_dragging() {
            self.update_editor(cx, |ed| ed.mouse_up());
        }
        self.link_mouse_up(cx);
    }

    fn start_autoscroll(&mut self, cx: &mut Context<Self>) {
        self.autoscroll_epoch += 1;
        let (epoch, window) = (self.autoscroll_epoch, self.window);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(AUTOSCROLL_TICK).await;
                let now = cx.background_executor().now();
                // A tick that finds the app busy is skipped; the next one scrolls by the
                // time that passed.
                let keep = busy::try_update(window, &this, cx, |this, cx| {
                    this.autoscroll_epoch == epoch && this.autoscroll_tick(now, cx)
                });
                if matches!(keep, Ok(false) | Err(Unavailable::Gone)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// VS Code `DragScrollingOperation._execute`: scroll at a speed that grows with the
    /// distance past the edge, then drag the selection (without revealing it, `revealType`
    /// None). Vertically: to the first visible line's start (above) or to the pointer's x on
    /// the last visible line (below; the text end once it shows). Horizontally: to the start
    /// (left) or end (right) of the line under the pointer. False when the autoscroll is over.
    fn autoscroll_tick(&mut self, now: Instant, cx: &mut Context<Self>) -> bool {
        let Some(l) = &self.layout else { return false };
        let (bounds, m) = (l.bounds, l.metrics);
        let font_size = self.font_at(self.zoom_applied).0.as_f32();
        let Some(a) = self.autoscroll.as_mut() else {
            return false;
        };
        if !self.editor.is_dragging() || m.line_height <= 0.0 {
            self.autoscroll = None;
            return false;
        }
        let (edge, position) = (a.edge, a.position);
        let horizontal = matches!(edge, Edge::Left | Edge::Right);
        // Speeds are in lines (vertical) or VS Code `typicalFullwidthCharacterWidth`s: the
        // advance of `水`, 1em in the CJK fallback font.
        let unit = if horizontal { font_size } else { m.line_height };
        let viewport = if horizontal {
            m.content_width(plan::line_count(&self.editor))
        } else {
            m.height
        };
        let dt = now.saturating_duration_since(a.last_tick).as_secs_f32();
        a.last_tick = now;
        let delta = autoscroll_speed(viewport / unit, a.distance / unit) * dt * unit;
        if horizontal {
            // `deltaScrollNow(n, 0)` with `n = speed * dt * width * .5`.
            let dx = delta * 0.5;
            let dx = if edge == Edge::Left { -dx } else { dx };
            self.set_scroll_x(self.scroll_x + dx, cx);
            let y = (position.y - bounds.top()).as_f32();
            let row = self
                .editor
                .row_at_layout(self.editor.scroll_row() + y / m.line_height);
            let column = if edge == Edge::Left { 0 } else { u32::MAX };
            let offset = self
                .editor
                .offset_at(DisplayPoint::new(row, column), Bias::Left);
            self.drag_without_reveal(offset, cx);
            return true;
        }
        let rows = delta / m.line_height;
        let below = edge == Edge::Below;
        let x = position.x;
        self.update_editor(cx, |ed| {
            let row = ed.scroll_row() + if below { rows } else { -rows };
            ed.set_scroll_row(row);
        });
        let scroll = self.editor.scroll_row();
        let offset = if below {
            let total = plan::line_count(&self.editor);
            let long_lines = self.max_scroll_x_in(&m) > 0.0;
            let bar = if long_lines {
                plan::HORIZONTAL_SCROLLBAR_HEIGHT
            } else {
                0.0
            };
            let y = m.height - bar - 0.1;
            let last_visible = self.editor.row_at_layout(scroll + y / m.line_height);
            if last_visible + 1 >= total {
                self.editor.rope().len_bytes()
            } else {
                self.offset_for_position(point(x, bounds.top() + px(y)))
            }
        } else {
            self.editor.offset_at(
                DisplayPoint::new(self.editor.row_at_layout(scroll), 0),
                Bias::Left,
            )
        };
        self.drag_without_reveal(offset, cx);
        true
    }

    /// An autoscroll moves the selection with `revealType` None: the scroll it set stays.
    fn drag_without_reveal(&mut self, offset: usize, cx: &mut Context<Self>) {
        let reveal = self.reveal_x;
        self.update_editor(cx, |ed| ed.mouse_drag(offset));
        self.reveal_x = reveal;
    }

    // ---- input events ---------------------------------------------------------------------

    /// Enter never reaches the input handler on macOS (`insertNewline:` is dropped when not
    /// composing) and has no editor binding, so the view types the line break itself.
    fn on_key_down(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        if self.focused
            && self.sticky.focused.is_none()
            && ev.keystroke.key == "enter"
            && !(m.control || m.alt || m.platform || m.function)
            && self.marked.is_none()
        {
            self.run_command("type", &Args(serde_json::json!({ "text": "\n" })), cx);
            cx.stop_propagation();
        }
    }

    /// The minimap under a window position, and the position relative to its top-left.
    pub(crate) fn minimap_at(
        &self,
        position: Point<Pixels>,
    ) -> Option<(crate::plan::MinimapLayout, f32, f32)> {
        let l = self.layout.as_ref()?;
        let mm = l.plan.minimap?;
        // A hidden `scroll` minimap has `pointer-events: none`; a `mouseover` one keeps them.
        if self.style.minimap.as_ref().is_some_and(|m| {
            m.autohide == nv_settings::MinimapAutohide::Scroll && !self.minimap_active
        }) {
            return None;
        }
        let x = (position.x - l.bounds.origin.x).as_f32() - mm.x;
        let y = (position.y - l.bounds.origin.y).as_f32();
        (x >= 0.0 && x < mm.width && y >= 0.0 && y < l.metrics.height).then_some((mm, x, y))
    }

    /// Scroll so the minimap slider's top is at minimap `top`.
    fn drag_minimap_to(&mut self, top: f32, cx: &mut Context<Self>) {
        let Some(l) = &self.layout else { return };
        let Some(mm) = l.plan.minimap else { return };
        let row = mm.scroll_for_slider_top(&l.metrics, top);
        self.update_editor(cx, |ed| ed.set_scroll_row(ed.layout_scroll(row)));
    }

    /// A press on the minimap: on the slider it starts a drag; elsewhere it centres that
    /// line (VS Code reveals it in the centre) and drags from there.
    fn minimap_mouse_down(
        &mut self,
        mm: crate::plan::MinimapLayout,
        y: f32,
        cx: &mut Context<Self>,
    ) {
        if y >= mm.slider_top && y < mm.slider_top + mm.slider_height {
            self.minimap_drag = Some(y - mm.slider_top);
            cx.notify();
            return;
        }
        // `fill` and `fit` minimaps do not reveal a line: the slider's centre goes under the
        // pointer and follows it (`_startSliderDragging(e, sliderCentreY, layout)`).
        let proportional = self
            .style
            .minimap
            .as_ref()
            .is_none_or(|m| m.size == nv_settings::MinimapSize::Proportional);
        if !proportional {
            self.minimap_drag = Some(mm.slider_height / 2.0);
            self.drag_minimap_to(y - mm.slider_height / 2.0, cx);
            cx.notify();
            return;
        }
        let Some(l) = &self.layout else { return };
        let viewport = l.metrics.height / l.metrics.line_height;
        let row = mm.row_at(y);
        // The row is a display row, the viewport counts layout rows: convert first.
        self.update_editor(cx, |ed| {
            ed.set_scroll_row((ed.layout_scroll(row) - viewport / 2.0).floor())
        });
        self.minimap_drag = Some(mm.slider_height / 2.0);
        cx.notify();
    }

    /// A window position over the minimap (whatever `autohide` says), the vertical scrollbar's
    /// column or the horizontal scrollbar's band, shown or not: VS Code's mouse target type
    /// 11, any child of the scrollable element.
    pub(crate) fn scrollbar_context_at(&self, position: Point<Pixels>) -> bool {
        let Some(l) = self.layout.as_ref() else {
            return false;
        };
        let m = &l.metrics;
        let x = (position.x - l.bounds.left()).as_f32();
        let y = (position.y - l.bounds.top()).as_f32();
        if !(0.0..m.width).contains(&x) || !(0.0..m.height).contains(&y) {
            return false;
        }
        if let Some(mm) = l.plan.minimap
            && x >= mm.x
            && x < mm.x + mm.width
        {
            return true;
        }
        let total = plan::line_count(&self.editor);
        x >= m.width - plan::SCROLLBAR_WIDTH
            || (y >= m.height - plan::HORIZONTAL_SCROLLBAR_HEIGHT
                && x >= l.text_x
                && x < l.text_x + m.content_width(total))
    }

    /// VS Code `ContextMenuController._onContextMenu`: focus the editor, put the cursor at the
    /// click unless a selection already contains it, and ask for the menu. The scrollbars and
    /// the minimap ask for their own ([`EditorEvent::ScrollbarContextMenu`]).
    fn on_right_mouse_down(
        &mut self,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.scrollbar_context_at(ev.position) {
            cx.emit(EditorEvent::ScrollbarContextMenu(ev.position));
            return;
        }
        window.focus(&self.focus_handle, cx);
        // The widget over the text has its own menu (`MenuId.StickyScrollContext`); the text
        // under it is not touched.
        if self.sticky_hit(ev.position).is_some() {
            cx.emit(EditorEvent::StickyScrollContextMenu(ev.position));
            return;
        }
        self.sticky.focused = None;
        self.marked = None;
        let offset = self.offset_for_position(ev.position);
        let inside = self
            .editor()
            .selections()
            .ranges()
            .iter()
            .any(|r| r.start() <= offset && offset <= r.end());
        if !inside {
            self.update_editor(cx, |ed| {
                ed.set_selections(nv_text::Selections::single(nv_text::SelRange::new(
                    offset, offset,
                )))
            });
        }
        cx.emit(EditorEvent::ContextMenu(ev.position));
    }

    /// The pointer over the minimap shows its slider.
    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((mm, _, y)) = self.minimap_at(ev.position) {
            self.minimap_mouse_down(mm, y, cx);
            return;
        }
        window.focus(&self.focus_handle, cx);
        // The widget over the text takes its own presses.
        if self.sticky_mouse_down(ev.position, ev.modifiers, cx) {
            return;
        }
        // A press anywhere else in the editor takes the focus from the widget.
        self.sticky.focused = None;
        // The scrollbars scroll; they never move the cursor or start a text drag.
        if let Some((bar, pointer)) = self.scrollbar_at(ev.position) {
            self.autoscroll = None;
            self.start_slider_drag(bar, pointer, cx);
            return;
        }
        // A hint with an action takes the press: the cursor stays where it is.
        let click = crate::inline::InlineClick {
            modifiers: ev.modifiers,
            click_count: ev.click_count,
        };
        if self.inline_click(ev.position, click, window, cx) {
            return;
        }
        // So does a folding control.
        if self.fold_mouse_down(ev.position) {
            return;
        }
        self.autoscroll = None;
        if let Some(offset) = self.try_start_dnd(ev) {
            self.link_mouse_down(ev.modifiers, offset);
            cx.notify();
            return;
        }
        // A click commits a composition: gpui_macos hands the mouse-down to the input context
        // first, so the IME has finished; the text stays and is no longer marked.
        self.marked = None;
        self.autoscroll = None;
        let (offset, affinity) = self.hit_test(ev.position);
        let kind = ClickKind::from_count(ev.click_count);
        let (shift, alt) = (ev.modifiers.shift, ev.modifiers.alt);
        self.update_editor(cx, |ed| {
            ed.mouse_down(offset, kind, shift, alt);
            ed.set_primary_affinity(affinity_at(ed, offset, affinity));
        });
        if kind == ClickKind::Single {
            self.link_mouse_down(ev.modifiers, offset);
        } else {
            self.link_down = None;
        }
    }

    /// The middle button toggles folds like shift does; it never touches the text.
    fn on_middle_mouse_down(&mut self, ev: &MouseDownEvent, _: &mut Window, _: &mut Context<Self>) {
        self.fold_mouse_down(ev.position);
    }

    /// VS Code's wheel: the predominant axis only (`scrollPredominantAxis`). On macOS the
    /// system turns shift+wheel into a horizontal delta, and VS Code adds no flip of its own
    /// there (`!isMacintosh && shiftKey`).
    /// Alt multiplies both axes by `editor.fastScrollSensitivity`, after the axis is picked.
    ///
    /// The editor always takes the wheel over it (`alwaysConsumeMouseWheel`), so an editor
    /// inside a zone of another scrolls alone.
    fn on_scroll(&mut self, ev: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        // A simple widget lets a wheel it cannot scroll by go on to what is under it
        // (`alwaysConsumeMouseWheel: false`).
        let before = (self.editor.scroll_row(), self.scroll_x);
        if self.style.simple.is_some() {
            self.scroll_simple(ev, cx);
            if (self.editor.scroll_row(), self.scroll_x) != before {
                cx.stop_propagation();
            }
            return;
        }
        cx.stop_propagation();
        // The rows move under the pointer: its tooltip target waits for the next move.
        if self.update_fold_tooltip(None) {
            cx.notify();
        }
        let lh = self.font_at(self.zoom_applied).1;
        if self.style.display.mouse_wheel_zoom && self.wheel_zoom(ev, lh, cx) {
            return;
        }
        let fast = if ev.modifiers.alt {
            FAST_SCROLL_SENSITIVITY
        } else {
            1.0
        };
        let d = ev.delta.pixel_delta(lh) * fast;
        if d.y.abs() >= d.x.abs() {
            let rows = -(d.y / lh);
            self.update_editor(cx, |ed| ed.set_scroll_row(ed.scroll_row() + rows));
        } else {
            self.set_scroll_x(self.scroll_x - d.x.as_f32(), cx);
        }
    }
}

impl EditorView {
    /// A wheel over a simple widget: it scrolls the content (no zoom, no fast scroll).
    fn scroll_simple(&mut self, ev: &ScrollWheelEvent, cx: &mut Context<Self>) {
        let lh = self.style.line_height;
        let d = ev.delta.pixel_delta(lh);
        if d.y.abs() >= d.x.abs() {
            let rows = -(d.y / lh);
            self.update_editor(cx, |ed| ed.set_scroll_row(ed.scroll_row() + rows));
        } else {
            self.set_scroll_x(self.scroll_x - d.x.as_f32(), cx);
        }
    }

    /// `_setupMouseWheelZoomListener`: a wheel with the modifier down zooms the editors and is
    /// not scrolled. True when the event was a zoom.
    fn wheel_zoom(&mut self, ev: &ScrollWheelEvent, lh: Pixels, cx: &mut Context<Self>) -> bool {
        let m = ev.modifiers;
        let physical = matches!(ev.delta, gpui::ScrollDelta::Lines(_));
        // `StandardWheelEvent.deltaY`: a pixel delta is -deltaY / 40 ticks (a line delta only
        // has its sign used).
        let delta_y = ev.delta.pixel_delta(lh).y.as_f32()
            / if physical {
                1.0
            } else {
                crate::zoom::PIXELS_PER_TICK
            };
        let level = cx.global::<EditorZoom>().level();
        let now = self.zoom_clock.elapsed().as_millis() as u64;
        let modifier = wheel_modifier(m.platform, m.control, m.shift, m.alt);
        let Some(to) = self
            .wheel_zoom
            .on_wheel(now, delta_y, physical, modifier, level)
        else {
            return false;
        };
        cx.update_global::<EditorZoom, _>(|z, _| z.set(to));
        true
    }
}

/// VS Code `_computeScrollLeftToReveal` for the primary selection, over this frame's shaped
/// `rows`: the horizontal scroll that keeps it, 30px to its left and 15px to its right,
/// inside the text area less the vertical scrollbar. A selection over several lines, or one
/// wider than the text area, leaves `scroll_x` as it is.
/// VS Code `_getScrollSpeed`, in units per second: `viewport` and `t` (the distance past the
/// edge) are in the same unit (lines, or fullwidth chars).
fn autoscroll_speed(viewport: f32, t: f32) -> f32 {
    if t <= 1.5 {
        (viewport * (1.0 + t)).max(30.0)
    } else if t <= 3.0 {
        (viewport * (2.0 + t)).max(60.0)
    } else {
        (viewport * (7.0 + t)).max(200.0)
    }
}

pub(crate) fn reveal_x(
    editor: &Editor,
    rows: &[(DisplayLine, ShapedLine)],
    m: &Metrics,
    scroll_x: f32,
) -> f32 {
    let sel = *editor.selections().primary();
    let row = editor.display_point(sel.start()).row;
    if editor.display_point(sel.end()).row != row {
        return scroll_x;
    }
    let Some((line, shaped)) = crate::element::find_shaped_row(rows, row) else {
        return scroll_x;
    };
    let x_of = |offset: usize| {
        let col = offset.saturating_sub(line.buffer_start);
        shaped.x_for_index(line.text_index(col)).as_f32().round()
    };
    let box_start = (x_of(sel.start()) - REVEAL_LEFT_PADDING).max(0.0);
    let box_end = x_of(sel.end()) + REVEAL_RIGHT_PADDING;
    let width = m.content_width(plan::line_count(editor));
    if box_end - box_start > width {
        return scroll_x;
    }
    let len = width - plan::SCROLLBAR_WIDTH;
    // Wider than the viewport, or starting left of it: its start goes to the left edge.
    if box_end - box_start >= len || box_start < scroll_x {
        box_start
    } else if box_end > scroll_x + len {
        (box_end - len).max(0.0)
    } else {
        scroll_x
    }
}

/// The affinity a click or drag that landed on `offset` gives the cursor: `Before` only counts
/// where the cursor really is.
fn affinity_at(ed: &Editor, offset: usize, affinity: Affinity) -> Affinity {
    if ed.selections().primary().head == offset {
        affinity
    } else {
        Affinity::After
    }
}

/// Nearest char boundary to `x`. (gpui's `closest_index_for_x` returns the line length for
/// any x past the start of the last glyph, so clicking the left half of the last char would
/// land after it.)
fn closest_text_index(line: &DisplayLine, shaped: &ShapedLine, x: Pixels) -> usize {
    if x >= shaped.width() {
        return line.text.len();
    }
    let ix = shaped.index_for_x(x).unwrap_or(line.text.len());
    let Some(c) = line.text.get(ix..).and_then(|t| t.chars().next()) else {
        return line.text.len();
    };
    let next = ix + c.len_utf8();
    let (left, right) = (shaped.x_for_index(ix), shaped.x_for_index(next));
    if x - left <= right - x { ix } else { next }
}

fn clipboard_item(p: &ClipboardPayload) -> ClipboardItem {
    let json = serde_json::to_string(p).expect("payload serializes");
    ClipboardItem::new_string_with_metadata(p.text.clone(), json)
}

impl Focusable for EditorView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for EditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let slot = crate::frame_clock::frame_slot(window, cx);
        self.stamp_syntax_painted(slot, cx);
        let find_widget = self.render_find_widget(cx);
        let zones = self.render_zones();
        let lenses = self.render_lenses();
        let message = self.render_message(window);
        let content_widgets = self.render_content_widgets(cx);
        let cursor = if let Some(dnd) = &self.dnd {
            dnd.cursor
        } else if self.link.is_some() {
            CursorStyle::PointingHand
        } else {
            CursorStyle::IBeam
        };
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(
                div()
                    .id("editor")
                    .track_focus(&self.focus_handle)
                    .cursor(cursor)
                    .size_full()
                    // Capture phase: DND cancels on non-modifier keys like VS Code's document monitor.
                    .capture_key_down(
                        cx.listener(|this, ev: &KeyDownEvent, _, cx| this.dnd_key_down(ev, cx)),
                    )
                    .on_key_down(cx.listener(Self::on_key_down))
                    .on_key_up(cx.listener(|this, ev: &KeyUpEvent, _, cx| this.dnd_key_up(ev, cx)))
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
                    .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_middle_mouse_down))
                    .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_mouse_down))
                    // VS Code's scrollable element listens on the whole editor
                    // (`listenOnDomNode`); typing must not count as the pointer leaving.
                    .on_hover(cx.listener(Self::on_hover))
                    .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
                    .on_mouse_move(cx.listener(Self::on_mouse_move))
                    .on_modifiers_changed(cx.listener(
                        |this, ev: &gpui::ModifiersChangedEvent, _, cx| {
                            this.dnd_modifiers_changed(ev.modifiers, cx);
                            if this.sticky_modifiers_changed(ev.modifiers) {
                                cx.notify();
                            }
                            this.link_modifiers_changed(ev.modifiers, cx)
                        },
                    ))
                    .on_scroll_wheel(cx.listener(Self::on_scroll))
                    .child(EditorElement::new(cx.entity())),
            )
            .children(zones)
            .children(lenses)
            .children(self.render_fold_tooltip())
            .children(message)
            .children(content_widgets)
            .children(find_widget)
    }
}
