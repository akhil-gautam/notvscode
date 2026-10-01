//! Which language server serves which language, and where its program is. VS Code gets
//! these from extensions; notvscode builds them in. A server whose program is not found is
//! simply not started: the language keeps its syntax highlighting.
use crate::launch::ServerCommand;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// One language server: the languages it serves (VS Code language ids, which are also the
/// LSP `languageId`s) and the programs that run it, tried in order.
#[derive(Clone, Debug, PartialEq)]
pub struct ServerSpec {
    pub name: String,
    pub languages: Vec<String>,
    pub commands: Vec<ServerCommand>,
    pub initialization_options: Option<Value>,
    /// How long a request may go unanswered; [`crate::client::REQUEST_TIMEOUT`] when unset.
    pub request_timeout: Option<std::time::Duration>,
}

impl ServerSpec {
    pub fn new(name: &str, languages: &[&str], commands: &[(&str, &[&str])]) -> Self {
        Self {
            name: name.to_string(),
            languages: languages.iter().map(|l| l.to_string()).collect(),
            commands: commands
                .iter()
                .map(|(program, args)| ServerCommand {
                    program: program.into(),
                    args: args.iter().map(|a| a.to_string()).collect(),
                })
                .collect(),
            initialization_options: None,
            request_timeout: None,
        }
    }

    pub fn with_request_timeout(mut self, limit: std::time::Duration) -> Self {
        self.request_timeout = Some(limit);
        self
    }

    pub fn with_initialization_options(mut self, options: Value) -> Self {
        self.initialization_options = Some(options);
        self
    }

    pub fn serves(&self, language: &str) -> bool {
        self.languages.iter().any(|l| l == language)
    }
}

/// The table of servers. The first spec that serves a language wins.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Registry {
    pub specs: Vec<ServerSpec>,
}

impl Registry {
    /// The servers notvscode knows: the ones VS Code's language extensions start.
    pub fn builtin() -> Self {
        Self {
            specs: vec![
                ServerSpec::new("rust-analyzer", &["rust"], &[("rust-analyzer", &[])]),
                ServerSpec::new(
                    "TypeScript",
                    &[
                        "typescript",
                        "typescriptreact",
                        "javascript",
                        "javascriptreact",
                    ],
                    &[("typescript-language-server", &["--stdio"])],
                ),
                ServerSpec::new(
                    "Pyright",
                    &["python"],
                    &[
                        ("basedpyright-langserver", &["--stdio"]),
                        ("pyright-langserver", &["--stdio"]),
                    ],
                ),
                ServerSpec::new("gopls", &["go"], &[("gopls", &[])]),
                ServerSpec::new(
                    "clangd",
                    &["c", "cpp", "objective-c", "objective-cpp"],
                    &[("clangd", &[])],
                ),
                // VS Code's JSON extension asks its server for formatting this way.
                ServerSpec::new(
                    "JSON",
                    &["json", "jsonc"],
                    &[
                        ("vscode-json-language-server", &["--stdio"]),
                        ("vscode-json-languageserver", &["--stdio"]),
                    ],
                )
                .with_initialization_options(serde_json::json!({ "provideFormatter": true })),
            ],
        }
    }

    /// The index of the spec serving `language`.
    pub fn spec_for(&self, language: &str) -> Option<usize> {
        self.specs.iter().position(|s| s.serves(language))
    }
}

/// Where programs are looked up. An app started from the Dock gets launchd's short `PATH`,
/// so the usual install directories are searched after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchPath {
    Dirs(Vec<PathBuf>),
    /// Every program resolves to its own name (tests, with a launcher that runs servers in
    /// process).
    Verbatim,
    /// The `PATH` of the login shell once it has been read, until then the process's own
    /// (see [`crate::shell_env`]). Never waits.
    Login(std::sync::Arc<crate::shell_env::LoginEnv>),
}

impl SearchPath {
    /// `$PATH`, then the install directories of rustup, Homebrew, Go, npm, pip and Volta.
    pub fn from_env() -> Self {
        Self::with_path(std::env::var_os("PATH"))
    }

    fn with_path(path: Option<std::ffi::OsString>) -> Self {
        let mut all: Vec<PathBuf> = path
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            for d in [
                ".cargo/bin",
                "go/bin",
                ".local/bin",
                ".npm-global/bin",
                ".volta/bin",
                ".bun/bin",
            ] {
                all.push(home.join(d));
            }
        }
        for d in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
            all.push(PathBuf::from(d));
        }
        let mut dirs = Vec::new();
        for d in all {
            if !dirs.contains(&d) {
                dirs.push(d);
            }
        }
        SearchPath::Dirs(dirs)
    }

    /// The app's search path: the login shell's `PATH` (see [`crate::shell_env`]) in place
    /// of the process's once the shell has been read. Does not wait for it.
    pub fn from_login_env() -> Self {
        SearchPath::Login(crate::shell_env::global().clone())
    }

    /// Follow `env`.
    pub fn login(env: std::sync::Arc<crate::shell_env::LoginEnv>) -> Self {
        SearchPath::Login(env)
    }

    /// Whether this path still waits for the login shell to be read.
    pub fn pending(&self) -> bool {
        matches!(self, SearchPath::Login(env) if !env.finished())
    }

    /// The directories to look in now.
    fn dirs(&self) -> Vec<PathBuf> {
        match self {
            SearchPath::Dirs(dirs) => dirs.clone(),
            SearchPath::Verbatim => Vec::new(),
            SearchPath::Login(env) => {
                let login = env
                    .captured()
                    .and_then(|env| env.iter().find(|(k, _)| k == "PATH"))
                    .map(|(_, v)| std::ffi::OsString::from(v));
                match Self::with_path(login.or_else(|| std::env::var_os("PATH"))) {
                    SearchPath::Dirs(dirs) => dirs,
                    _ => Vec::new(),
                }
            }
        }
    }

    /// The full path of `program` (an absolute path is checked as is).
    pub fn find(&self, program: &Path) -> Option<PathBuf> {
        match self {
            SearchPath::Verbatim => Some(program.to_path_buf()),
            _ => {
                if program.is_absolute() {
                    return is_executable(program).then(|| program.to_path_buf());
                }
                self.dirs()
                    .iter()
                    .map(|d| d.join(program))
                    .find(|p| is_executable(p))
            }
        }
    }

    /// The first of `spec`'s commands whose program is found, with the program's full path.
    pub fn resolve(&self, spec: &ServerSpec) -> Option<ServerCommand> {
        spec.commands.iter().find_map(|c| {
            self.find(&c.program).map(|program| ServerCommand {
                program,
                args: c.args.clone(),
            })
        })
    }
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}
