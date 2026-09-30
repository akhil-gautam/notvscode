//! The integrated terminal on screen: [`TerminalView`] (a gpui entity owning an
//! `nv_terminal::Terminal`) and its element, which paints the terminal's frame cell by cell
//! on the device-pixel grid xterm.js's WebGL renderer uses.
mod element;
pub mod style;
mod view;

pub use element::TerminalElement;
pub use style::TerminalStyle;
pub use view::{BLINK_INTERVAL, TerminalView, TerminalViewEvent};
