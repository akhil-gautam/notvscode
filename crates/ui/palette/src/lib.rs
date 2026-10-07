//! Command palette: VS Code's command filter over `PaletteItem`s, and the quick input list
//! (`QuickPick`) every quick access provider and picker draws in.
mod filter;
mod quick_pick;
pub use filter::{PaletteItem, PaletteMatch, filter, filter_suggested, separators, word_filter};
pub use quick_pick::{
    DetailPart, Glyph, ItemButton, KeybindingLabelStyle, QUICK_INPUT_ROW_HEIGHT, QuickNavigate,
    QuickPick, QuickPickEvent, QuickPickItem, QuickPickStyle, ReleaseKey, keycaps, list_max_height,
    widget_frame,
};

/// `CommandsQuickAccessProvider.PREFIX`.
pub const COMMANDS_PREFIX: &str = ">";
