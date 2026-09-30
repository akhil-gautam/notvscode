//! The integrated terminal's model: a shell in a pseudoterminal, parsed into a grid by
//! `alacritty_terminal` (its PTY I/O thread, VT parser and scrollback), plus the parts of
//! xterm.js's behaviour that VS Code's terminal has on top of it. No UI dependencies:
//! `nv_terminal_view` draws a [`Terminal`] and feeds it keys.
mod launch;
mod process;
mod terminal;

pub use alacritty_terminal;
pub use launch::{Launch, LaunchContext, default_launch, launch_cwd};
pub use terminal::{
    DEFAULT_WORD_SEPARATORS, RawEvent, SpawnError, Terminal, TerminalEvent, TerminalOptions,
    TerminalSize,
};
