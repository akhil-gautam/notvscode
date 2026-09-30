//! What a terminal runs: the shell, its arguments, starting folder and environment.
use std::{collections::BTreeMap, path::PathBuf};

/// A resolved shell launch (VS Code `IShellLaunchConfig`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launch {
    /// The shell: an absolute path, or a name looked up on `PATH`.
    pub program: String,
    pub args: Vec<String>,
    /// The starting folder; `None` inherits the app's.
    pub cwd: Option<PathBuf>,
    /// Variables set on top of the inherited environment.
    pub env: BTreeMap<String, String>,
    /// Inherited variables to remove (`terminal.integrated.env.osx` entries set to `null`).
    pub env_remove: Vec<String>,
}

impl Launch {
    /// The command line VS Code quotes in its exit messages: the program, then each
    /// argument as ` '<arg>'`, joined by commas (`/bin/zsh '-l'`).
    pub fn command_line(&self) -> String {
        let args: Vec<String> = self.args.iter().map(|a| format!(" '{a}'")).collect();
        format!("{}{}", self.program, args.join(","))
    }
}
