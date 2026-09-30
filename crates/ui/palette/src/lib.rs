//! Command palette: VS Code's command filter over `PaletteItem`s and the quick input view;
//! and the general quick input list (`QuickPick`) the other pickers are built on.
mod filter;
mod quick_pick;
mod view;
pub use filter::{PaletteItem, PaletteMatch, filter, separators, word_filter};
pub use quick_pick::{
    Glyph, QUICK_INPUT_MAX_ROWS, QUICK_INPUT_ROW_HEIGHT, QUICK_INPUT_WIDTH, QuickPick,
    QuickPickEvent, QuickPickItem, QuickPickStyle,
};
pub use view::{
    COMMANDS_PREFIX, CommandPalette, KeybindingLabelStyle, PaletteEvent, PaletteMode, PaletteStyle,
    keycaps, list_max_height, widget_frame,
};
