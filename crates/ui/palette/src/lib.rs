//! Command palette: VS Code's command filter over `PaletteItem`s, and the quick input list
//! (`QuickPick`) every quick access provider and picker draws in.
mod filter;
mod quick_pick;
pub use filter::{
    PaletteItem, PaletteMatch, filter, filter_suggested, fold_for_match, separators, word_filter,
};
pub use quick_pick::{
    DetailPart, Glyph, ItemButton, KeybindingLabelStyle, KeycapPaint, QUICK_INPUT_ROW_HEIGHT,
    QuickNavigate, QuickPick, QuickPickEvent, QuickPickItem, QuickPickStyle, ReleaseKey,
    keybinding_label, keycap_paint, keycaps, list_max_height, widget_frame,
};

/// `CommandsQuickAccessProvider.PREFIX`.
pub const COMMANDS_PREFIX: &str = ">";
