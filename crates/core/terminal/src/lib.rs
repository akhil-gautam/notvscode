//! The integrated terminal's model: a shell in a pseudoterminal, parsed into a grid by
//! `alacritty_terminal` (its PTY I/O thread, VT parser and scrollback), plus the parts of
//! xterm.js's behaviour that VS Code's terminal has on top of it. No UI dependencies:
//! `nv_terminal_view` draws a [`Terminal`] and feeds it keys.
pub mod colors;
pub mod frame;
pub mod input;
pub mod interact;
mod launch;
pub mod links;
pub mod metrics;
mod process;
pub mod profiles;
pub mod search;
pub mod shell_env;
mod skip_shell;
mod terminal;

pub use alacritty_terminal;
pub use launch::{Launch, LaunchContext, default_launch, launch_cwd};
pub use skip_shell::{DEFAULT_COMMANDS_TO_SKIP_SHELL, KeybindingMatch, SkipShell};
pub use terminal::{
    DEFAULT_WORD_SEPARATORS, Listener, Played, RawEvent, SpawnError, Terminal, TerminalEvent,
    TerminalOptions, TerminalSize,
};
