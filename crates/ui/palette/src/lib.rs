//! Command palette: fuzzy filter over `PaletteItem`s and the modal view.
mod filter;
mod view;
pub use filter::{PaletteItem, filter};
pub use view::{CommandPalette, PaletteEvent, PaletteStyle};
