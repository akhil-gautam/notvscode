//! Command palette: VS Code's command filter over `PaletteItem`s and the quick input view.
mod filter;
mod view;
pub use filter::{PaletteItem, PaletteMatch, filter, separators, word_filter};
pub use view::{
    COMMANDS_PREFIX, CommandPalette, KeybindingLabelStyle, PaletteEvent, PaletteMode, PaletteStyle,
    keycaps, list_max_height, widget_frame,
};
