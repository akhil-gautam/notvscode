//! VS Code 1.139.1's chat view measurements (its CSS, with the design tokens resolved:
//! `spacing.size60` = 6 px, `cornerRadius.medium` = 6 px, `codiconFontSize.compact` = 12 px).

/// `.interactive-session` body text (`fontSize.body1`).
pub const FONT_SIZE: f32 = 13.;
/// `.rendered-markdown { line-height: 1.5em }`.
pub const LINE_HEIGHT: f32 = 19.5;
/// `.interactive-item-container { padding: spacing.size60 spacing.size160 }`.
pub const ITEM_PADDING_Y: f32 = 6.;
pub const ITEM_PADDING_X: f32 = 16.;
/// The request bubble: `padding: 8px 12px`, `cornerRadius.medium`, `max-width: 90%`,
/// `margin-bottom: spacing.size60`.
pub const BUBBLE_PADDING_Y: f32 = 8.;
pub const BUBBLE_PADDING_X: f32 = 12.;
pub const BUBBLE_RADIUS: f32 = 6.;
pub const BUBBLE_MAX_WIDTH: f32 = 0.9;
pub const BUBBLE_MARGIN_BOTTOM: f32 = 6.;
/// `.interactive-input-part { margin: 0 12px; padding: 4px 0 }`.
pub const INPUT_PART_MARGIN_X: f32 = 12.;
pub const INPUT_PART_PADDING_Y: f32 = 4.;
/// `.chat-input-container`: `cornerRadius.large`, `padding: 0 6px 6px`.
pub const INPUT_RADIUS: f32 = 8.;
pub const INPUT_PADDING_X: f32 = 6.;
pub const INPUT_PADDING_BOTTOM: f32 = 6.;
/// `.chat-editor-container { padding: 0 0 0 4px }`.
pub const EDITOR_PADDING_LEFT: f32 = 4.;
/// `.chat-input-toolbars { gap: 2px; margin-top: 4px }`.
pub const TOOLBAR_GAP: f32 = 2.;
pub const TOOLBAR_MARGIN_TOP: f32 = 4.;
/// `--chat-input-control-height`.
pub const CONTROL_HEIGHT: f32 = 22.;
/// `codiconFontSize.compact`, the submit button's arrow.
pub const COMPACT_ICON: f32 = 12.;
/// `codiconFontSize`.
pub const ICON: f32 = 16.;
/// `.interactive-session { max-width: 950px; margin: auto }`.
pub const CHAT_MAX_WIDTH: f32 = 950.;
/// `SESSIONS_SIDEBAR_DEFAULT_WIDTH`, and `SESSIONS_SIDEBAR_VIEW_MIN_WIDTH`: the room it takes
/// for the list to show beside the chat (300 px each).
pub const SESSIONS_WIDTH: f32 = 300.;
pub const SESSIONS_VIEW_MIN_WIDTH: f32 = 600.;
/// A picker's menu scrolls past this height (ours).
pub const MENU_MAX_HEIGHT: f32 = 320.;
/// The list's title row and its New Session button (measured in 1.151.1).
pub const SESSIONS_ROW_HEIGHT: f32 = 26.;
/// `.rendered-markdown p { margin: 0 0 16px }`.
pub const PARAGRAPH_GAP: f32 = 16.;
/// The welcome view: a 40 px icon 24 px above a 13 px semibold title.
pub const WELCOME_ICON: f32 = 40.;
pub const WELCOME_ICON_GAP: f32 = 24.;
/// Picker labels and secondary text (`fontSize.label1`).
pub const LABEL_FONT_SIZE: f32 = 12.;
/// `cornerRadius.small` / `.xSmall`.
pub const RADIUS_SMALL: f32 = 4.;
pub const RADIUS_XSMALL: f32 = 2.;
/// The editor font for code (VS Code's macOS default, Menlo 12 px).
pub const CODE_FONT: &str = "Menlo";
pub const CODE_FONT_SIZE: f32 = 12.;
pub const CODE_LINE_HEIGHT: f32 = 18.;
