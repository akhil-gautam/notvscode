//! The workbench's geometry and chrome colours in one place: VS Code 1.139.1's default
//! "floating panels" layout (theme Dark 2026, `.monaco-workbench.floating-panels.modern-ui`).
//!
//! Values are points. Token values come from VS Code's size registry and CSS; measured values
//! come from `.superpowers/parity-ref/vscode-file.png` (1440x900 pt at 2x), recorded in
//! `.superpowers/parity-ref/metrics.md`. Each constant says which.
use gpui::FontWeight;
use nv_theme::{Rgba, Theme};

/// VS Code design tokens (`workbench.desktop.main.js` size registry).
pub mod tokens {
    /// `spacing.size20` … `spacing.size160`.
    pub const SPACING_2: f32 = 2.;
    pub const SPACING_4: f32 = 4.;
    pub const SPACING_6: f32 = 6.;
    pub const SPACING_8: f32 = 8.;
    pub const SPACING_12: f32 = 12.;
    /// `cornerRadius.small` / `.medium` / `.large`.
    pub const RADIUS_SMALL: f32 = 4.;
    pub const RADIUS_MEDIUM: f32 = 6.;
    pub const RADIUS_LARGE: f32 = 8.;
    /// `strokeThickness`.
    pub const STROKE: f32 = 1.;
    /// `fontSize.body1` / `fontSize.label1`.
    pub const FONT_SIZE_BODY1: f32 = 13.;
    pub const FONT_SIZE_LABEL1: f32 = 12.;
    /// `fontWeight.regular` (400) / `fontWeight.semiBold` (600).
    pub const FONT_WEIGHT_REGULAR: super::FontWeight = super::FontWeight::NORMAL;
    pub const FONT_WEIGHT_SEMIBOLD: super::FontWeight = super::FontWeight::SEMIBOLD;
}

/// Margin around and between cards: `--modern-ui-floating-card-margin` = `spacing.size40`.
pub const CARD_MARGIN: f32 = tokens::SPACING_4;
/// Card corner radius: `cornerRadius.large`.
pub const CARD_RADIUS: f32 = tokens::RADIUS_LARGE;

/// Quick input top: VS Code `quickPickTop` is 6 when the title bar shows the command
/// center (`window.commandCenter`, default on), so the palette covers the command center.
pub const QUICK_INPUT_TOP: f32 = tokens::SPACING_6;
/// The notification center: `right: 8px`, `bottom: 36px` (32 without the status bar).
pub const NOTIFICATION_CENTER_RIGHT: f32 = 8.;
pub const NOTIFICATION_CENTER_BOTTOM: f32 = 36.;
pub const NOTIFICATION_CENTER_BOTTOM_NO_STATUS: f32 = 32.;
/// Corner radius of the center and of a toast (`cornerRadius.large`; the modern layout is on by
/// default, `workbench.experimental.modernUI`).
pub const NOTIFICATION_CENTER_RADIUS: f32 = 8.;
pub const NOTIFICATION_TOAST_RADIUS: f32 = 8.;
/// The center's header height.
pub const NOTIFICATION_HEADER_HEIGHT: f32 = 35.;
/// The toasts: `right: 4px`, `bottom: 32px` (28 without the status bar), each with a 4 px margin.
pub const TOAST_RIGHT: f32 = 4.;
pub const TOAST_BOTTOM: f32 = 32.;
pub const TOAST_BOTTOM_NO_STATUS: f32 = 28.;
pub const TOAST_MARGIN: f32 = 4.;
/// Title bar height (measured: y 0..35).
pub const TITLE_BAR_HEIGHT: f32 = 35.;
/// Command center box height (measured: y 6.5..30.5; CSS 22px + 1px border each side).
pub const COMMAND_CENTER_HEIGHT: f32 = 24.;
/// Command center width: CSS `width: 38vw; max-width: 600px`.
pub const COMMAND_CENTER_WIDTH_FRACTION: f32 = 0.38;
pub const COMMAND_CENTER_MAX_WIDTH: f32 = 600.;
/// Command center corners: `cornerRadius.medium`; horizontal margin `0 6px`.
pub const COMMAND_CENTER_RADIUS: f32 = tokens::RADIUS_MEDIUM;
pub const COMMAND_CENTER_MARGIN: f32 = tokens::SPACING_6;
/// Label inset inside the command center (measured: "ws" starts ~8pt in).
pub const COMMAND_CENTER_PADDING: f32 = tokens::SPACING_8;
/// Title bar and card toolbar buttons: 22pt square, 4pt apart (measured: back/forward
/// centers x 424/450, layout toggles 26pt apart), 16pt codicons.
pub const TOOLBAR_BUTTON: f32 = 22.;
pub const TOOLBAR_GAP: f32 = tokens::SPACING_4;
pub const TOOLBAR_ICON: f32 = 16.;
/// Space between the back/forward buttons and the command center margin (measured:
/// forward ends x 461, command center starts x 472 = 5 + 6 margin).
pub const NAV_GAP: f32 = 5.;
/// Title bar right padding after the layout toggles (measured: last center x 1417).
pub const TITLE_BAR_RIGHT_PADDING: f32 = 12.;
/// Traffic lights: first button's top-left (measured centers x 18, y 16.5; 14pt buttons).
pub const TRAFFIC_LIGHT_X: f32 = 11.;
pub const TRAFFIC_LIGHT_Y: f32 = 10.;

/// Activity bar width including its 1pt border (measured x 4..48): VS Code's floating
/// `FLOATING_ACTIVITYBAR_WIDTH` 36 + `FLOATING_LANE` 8 (`workbench.activityBar.compact` is
/// off by default, so the workbench has no `activitybar-compact` class).
pub const ACTIVITY_BAR_WIDTH: f32 = 44.;
/// One activity item row: `FLOATING_ACTION_HEIGHT` 36 + `FLOATING_ACTION_GAP` 8 (measured:
/// icon centers 44pt apart at y 57, 101, ...; the rows start at the card's top edge, over
/// its 1pt border, and the bottom rows end at its bottom edge: Manage centered at 846).
pub const ACTIVITY_ITEM_HEIGHT: f32 = 44.;
/// Active item indicator: `.active-item-indicator{width/height: calc(action height - 4px);
/// border-radius: cornerRadius-small}` (measured 32x32 at x 10..42, y 41..73, no border),
/// filled with `activityBar.activeBackground` (VS Code's theme rule for the checked item
/// overrides the modern-ui CSS). Icons: `ICON_SIZE` 24.
pub const ACTIVITY_INDICATOR: f32 = 32.;
pub const ACTIVITY_ICON: f32 = 24.;
pub const ACTIVITY_INDICATOR_RADIUS: f32 = tokens::RADIUS_SMALL;

/// Where the panel sits (`workbench.panel.defaultLocation`; WB `Position`: 0 to 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PanelPosition {
    Left,
    Right,
    Bottom,
    Top,
}

impl PanelPosition {
    /// `"left"`, `"right"`, `"bottom"` or `"top"`; anything else (or no value) is the bottom,
    /// the default of `workbench.panel.defaultLocation`.
    pub fn parse(v: Option<&serde_json::Value>) -> PanelPosition {
        match v.and_then(|v| v.as_str()) {
            Some("left") => PanelPosition::Left,
            Some("right") => PanelPosition::Right,
            Some("top") => PanelPosition::Top,
            _ => PanelPosition::Bottom,
        }
    }

    /// The lower-case name (`Kx(position)` in the bundle), also the `panelPosition` key's value.
    pub fn as_str(self) -> &'static str {
        match self {
            PanelPosition::Left => "left",
            PanelPosition::Right => "right",
            PanelPosition::Bottom => "bottom",
            PanelPosition::Top => "top",
        }
    }

    /// The panel sits beside the editor (left or right), not above or below it.
    pub fn is_vertical(self) -> bool {
        matches!(self, PanelPosition::Left | PanelPosition::Right)
    }

    /// The bundle's `Position` enum: 0 left, 1 right, 2 bottom, 3 top.
    pub fn index(self) -> u8 {
        match self {
            PanelPosition::Left => 0,
            PanelPosition::Right => 1,
            PanelPosition::Bottom => 2,
            PanelPosition::Top => 3,
        }
    }
}

/// `workbench.sideBar.location` (`left`, the default, or `right`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SideBarPosition {
    Left,
    Right,
}

impl SideBarPosition {
    pub fn parse(v: Option<&serde_json::Value>) -> SideBarPosition {
        match v.and_then(|v| v.as_str()) {
            Some("right") => SideBarPosition::Right,
            _ => SideBarPosition::Left,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            SideBarPosition::Left => "left",
            SideBarPosition::Right => "right",
        }
    }

    pub fn flipped(self) -> SideBarPosition {
        match self {
            SideBarPosition::Left => SideBarPosition::Right,
            SideBarPosition::Right => SideBarPosition::Left,
        }
    }
}

/// `workbench.activityBar.location` (WB enum `default`, `top`, `bottom`, `hidden`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivityBarLocation {
    Default,
    Top,
    Bottom,
    Hidden,
}

impl ActivityBarLocation {
    /// An unknown or wrongly typed value is the default.
    pub fn parse(v: Option<&serde_json::Value>) -> ActivityBarLocation {
        match v.and_then(|v| v.as_str()) {
            Some("top") => ActivityBarLocation::Top,
            Some("bottom") => ActivityBarLocation::Bottom,
            Some("hidden") => ActivityBarLocation::Hidden,
            _ => ActivityBarLocation::Default,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ActivityBarLocation::Default => "default",
            ActivityBarLocation::Top => "top",
            ActivityBarLocation::Bottom => "bottom",
            ActivityBarLocation::Hidden => "hidden",
        }
    }
}

/// `WindowMinimumSize` (`mainImpl.js`): the smallest window, `(WIDTH, HEIGHT)`. With the panel
/// at the left or right the width is [`WINDOW_MIN_WIDTH_WITH_VERTICAL_PANEL`].
pub const WINDOW_MIN_SIZE: (f32, f32) = (400.0, 270.0);
pub const WINDOW_MIN_WIDTH_WITH_VERTICAL_PANEL: f32 = 600.0;

/// Primary side bar width including its right border (measured x 48..348).
pub const SIDEBAR_WIDTH: f32 = 300.;
/// A part's title area ("Explorer" and its actions): `CompositePart` lays it out
/// `AREA_HEIGHT_MODERN_UI` 32 high when floating panels are on (`TITLE_HEIGHT` 35
/// otherwise), under the card's top border (measured: the "···" ink at y 51..53, its 22pt
/// action centered at 52).
pub const PANE_TITLE_HEIGHT: f32 = 32.;
/// The Output view's filter box (`.monaco-action-bar .output-filter`, the filter widget's
/// default width).
pub const OUTPUT_FILTER_WIDTH: f32 = 200.;
/// Title label text: `.modern-ui.monaco-workbench .part>.title>.title-label h2{font-size:
/// var(--vscode-fontSize-label1);font-weight:var(--vscode-fontWeight-semiBold)}`, 12px and
/// 600 (measured: "Explorer" ink 48pt wide).
pub const PANE_TITLE_FONT: f32 = tokens::FONT_SIZE_LABEL1;
pub const PANE_TITLE_WEIGHT: FontWeight = tokens::FONT_WEIGHT_SEMIBOLD;
/// The panel's title is its composite bar, whose tab labels are `.modern-ui-tabs
/// .pane-composite-part>:is(.title,.header-or-footer)>.composite-bar-container>.composite-bar>
/// .monaco-action-bar .action-item:not(.icon) .action-label{font-size:var(--vscode-fontSize-
/// body1);font-weight:var(--vscode-fontWeight-regular);line-height:22px}` (floating panels
/// add `modern-ui-tabs`).
pub const PANEL_TAB_FONT: f32 = tokens::FONT_SIZE_BODY1;
pub const PANEL_TAB_WEIGHT: FontWeight = tokens::FONT_WEIGHT_REGULAR;
pub const PANEL_TAB_LINE_HEIGHT: f32 = 22.;
/// Title label inset: `.modern-ui.monaco-workbench .part>.title{padding-left:
/// var(--vscode-spacing-size40)}` plus `.modern-ui ... .part>.title>.title-label{padding-left:
/// var(--vscode-spacing-size80, 8px)}`.
pub const PANE_TITLE_PADDING: f32 = tokens::SPACING_4 + tokens::SPACING_8;
/// The title's right padding before its actions: the same `.part>.title` rule's
/// `padding-right: var(--vscode-spacing-size40)`.
pub const PANE_TITLE_ACTIONS_PADDING: f32 = tokens::SPACING_4;
/// The side bar card's left border next to the activity bar: `border: 1px solid` with
/// `--modern-ui-floating-card-seam-left-color: transparent` (`.floating-panels:not(
/// .noactivitybar) .part.sidebar.left`), so it takes 1pt but shows nothing.
pub const SIDEBAR_SEAM: f32 = tokens::STROKE;
/// Tree/list rows (measured 22pt), selection inset 5pt each side (x 53..342), rounded.
pub const LIST_ROW_HEIGHT: f32 = 22.;
/// `OpenEditorsView.ITEM_HEIGHT`: a row of the Open Editors list.
pub const OPEN_EDITORS_ITEM_HEIGHT: f32 = 22.;
/// `.pane-header`: 22px, the title at 11px bold uppercase after a 16px chevron with 2px
/// margins.
pub const PANE_HEADER_HEIGHT: f32 = 22.;
pub const PANE_HEADER_FONT: f32 = 11.;
pub const PANE_HEADER_TWISTIE_MARGIN: f32 = 2.;
/// Tree rows (`renderTreeElement`): the twistie's `padding-left` is `DefaultIndent` (8px)
/// for a top-level row plus `workbench.tree.indent` (8px) per level below it. The twistie
/// (`.monaco-tl-twistie`) is 16px with `padding-right: 6px`, and `transform: translate(3px)`
/// draws its chevron 3px right without moving the rest; files keep the twistie's space so
/// their icons line up with folders'.
pub const TREE_DEFAULT_INDENT: f32 = 8.;
pub const TREE_INDENT: f32 = 8.;
pub const TREE_TWISTIE_WIDTH: f32 = 16.;
pub const TREE_TWISTIE_PADDING: f32 = 6.;
pub const TREE_TWISTIE_SHIFT: f32 = 3.;

/// The space before a tree row's twistie at `depth` (0 for the top level).
pub fn tree_indent(depth: usize) -> f32 {
    TREE_DEFAULT_INDENT + depth as f32 * TREE_INDENT
}
/// `.welcome-view-content`: `padding: 0 20px`, paragraphs 1em apart, buttons up to 300px
/// wide and 28px tall (4px padding, 18px line, 1px border).
pub const WELCOME_PADDING_X: f32 = 20.;
pub const WELCOME_GAP: f32 = 13.;
pub const WELCOME_BUTTON_MAX_WIDTH: f32 = 300.;
pub const WELCOME_BUTTON_HEIGHT: f32 = 28.;
pub const WELCOME_BUTTON_RADIUS: f32 = tokens::RADIUS_SMALL;
/// `.monaco-inputbox-message`: 0.4em padding at 12px.
pub const INPUT_MESSAGE_PADDING: f32 = 5.;
pub const LIST_ROW_INSET: f32 = 5.;
pub const LIST_ROW_PADDING: f32 = 8.;
pub const LIST_ROW_RADIUS: f32 = tokens::RADIUS_SMALL;

// Search view (`searchview.css`, `findInput.css`, `countBadge.css`).
/// `.search-widgets-container`: `margin: 0 12px 0 2px; padding: 6px 0`.
pub const SEARCH_WIDGETS_MARGIN_LEFT: f32 = 2.;
pub const SEARCH_WIDGETS_MARGIN_RIGHT: f32 = 12.;
pub const SEARCH_WIDGETS_PADDING_Y: f32 = 6.;
/// `.toggle-replace-button` (the inputs start 18px in).
pub const SEARCH_REPLACE_TOGGLE_WIDTH: f32 = 16.;
/// `.replace-container { margin-top: 6px }`.
pub const SEARCH_ROW_GAP: f32 = 6.;
/// `.query-details .more`: 25 × 16.
pub const SEARCH_DETAILS_TOGGLE_WIDTH: f32 = 25.;
/// `.search-view .message { padding: 0 22px }`.
pub const SEARCH_MESSAGE_PADDING_X: f32 = 22.;
/// The find input box and its option toggles (`.monaco-custom-toggle`: 20 × 20, 2px apart).
pub const FIND_INPUT_HEIGHT: f32 = 26.;
pub const FIND_INPUT_PADDING: f32 = 4.;
pub const FIND_INPUT_RADIUS: f32 = tokens::RADIUS_SMALL;
pub const FIND_TOGGLE_SIZE: f32 = 20.;
pub const FIND_TOGGLE_GAP: f32 = 2.;
pub const FIND_TOGGLE_RADIUS: f32 = 3.;
/// The Source Control view (`scm.css`): the commit input's row is its 24px editor (20px
/// lines, 2px padding) plus 10, the box 26 with its border; the action button row is 28;
/// both start 11px in. A resource's status letter is a 16px box, 4px from the row's end.
pub const SCM_INPUT_ROW_HEIGHT: f32 = 34.;
pub const SCM_INPUT_HEIGHT: f32 = 26.;
pub const SCM_INPUT_PADDING_LEFT: f32 = 11.;
pub const SCM_ROW_PADDING_RIGHT: f32 = tokens::SPACING_4;
pub const SCM_BUTTON_ROW_HEIGHT: f32 = 28.;
pub const SCM_BUTTON_HEIGHT: f32 = 26.;
pub const SCM_LETTER_WIDTH: f32 = 16.;
/// An inline action: a 16px icon with 2px padding.
pub const SCM_ACTION_SIZE: f32 = 20.;
pub const SCM_LETTER_FONT: f32 = 11.;
pub const SCM_COUNT_MARGIN: f32 = tokens::SPACING_6;
/// A resource's folder (`.label-description`): 0.9em, 6px after the name.
pub const SCM_DESCRIPTION_GAP: f32 = tokens::SPACING_6;

/// The activity bar's number badge (modern-ui `.badge .badge-content`): 18px from the item's
/// top, 3px from its right, 16px high with 4px padding, 9px semibold text.
pub const ACTIVITY_BADGE_TOP: f32 = 18.;
pub const ACTIVITY_BADGE_RIGHT: f32 = 3.;
pub const ACTIVITY_BADGE_HEIGHT: f32 = 16.;
pub const ACTIVITY_BADGE_MIN_WIDTH: f32 = 8.;
pub const ACTIVITY_BADGE_PADDING_X: f32 = tokens::SPACING_4;
pub const ACTIVITY_BADGE_FONT: f32 = 9.;
pub const ACTIVITY_BADGE_RADIUS: f32 = 20.;

/// `.monaco-count-badge`: 18px high, at least 18px wide, 11px text.
pub const BADGE_HEIGHT: f32 = 18.;
pub const BADGE_MIN_WIDTH: f32 = 18.;

/// Secondary side bar (chat) card width (measured x 1144..1436).
pub const AUX_BAR_WIDTH: f32 = 292.;
/// The panel's title: `.part > .title { padding: 0 8px }`; tabs are `padding: 2px 10px`
/// (labels: [`PANEL_TAB_FONT`]), with a 1px `panelTitle.activeBorder` line under the label.
pub const PANEL_TITLE_PADDING_X: f32 = 8.;
pub const PANEL_TAB_PADDING_X: f32 = 10.;
pub const PANEL_TAB_INDICATOR_BOTTOM: f32 = 6.;
/// `.title-actions .action-item { margin-right: 4px }`.
pub const PANEL_ACTION_GAP: f32 = 4.;
/// `.markers-panel .message-box-container { padding-left: 20px; line-height: 22px }`.
pub const PANEL_MESSAGE_PADDING: f32 = 20.;
/// The terminal tabs list: 120px wide in a bottom panel (`_getLastListWidth`), 22px rows
/// inset 4px (`.modern-ui .monaco-pane-view .pane-body .monaco-list-row`) with 8px padding
/// (`.modern-ui-tabs … .terminal-tabs-entry`), the codicon 4px before the title.
pub const TERMINAL_TABS_WIDTH: f32 = 120.;
pub const TERMINAL_TAB_INSET: f32 = tokens::SPACING_4;
pub const TERMINAL_TAB_PADDING_X: f32 = tokens::SPACING_8;
pub const TERMINAL_TAB_ICON_GAP: f32 = tokens::SPACING_4;
/// The active terminal's name in the panel title (`.single-terminal-tab`): a 2px-padded
/// action label, its codicon 4px before the text.
pub const SINGLE_TERMINAL_TAB_PADDING: f32 = tokens::SPACING_2;

/// Editor tab strip (measured y 36..68) and tab label inset (measured: file icon at x 363 in
/// a tab starting at 353).
pub const TAB_HEIGHT: f32 = 32.;
/// VS Code 1.151.1 `--tab-sizing-fit-max-width`. The base rule's 120px minimum does not hold:
/// `.modern-ui-tabs .tab.sizing-fit { min-width: 0 !important }`.
pub const TAB_FIT_MAX_WIDTH: f32 = 400.;
/// `2 * (--modern-ui-connected-tab-shoulder-radius + strokeThickness)`.
pub const TAB_FIT_SHOULDERS: f32 = 2. * (tokens::RADIUS_MEDIUM + 2. * tokens::STROKE);
/// `.tab-divider { height: var(--vscode-spacing-size160) }` (`spacing.size160`).
pub const TAB_DIVIDER_HEIGHT: f32 = 16.;
pub const TAB_PADDING_LEFT: f32 = 10.;
/// `.tab.drop-target-left:after, .tab.drop-target-right:before { width: 2px }`: the line
/// between tabs where a dragged tab would drop.
pub const TAB_DROP_LINE_WIDTH: f32 = 2.;
pub const TAB_FONT: f32 = 13.;
/// The close button: VS Code's 28px `.tab-actions` slot after the label (measured: label
/// ink ends x 425, tab ends 453.5), a 16px codicon in a 20px action label (16 + 2px
/// padding), its × centered 12.25pt before the tab's end (measured 436.5..446 ink).
pub const TAB_CLOSE_SLOT: f32 = 28.;
pub const TAB_CLOSE_BUTTON: f32 = 20.;
pub const TAB_CLOSE_RIGHT: f32 = 12.25 - TAB_CLOSE_BUTTON / 2.;
/// Connected editor tabs (`.modern-ui-connected-editor-tabs`): the active tab's top corners
/// are `--modern-ui-connected-tab-radius` (`cornerRadius.small`), and the strip curves into
/// it with `--modern-ui-connected-tab-shoulder-radius` = radius + stroke (measured: the
/// active fill reaches x 455 one point above the strip's bottom).
pub const TAB_RADIUS: f32 = tokens::RADIUS_SMALL;
pub const TAB_SHOULDER_RADIUS: f32 = TAB_RADIUS + tokens::STROKE;
/// A same-name tab's folder description, CSS `.monaco-icon-label-container
/// .label-description{opacity:.7;margin-left:.5em;font-size:.9em}` on the 13px tab label.
pub const TAB_DESCRIPTION_GAP: f32 = TAB_FONT * 0.5;
pub const TAB_DESCRIPTION_FONT: f32 = TAB_FONT * 0.9;
pub const TAB_DESCRIPTION_OPACITY: f32 = 0.7;
/// Breadcrumbs row under the tabs (measured y 68..90, 13pt).
pub const BREADCRUMBS_HEIGHT: f32 = 22.;
pub const BREADCRUMBS_PADDING: f32 = 12.;
/// `.monaco-breadcrumb-item:last-child { padding-right: 8px }`.
pub const BREADCRUMB_LAST_PADDING: f32 = 8.;
/// `.shows-symbol-icon .codicon[class*=codicon-symbol-] { padding-right: 6px }`.
pub const BREADCRUMB_SYMBOL_ICON_GAP: f32 = 6.;

/// Status bar height and bottom padding: NV keeps its 28pt bar (`STATUS_BAR_HEIGHT` 28,
/// bottom padding 4, items centered at y 884 = (872 + 896) / 2). The 1.151.1 CSS changes
/// the horizontal inset via [`status_bar_inline_inset`]; its `.matches-shell-background`
/// and `--modern-ui-statusbar-block-end-inset` adjustments only affect vertical padding.
pub const STATUS_BAR_HEIGHT: f32 = 28.;
pub const STATUS_BAR_PADDING_BOTTOM: f32 = tokens::SPACING_4;

/// The status bar's horizontal inset `--modern-ui-statusbar-inline-inset` on
/// `.monaco-workbench.floating-panels .part.statusbar` (VS Code 1.151.1 CSS):
/// `size120` (12px) by default; `size80` (8px) on `.activitybar-compact:not(.modern-ui-compact)
/// :not(.noactivitybar)` or `.modern-ui-compact`; `size40` (4px) on `.modern-ui-compact
/// .activitybar-compact` or `.noactivitybar`. NV's shell always renders floating panels.
pub fn status_bar_inline_inset(
    activity_bar_compact: bool,
    modern_ui_compact: bool,
    activity_bar_shown: bool,
) -> f32 {
    if !activity_bar_shown || (modern_ui_compact && activity_bar_compact) {
        tokens::SPACING_4
    } else if modern_ui_compact || activity_bar_compact {
        tokens::SPACING_8
    } else {
        tokens::SPACING_12
    }
}

/// Status items: `.statusbar-item-label{margin:0 3px;padding:0 5px}`, 12px text, 16px
/// codicons (the `.codicon` default; measured: the error icon's ink is 14pt wide).
pub const STATUS_ITEM_PADDING: f32 = 5.;
pub const STATUS_ITEM_MARGIN: f32 = 3.;
/// The first left and last right items: outer item padding 0 on the bar's edge side
/// (VS Code 1.151.1 `.floating-panels ... .first-visible-item { padding-left: sizeNone }`
/// and `.last-visible-item { padding-right: sizeNone }`, overriding `padding-left: 2px`),
/// label margin 0 and label padding `0 size60` (6px).
pub const STATUS_EDGE_LABEL_PADDING: f32 = tokens::SPACING_6;
pub const STATUS_FONT: f32 = 12.;
pub const STATUS_ICON: f32 = 16.;

/// VS Code `DEFAULT_EMPTY_WINDOW_SIZE`, a new window without a workspace (main.js:
/// `ER={width:1200,height:800}`; 1440x900 is the size with a folder, plan 3).
pub const DEFAULT_WINDOW: (f32, f32) = (1200., 800.);
/// The size of a new window that opens a folder or workspace (`lT` in the main process;
/// `aT`, [`DEFAULT_WINDOW`], is the empty window's).
pub const FOLDER_WINDOW: (f32, f32) = (1440., 900.);

/// VS Code's reference window size (the parity screenshots): 1440x900 pt.
pub const REFERENCE_WINDOW: (f32, f32) = (1440., 900.);

const CARDS_TOP: f32 = TITLE_BAR_HEIGHT;
const CARDS_HEIGHT: f32 = REFERENCE_WINDOW.1 - TITLE_BAR_HEIGHT - CARD_MARGIN - STATUS_BAR_HEIGHT;
const EDITOR_X: f32 = CARD_MARGIN + ACTIVITY_BAR_WIDTH + SIDEBAR_WIDTH + CARD_MARGIN;
const AUX_X: f32 = REFERENCE_WINDOW.0 - CARD_MARGIN - AUX_BAR_WIDTH;
const EDITOR_INNER_X: f32 = EDITOR_X + tokens::STROKE;
const EDITOR_INNER_W: f32 = AUX_X - CARD_MARGIN - EDITOR_X - 2. * tokens::STROKE;

/// Regions `parity_diff` compares against VS Code's reference screenshot, as `[x, y, w, h]`
/// points in the [`REFERENCE_WINDOW`] with the side bar and secondary side bar shown and one
/// editor open.
pub const PARITY_REGIONS: [(&str, [f32; 4]); 9] = [
    ("title bar", [0., 0., REFERENCE_WINDOW.0, TITLE_BAR_HEIGHT]),
    (
        "activity bar",
        [CARD_MARGIN, CARDS_TOP, ACTIVITY_BAR_WIDTH, CARDS_HEIGHT],
    ),
    (
        "side bar",
        [
            CARD_MARGIN + ACTIVITY_BAR_WIDTH,
            CARDS_TOP,
            SIDEBAR_WIDTH,
            CARDS_HEIGHT,
        ],
    ),
    (
        "editor card",
        [
            EDITOR_X,
            CARDS_TOP,
            AUX_X - CARD_MARGIN - EDITOR_X,
            CARDS_HEIGHT,
        ],
    ),
    (
        "editor tabs",
        [
            EDITOR_INNER_X,
            CARDS_TOP + tokens::STROKE,
            EDITOR_INNER_W,
            TAB_HEIGHT,
        ],
    ),
    (
        "breadcrumbs",
        [
            EDITOR_INNER_X,
            CARDS_TOP + tokens::STROKE + TAB_HEIGHT,
            EDITOR_INNER_W,
            BREADCRUMBS_HEIGHT,
        ],
    ),
    (
        "editor text",
        [
            EDITOR_INNER_X,
            CARDS_TOP + tokens::STROKE + TAB_HEIGHT + BREADCRUMBS_HEIGHT,
            EDITOR_INNER_W,
            CARDS_HEIGHT - 2. * tokens::STROKE - TAB_HEIGHT - BREADCRUMBS_HEIGHT,
        ],
    ),
    (
        "secondary side bar",
        [AUX_X, CARDS_TOP, AUX_BAR_WIDTH, CARDS_HEIGHT],
    ),
    (
        "status bar",
        [
            0.,
            REFERENCE_WINDOW.1 - STATUS_BAR_HEIGHT,
            REFERENCE_WINDOW.0,
            STATUS_BAR_HEIGHT,
        ],
    ),
];

/// Command center width in a window `window_width` wide.
pub fn command_center_width(window_width: f32) -> f32 {
    (window_width * COMMAND_CENTER_WIDTH_FRACTION).min(COMMAND_CENTER_MAX_WIDTH)
}

/// The chrome colours that change with window activation, resolved from the theme the way
/// VS Code's floating-panels CSS reads them. An inactive window shows
/// `modernUI.inactiveShellBackground` behind the cards and fades the title bar's content
/// (`.part.titlebar.inactive>*{opacity:.6}`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShellColors {
    /// Title bar, gaps between cards and the status bar (they have no fill of their own).
    pub shell: Rgba,
    pub title_foreground: Rgba,
    /// Opacity of everything in the title bar.
    pub title_opacity: f32,
    pub command_center_background: Rgba,
    pub command_center_border: Rgba,
    pub command_center_foreground: Rgba,
    pub card_border: Rgba,
    pub activity_bar_background: Rgba,
    pub activity_bar_border: Rgba,
    /// A title bar or toolbar action that cannot run (`disabledForeground`; VS Code draws
    /// back/forward this way with no history).
    pub disabled_foreground: Rgba,
    /// Selection in a list without keyboard focus (the explorer while the editor has it).
    pub list_selection_background: Rgba,
    pub list_selection_foreground: Rgba,
}

/// What the status bar is painted with: its background and its text (VS Code 1.151.1
/// `StatusbarPart.updateStyles`; its top border is not drawn with floating panels).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StatusColors {
    pub background: Rgba,
    pub foreground: Rgba,
    /// The background is the shell's own (`.matches-shell-background`).
    pub matches_shell: bool,
}

impl StatusColors {
    pub fn resolve(theme: &Theme, window_active: bool, folder: bool) -> StatusColors {
        let shell = ShellColors::resolve(theme, window_active).shell;
        let (background, foreground) = if folder {
            ("statusBar.background", "statusBar.foreground")
        } else {
            (
                "statusBar.noFolderBackground",
                "statusBar.noFolderForeground",
            )
        };
        let inactive = (folder && !window_active)
            .then(|| theme.color("statusBar.inactiveBackground"))
            .flatten();
        let background = inactive
            .or_else(|| theme.color(background))
            .unwrap_or(shell);
        StatusColors {
            background,
            foreground: theme.drawn_color(foreground),
            matches_shell: background == shell,
        }
    }
}

fn first(theme: &Theme, keys: &[&str]) -> Rgba {
    keys.iter()
        .find_map(|k| theme.color(k))
        .unwrap_or_else(|| theme.drawn_color(keys[keys.len() - 1]))
}

impl ShellColors {
    pub fn resolve(theme: &Theme, window_active: bool) -> ShellColors {
        let f = |keys: &[&str]| first(theme, keys);
        let card_border = f(&["surface.border", "widget.border"]);
        if window_active {
            ShellColors {
                shell: f(&["modernUI.shellBackground", "titleBar.activeBackground"]),
                title_foreground: f(&["titleBar.activeForeground"]),
                title_opacity: 1.,
                command_center_background: f(&["commandCenter.background"]),
                command_center_border: f(&["commandCenter.border"]),
                command_center_foreground: f(&["commandCenter.foreground"]),
                card_border,
                activity_bar_background: f(&[
                    "modernActivityBar.background",
                    "activityBar.background",
                ]),
                activity_bar_border: f(&[
                    "modernActivityBar.border",
                    "surface.border",
                    "widget.border",
                ]),
                disabled_foreground: f(&["disabledForeground"]),
                list_selection_background: f(&["list.inactiveSelectionBackground"]),
                list_selection_foreground: f(&[
                    "list.inactiveSelectionForeground",
                    "sideBar.foreground",
                ]),
            }
        } else {
            ShellColors {
                shell: f(&[
                    "modernUI.inactiveShellBackground",
                    "titleBar.inactiveBackground",
                    "modernUI.shellBackground",
                    "titleBar.activeBackground",
                ]),
                title_foreground: f(&["titleBar.inactiveForeground", "titleBar.activeForeground"]),
                title_opacity: 0.6,
                command_center_foreground: f(&[
                    "titleBar.inactiveForeground",
                    "commandCenter.foreground",
                ]),
                command_center_border: f(&["commandCenter.inactiveBorder", "commandCenter.border"]),
                activity_bar_background: f(&[
                    "modernActivityBar.inactiveBackground",
                    "modernActivityBar.background",
                    "activityBar.background",
                ]),
                ..ShellColors::resolve(theme, true)
            }
        }
    }
}
