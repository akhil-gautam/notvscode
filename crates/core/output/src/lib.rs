//! The store behind the Output panel: named channels, each a read-only text, kept headless so
//! Git, the language servers, the agents and anything later can write to it without a UI and
//! so its bounds are tested. A channel is a ring of lines with a byte bound; the hub bounds
//! all channels together.
mod channel;
mod clock;
mod filter;

pub use channel::{
    Channel, ChannelGroup, ChannelId, ChannelInfo, ChannelKind, LINE_OVERHEAD, Line,
    MAX_CHANNEL_BYTES, MAX_LINE_BYTES, MAX_TOTAL_BYTES, OutputHub,
};
pub use clock::{LOG_LINE_FORMAT, format_log_line, format_log_line_at};
pub use filter::{Filter, LevelMask, parse};

/// wb.js `WE()`: 1 trace, 2 debug, 3 info, 4 warn, 5 error, 0 off. Labels `Ect()`: Trace,
/// Debug, Info, Warning, Error, Off.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogLevel {
    Trace = 1,
    Debug = 2,
    Info = 3,
    Warning = 4,
    Error = 5,
}

impl LogLevel {
    pub const ALL: [LogLevel; 5] = [
        LogLevel::Trace,
        LogLevel::Debug,
        LogLevel::Info,
        LogLevel::Warning,
        LogLevel::Error,
    ];

    pub fn label(self) -> &'static str {
        match self {
            LogLevel::Trace => "Trace",
            LogLevel::Debug => "Debug",
            LogLevel::Info => "Info",
            LogLevel::Warning => "Warning",
            LogLevel::Error => "Error",
        }
    }

    /// The word in a log line: `[info]`.
    pub fn tag(self) -> &'static str {
        match self {
            LogLevel::Trace => "trace",
            LogLevel::Debug => "debug",
            LogLevel::Info => "info",
            LogLevel::Warning => "warning",
            LogLevel::Error => "error",
        }
    }
}
