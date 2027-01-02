//! [`Terminal`]: one shell in a pseudoterminal, or (for UI tests) an in-process terminal
//! whose output is fed by hand.
use crate::{Launch, colors::TerminalPalette, frame::resolve_index, process};
use alacritty_terminal::{
    event::{Event as AlacEvent, EventListener, WindowSize},
    event_loop::{EventLoop, EventLoopSender, Msg},
    grid::Dimensions,
    index::{Column, Line},
    sync::FairMutex,
    term::{Config, Term, cell::Flags},
    tty,
    vte::ansi::{CursorShape, CursorStyle, Processor, Rgb, StdSyncHandler},
};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use nv_settings::{TerminalCursorStyle, TerminalSettings};
use std::{
    borrow::Cow,
    collections::HashMap,
    fs::File,
    path::{Path, PathBuf},
    sync::Arc,
};

/// The grid size and the cell size in points (the PTY reports both to the process).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerminalSize {
    pub cols: u16,
    pub rows: u16,
    pub cell_width: f32,
    pub cell_height: f32,
}

impl TerminalSize {
    fn window_size(&self) -> WindowSize {
        WindowSize {
            num_lines: self.rows.max(1),
            num_cols: self.cols.max(1),
            cell_width: self.cell_width.round().max(1.0) as u16,
            cell_height: self.cell_height.round().max(1.0) as u16,
        }
    }
}

impl Dimensions for TerminalSize {
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }
    fn screen_lines(&self) -> usize {
        self.rows.max(1) as usize
    }
    fn columns(&self) -> usize {
        self.cols.max(2) as usize
    }
}

/// Emulation options that come from settings.
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalOptions {
    /// `terminal.integrated.scrollback`: lines kept above the screen.
    pub scrollback: usize,
    /// `terminal.integrated.wordSeparators`: where a double-click word selection stops.
    pub word_separators: String,
    /// `terminal.integrated.cursorStyle` / `cursorBlinking`, until the program changes them
    /// (DECSCUSR).
    pub cursor_style: TerminalCursorStyle,
    pub cursor_blinking: bool,
}

/// VS Code's default `terminal.integrated.wordSeparators`.
pub const DEFAULT_WORD_SEPARATORS: &str = " ()[]{}',\"`\u{2500}\u{2018}\u{2019}\u{201C}\u{201D}|";

impl Default for TerminalOptions {
    fn default() -> Self {
        Self {
            scrollback: 1000,
            word_separators: DEFAULT_WORD_SEPARATORS.to_string(),
            cursor_style: TerminalCursorStyle::Block,
            cursor_blinking: false,
        }
    }
}

impl TerminalOptions {
    pub fn from_settings(t: &TerminalSettings) -> Self {
        Self {
            scrollback: t.scrollback,
            word_separators: t.word_separators.clone(),
            cursor_style: t.cursor_style,
            cursor_blinking: t.cursor_blinking,
        }
    }

    fn config(&self) -> Config {
        Config {
            scrolling_history: self.scrollback,
            semantic_escape_chars: self.word_separators.clone(),
            default_cursor_style: CursorStyle {
                shape: match self.cursor_style {
                    TerminalCursorStyle::Block => CursorShape::Block,
                    TerminalCursorStyle::Line => CursorShape::Beam,
                    TerminalCursorStyle::Underline => CursorShape::Underline,
                },
                blinking: self.cursor_blinking,
            },
            ..Config::default()
        }
    }
}

/// What a terminal tells its view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalEvent {
    /// New content: repaint.
    Wakeup,
    /// The program set the title (OSC 0/2).
    Title(String),
    ResetTitle,
    Bell,
    /// The program asked to copy text (OSC 52).
    ClipboardStore(String),
    /// DECSCUSR changed whether the cursor blinks.
    CursorBlinkingChange,
    /// The shell exited, with its exit code (`None`: killed by a signal).
    Exited(Option<i32>),
}

/// An event from the terminal's parser, to pass to [`Terminal::handle`] on the thread that
/// owns the terminal.
pub struct RawEvent(AlacEvent);

/// Why a shell could not start, in VS Code's words (`launchFail.*`).
#[derive(Debug, thiserror::Error)]
pub enum SpawnError {
    #[error("Path to shell executable \"{0}\" does not exist")]
    ExecutableDoesNotExist(String),
    #[error("Path to shell executable \"{0}\" is not a file or a symlink")]
    ExecutableIsNotFile(String),
    #[error("Starting directory (cwd) \"{}\" does not exist", .0.display())]
    CwdDoesNotExist(PathBuf),
    #[error("Starting directory (cwd) \"{}\" is not a directory", .0.display())]
    CwdNotDirectory(PathBuf),
    /// nls 22351. Nothing was started.
    #[error("Cannot launch a terminal process in an untrusted workspace")]
    Untrusted,
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

/// Sends the parser's events to the terminal's owner.
#[derive(Clone)]
pub struct Listener(UnboundedSender<RawEvent>);

impl EventListener for Listener {
    fn send_event(&self, event: AlacEvent) {
        let _ = self.0.unbounded_send(RawEvent(event));
    }
}

enum Backend {
    /// A real shell: the I/O thread's channel and a copy of the PTY master (process queries).
    Pty {
        sender: EventLoopSender,
        master: File,
    },
    /// Output comes from [`Terminal::feed`]; input is recorded, or goes to who plays the
    /// program (an extension).
    Test {
        parser: Box<Processor>,
        written: Vec<u8>,
        to: Option<UnboundedSender<Played>>,
    },
}

/// What someone who plays a terminal's program hears of it.
#[derive(Clone, Debug, PartialEq)]
pub enum Played {
    Input(Vec<u8>),
    Size(TerminalSize),
}

pub struct Terminal {
    listener: Listener,
    /// The program's process id.
    pid: Option<u32>,
    /// The program is over and the next key ends the terminal too ([`Terminal::hold`]).
    held: bool,
    term: Arc<FairMutex<Term<Listener>>>,
    backend: Backend,
    events: Option<UnboundedReceiver<RawEvent>>,
    size: TerminalSize,
    palette: TerminalPalette,
    title: Option<String>,
    exit_code: Option<i32>,
    exited: bool,
}

/// Variables `alacritty_terminal` sets for its own windows; a notvscode terminal is not one.
const ALACRITTY_VARIABLES: [&str; 2] = ["ALACRITTY_WINDOW_ID", "WINDOWID"];

impl Terminal {
    /// Start `launch` in a new pseudoterminal of `size`. The shell and folder are checked
    /// first, like VS Code's `TerminalProcess._validateCwd` / `_validateExecutable`.
    pub fn spawn(
        launch: &Launch,
        size: TerminalSize,
        options: TerminalOptions,
    ) -> Result<Terminal, SpawnError> {
        // Workspace Trust first: a refused launch checks nothing and starts nothing.
        if launch.untrusted {
            return Err(SpawnError::Untrusted);
        }
        if let Some(cwd) = &launch.cwd {
            // Only a missing folder is reported; one that cannot be read goes on to the spawn.
            match std::fs::metadata(cwd) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    return Err(SpawnError::CwdDoesNotExist(cwd.clone()));
                }
                Ok(m) if !m.is_dir() => return Err(SpawnError::CwdNotDirectory(cwd.clone())),
                _ => {}
            }
        }
        // The launch's own PATH (the settings', or the login shell's) when it has one.
        let path = match launch.env.get("PATH") {
            Some(p) => Some(std::ffi::OsString::from(p)),
            None => std::env::var_os("PATH"),
        };
        let program = find_executable(&launch.program, path.as_deref(), launch.cwd.as_deref())?;
        // `env` removes variables and then execs the shell (same process). A name `env`
        // cannot take (empty, with `=` or NUL) is dropped rather than stop the shell.
        let valid = |name: &str| !name.is_empty() && !name.contains(['=', '\0']);
        let mut args = Vec::new();
        for name in ALACRITTY_VARIABLES
            .iter()
            .copied()
            .chain(launch.env_remove.iter().map(String::as_str))
            .filter(|n| valid(n))
        {
            args.push("-u".to_string());
            args.push(name.to_string());
        }
        args.push(program.to_string_lossy().into_owned());
        args.extend(launch.args.iter().cloned());
        let pty_options = tty::Options {
            shell: Some(tty::Shell::new("/usr/bin/env".into(), args)),
            working_directory: launch.cwd.clone(),
            drain_on_exit: true,
            env: launch
                .env
                .iter()
                .filter(|(k, v)| valid(k) && !v.contains('\0'))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect::<HashMap<_, _>>(),
        };
        let (tx, rx) = unbounded();
        let listener = Listener(tx);
        let term = Arc::new(FairMutex::new(Term::new(
            options.config(),
            &size,
            listener.clone(),
        )));
        if !launch.banner.is_empty() {
            Processor::<StdSyncHandler>::new().advance(&mut *term.lock(), launch.banner.as_bytes());
        }
        let pty = tty::new(&pty_options, size.window_size(), 0)?;
        let pid = pty.child().id();
        let master = pty.file().try_clone()?;
        let event_loop = EventLoop::new(term.clone(), listener.clone(), pty, true, false)?;
        let sender = event_loop.channel();
        event_loop.spawn();
        Ok(Terminal {
            listener,
            pid: Some(pid),
            held: false,
            term,
            backend: Backend::Pty { sender, master },
            events: Some(rx),
            size,
            palette: TerminalPalette::default(),
            title: None,
            exit_code: None,
            exited: false,
        })
    }

    /// A terminal with no process: [`Terminal::feed`] is its output and
    /// [`Terminal::take_written`] its input.
    pub fn new_test(size: TerminalSize, options: TerminalOptions) -> Terminal {
        let (tx, rx) = unbounded();
        let listener = Listener(tx);
        let term = Arc::new(FairMutex::new(Term::new(
            options.config(),
            &size,
            listener.clone(),
        )));
        Terminal {
            listener,
            pid: None,
            held: false,
            term,
            backend: Backend::Test {
                parser: Box::default(),
                written: Vec::new(),
                to: None,
            },
            events: Some(rx),
            size,
            palette: TerminalPalette::default(),
            title: None,
            exit_code: None,
            exited: false,
        }
    }

    /// A terminal whose program someone plays: its output is fed, its input goes to `to`.
    pub fn new_played(
        size: TerminalSize,
        options: TerminalOptions,
        to: UnboundedSender<Played>,
    ) -> Terminal {
        let mut terminal = Terminal::new_test(size, options);
        if let Backend::Test { to: played, .. } = &mut terminal.backend {
            *played = Some(to);
        }
        terminal
    }

    /// The program is over: the terminal stays with `message` under its output, and the next
    /// key sends [`TerminalEvent::Exited`] once more.
    pub fn hold(&mut self, message: &str) {
        self.held = true;
        // What the program turned on and can no longer turn off: the other screen, a hidden
        // cursor, reports of the mouse and of the focus.
        let over = "\x1b[?1049l\x1b[?25h\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1004l\x1b[0m";
        let text = format!("{over}{message}");
        Processor::<StdSyncHandler>::new().advance(&mut *self.term.lock(), text.as_bytes());
        self.listener.send_event(AlacEvent::Wakeup);
    }

    /// The process the terminal started; `None` for one without.
    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// Output for a test terminal (ignored by a real one).
    pub fn feed(&mut self, bytes: &[u8]) {
        if let Backend::Test { parser, .. } = &mut self.backend {
            parser.advance(&mut *self.term.lock(), bytes);
            self.listener.send_event(AlacEvent::Wakeup);
        }
    }

    /// A test terminal's program exits with `code` (ignored by a real one).
    pub fn simulate_exit(&mut self, code: Option<i32>) {
        if let Backend::Test { .. } = &self.backend {
            use std::os::unix::process::ExitStatusExt;
            let status = match code {
                Some(c) => std::process::ExitStatus::from_raw((c & 0xff) << 8),
                None => std::process::ExitStatus::from_raw(libc::SIGKILL),
            };
            self.listener.send_event(AlacEvent::ChildExit(status));
            self.listener.send_event(AlacEvent::Exit);
        }
    }

    /// What a test terminal's program was sent since the last call.
    pub fn take_written(&mut self) -> Vec<u8> {
        match &mut self.backend {
            Backend::Test { written, .. } => std::mem::take(written),
            Backend::Pty { .. } => Vec::new(),
        }
    }

    /// Send input to the program.
    pub fn write(&mut self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        if self.held && !bytes.is_empty() {
            self.held = false;
            self.listener.send_event(AlacEvent::Exit);
        }
        if bytes.is_empty() || self.exited {
            return;
        }
        match &mut self.backend {
            Backend::Pty { sender, .. } => {
                let _ = sender.send(Msg::Input(bytes));
            }
            Backend::Test { to: Some(to), .. } => {
                let _ = to.unbounded_send(Played::Input(bytes.into_owned()));
            }
            Backend::Test { written, .. } => written.extend_from_slice(&bytes),
        }
    }

    /// Resize the grid (reflowing it) and the PTY.
    pub fn resize(&mut self, size: TerminalSize) {
        if size == self.size {
            return;
        }
        self.size = size;
        self.term.lock().resize(size);
        match &self.backend {
            Backend::Pty { sender, .. } => {
                let _ = sender.send(Msg::Resize(size.window_size()));
            }
            Backend::Test { to: Some(to), .. } => {
                let _ = to.unbounded_send(Played::Size(size));
            }
            Backend::Test { .. } => {}
        }
    }

    pub fn size(&self) -> TerminalSize {
        self.size
    }

    /// Apply changed settings (scrollback, word separators, default cursor).
    pub fn set_options(&mut self, options: &TerminalOptions) {
        self.term.lock().set_options(options.config());
    }

    /// The colours the screen is drawn in and colour queries are answered with.
    pub fn set_palette(&mut self, palette: TerminalPalette) {
        self.palette = palette;
    }

    pub fn palette(&self) -> &TerminalPalette {
        &self.palette
    }

    /// The events stream, for a view that awaits it (taken once; afterwards
    /// [`Terminal::poll_events`] sees nothing). Pass each event to [`Terminal::handle`].
    pub fn take_events(&mut self) -> Option<UnboundedReceiver<RawEvent>> {
        self.events.take()
    }

    /// Handle every event that has arrived (tests and synchronous callers).
    pub fn poll_events(&mut self) -> Vec<TerminalEvent> {
        let mut raw = Vec::new();
        if let Some(rx) = &mut self.events {
            while let Ok(ev) = rx.try_recv() {
                raw.push(ev);
            }
        }
        raw.into_iter().filter_map(|ev| self.handle(ev)).collect()
    }

    /// Act on one parser event: answer the program's queries, remember the title and exit
    /// code, and return what the view needs to know.
    pub fn handle(&mut self, RawEvent(event): RawEvent) -> Option<TerminalEvent> {
        match event {
            AlacEvent::Wakeup => Some(TerminalEvent::Wakeup),
            AlacEvent::Title(title) => {
                self.title = Some(title.clone());
                Some(TerminalEvent::Title(title))
            }
            AlacEvent::ResetTitle => {
                self.title = None;
                Some(TerminalEvent::ResetTitle)
            }
            AlacEvent::Bell => Some(TerminalEvent::Bell),
            AlacEvent::ClipboardStore(_, text) => Some(TerminalEvent::ClipboardStore(text)),
            AlacEvent::CursorBlinkingChange => Some(TerminalEvent::CursorBlinkingChange),
            AlacEvent::PtyWrite(text) => {
                self.write(text.into_bytes());
                None
            }
            AlacEvent::TextAreaSizeRequest(format) => {
                let reply = format(self.size.window_size());
                self.write(reply.into_bytes());
                None
            }
            AlacEvent::ChildExit(status) => {
                self.exit_code = status.code();
                None
            }
            AlacEvent::Exit => {
                self.exited = true;
                Some(TerminalEvent::Exited(self.exit_code))
            }
            // OSC 4/10/11/12 queries: answer with the colour on screen.
            AlacEvent::ColorRequest(index, format) => {
                let c = self.with_term(|term| resolve_index(&self.palette, term.colors(), index));
                let reply = format(Rgb {
                    r: c.0,
                    g: c.1,
                    b: c.2,
                });
                self.write(reply.into_bytes());
                None
            }
            // Clipboard reads (OSC 52 paste) are off, like xterm.js's default; the mouse
            // cursor is not tracked.
            AlacEvent::ClipboardLoad(..) | AlacEvent::MouseCursorDirty => None,
        }
    }

    /// Run `f` on the locked grid.
    pub fn with_term<R>(&self, f: impl FnOnce(&Term<Listener>) -> R) -> R {
        f(&self.term.lock())
    }

    /// Run `f` on the locked grid, mutably (scrolling, selection).
    pub fn with_term_mut<R>(&self, f: impl FnOnce(&mut Term<Listener>) -> R) -> R {
        f(&mut self.term.lock())
    }

    /// The screen's text: each row with trailing blanks removed, trailing empty rows
    /// dropped, rows joined by `\n`.
    pub fn screen_text(&self) -> String {
        self.with_term(|term| {
            let grid = term.grid();
            let mut rows: Vec<String> = (0..grid.screen_lines())
                .map(|line| {
                    let row = &grid[Line(line as i32)];
                    let mut text = String::new();
                    for col in 0..grid.columns() {
                        let cell = &row[Column(col)];
                        if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                            continue;
                        }
                        text.push(cell.c);
                    }
                    text.trim_end().to_string()
                })
                .collect();
            while rows.last().is_some_and(String::is_empty) {
                rows.pop();
            }
            rows.join("\n")
        })
    }

    /// Lines scrolled off the top that are kept.
    pub fn history_size(&self) -> usize {
        self.with_term(|term| term.grid().history_size())
    }

    /// The title the program set, if any.
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// The shell has exited.
    pub fn has_exited(&self) -> bool {
        self.exited
    }

    /// The exit code, once the shell has exited (`None` also when a signal killed it).
    pub fn exit_code(&self) -> Option<i32> {
        self.exit_code
    }

    /// The foreground process's name (VS Code's `${process}`); `None` for a test terminal.
    pub fn process_name(&self) -> Option<String> {
        match &self.backend {
            Backend::Pty { master, .. } if !self.exited => process::foreground_name(master),
            _ => None,
        }
    }

    /// The foreground process's working directory; `None` for a test terminal.
    pub fn process_cwd(&self) -> Option<PathBuf> {
        match &self.backend {
            Backend::Pty { master, .. } if !self.exited => process::foreground_cwd(master),
            _ => None,
        }
    }
}

impl std::fmt::Debug for Terminal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Terminal")
            .field("size", &self.size)
            .field("title", &self.title)
            .field("exited", &self.exited)
            .finish_non_exhaustive()
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        // The I/O thread drops the PTY, which hangs up the shell (SIGHUP) and reaps it. A
        // shell that ignores SIGHUP is not reaped: the wait blocks that thread, which leaks
        // with the PTY until the shell exits (accepted).
        if let Backend::Pty { sender, .. } = &self.backend {
            let _ = sender.send(Msg::Shutdown);
        }
    }
}

/// VS Code `findExecutable`: a program with a folder is taken as it is (relative ones from
/// `cwd`), one without is looked up on `path`.
pub(crate) fn find_executable(
    program: &str,
    path: Option<&std::ffi::OsStr>,
    cwd: Option<&Path>,
) -> Result<PathBuf, SpawnError> {
    let check = |p: &Path| match std::fs::metadata(p) {
        Ok(m) if m.is_file() => Ok(p.to_path_buf()),
        Ok(_) => Err(SpawnError::ExecutableIsNotFile(program.to_string())),
        Err(_) => Err(SpawnError::ExecutableDoesNotExist(program.to_string())),
    };
    if program.contains('/') {
        let p = Path::new(program);
        return match cwd {
            Some(cwd) if p.is_relative() => check(&cwd.join(p)),
            _ => check(p),
        };
    }
    let dirs = path.map(std::env::split_paths).into_iter().flatten();
    nv_shell_env::search::find_in(dirs, Path::new(program), |p| p.is_file())
        .ok_or_else(|| SpawnError::ExecutableDoesNotExist(program.to_string()))
}
