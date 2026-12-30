//! The agent panel's state: which agent, the conversation (a thread, live in an
//! [`AgentSession`] once the user sends), the input, and the actions VS Code's chat commands
//! run. The session's inputs are pumped on the UI thread; documents open in editors are
//! reached through the shell's [`Documents`].
use crate::{
    chats::{
        Chat, ChatId, ChatRow, ChatStatus, Conversation, Finished, MAX_FINISHED_CHATS,
        MAX_KEPT_CHATS, MAX_LIVE_CHATS, Queued, TOO_MANY_CHATS, TOO_MANY_KEPT,
    },
    colors::ChatColors,
    input::{ChatInput, ChatInputEvent, ChatInputStyle},
    launcher::{Agents, Detection, Launcher},
    pickers::OpenMenu,
};
use gpui::{
    App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, Global, ScrollHandle,
    Subscription, Task, WeakEntity, Window, px,
};
use nv_agent_host::{
    AgentSession, HostDelegate, HostEvent, Input, PermissionChoice, QUIT_GRACE, Status, ThreadClaim,
};
use nv_chat::{
    attachment::{Attachment, AttachmentSet, TextPos},
    markdown::Block,
};
use nv_keymap::ContextKeys;
use nv_text::TextEdit;
use nv_threads::{NoticeLevel, Thread, ThreadStore, ThreadSummary, now_ms};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

/// Parsed markdown by (entry, block): the text length it was parsed at, the blocks.
pub(crate) type MarkdownCache = HashMap<(usize, usize), (usize, Rc<Vec<Block>>)>;

/// The app's panels, stopped together when it quits ([`stop_on_quit`]).
#[derive(Default)]
struct QuitList(Vec<WeakEntity<AgentPanel>>);

impl Global for QuitList {}

/// Stop this panel's agent when the app quits (cmd+q, the Quit menu, the system logging out),
/// before it exits: nothing is left running to finish that later. All panels quit together.
fn stop_on_quit(cx: &mut Context<AgentPanel>) {
    if !cx.has_global::<QuitList>() {
        cx.set_global(QuitList::default());
        App::on_app_quit(cx, |cx| {
            stop_all(cx);
            async {}
        })
        .detach();
    }
    let me = cx.weak_entity();
    let list = &mut cx.global_mut::<QuitList>().0;
    list.retain(|p| p.upgrade().is_some());
    list.push(me);
}

/// Every panel's agent is told to exit first; then they share one grace, so a quit with
/// several windows waits one grace, not one per window.
fn stop_all(cx: &mut App) {
    let panels: Vec<Entity<AgentPanel>> = cx
        .try_global::<QuitList>()
        .map(|l| l.0.iter().filter_map(WeakEntity::upgrade).collect())
        .unwrap_or_default();
    for p in &panels {
        p.update(cx, |p, _| {
            for chat in p.chats_mut() {
                if let Some(s) = chat.session_mut() {
                    s.shutdown();
                }
            }
        });
    }
    let deadline = Instant::now() + QUIT_GRACE;
    for p in &panels {
        p.update(cx, |p, _| {
            for chat in p.chats_mut() {
                if let Some(s) = chat.session_mut() {
                    s.stop_by(deadline);
                }
            }
        });
    }
}

/// The quit path, for tests: every panel's chats are stopped as on cmd+q.
#[doc(hidden)]
pub fn stop_all_for_test(cx: &mut App) {
    stop_all(cx);
}

/// How often a running turn re-renders on its own (terminal output streams in without
/// session input).
const TICK: Duration = Duration::from_millis(500);

/// The editors, as the shell has them.
pub trait Documents {
    /// The text of `path` if it is open in an editor (unsaved changes included).
    fn open_text(&self, path: &Path, cx: &App) -> Option<String>;
    /// The text of `start..end` of `path` if it is open in an editor (unsaved changes
    /// included), read only when it is at most `max_bytes` (else `Some(None)`); `None` when
    /// it is not open.
    fn open_range(
        &self,
        _path: &Path,
        _start: TextPos,
        _end: TextPos,
        _max_bytes: usize,
        _cx: &App,
    ) -> Option<Option<String>> {
        None
    }
    /// Apply `edits` to the open document for `path`, and save it.
    fn edit_open(&self, path: &Path, edits: &[TextEdit], cx: &mut App) -> Result<(), String>;
    /// [`Documents::edit_open`] for the user's own Undo: a refusal is worded for the user.
    fn edit_open_for_review(
        &self,
        path: &Path,
        edits: &[TextEdit],
        cx: &mut App,
    ) -> Result<(), String> {
        self.edit_open(path, edits, cx)
    }
    /// The open editor for `path` has unsaved changes.
    fn is_dirty(&self, _path: &Path, _cx: &App) -> bool {
        false
    }
    /// These files changed on disk: reload their editors.
    fn reload(&self, paths: &[PathBuf], cx: &mut App);
    /// The agent's changes to these files are decided (kept or undone).
    fn settled(&self, _paths: &[PathBuf], _cx: &mut App) {}
    /// Show `path` in an editor, at `line` (1-based) when given.
    fn open(&self, path: &Path, line: Option<u32>, window: &mut Window, cx: &mut App);
    /// Open the folder `path` (a chat's worktree) in a window of its own.
    fn open_folder(&self, _path: &Path, _window: &mut Window, _cx: &mut App) {}
    /// The workspace's files matching `query`, best first, at most `limit` (the `#` / `@`
    /// picker). The shell asks its quick-open index (pre-audit T15-07).
    fn workspace_files(&self, _query: &str, _limit: usize, _cx: &App) -> Vec<PathBuf> {
        Vec::new()
    }
    /// The focused editor's non-empty selection, as an attachment.
    fn active_selection(&self, _cx: &App) -> Option<Attachment> {
        None
    }
    /// The active editor's file.
    fn active_file(&self, _cx: &App) -> Option<PathBuf> {
        None
    }
    /// The problems of `path` (every file's when `None`), one line each: `12:5 error: …`.
    fn problems(&self, _path: Option<&Path>, _cx: &App) -> Vec<String> {
        Vec::new()
    }
    /// MCP server definitions for a starting session, plus any load notices and whether
    /// workspace `.vscode/mcp.json` needs Workspace Trust (pre-audit T17-04, T18-03).
    fn mcp_servers(&self, _cx: &App) -> nv_agent_host::mcp::McpLoad {
        nv_agent_host::mcp::McpLoad::default()
    }
}

/// No editors: everything goes to disk.
pub struct NoEditors;

impl Documents for NoEditors {
    fn open_text(&self, _: &Path, _: &App) -> Option<String> {
        None
    }
    fn edit_open(&self, path: &Path, _: &[TextEdit], _: &mut App) -> Result<(), String> {
        Err(format!("{} is not open", path.display()))
    }
    fn reload(&self, _: &[PathBuf], _: &mut App) {}
    fn open(&self, _: &Path, _: Option<u32>, _: &mut Window, _: &mut App) {}
}

/// [`Documents`] as the session's [`HostDelegate`].
pub(crate) struct Delegate<'a> {
    docs: &'a dyn Documents,
    cx: &'a mut App,
}

pub(crate) fn delegate<'a>(docs: &'a dyn Documents, cx: &'a mut App) -> Delegate<'a> {
    Delegate { docs, cx }
}

impl HostDelegate for Delegate<'_> {
    fn open_text(&mut self, path: &Path) -> Option<String> {
        self.docs.open_text(path, self.cx)
    }
    fn edit_open(&mut self, path: &Path, edits: &[TextEdit]) -> Result<(), String> {
        self.docs.edit_open(path, edits, self.cx)
    }
    fn edit_open_for_review(&mut self, path: &Path, edits: &[TextEdit]) -> Result<(), String> {
        self.docs.edit_open_for_review(path, edits, self.cx)
    }
    fn is_dirty(&mut self, path: &Path) -> bool {
        self.docs.is_dirty(path, self.cx)
    }
}

/// What a message's attachments are read from: a selection's text from its open document
/// (unsaved changes included), as the agent's own reads are ([`HostDelegate::open_text`]);
/// the rest, and a selection of a closed file, from disk.
struct OpenFiles<'a> {
    docs: &'a dyn Documents,
    cx: &'a App,
}

impl nv_agent_host::attach::Files for OpenFiles<'_> {
    fn len(&self, path: &Path) -> std::io::Result<u64> {
        nv_agent_host::attach::Disk.len(path)
    }
    fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        nv_agent_host::attach::Disk.read(path)
    }
    fn read_range(
        &self,
        path: &Path,
        start: TextPos,
        end: TextPos,
        max_bytes: usize,
    ) -> std::io::Result<Option<String>> {
        match self.docs.open_range(path, start, end, max_bytes, self.cx) {
            Some(text) => Ok(text),
            None => nv_agent_host::attach::Disk.read_range(path, start, end, max_bytes),
        }
    }
}

/// Send `message` in `session`, its selections read through `docs`.
fn prompt(
    session: &mut AgentSession,
    message: &Queued,
    docs: &dyn Documents,
    cx: &App,
) -> Result<Vec<String>, nv_agent_host::PromptError> {
    session.prompt_with_files(&message.text, &message.attachments, &OpenFiles { docs, cx })
}

/// What the panel shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Chat,
    History,
    /// The chats' session worktrees ([`AgentPanel::show_worktrees`]).
    Worktrees,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentPanelEvent {
    /// The panel's state changed in a way the workbench's context keys see.
    ContextChanged,
    /// A chat could not start because the window is not trusted (Workspace Trust): the
    /// shell may ask the user to trust it.
    TrustRequired,
    /// Workspace `.vscode/mcp.json` defines MCP servers while the window is untrusted
    /// (VS Code 1.143.0 nls 21947; pre-audit T17-04).
    McpTrustRequired,
    /// A user-visible warning notification (e.g. Codex MCP env conflict or dropped headers).
    Warning(String),
}

/// nls 10220: what a chat says when the window is not trusted.
pub const UNTRUSTED_NOTICE: &str =
    "AI features are currently only supported in trusted workspaces.";

/// A new chat's first message, waiting for the chat's worktree (made off the UI thread).
struct Preparing {
    /// Which preparation this is: a result for another (a replaced or stopped chat's) is
    /// dropped.
    generation: u64,
    message: Queued,
}

/// A panel-level notice (the agent could not start): shown under the transcript.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelNotice {
    pub level: NoticeLevel,
    pub text: String,
}

/// Builds the hover tooltip for a panel button from its tooltip text (same pattern as
/// `nv_palette::QuickPick::set_tooltip`).
pub type TooltipBuilder = Rc<dyn Fn(&str, &mut App) -> gpui::AnyView>;

pub struct AgentPanel {
    pub(crate) focus_handle: FocusHandle,
    pub(crate) colors: ChatColors,
    pub(crate) tooltip: Option<TooltipBuilder>,
    pub(crate) input: Entity<ChatInput>,
    pub(crate) agents: Option<Agents>,
    /// The agent the picker shows; the first installed one until the user picks.
    pub(crate) agent_id: Option<String>,
    launcher: Rc<dyn Launcher>,
    docs: Rc<dyn Documents>,
    store: Option<ThreadStore>,
    cwd: PathBuf,
    /// The window's workspace folders, when the shell says ([`AgentPanel::set_workspace`]).
    workspace: Option<Vec<PathBuf>>,
    /// The chat the panel shows.
    pub(crate) current: Chat,
    /// Chats the user moved away from while they ran, in park order; and finished ones kept
    /// for their pending Keep / Undo (their agents shut down).
    pub(crate) background: Vec<Chat>,
    /// Background chats that finished with nothing to review, newest last (capped).
    finished: Vec<Finished>,
    /// The last [`ChatId`] handed out.
    next_chat: u64,
    pub(crate) notices: Vec<PanelNotice>,
    /// The cwd is a git repository a worktree can branch from ([`AgentPanel::detect_worktrees`]).
    pub(crate) worktrees: bool,
    /// New chats start in a worktree of their own (the isolation picker).
    pub(crate) isolate: bool,
    /// Agents are being looked for ([`AgentPanel::detect_agents`]).
    detecting: bool,
    /// The panel finds its agents itself ([`AgentPanel::detect_agents`] was asked for), so it
    /// looks again; one given its agents ([`AgentPanel::set_agents`]) keeps them.
    detects_agents: bool,
    detection: Detection,
    /// When agents were last looked for.
    detected_at: Option<Instant>,
    /// Approve-everything modes the user confirmed this session ([`AgentPanel::pick`]).
    pub(crate) enabled_modes: HashSet<String>,
    /// [`AgentPanel::detect_worktrees`] was asked for: a new cwd is checked again.
    detects_worktrees: bool,
    /// The cwd's repository check has answered.
    pub(crate) worktrees_checked: bool,
    /// The window is trusted (Workspace Trust). While it is not, no chat starts and no `git`
    /// runs in the folder (a repository's own configuration can run programs).
    trusted: bool,
    /// A new chat's worktree is being made (off the UI thread); its message is sent after.
    preparing: Option<Preparing>,
    /// Worktree preparations started, numbering them.
    preparations: u64,
    /// A preparation stopped before its worktree was made: (generation, thread id). Sending
    /// again in that chat waits for it instead of asking git for the same branch twice.
    stopped_preparation: Option<(u64, String)>,
    /// Why the worktree could not be made, shown once the chat starts without it.
    worktree_warning: Option<PanelNotice>,
    pub(crate) page: Page,
    pub(crate) worktree_page: crate::worktrees_ui::WorktreePage,
    pub(crate) scroll: ScrollHandle,
    pub(crate) drawn_permission: RefCell<Option<(String, u64)>>,
    pub(crate) confirmation_scrolls: RefCell<HashMap<(usize, usize), ScrollHandle>>,
    /// Working sections the user folded or unfolded, by (entry, block).
    pub(crate) expanded: HashMap<(usize, usize), bool>,
    pub(crate) markdown_cache: RefCell<MarkdownCache>,
    /// The todo list above the input shows every item (else just the current one).
    pub(crate) plan_expanded: bool,
    pub(crate) working_set_expanded: bool,
    /// Changed files whose hunks the working set lists.
    pub(crate) hunks_open: HashSet<PathBuf>,
    /// The picker menu that is open.
    pub(crate) menu: Option<OpenMenu>,
    /// The history page's list (`None` until loaded).
    pub(crate) history: Option<Vec<ThreadSummary>>,
    /// The sessions list beside the chat.
    pub(crate) sessions: crate::sessions::Sessions,
    /// The next message's attachments (the pills in the input).
    pub(crate) attachments: AttachmentSet,
    /// The `#` / `@` picker, while open.
    pub(crate) mention_state: Option<crate::attach_ui::MentionState>,
    /// The mention (by its start) the user closed the picker on: it stays closed for it.
    pub(crate) mention_dismissed: Option<usize>,
    /// The `/` menu, while open.
    pub(crate) slash_state: Option<crate::slash::SlashState>,
    /// The user closed the `/` menu: it stays closed while the text is a command name.
    pub(crate) slash_dismissed: bool,
    /// The last agent's slash commands, by agent id, for its next chat.
    pub(crate) slash_cache: Option<(String, Vec<nv_agent_host::commands::SlashCommand>)>,
    /// Focus is in the panel, and in its input ([`AgentPanel::watch_focus`]).
    in_chat: bool,
    in_input: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<AgentPanelEvent> for AgentPanel {}

pub(crate) fn input_style(c: &ChatColors) -> ChatInputStyle {
    ChatInputStyle {
        foreground: c.input_foreground,
        placeholder: c.placeholder,
        selection: c.selection,
        cursor: c.cursor,
    }
}

/// `this.update` from one of the panel's tasks. A task can resume while AppKit runs a
/// nested run loop with the app borrowed, where `WeakEntity::update` panics; this waits the
/// busy app out (a frame) instead. `None` when the panel is gone.
pub(crate) async fn update_panel<R>(
    this: &WeakEntity<AgentPanel>,
    cx: &mut gpui::AsyncApp,
    update: impl FnOnce(&mut AgentPanel, &mut Context<AgentPanel>) -> R,
) -> Option<R> {
    nv_widgets::busy::update_app_when_free(cx, |cx| this.update(cx, update).ok()).await
}

impl AgentPanel {
    pub fn new(
        colors: ChatColors,
        cwd: PathBuf,
        store: Option<ThreadStore>,
        launcher: Rc<dyn Launcher>,
        docs: Rc<dyn Documents>,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| ChatInput::new("", input_style(&colors), cx));
        let sub = cx.subscribe(
            &input,
            |this: &mut Self, _, ev: &ChatInputEvent, cx| match ev {
                ChatInputEvent::Changed => {
                    this.update_mention(cx);
                    this.update_slash(cx);
                    cx.emit(AgentPanelEvent::ContextChanged);
                    cx.notify();
                }
                ChatInputEvent::Moved => {
                    this.update_mention(cx);
                    this.update_slash(cx);
                }
                ChatInputEvent::Submit => this.submit(cx),
                ChatInputEvent::BackspaceWhenEmpty => {
                    if let Some(last) = this.attachments.len().checked_sub(1) {
                        this.remove_attachment(last, cx);
                    }
                }
                ChatInputEvent::PasteImage { mime, data } => {
                    this.paste_image(mime.clone(), data.clone(), cx)
                }
                ChatInputEvent::UnsupportedImage => {
                    this.notice(
                        NoticeLevel::Warning,
                        crate::attach_ui::UNSUPPORTED_IMAGE.to_string(),
                    );
                    cx.notify();
                }
            },
        );
        stop_on_quit(cx);
        let thread = Thread::new(cwd.clone(), now_ms());
        AgentPanel {
            focus_handle: cx.focus_handle(),
            colors,
            tooltip: None,
            input,
            agents: None,
            agent_id: None,
            launcher,
            docs,
            store,
            cwd,
            current: Chat::idle(ChatId(1), thread),
            background: Vec::new(),
            finished: Vec::new(),
            next_chat: 1,
            notices: Vec::new(),
            worktrees: false,
            isolate: false,
            detects_worktrees: false,
            worktrees_checked: false,
            trusted: true,
            preparing: None,
            preparations: 0,
            stopped_preparation: None,
            enabled_modes: HashSet::new(),
            detecting: false,
            detects_agents: false,
            detection: Detection::default(),
            detected_at: None,
            workspace: None,
            worktree_warning: None,
            page: Page::Chat,
            worktree_page: Default::default(),
            scroll: ScrollHandle::new(),
            drawn_permission: RefCell::new(None),
            confirmation_scrolls: RefCell::new(HashMap::new()),
            expanded: HashMap::new(),
            markdown_cache: RefCell::new(HashMap::new()),
            plan_expanded: false,
            working_set_expanded: false,
            hunks_open: HashSet::new(),
            menu: None,
            history: None,
            sessions: Default::default(),
            attachments: AttachmentSet::default(),
            mention_state: None,
            mention_dismissed: None,
            slash_state: None,
            slash_dismissed: false,
            slash_cache: None,
            in_chat: false,
            in_input: false,
            _subs: vec![sub],
        }
    }

    /// How a button's hover tooltip is drawn (injected by the shell).
    pub fn set_tooltip(&mut self, build: TooltipBuilder) {
        self.tooltip = Some(build);
    }

    /// Find the installed agents in the background ([`Agents::detect`]), and whether chats
    /// can have worktrees. When the login shell's capture ends after detection stopped
    /// waiting for it, they are looked for again with its `PATH`; so they are when the window
    /// is activated (a CLI installed meanwhile), as VS Code refreshes its agents.
    pub fn detect_agents(&mut self, cx: &mut Context<Self>) {
        self.detects_agents = true;
        self.refresh_agents(cx);
        self.detect_worktrees(cx);
    }

    /// How [`AgentPanel::detect_agents`] looks (tests: only where their fakes are).
    pub fn set_detection(&mut self, detection: Detection) {
        self.detection = detection;
    }

    fn refresh_agents(&mut self, cx: &mut Context<Self>) {
        if self.detecting {
            return;
        }
        self.detecting = true;
        self.detected_at = Some(Instant::now());
        let detection = self.detection.clone();
        let again = detection.clone();
        let task = cx.background_spawn(async move {
            (Agents::detect_with(&detection), Agents::capture_pending())
        });
        cx.spawn(async move |this, cx| {
            let (agents, late) = task.await;
            update_panel(&this, cx, |this, cx| this.set_agents(agents, cx)).await;
            if late {
                let again = cx
                    .background_spawn(async move { Agents::detect_after_capture(&again) })
                    .await;
                update_panel(&this, cx, |this, cx| this.set_agents(again, cx)).await;
            }
            update_panel(&this, cx, |this, _| this.detecting = false).await;
        })
        .detach();
    }

    /// Find out in the background whether the cwd is a repository a chat's worktree can
    /// branch from; the isolation picker shows once it is.
    pub fn detect_worktrees(&mut self, cx: &mut Context<Self>) {
        self.detects_worktrees = true;
        if !self.trusted {
            self.worktrees = false;
            return;
        }
        let cwd = self.cwd.clone();
        let checked = cwd.clone();
        let task = cx.background_spawn(async move { nv_agent_host::worktree_available(&checked) });
        cx.spawn(async move |this, cx| {
            let available = task.await;
            update_panel(&this, cx, |this, cx| {
                // The folder may have changed meanwhile; its own check decides then.
                if this.cwd == cwd {
                    this.worktrees = available;
                    this.worktrees_checked = true;
                    cx.notify();
                }
            })
            .await;
        })
        .detach();
    }

    /// Workspace Trust changed. Losing trust stops the running chat (its thread stays) and
    /// the repository checks; gaining it looks for the repository again.
    pub fn set_trusted(&mut self, trusted: bool, cx: &mut Context<Self>) {
        if self.trusted == trusted {
            return;
        }
        self.trusted = trusted;
        if trusted {
            self.notices.retain(|n| n.text != UNTRUSTED_NOTICE);
            if self.detects_worktrees {
                self.detect_worktrees(cx);
            }
        } else {
            self.worktrees = false;
            self.worktrees_checked = false;
            self.isolate = false;
            self.preparing = None;
            // Every chat, not only the one shown: no agent keeps working in a window that
            // lost Workspace Trust (pre-audit T10-05). Edits still awaiting review survive.
            self.stop_foreground_session_keeping_review();
            self.stop_background(cx);
        }
        cx.notify();
    }

    /// The folder agents work in changed (the window opened or closed a folder): start
    /// over with an empty chat there, as VS Code's window reload does. Earlier chats stay in
    /// the history.
    pub fn set_cwd(&mut self, cwd: PathBuf, cx: &mut Context<Self>) {
        if cwd == self.cwd {
            return;
        }
        self.cwd = cwd;
        self.worktrees = false;
        self.worktrees_checked = false;
        // A new folder's chats start in the workspace until the user picks otherwise.
        self.isolate = false;
        if self.detects_worktrees {
            self.detect_worktrees(cx);
        }
        // Every chat stops: none keeps editing the folder the window left (T10-05). A chat
        // with edits to review is kept (parked by `clear_thread`) with its review intact.
        self.stop_foreground_session_keeping_review();
        self.stop_background(cx);
        self.clear_thread(cx);
    }

    /// The folders open in the window (none: no folder is). Sessions started after this keep
    /// to them ([`AgentSession::set_workspace`]).
    pub fn set_workspace(&mut self, folders: Vec<PathBuf>) {
        self.workspace = Some(folders);
    }

    pub fn workspace(&self) -> Option<&[PathBuf]> {
        self.workspace.as_deref()
    }

    pub fn set_agents(&mut self, agents: Agents, cx: &mut Context<Self>) {
        // A second look at the same agents.json says its problems once.
        let known = self.agents.as_ref().map(|a| a.warnings.clone());
        for w in agents
            .warnings
            .iter()
            .filter(|w| known.as_ref().is_none_or(|k| !k.contains(w)))
        {
            self.notices.push(PanelNotice {
                level: NoticeLevel::Warning,
                text: format!("agents.json: {w}"),
            });
        }
        let keep = self
            .agent_id
            .as_deref()
            .is_some_and(|id| agents.get(id).is_some_and(|a| a.installed()));
        if !keep {
            self.agent_id = agents.installed().next().map(|a| a.spec.id.clone());
        }
        self.agents = Some(agents);
        self.update_placeholder(cx);
        cx.emit(AgentPanelEvent::ContextChanged);
        cx.notify();
    }

    pub fn set_colors(&mut self, colors: ChatColors, cx: &mut Context<Self>) {
        self.colors = colors;
        self.input
            .update(cx, |i, cx| i.set_style(input_style(&colors), cx));
        cx.notify();
    }

    pub fn input(&self) -> &Entity<ChatInput> {
        &self.input
    }

    pub fn thread(&self) -> &Thread {
        self.current.thread()
    }

    pub fn session(&self) -> Option<&AgentSession> {
        self.current.session()
    }

    pub(crate) fn session_mut(&mut self) -> Option<&mut AgentSession> {
        self.current.session_mut()
    }

    /// The foreground chat's id (tests: a new chat never reuses one).
    #[doc(hidden)]
    pub fn current_chat_id(&self) -> ChatId {
        self.current.id
    }

    fn next_chat_id(&mut self) -> ChatId {
        self.next_chat += 1;
        ChatId(self.next_chat)
    }

    /// The current chat, then the background ones.
    pub(crate) fn chats_mut(&mut self) -> impl Iterator<Item = &mut Chat> {
        std::iter::once(&mut self.current).chain(self.background.iter_mut())
    }

    /// Chat `id`: the current one, else a background one.
    pub(crate) fn chat_mut(&mut self, id: ChatId) -> Option<&mut Chat> {
        self.chats_mut().find(|c| c.id == id)
    }

    /// How many worktree preparations this panel has started: a message sent again after a
    /// stop waits for the one under way instead of starting another.
    pub fn worktree_preparations(&self) -> u64 {
        self.preparations
    }

    pub fn notices(&self) -> &[PanelNotice] {
        &self.notices
    }

    pub fn page(&self) -> Page {
        self.page
    }

    /// The window is trusted (Workspace Trust): chats may start and git may run.
    pub fn trusted(&self) -> bool {
        self.trusted
    }

    pub(crate) fn docs(&self) -> Rc<dyn Documents> {
        self.docs.clone()
    }

    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    pub fn store(&self) -> Option<&ThreadStore> {
        self.store.as_ref()
    }

    /// The agents found so far ([`AgentPanel::detect_agents`]); `None` until the first look.
    pub fn agents(&self) -> Option<&Agents> {
        self.agents.as_ref()
    }

    /// The agent the picker shows.
    pub fn agent(&self) -> Option<&nv_agents::Detected> {
        let id = self.agent_id.as_deref()?;
        self.agents.as_ref()?.get(id)
    }

    /// A turn is running (from the user's message until the agent ends it).
    pub fn is_busy(&self) -> bool {
        self.preparing.is_some() || self.session().is_some_and(|s| s.is_busy())
    }

    /// The current chat or a background one is running a turn (a folder change asks first).
    pub fn any_busy(&self) -> bool {
        self.is_busy()
            || self
                .background
                .iter()
                .any(|c| c.is_live() && c.session().is_some_and(|s| s.is_busy()))
    }

    /// Chats kept in the background (parked, or finished with edits to review).
    pub fn background_chats(&self) -> usize {
        self.background.len()
    }

    /// Parsed markdown blocks cached for the transcript (tests: a swap clears them).
    #[doc(hidden)]
    pub fn markdown_cache_len(&self) -> usize {
        self.markdown_cache.borrow().len()
    }

    /// Sessions whose agent is still running, in every chat.
    #[doc(hidden)]
    pub fn live_sessions(&self) -> usize {
        std::iter::once(&self.current)
            .chain(&self.background)
            .filter(|c| c.is_live())
            .count()
    }

    /// The foreground chat if it is live, then the background chats in park order, then the
    /// finished ones (until opened).
    pub fn chat_rows(&self) -> Vec<ChatRow> {
        let row = |c: &Chat, status, foreground| ChatRow {
            thread_id: c.thread().id.clone(),
            title: c.thread().title.clone(),
            status,
            foreground,
        };
        let mut rows = Vec::new();
        if self.current.is_live() {
            let status = match self.current.session() {
                Some(s) if !s.permissions().is_empty() => ChatStatus::NeedsInput,
                Some(s) if s.is_busy() => ChatStatus::InProgress,
                _ => ChatStatus::Completed,
            };
            rows.push(row(&self.current, status, true));
        }
        rows.extend(self.background.iter().map(|c| row(c, c.status(), false)));
        rows.extend(self.finished.iter().rev().map(|f| ChatRow {
            thread_id: f.thread_id.clone(),
            title: f.title.clone(),
            status: f.status,
            foreground: false,
        }));
        rows
    }

    pub fn status_of(&self, thread_id: &str) -> Option<ChatStatus> {
        self.chat_rows()
            .into_iter()
            .find(|r| r.thread_id == thread_id)
            .map(|r| r.status)
    }

    /// The message waiting for its chat's worktree (sent once it is made).
    pub fn pending_request(&self) -> Option<&str> {
        self.preparing.as_ref().map(|p| p.message.text.as_str())
    }

    /// Whether the cwd's repository check has answered ([`AgentPanel::detect_worktrees`]).
    pub fn worktrees_checked(&self) -> bool {
        self.worktrees_checked
    }

    /// The transcript's scroll position.
    pub fn transcript_scroll(&self) -> &ScrollHandle {
        &self.scroll
    }

    /// The transcript is at its end (or shorter than the panel): new content keeps it there.
    fn at_bottom(&self) -> bool {
        let max = self.scroll.max_offset().y;
        max <= px(1.) || self.scroll.offset().y <= -max + px(2.)
    }

    fn update_placeholder(&mut self, cx: &mut Context<Self>) {
        // `chat.input.placeholder.lockedToAgent`
        let text = self
            .agent()
            .map(|a| format!("Chat with {}", a.spec.name))
            .unwrap_or_default();
        self.input.update(cx, |i, cx| i.set_placeholder(text, cx));
    }

    // ---- actions (VS Code's chat commands) ------------------------------------------------

    /// `workbench.action.chat.submit`: send the input to the agent, starting it if needed.
    pub fn submit(&mut self, cx: &mut Context<Self>) {
        let text = self.input.read(cx).text().to_string();
        // A message of attachments alone is sent, as VS Code sends a request with only
        // attachments (pre-audit T15-09).
        if (text.trim().is_empty() && self.attachments.is_empty()) || self.is_busy() {
            return;
        }
        // `/clear` is ours (VS Code's core slash command): a new chat, nothing is sent.
        if text.trim() == format!("/{}", crate::slash::CLEAR) && self.attachments.is_empty() {
            return self.run_clear(cx);
        }
        if !self.ensure_session(cx) {
            return;
        }
        let message = self.take_message(cx);
        if !self.send(&message, cx) {
            self.restore_input(message, cx);
        }
        cx.emit(AgentPanelEvent::ContextChanged);
        cx.notify();
    }

    /// The input's text and the pills, as a message; both are cleared.
    fn take_message(&mut self, cx: &mut Context<Self>) -> Queued {
        self.mention_state = None;
        self.slash_state = None;
        let attachments = self.attachments.take();
        if !attachments.is_empty() {
            cx.emit(AgentPanelEvent::ContextChanged);
        }
        Queued {
            text: self.input.update(cx, |i, cx| i.take(cx)),
            attachments,
        }
    }

    /// Prompt the running agent with `message`. False (with a notice) if it was not sent.
    /// What was left out of the attachments the session says in the thread (warnings). The files are read here,
    /// bounded (`nv_agent_host::attach`; pre-audit T14-05).
    fn send(&mut self, message: &Queued, cx: &App) -> bool {
        let docs = self.docs.clone();
        let Some(session) = self.session_mut() else {
            return false;
        };
        match prompt(session, message, &*docs, cx) {
            Ok(_) => {
                self.page = Page::Chat;
                // VS Code scrolls to the new request and follows its response.
                self.scroll.scroll_to_bottom();
                true
            }
            Err(e) => {
                self.notices.push(PanelNotice {
                    level: NoticeLevel::Error,
                    text: format!("The message was not sent: {e}."),
                });
                false
            }
        }
    }

    /// Put `message` (one that was not sent) back in the input, ahead of any draft, and its
    /// attachments back in the pills.
    fn restore_input(&mut self, message: Queued, cx: &mut Context<Self>) {
        let Queued { text, attachments } = message;
        self.input.update(cx, |i, cx| {
            let draft = i.text().to_string();
            let text = if draft.trim().is_empty() {
                text
            } else if text.trim().is_empty() {
                draft
            } else {
                format!("{text}\n\n{draft}")
            };
            i.set_text(&text, cx);
        });
        let draft = self.attachments.take();
        for a in attachments.into_iter().chain(draft) {
            // Each was attached once, under the same caps; one that no longer fits is said.
            self.attach(a, cx);
        }
    }

    /// Drop the worktree preparation, if any: its message, and any queued after it, go back to
    /// the input.
    fn unprepare(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.preparing.take() {
            self.stopped_preparation = Some((p.generation, self.thread().id.clone()));
            let message = match self.current.queued.take() {
                Some(q) => p.message.merge(q),
                None => p.message,
            };
            self.restore_input(message, cx);
        }
    }

    /// The agent stopped with a message still queued: it goes back to the input.
    fn unqueue(&mut self, message: Queued, cx: &mut Context<Self>) {
        self.restore_input(message, cx);
        self.notices.push(PanelNotice {
            level: NoticeLevel::Error,
            text: "The agent stopped before it could take your queued message; it is back in \
                   the input."
                .to_string(),
        });
    }

    /// `workbench.action.chat.queueMessage`: send the input once the running turn ends.
    pub fn queue_message(&mut self, cx: &mut Context<Self>) {
        if !self.is_busy() {
            return self.submit(cx);
        }
        if self.input.read(cx).text().trim().is_empty() && self.attachments.is_empty() {
            return;
        }
        let message = self.take_message(cx);
        // Two queued messages are one: the texts joined, the attachments of both
        // (pre-audit T15-06).
        self.current.queued = Some(match self.current.queued.take() {
            Some(q) => q.merge(message),
            None => message,
        });
        cx.emit(AgentPanelEvent::ContextChanged);
        cx.notify();
    }

    /// `workbench.action.chat.cancel`.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        // Stopped before it was sent: the message goes back to the input, and the worktree
        // is removed once made.
        self.unprepare(cx);
        self.current.queued = None;
        if let Some(s) = self.session_mut() {
            s.cancel();
        }
        cx.emit(AgentPanelEvent::ContextChanged);
        cx.notify();
    }

    /// `workbench.action.chat.newChat`: stop the agent and start over with an empty thread.
    pub fn new_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_chat(cx);
        window.focus(&self.input.focus_handle(cx), cx);
    }

    /// Start a new chat, clearing the input and its pills.
    pub(crate) fn clear_chat(&mut self, cx: &mut Context<Self>) {
        // A message still waiting for its worktree (and anything queued behind it) comes back
        // to the input rather than being dropped with the chat.
        let waiting = self.preparing.is_some();
        if self.clear_thread(cx) && !waiting {
            self.input.update(cx, |i, cx| i.clear(cx));
            self.attachments = AttachmentSet::default();
            self.mention_state = None;
            self.slash_state = None;
        }
    }

    /// Start over with an empty thread (the agent stays picked).
    pub(crate) fn clear_thread(&mut self, cx: &mut Context<Self>) -> bool {
        self.show_thread(Thread::new(self.cwd.clone(), now_ms()), cx)
    }

    /// Move away from the current chat: park it when its agent is working (or waits on the
    /// user, or has a message queued); keep it, its agent shut down, while its edits wait for
    /// Keep / Undo (its review is never dropped silently, as a finished background chat's);
    /// else stop it. False, with a notice, when parking it would run more than
    /// [`MAX_LIVE_CHATS`] chats, or keeping it would keep more than [`MAX_KEPT_CHATS`]:
    /// nothing changes then.
    fn park_or_stop(&mut self, cx: &mut Context<Self>) -> bool {
        let park = self.current.should_park();
        let keep = !park && self.current.has_pending_review();
        if !park && !keep {
            self.stop_session();
            return true;
        }
        let live = self.background.iter().filter(|c| c.is_live()).count();
        let full = if park {
            (live + 1 >= MAX_LIVE_CHATS).then_some(TOO_MANY_CHATS)
        } else {
            (self.background.len() - live >= MAX_KEPT_CHATS).then_some(TOO_MANY_KEPT)
        };
        if let Some(text) = full {
            if !self.notices.iter().any(|n| n.text == text) {
                self.notices.push(PanelNotice {
                    level: NoticeLevel::Error,
                    text: text.to_string(),
                });
            }
            cx.notify();
            return false;
        }
        let placeholder = Chat::idle(
            self.next_chat_id(),
            Thread::with_id(String::new(), PathBuf::new(), 0),
        );
        let mut chat = std::mem::replace(&mut self.current, placeholder);
        // A background chat does not re-render the panel on its own (T10-06).
        chat.ticker = None;
        chat.notices = std::mem::take(&mut self.notices);
        chat.failed = false;
        if keep {
            if let Some(s) = chat.session_mut() {
                s.shutdown();
            }
            chat.outcome = Some(ChatStatus::Completed);
        }
        self.background.push(chat);
        self.sync_review_guards();
        true
    }

    /// Stop every background chat: the agents exit; a chat with edits left to review stays
    /// (its review is never dropped silently), the rest are remembered as finished.
    fn stop_background(&mut self, cx: &mut Context<Self>) {
        for ix in (0..self.background.len()).rev() {
            if self.background[ix].is_live() {
                self.finish_background(ix, cx);
            }
        }
    }

    /// Background chat `ix` is over: shut its agent down and keep only what is needed: the
    /// whole chat while its edits wait for Keep / Undo, else a summary (pre-audit T10-07).
    fn finish_background(&mut self, ix: usize, cx: &mut Context<Self>) {
        let mut chat = self.background.remove(ix);
        let status = if chat.failed {
            ChatStatus::Failed
        } else {
            ChatStatus::Completed
        };
        if chat.has_pending_review() {
            if let Some(s) = chat.session_mut() {
                s.shutdown();
            }
            chat.outcome = Some(status);
            self.background.insert(ix, chat);
            self.sync_review_guards();
        } else {
            let thread = chat.thread();
            let summary = Finished {
                thread_id: thread.id.clone(),
                title: thread.title.clone(),
                status,
            };
            chat.stop();
            self.finished.retain(|f| f.thread_id != summary.thread_id);
            self.finished.push(summary);
            if self.finished.len() > MAX_FINISHED_CHATS {
                self.finished.remove(0);
            }
        }
        cx.notify();
    }

    /// Bring background chat `ix` to the foreground: the current chat is parked or stopped
    /// in its place.
    pub(crate) fn swap_in(&mut self, ix: usize, cx: &mut Context<Self>) {
        let chat = self.background.remove(ix);
        // A kept chat coming forward frees no running slot: parking a busy current chat can
        // still be refused (the notice says so), and the chat goes back.
        if !self.park_or_stop(cx) {
            self.background.insert(ix, chat);
            return;
        }
        self.unprepare(cx);
        let mut chat = chat;
        chat.outcome = None;
        chat.failed = false;
        self.notices = std::mem::take(&mut chat.notices);
        let unsent = chat.unsent.take();
        if chat.is_live() {
            chat.ticker = Some(self.ticker(cx));
        }
        if let Some(agent) = chat.session().map(|s| s.agent().id.clone()) {
            self.agent_id = Some(agent);
            self.update_placeholder(cx);
        }
        self.current = chat;
        self.reset_view();
        if let Some(message) = unsent {
            self.unqueue(message, cx);
        }
        self.scroll.scroll_to_bottom();
        cx.emit(AgentPanelEvent::ContextChanged);
        cx.notify();
    }

    /// The per-chat view state goes with the chat it was for (pre-audit T10-04): parsed
    /// markdown is keyed by entry and block, so another chat's would be shown.
    fn reset_view(&mut self) {
        self.stopped_preparation = None;
        self.worktree_warning = None;
        self.expanded.clear();
        self.markdown_cache.borrow_mut().clear();
        self.hunks_open.clear();
        self.plan_expanded = false;
        self.menu = None;
        self.page = Page::Chat;
    }

    /// Make `thread` the conversation, parking or stopping the current chat. False (with a
    /// notice) when too many chats run to park it.
    pub(crate) fn show_thread(&mut self, mut thread: Thread, cx: &mut Context<Self>) -> bool {
        if !self.park_or_stop(cx) {
            return false;
        }
        // A new chat's worktree being made is for the chat this replaces; its message stays
        // in the input.
        self.unprepare(cx);
        self.stopped_preparation = None;
        self.worktree_warning = None;
        // A chat saved mid-turn (the app quit, an older build) cannot continue that turn:
        // it ended, as a stop would have ended it. The next session saves this.
        if thread.in_turn() {
            thread.apply(&nv_threads::ThreadEvent::TurnEnded {
                stop: nv_threads::Stop::Cancelled,
                at: now_ms(),
            });
        }
        let id = self.next_chat_id();
        self.current = Chat::idle(id, thread);
        self.reset_view();
        self.notices.clear();
        cx.emit(AgentPanelEvent::ContextChanged);
        cx.notify();
        true
    }

    /// Answer the oldest permission prompt (`workbench.action.chat.acceptTool`, `skipTool`).
    /// Accept acts only on the prompt and revision last drawn on a card; Skip always acts.
    pub fn answer_permission(&mut self, choice: PermissionChoice, cx: &mut Context<Self>) {
        let drawn = self.drawn_permission.borrow().clone();
        let Some(s) = self.session_mut() else {
            return;
        };
        if choice == PermissionChoice::Reject {
            if let Some(id) = s.permissions().first().map(|p| p.tool_call_id.clone()) {
                s.answer_permission(&id, choice);
            }
        } else if let Some((id, rev)) = drawn {
            s.answer_permission_shown(&id, choice, rev);
        }
        cx.emit(AgentPanelEvent::ContextChanged);
        cx.notify();
    }

    /// Answer the permission prompt of tool call `id` (the confirmation's buttons).
    pub fn answer_permission_for(
        &mut self,
        id: &str,
        choice: PermissionChoice,
        cx: &mut Context<Self>,
    ) {
        if let Some(s) = self.session_mut() {
            s.answer_permission(id, choice);
        }
        cx.emit(AgentPanelEvent::ContextChanged);
        cx.notify();
    }

    /// Answer a confirmation button only if the prompt still shows `revision`.
    pub fn answer_permission_option_shown(
        &mut self,
        id: &str,
        option: &str,
        revision: u64,
        cx: &mut Context<Self>,
    ) {
        if let Some(s) = self.session_mut() {
            s.answer_permission_option_shown(id, option, revision);
        }
        cx.emit(AgentPanelEvent::ContextChanged);
        cx.notify();
    }

    /// Answer the permission prompt of tool call `id` with the agent's option `option` (a
    /// confirmation button).
    pub fn answer_permission_option(&mut self, id: &str, option: &str, cx: &mut Context<Self>) {
        if let Some(s) = self.session_mut() {
            s.answer_permission_option(id, option);
        }
        cx.emit(AgentPanelEvent::ContextChanged);
        cx.notify();
    }

    /// Pick the agent for the next message. The thread carries over: the new agent gets
    /// the conversation so far (VS Code's "continue in").
    pub fn set_agent(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.agent_id.as_deref() == Some(id) || self.is_busy() {
            return;
        }
        let Some(agents) = &self.agents else {
            return;
        };
        if !agents.get(id).is_some_and(|a| a.installed()) {
            return;
        }
        self.agent_id = Some(id.to_string());
        if self.current.has_pending_review() {
            // Keep the closed session so `ensure_session` carries its ReviewSet into the
            // picked agent's session, matching VS Code 1.143.0 `commitChatSession` (`Vdi`,
            // `workbench.desktop.main.js` offset 5993267: transfers `editingSession` via
            // `transferOutEditingSession()` with no prompt) (P7E-C2-F1 I-2).
            if let Some(s) = self.session_mut() {
                s.shutdown();
            }
            self.current.pump = None;
            self.current.ticker = None;
        } else if self.session().is_some() {
            self.stop_session();
        }
        self.sync_review_guards();
        self.update_placeholder(cx);
        cx.notify();
    }

    /// Open a link from the agent's markdown: a web or mail URL in the system, a path
    /// (`src/main.rs:12`) in an editor.
    pub fn open_link(&mut self, link: &str, window: &mut Window, cx: &mut Context<Self>) {
        // A link with a scheme is a URL, not a path: web and mail links open, the rest
        // (`smb://`, an app's own scheme) are not opened at all.
        if (link.contains("://") && !link.starts_with("file://"))
            || link.to_ascii_lowercase().starts_with("mailto:")
        {
            crate::links::open_web_link(link, cx);
            return;
        }
        let link = link.strip_prefix("file://").unwrap_or(link);
        let (path, line) = match link.rsplit_once(':').or_else(|| link.rsplit_once('#')) {
            Some((p, l)) if l.trim_start_matches('L').parse::<u32>().is_ok() => {
                (p, l.trim_start_matches('L').parse::<u32>().ok())
            }
            _ => (link, None),
        };
        let path = self.cwd.join(path);
        self.open_location(&path, line, window, cx);
    }

    pub fn open_location(
        &mut self,
        path: &Path,
        line: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.docs.clone().open(path, line, window, cx);
    }

    /// `workbench.action.chat.focusInput`.
    pub fn focus_input(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.input.focus_handle(cx), cx);
    }

    // ---- the session ----------------------------------------------------------------------

    /// Turn a closed session back into its thread, dropping the pump.
    fn stop_session(&mut self) {
        self.current.stop();
    }

    /// Shut the foreground agent down without dropping its pending Keep / Undo review:
    /// the closed session keeps the review (as `set_agent` keeps it).
    fn stop_foreground_session_keeping_review(&mut self) {
        if self.current.has_pending_review() {
            if let Some(s) = self.session_mut() {
                s.shutdown();
            }
            self.current.pump = None;
            self.current.ticker = None;
            self.sync_review_guards();
        } else {
            self.stop_session();
        }
    }

    pub(crate) fn stop_current(&mut self) {
        self.stop_session();
    }

    pub(crate) fn forget_finished(&mut self, thread_id: &str) {
        self.finished.retain(|f| f.thread_id != thread_id);
    }

    /// Refresh the cross-window review guards of the current and background chats.
    pub(crate) fn sync_review_guards(&mut self) {
        let store_dir = self.store.as_ref().map(|s| s.dir().to_path_buf());
        for chat in std::iter::once(&mut self.current).chain(self.background.iter_mut()) {
            chat.sync_review_guard(store_dir.as_deref());
        }
    }

    /// Whether `part`'s user messages all appear, in order, at the start of `whole`'s.
    /// User turns ignore in-place entry updates (TurnEnded, tool updates, session ids).
    fn thread_is_prefix(part: &Thread, whole: &Thread) -> bool {
        let mut whole_msgs = whole.user_messages();
        part.user_messages().all(|m| whole_msgs.next() == Some(m))
    }

    /// Start the picked agent on the thread unless one is running. False (with a notice) if
    /// it cannot start.
    fn ensure_session(&mut self, cx: &mut Context<Self>) -> bool {
        if self.session().is_some_and(|s| s.status() != Status::Closed) {
            return true;
        }
        if !self.trusted {
            // Before anything else: a worktree is made with `git`.
            if !self.notices.iter().any(|n| n.text == UNTRUSTED_NOTICE) {
                self.notices.push(PanelNotice {
                    level: NoticeLevel::Error,
                    text: UNTRUSTED_NOTICE.to_string(),
                });
            }
            cx.emit(AgentPanelEvent::TrustRequired);
            cx.notify();
            return false;
        }
        let Some(agent) = self.agent().cloned() else {
            self.notices.push(PanelNotice {
                level: NoticeLevel::Error,
                text: match &self.agents {
                    None => "Looking for installed agents…".to_string(),
                    Some(_) => "No agent is installed. Install Claude Code, Codex, Gemini CLI \
                                or OpenCode and sign in to it."
                        .to_string(),
                },
            });
            cx.notify();
            return false;
        };
        let path_var = self
            .agents
            .as_ref()
            .map(|a| a.path_var.clone())
            .unwrap_or_default();
        // A new chat set to a worktree gets it before the agent starts, so it works there.
        // `git worktree add` checks out the whole tree: it runs off the UI thread, and the
        // message (out of the input, as sent) waits for it.
        if self.isolate
            && self.worktrees
            && self.thread().worktree.is_none()
            && self.thread().entries.is_empty()
        {
            self.stop_session();
            let thread = self.thread().clone();
            let message = self.take_message(cx);
            match self.stopped_preparation.take_if(|(_, id)| *id == thread.id) {
                Some((generation, _)) => self.wait_for_worktree(generation, message, cx),
                None => self.prepare_worktree(thread, message, cx),
            }
            return false;
        }
        let warning = self.worktree_warning.take();
        let mut thread = self.thread().clone();
        let claim = match &self.store {
            Some(store) => match ThreadClaim::acquire(store.dir(), &thread.id) {
                Some(claim) => Some(claim),
                None => {
                    self.notices.push(PanelNotice {
                        level: NoticeLevel::Error,
                        text: crate::history::OPEN_IN_OTHER_WINDOW.to_string(),
                    });
                    cx.notify();
                    return false;
                }
            },
            None => None,
        };
        if let Some(store) = &self.store {
            match store.load(&thread.id) {
                Ok(saved) => {
                    let local_prefix = Self::thread_is_prefix(&thread, &saved);
                    let disk_prefix = Self::thread_is_prefix(&saved, &thread);
                    if local_prefix && !disk_prefix {
                        // The log on disk has turns this in-memory copy lacks (another
                        // window finished and closed its session): continue from disk.
                        thread = saved;
                        if self.current.has_pending_review() {
                            if thread.in_turn() {
                                thread.apply(&nv_threads::ThreadEvent::TurnEnded {
                                    stop: nv_threads::Stop::Cancelled,
                                    at: now_ms(),
                                });
                            }
                        } else {
                            self.show_thread(thread, cx);
                            thread = self.thread().clone();
                        }
                    } else if !local_prefix && !disk_prefix {
                        self.notices.extend(warning);
                        self.notices.push(PanelNotice {
                            level: NoticeLevel::Error,
                            text: "This chat's saved log and this window's copy have different turns. Nothing was overwritten; your message is still in the input."
                                .to_string(),
                        });
                        cx.notify();
                        return false;
                    }
                }
                Err(nv_threads::StoreError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                    // A chat not yet saved, or its log was deleted meanwhile: continue
                    // from the copy in memory, which `open_log` writes out again.
                }
                Err(e) => {
                    tracing::warn!("cannot read thread {} log before starting: {e}", thread.id);
                    self.notices.extend(warning);
                    self.notices.push(PanelNotice {
                        level: NoticeLevel::Error,
                        text: format!(
                            "Could not read this chat's saved log ({e}); it was not overwritten. Your message is still in the input."
                        ),
                    });
                    cx.notify();
                    return false;
                }
            }
        }
        match self.launcher.start(
            &agent,
            &path_var,
            self.cwd.clone(),
            thread,
            self.store.clone(),
        ) {
            Ok((mut session, rx)) => {
                session.set_claim(claim);
                // Continuing a kept-for-review chat carries its pending ReviewSet into the
                // new session (as VS Code's ChatEditingSession persists across follow-ups)
                // and clears any stale background outcome (P7E-C2-F1 I-1).
                if let Some(old) = self.current.session_mut()
                    && old.review().pending().next().is_some()
                {
                    *session.review_mut() = std::mem::take(old.review_mut());
                }
                session.set_workspace(self.workspace.clone());
                let mcp = self.docs.mcp_servers(cx);
                if mcp.trust_required {
                    cx.emit(AgentPanelEvent::McpTrustRequired);
                }
                let (servers, codex_warnings) =
                    if agent.spec.protocol == nv_agents::Protocol::CodexAppServer {
                        nv_agent_host::mcp::filter_for_codex(&mcp.servers)
                    } else {
                        (mcp.servers, Vec::new())
                    };
                session.set_mcp_defs(servers);
                self.notices.clear();
                self.notices.extend(warning);
                for text in mcp.notices {
                    self.notices.push(PanelNotice {
                        level: NoticeLevel::Warning,
                        text,
                    });
                }
                for text in codex_warnings {
                    self.notices.push(PanelNotice {
                        level: NoticeLevel::Warning,
                        text: text.clone(),
                    });
                    cx.emit(AgentPanelEvent::Warning(text));
                }
                self.current.outcome = None;
                self.current.failed = false;
                self.current.conversation = Conversation::Live(session);
                self.current.pump = Some(self.pump(self.current.id, rx, cx));
                self.current.ticker = Some(self.ticker(cx));
                self.sync_review_guards();
                true
            }
            Err(e) => {
                if !self.current.has_pending_review() {
                    self.stop_session();
                }
                self.notices.push(PanelNotice {
                    level: NoticeLevel::Error,
                    text: format!("Could not start {}: {e}", agent.spec.name),
                });
                self.notices.extend(warning);
                self.sync_review_guards();
                cx.notify();
                false
            }
        }
    }

    /// Send `text` once preparation `generation`'s worktree is made.
    fn wait_for_worktree(&mut self, generation: u64, message: Queued, cx: &mut Context<Self>) {
        self.preparing = Some(Preparing {
            generation,
            message,
        });
        self.page = Page::Chat;
        self.scroll.scroll_to_bottom();
        cx.emit(AgentPanelEvent::ContextChanged);
        cx.notify();
    }

    fn prepare_worktree(&mut self, mut thread: Thread, message: Queued, cx: &mut Context<Self>) {
        self.preparations += 1;
        let generation = self.preparations;
        self.wait_for_worktree(generation, message, cx);
        let task = cx.background_spawn(async move {
            let result = nv_agent_host::create_worktree(&mut thread)
                .map(|_| ())
                .map_err(|e| e.to_string());
            (thread, result)
        });
        cx.spawn(async move |this, cx| {
            let (thread, result) = task.await;
            update_panel(&this, cx, |this, cx| {
                this.worktree_ready(generation, thread, result, cx)
            })
            .await;
        })
        .detach();
    }

    /// Preparation `generation`'s worktree is made (or could not be): start the chat and
    /// send its message.
    fn worktree_ready(
        &mut self,
        generation: u64,
        thread: Thread,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.preparing.take_if(|p| p.generation == generation) else {
            // Its chat was replaced, or the user stopped it: nothing will work there.
            self.stopped_preparation
                .take_if(|(stopped, _)| *stopped == generation);
            // Not while untrusted: `git` would run in a repository whose configuration is
            // not trusted. The worktree stays, for the user to prune.
            if result.is_ok() && self.trusted {
                cx.background_spawn(async move {
                    if let Err(e) = nv_agent_host::remove_worktree(&thread) {
                        tracing::warn!("removing an unused worktree: {e}");
                    }
                })
                .detach();
            }
            return;
        };
        match result {
            Ok(()) => {
                if let Conversation::Idle(current) = &mut self.current.conversation
                    && current.id == thread.id
                {
                    *current = thread;
                }
            }
            Err(e) => {
                // Never claim isolation while the agent edits the real tree.
                self.isolate = false;
                self.worktree_warning = Some(PanelNotice {
                    level: NoticeLevel::Warning,
                    text: format!(
                        "Could not create a worktree ({e}); working in {}.",
                        self.cwd.display()
                    ),
                });
            }
        }
        if !(self.ensure_session(cx) && self.send(&p.message, cx)) {
            // It could not start (the notice says why): the message goes back to the
            // input, with any queued after it.
            let message = match self.current.queued.take() {
                Some(q) => p.message.merge(q),
                None => p.message,
            };
            self.restore_input(message, cx);
        }
        cx.emit(AgentPanelEvent::ContextChanged);
        cx.notify();
    }

    /// Feed chat `id`'s session input to [`AgentPanel::handle_input`] on the UI thread.
    fn pump(
        &self,
        id: ChatId,
        rx: async_channel::Receiver<Input>,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        cx.spawn(async move |this, cx| {
            while let Ok(input) = rx.recv().await {
                if update_panel(&this, cx, |this, cx| this.handle_input(id, input, cx))
                    .await
                    .is_none()
                {
                    break;
                }
            }
        })
    }

    fn ticker(&self, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let alive = update_panel(&this, cx, |this, cx| {
                    if this.is_busy() {
                        cx.notify();
                    }
                })
                .await
                .is_some();
                if !alive {
                    break;
                }
            }
        })
    }

    /// Session input for chat `id`; an unknown chat (stopped, replaced) drops it.
    fn handle_input(&mut self, id: ChatId, input: Input, cx: &mut Context<Self>) {
        if id != self.current.id {
            return self.handle_background_input(id, input, cx);
        }
        let docs = self.docs.clone();
        let follow = self.at_bottom();
        let Some(chat) = self.chat_mut(id) else {
            return;
        };
        let Some(session) = chat.session_mut() else {
            return;
        };
        let events = {
            let mut delegate = delegate(&*docs, cx);
            session.handle(input, &mut delegate)
        };
        for event in events {
            match event {
                HostEvent::FilesChanged(paths) => docs.reload(&paths, cx),
                HostEvent::TurnEnded(_) => {
                    if let Some(q) = self.current.queued.take() {
                        // The agent is gone (it crashed) if it refuses the message.
                        let sent = self
                            .session_mut()
                            .is_some_and(|s| prompt(s, &q, &*docs, cx).is_ok());
                        if !sent {
                            self.unqueue(q, cx);
                        }
                    }
                }
                HostEvent::Closed => {
                    // Closed with no turn to end (it could not start a session).
                    if let Some(q) = self.current.queued.take() {
                        self.unqueue(q, cx);
                    }
                }
                HostEvent::PermissionRequested { .. } => {}
            }
        }
        self.remember_slash_commands();
        if follow {
            self.scroll.scroll_to_bottom();
        }
        cx.emit(AgentPanelEvent::ContextChanged);
        cx.notify();
    }

    /// Input for a background chat: it goes to that chat's session only. Nothing of the
    /// foreground chat (its scroll, queue, focus) changes, and the panel re-renders only when
    /// the chat's status does (pre-audit T10-06).
    fn handle_background_input(&mut self, id: ChatId, input: Input, cx: &mut Context<Self>) {
        let docs = self.docs.clone();
        let Some(ix) = self.background.iter().position(|c| c.id == id) else {
            return;
        };
        let chat = &mut self.background[ix];
        let before = chat.status();
        let Some(session) = chat.session_mut() else {
            return;
        };
        let events = {
            let mut delegate = delegate(&*docs, cx);
            session.handle(input, &mut delegate)
        };
        for event in events {
            let chat = &mut self.background[ix];
            match event {
                HostEvent::FilesChanged(paths) => docs.reload(&paths, cx),
                HostEvent::TurnEnded(stop) => {
                    if matches!(stop, nv_threads::Stop::Error { .. }) {
                        chat.failed = true;
                    }
                    if let Some(q) = chat.queued.take() {
                        let sent = chat
                            .session_mut()
                            .is_some_and(|s| prompt(s, &q, &*docs, cx).is_ok());
                        if !sent {
                            chat.unsent = Some(q);
                        }
                    }
                }
                HostEvent::Closed => {
                    chat.failed = true;
                    if let Some(q) = chat.queued.take() {
                        chat.unsent = Some(q);
                    }
                }
                HostEvent::PermissionRequested { .. } => {}
            }
        }
        if self.background[ix].is_done() && self.background[ix].outcome.is_none() {
            self.finish_background(ix, cx);
        } else if self.background[ix].status() != before {
            cx.notify();
        }
    }

    // ---- context keys ---------------------------------------------------------------------

    /// Follow focus in `window` for [`AgentPanel::write_context`], which the shell calls
    /// without a window.
    pub fn watch_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.input.focus_handle(cx);
        let panel = self.focus_handle.clone();
        self._subs.extend([
            cx.on_focus_in(&panel, window, Self::sync_focus),
            cx.on_focus_out(&panel, window, |this, _, window, cx| {
                this.sync_focus(window, cx)
            }),
            cx.on_focus(&input, window, Self::sync_focus),
            cx.on_blur(&input, window, Self::sync_focus),
            cx.observe_window_activation(window, |this, window, cx| {
                // Not on every Cmd+Tab back: each look runs every installed CLI.
                let due = this
                    .detected_at
                    .is_none_or(|at| at.elapsed() >= this.detection.refresh_every);
                if window.is_window_active() && this.detects_agents && due {
                    this.refresh_agents(cx);
                }
            }),
        ]);
        self.sync_focus(window, cx);
    }

    fn sync_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let in_input = self.input.focus_handle(cx).is_focused(window);
        let in_chat = in_input || self.focus_handle.contains_focused(window, cx);
        if (in_chat, in_input) != (self.in_chat, self.in_input) {
            (self.in_chat, self.in_input) = (in_chat, in_input);
            cx.emit(AgentPanelEvent::ContextChanged);
        }
    }

    /// The chat context keys VS Code sets for the chat view (`ChatContextKeys`). Focus keys
    /// follow [`AgentPanel::watch_focus`]. The chat input is a text input, so it also sets
    /// `textInputFocus` (never the editor's `editorTextFocus`).
    pub fn write_context(&self, ctx: &mut ContextKeys, cx: &App) {
        // An open picker menu has the keyboard, as VS Code's picker widget takes focus: enter
        // and escape go to it, not to the input's commands.
        let (in_chat, in_input) = (
            self.in_chat,
            self.in_input
                && self.menu.is_none()
                && self.mention_state.is_none()
                && self.slash_state.is_none(),
        );
        ctx.set_bool("chatIsEnabled", true);
        ctx.set("chatLocation", "panel");
        ctx.set_bool("inChat", in_chat);
        ctx.set_bool("inChatInput", in_input);
        if in_input {
            ctx.set_bool("textInputFocus", true);
        }
        // VS Code's `ChatContextKeys` live on the chat widget's own context-key scope, so the
        // session, input and tool-confirmation keys exist only while focus is inside the chat
        // view; written window-wide, Cmd+Escape in an editor would cancel a running turn.
        if !in_chat {
            return;
        }
        ctx.set_bool(
            "hasUndecidedChatEditingResource",
            self.session()
                .is_some_and(|s| s.review().pending().next().is_some()),
        );
        let input = self.input.read(cx);
        let has_text = !input.text().is_empty();
        let session = self.session();
        let busy = self.is_busy();
        ctx.set_bool("chatInputHasText", has_text);
        ctx.set_bool(
            "chatInputHasSendableContent",
            !input.is_empty() || !self.attachments.is_empty(),
        );
        // `chatHasFileAttachments` (1.143.0 nls 17349): a file or a file range is attached.
        ctx.set_bool("chatHasFileAttachments", self.attachments.has_files());
        ctx.set_bool("chatSessionOptionsValid", self.agent().is_some());
        ctx.set_bool("chatSessionRequestInProgress", busy);
        ctx.set_bool("chatSessionHasActiveRequest", busy);
        ctx.set_bool(
            "chatHasToolConfirmation",
            session.is_some_and(|s| !s.permissions().is_empty()),
        );
    }
}

impl Focusable for AgentPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

#[cfg(test)]
mod permission_keyboard_tests {
    use super::*;
    use gpui::TestAppContext;
    use nv_agent_host::AgentRef;
    use nv_fake_agent::{Script, Step, Turn, in_process};
    use nv_jsonrpc::Peer;

    struct FakeScriptLauncher(Script);

    impl Launcher for FakeScriptLauncher {
        fn start(
            &self,
            agent: &nv_agents::Detected,
            _: &str,
            cwd: PathBuf,
            thread: Thread,
            store: Option<ThreadStore>,
        ) -> std::io::Result<(AgentSession, async_channel::Receiver<Input>)> {
            let (reader, writer) = in_process(self.0.clone());
            let (peer, peer_rx) = Peer::from_streams(reader, writer);
            Ok(AgentSession::connect(
                AgentRef::of(&agent.spec),
                peer,
                peer_rx,
                cwd,
                thread,
                store,
            ))
        }
    }

    fn fake_agents() -> Agents {
        Agents {
            list: vec![nv_agents::Detected {
                spec: nv_agents::AgentSpec {
                    id: "fake".into(),
                    name: "Fake".into(),
                    command: "nv-fake".into(),
                    args: Vec::new(),
                    env: std::collections::BTreeMap::new(),
                    protocol: nv_agents::Protocol::Acp,
                    builtin: true,
                },
                binary: Some(PathBuf::from("/usr/bin/true")),
                version: Some("1.0.0".into()),
            }],
            path_var: String::new(),
            warnings: Vec::new(),
        }
    }

    fn pump_until(
        cx: &mut TestAppContext,
        panel: &Entity<AgentPanel>,
        cond: impl Fn(&AgentPanel) -> bool,
        what: &str,
    ) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            cx.run_until_parked();
            if panel.read_with(cx, |p, _| cond(p)) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[gpui::test]
    fn keyboard_accept_acts_only_on_drawn_prompt_and_revision(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let steps: Vec<Step> = serde_json::from_value(serde_json::json!([
            {"do": "permission", "tool": "k1", "title": "Run k1"},
            {"do": "text", "text": "k1-done"}
        ]))
        .unwrap();
        let script = Script {
            turns: vec![Turn { when: None, steps }],
            ..Script::default()
        };
        let dir = tempfile::tempdir().unwrap();
        let launcher: Rc<dyn Launcher> = Rc::new(FakeScriptLauncher(script));
        let colors = ChatColors::from_theme(&nv_theme::Theme::dark_2026());
        let panel = cx.new(|cx| {
            AgentPanel::new(
                colors,
                dir.path().to_path_buf(),
                None,
                launcher,
                Rc::new(crate::NoEditors),
                cx,
            )
        });
        panel.update(cx, |p, cx| {
            p.set_agents(fake_agents(), cx);
            assert!(p.ensure_session(cx));
            p.session_mut().unwrap().prompt("go").unwrap();
        });
        let has_k1 = |p: &AgentPanel| {
            p.session()
                .is_some_and(|s| s.permissions().iter().any(|p| p.tool_call_id == "k1"))
        };
        pump_until(cx, &panel, has_k1, "first permission prompt");

        // Drawing the confirmation records the drawn (tool_call_id, revision).
        panel.update(cx, |p, cx| {
            let s = p.session().unwrap();
            let pr = s
                .permissions()
                .iter()
                .find(|p| p.tool_call_id == "k1")
                .unwrap();
            p.render_confirmation(0, pr, cx);
        });
        let rev1 = panel.read_with(cx, |p, _| {
            p.session()
                .unwrap()
                .permissions()
                .iter()
                .find(|p| p.tool_call_id == "k1")
                .map(|p| p.revision())
                .unwrap()
        });
        let drawn = panel.read_with(cx, |p, _| p.drawn_permission.borrow().clone());
        assert_eq!(
            drawn,
            Some(("k1".to_string(), rev1)),
            "draw records id+revision"
        );

        // Stale revision, missing draw and a different drawn tool all refuse Accept.
        for stale in [
            Some(("k1".to_string(), rev1.wrapping_add(1))),
            None,
            Some(("some-other-tool".to_string(), rev1)),
        ] {
            panel.read_with(cx, |p, _| *p.drawn_permission.borrow_mut() = stale);
            panel.update(cx, |p, cx| {
                p.answer_permission(PermissionChoice::AllowOnce, cx)
            });
            assert!(
                panel.read_with(cx, |p, _| has_k1(p)),
                "stale or undrawn Accept must leave k1 pending"
            );
        }

        // Freshly drawn prompt and revision is accepted.
        panel.update(cx, |p, cx| {
            let s = p.session().unwrap();
            let pr = s
                .permissions()
                .iter()
                .find(|p| p.tool_call_id == "k1")
                .unwrap();
            p.render_confirmation(0, pr, cx);
            p.answer_permission(PermissionChoice::AllowOnce, cx);
        });
        assert!(
            panel.read_with(cx, |p, _| !has_k1(p)),
            "Accept for the freshly drawn prompt and revision acts"
        );
        pump_until(
            cx,
            &panel,
            |p| !p.is_busy(),
            "first turn to end after allow",
        );

        // New turn, new prompt; draw an older revision first, then Skip.
        panel.update(cx, |p, _| p.session_mut().unwrap().prompt("again").unwrap());
        pump_until(cx, &panel, has_k1, "second permission prompt");
        let rev2 = panel.read_with(cx, |p, _| {
            p.session()
                .unwrap()
                .permissions()
                .iter()
                .find(|p| p.tool_call_id == "k1")
                .map(|p| p.revision())
                .unwrap()
        });
        panel.read_with(cx, |p, _| {
            *p.drawn_permission.borrow_mut() = Some(("k1".to_string(), rev2.wrapping_add(5)));
        });
        panel.update(cx, |p, cx| {
            p.answer_permission(PermissionChoice::Reject, cx)
        });
        assert!(
            panel.read_with(cx, |p, _| !has_k1(p)),
            "Skip must act despite stale drawn revision"
        );
        pump_until(
            cx,
            &panel,
            |p| !p.is_busy(),
            "second turn to end after skip",
        );
    }
}
