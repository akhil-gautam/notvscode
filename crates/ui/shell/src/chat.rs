//! The chat view in the secondary side bar: the workbench's [`AgentPanel`], VS Code's chat
//! commands (`workbench.action.chat.*`, `chatEditing.*`) and the editors the panel reads and
//! writes through ([`WorkbenchDocuments`]).
use crate::{
    documents::update_workbench,
    globals::{AppHandler, ThemeExt, ThemeGlobal},
    layout as l,
    workbench::Workbench,
};
use gpui::{
    App, AppContext, Context, Div, Entity, Global, Hsla, MouseButton, PromptLevel, Stateful,
    Subscription, WeakEntity, Window, div, prelude::*, px,
};
use nv_agent_host::{PermissionChoice, ReviewDecision};
use nv_agent_panel::{
    AgentPanel, Agents, ChatColors, Documents, Launcher, ProcessLauncher, TextPos, codicon,
};
use nv_command::{CommandId, CommandMeta, Registry};
use nv_text::{Point, SelRange, Selections, TextEdit};
use nv_threads::ThreadStore;
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

/// How the workbench's agent panel finds and starts agents. Unset, the panel has no agents
/// and keeps no history; the app sets [`AgentHostGlobal::installed`], tests a scripted agent.
pub struct AgentHostGlobal {
    pub launcher: Rc<dyn Launcher>,
    /// `None`: detect the installed agents, in the background.
    pub agents: Option<Agents>,
    pub store: Option<ThreadStore>,
    /// Where agents work with no folder open (else `$HOME`); tests point it at a temporary
    /// directory.
    pub cwd: Option<PathBuf>,
}
impl Global for AgentHostGlobal {}

impl AgentHostGlobal {
    /// The user's installed CLIs, run unmodified, with chats kept in
    /// [`nv_threads::default_dir`].
    pub fn installed() -> Self {
        nv_agent_host::sweep_stale_mcp_configs();
        AgentHostGlobal {
            launcher: Rc::new(ProcessLauncher),
            agents: None,
            store: nv_threads::default_dir().map(ThreadStore::new),
            cwd: None,
        }
    }
}

/// Test seam (pre-audit T18-07): injects the user `mcp.json` path so shell tests never touch
/// the real `~/Library` or race each other on the shared test `HOME`.
#[derive(Clone, Debug)]
pub struct McpUserConfigGlobal(pub Option<PathBuf>);
impl Global for McpUserConfigGlobal {}

/// The workbench's chat view, following the theme.
pub(crate) fn new_panel(
    window: &mut Window,
    cx: &mut Context<Workbench>,
    trusted: crate::trust::TrustFlag,
) -> Entity<AgentPanel> {
    let docs: Rc<dyn Documents> = Rc::new(WorkbenchDocuments(cx.entity().downgrade()));
    let colors = ChatColors::from_theme(cx.theme());
    let (launcher, agents, store) = match cx.try_global::<AgentHostGlobal>() {
        Some(g) => (g.launcher.clone(), g.agents.clone(), g.store.clone()),
        None => (
            Rc::new(ProcessLauncher) as Rc<dyn Launcher>,
            Some(Agents::default()),
            None,
        ),
    };
    // Whatever starts the agents asks the window's trust first (Workspace Trust).
    let launcher: Rc<dyn Launcher> = Rc::new(crate::trust::TrustGatedLauncher::new(
        launcher,
        trusted.clone(),
    ));
    // A new window has no folder open yet.
    let cwd = agent_cwd(None, cx);
    let panel = cx.new(|cx| {
        let mut p = AgentPanel::new(colors, cwd, store, launcher, docs, cx);
        p.set_tooltip(Rc::new(|text, cx| {
            cx.new(|_| crate::code_actions::ReasonTip(text.to_string()))
                .into()
        }));
        p.set_trusted(trusted.get(), cx);
        // A new window has no folder open.
        p.set_workspace(Vec::new());
        p.watch_focus(window, cx);
        match agents {
            Some(agents) => p.set_agents(agents, cx),
            None => p.detect_agents(cx),
        }
        p
    });
    cx.observe_global::<ThemeGlobal>(|wb, cx| {
        let colors = ChatColors::from_theme(cx.theme());
        wb.agent_panel.update(cx, |p, cx| p.set_colors(colors, cx));
    })
    .detach();
    // A chat that could not start for want of trust: ask the user.
    cx.subscribe_in(&panel, window, |wb, _, event, window, cx| match event {
        nv_agent_panel::AgentPanelEvent::TrustRequired => wb.ask_for_ai_trust(window, cx),
        nv_agent_panel::AgentPanelEvent::McpTrustRequired => wb.ask_for_mcp_trust(window, cx),
        nv_agent_panel::AgentPanelEvent::Warning(text) => {
            wb.notify_warning(text.clone(), cx);
        }
        nv_agent_panel::AgentPanelEvent::ContextChanged => {
            wb.sync_attachment_watchers(window, cx);
        }
    })
    .detach();
    let wb_entity = cx.entity();
    let panel_for_inline = panel.clone();
    window.defer(cx, move |window, cx| {
        crate::inline_review::attach(&wb_entity, &panel_for_inline, window, cx);
    });
    panel
}

/// The folder agents work in: the open folder (VS Code's workspace root), else
/// [`AgentHostGlobal::cwd`], else `$HOME`, else the process's current directory.
pub fn agent_cwd(folder: Option<&Path>, cx: &App) -> PathBuf {
    folder
        .map(Path::to_path_buf)
        .or_else(|| cx.try_global::<AgentHostGlobal>()?.cwd.clone())
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default()
}

/// Opening or closing a folder stops every running chat request, the background chats' too
/// (the chat starts over there): ask first, as VS Code does before changing the workspace
/// while a session is in progress.
pub(crate) fn confirm_workspace_change(
    wb: &mut Workbench,
    window: &mut Window,
    cx: &mut Context<Workbench>,
    change: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
) {
    if !wb.agent_panel.read(cx).any_busy() {
        return change(wb, window, cx);
    }
    // VS Code's `confirm` for it: a question with its default Yes / Cancel.
    let answer = window.prompt(
        PromptLevel::Info,
        "A session is in progress. Are you sure you want to change the workspace?",
        Some("The session will stop if you change the workspace."),
        &["Yes", "Cancel"],
        cx,
    );
    cx.spawn_in(window, async move |this, cx| {
        if answer.await == Ok(0) {
            update_workbench(&this, cx, change).await;
        }
    })
    .detach();
}

/// The window opened or closed a folder: the chat starts over there.
pub(crate) fn folder_changed(wb: &mut Workbench, cx: &mut Context<Workbench>) {
    let cwd = agent_cwd(wb.folder.as_deref(), cx);
    let folders: Vec<PathBuf> = wb.folder.iter().cloned().collect();
    wb.agent_panel.update(cx, |p, cx| {
        p.set_workspace(folders);
        p.set_cwd(cwd, cx)
    });
}

/// A title bar button with a codicon, like the card's other toolbar buttons.
pub(crate) fn title_button(id: &'static str, glyph: char, fg: Hsla, hover: Hsla) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex_none()
        .size(px(l::TOOLBAR_BUTTON))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(l::tokens::RADIUS_SMALL))
        .hover(move |s| s.bg(hover))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(codicon::glyph(glyph, px(l::TOOLBAR_ICON), fg))
}

pub(crate) const NEW_CHAT_GLYPH: char = codicon::ADD;
pub(crate) const HISTORY_GLYPH: char = codicon::HISTORY;

// ---- editors ----------------------------------------------------------------------------

/// The workbench's editors as the panel sees them: open documents are read and edited in
/// their editors (and saved); files changed on disk reload in clean editors.
pub struct WorkbenchDocuments(pub WeakEntity<Workbench>);

pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

/// `doc` is the loaded editor for `path`.
pub(crate) fn holds(doc: &crate::documents::Document, path: &Path) -> bool {
    !doc.loading && doc.path.as_deref().is_some_and(|p| same_file(p, path))
}

impl WorkbenchDocuments {
    fn find(&self, path: &Path, cx: &App) -> Option<(Entity<Workbench>, usize)> {
        let wb = self.0.upgrade()?;
        let ix = wb.read(cx).documents.iter().position(|d| holds(d, path))?;
        Some((wb, ix))
    }

    /// [`Documents::edit_open`] for the agent (`by_user` false) or for the user's Undo.
    fn edit_open_as(
        &self,
        path: &Path,
        edits: &[TextEdit],
        by_user: bool,
        cx: &mut App,
    ) -> Result<(), String> {
        let (wb, ix) = self
            .find(path, cx)
            .ok_or_else(|| format!("{} is not open", path.display()))?;
        wb.update(cx, |wb, cx| {
            let doc = &wb.documents[ix];
            if doc.meta.read_only {
                return Err(format!("{} is read-only", doc.file_name()));
            }
            let (id, view) = (doc.id, doc.primary_view().clone());
            // Not all the agent's (VS Code's `allEditsAreFromUs`): the user's typing, saved or
            // not, is theirs to save.
            let dirty = doc.has_unsaved_edits(cx) || doc.user_edited;
            if !dirty && let Err(refused) = wb.check_agent_write(id, by_user) {
                if refused.stale {
                    // The editor takes the file's text now, so the agent's next read of it
                    // (answered from the editor) is the real one and its retry can go through.
                    reload_clean(wb, id, path, cx);
                }
                return Err(refused.message);
            }
            let version = view
                .update(cx, |v, cx| {
                    v.update_editor(cx, |ed| {
                        ed.apply_edits(edits).map(|()| ed.alternative_version())
                    })
                })
                .map_err(|e| e.to_string())?;
            if let Some(d) = wb.doc_mut(id) {
                d.agent_version = Some(version);
            }
            if !dirty {
                wb.save_agent_edit(id, cx);
            }
            cx.notify();
            Ok(())
        })?;
        crate::inline_review::refresh_soon(&wb, cx);
        Ok(())
    }
}

/// Put the cursor at the start of `line` (1-based) and scroll to it.
fn reveal_line(view: &Entity<nv_editor_view::EditorView>, line: u32, cx: &mut App) {
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            let at = ed.rope().line_to_byte(line.saturating_sub(1) as usize);
            ed.set_selections(Selections::single(SelRange::cursor(at)));
            ed.reveal_primary();
        })
    });
}

/// Document `id`, clean, takes the text its file has now (`path`), as edits to the editor it
/// has (one undo step, cursors kept), and the language servers open it again.
fn reload_clean(
    wb: &mut Workbench,
    id: crate::documents::DocId,
    path: &Path,
    cx: &mut Context<Workbench>,
) {
    let Some(view) = wb.doc(id).map(|d| d.primary_view().clone()) else {
        return;
    };
    let loaded = match nv_fs::load(path) {
        Ok(l) => l,
        Err(err) => {
            tracing::warn!(%err, "reload after an agent change");
            return;
        }
    };
    let text = loaded.rope.to_string();
    let result = view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            let edits = nv_review::edits_between(&ed.text(), &text);
            ed.apply_edits(&edits).map(|()| ed.alternative_version())
        })
    });
    match result {
        Ok(version) => {
            if let Some(d) = wb.doc_mut(id) {
                d.agent_version = Some(version);
                d.deleted = false;
            }
            wb.adopt_disk_text(id, version, loaded.meta, loaded.stamp, cx)
        }
        Err(err) => tracing::warn!(%err, "reload after an agent change"),
    }
}

impl Documents for WorkbenchDocuments {
    fn open_text(&self, path: &Path, cx: &App) -> Option<String> {
        let (wb, ix) = self.find(path, cx)?;
        let doc = &wb.read(cx).documents[ix];
        // A clean editor of a file deleted on disk holds the removed text, not the file's.
        if doc.deleted && !doc.has_unsaved_edits(cx) {
            return None;
        }
        Some(doc.primary_view().read(cx).editor().text())
    }

    fn is_dirty(&self, path: &Path, cx: &App) -> bool {
        self.find(path, cx)
            .is_some_and(|(wb, ix)| wb.read(cx).documents[ix].has_unsaved_edits(cx))
    }

    fn open_range(
        &self,
        path: &Path,
        start: TextPos,
        end: TextPos,
        max_bytes: usize,
        cx: &App,
    ) -> Option<Option<String>> {
        let (wb, ix) = self.find(path, cx)?;
        let view = wb.read(cx).documents[ix].primary_view().read(cx);
        let rope = view.editor().rope();
        let at = |p: TextPos| {
            rope.point_to_offset(Point {
                row: p.line as usize,
                col: p.column as usize,
            })
        };
        let (start, end) = (at(start), at(end));
        Some((end.saturating_sub(start) <= max_bytes).then(|| rope.slice(start..end).into_owned()))
    }

    /// The agent's edit goes into the editor as one undo step. VS Code saves the model
    /// afterwards (`textFileService.save(uri,{reason:2,skipSaveParticipants:!0})` in the chat
    /// editing entry's `acceptAgentEdits`); here that save is the document's own: checked
    /// against the file's stamp, leaving its new stamp, and announced to the language
    /// servers. A document with unsaved changes of the user's is not written (their typing
    /// would reach the disk unasked): it keeps the edit, dirty, for the user or auto save.
    fn edit_open(&self, path: &Path, edits: &[TextEdit], cx: &mut App) -> Result<(), String> {
        self.edit_open_as(path, edits, false, cx)
    }

    fn edit_open_for_review(
        &self,
        path: &Path,
        edits: &[TextEdit],
        cx: &mut App,
    ) -> Result<(), String> {
        self.edit_open_as(path, edits, true, cx)
    }

    /// The agent's changes to these files are decided: the next ones start afresh.
    fn settled(&self, paths: &[PathBuf], cx: &mut App) {
        let Some(wb) = self.0.upgrade() else { return };
        wb.update(cx, |wb, _| {
            for doc in &mut wb.documents {
                if paths.iter().any(|p| holds(doc, p)) {
                    doc.agent_version = None;
                    doc.user_edited = false;
                }
            }
        });
        crate::inline_review::refresh_soon(&wb, cx);
    }

    /// Files the agent changed on disk take their new text in clean editors, as edits to
    /// the editor they have (one undo step), and the language servers open them again, as for
    /// every text replaced from disk.
    fn reload(&self, paths: &[PathBuf], cx: &mut App) {
        let mut touched = None;
        for path in paths {
            let Some((wb, ix)) = self.find(path, cx) else {
                continue;
            };
            let doc = &wb.read(cx).documents[ix];
            // An editor with unsaved changes keeps them, as VS Code does; plan 3's disk
            // check reports the conflict when the user saves. A read-only one cannot take
            // edits: the same check reloads it.
            if doc.is_dirty(cx) || doc.meta.read_only || doc.new_file {
                continue;
            }
            let id = doc.id;
            wb.update(cx, |wb, cx| reload_clean(wb, id, path, cx));
            touched = Some(wb);
        }
        if let Some(wb) = touched {
            crate::inline_review::refresh_soon(&wb, cx);
        }
    }

    /// A chat's worktree opens in a new window (or the window that has it comes forward), as
    /// VS Code opens a worktree: this window's folder, and so its chats, stay (pre-audit
    /// T12-02).
    fn open_folder(&self, path: &Path, window: &mut Window, cx: &mut App) {
        let Some(wb) = self.0.upgrade() else {
            return;
        };
        let anchor = Some(window.window_bounds());
        wb.update(cx, |wb, cx| {
            wb.open_folder_in_new_window(path.to_path_buf(), anchor, window, cx)
        });
    }

    fn workspace_files(&self, query: &str, limit: usize, cx: &App) -> Vec<PathBuf> {
        self.0
            .upgrade()
            .map(|wb| crate::chat_attach::workspace_files(wb.read(cx), query, limit, cx))
            .unwrap_or_default()
    }

    fn active_selection(&self, cx: &App) -> Option<nv_agent_panel::Attachment> {
        // The `#selection` item takes a non-empty selection only (the command takes the
        // cursor's line).
        crate::chat_attach::selection_of(self.0.upgrade()?.read(cx), false, cx)
    }

    fn active_file(&self, cx: &App) -> Option<PathBuf> {
        self.0.upgrade()?.read(cx).active_document()?.path.clone()
    }

    fn problems(&self, path: Option<&Path>, cx: &App) -> Vec<String> {
        self.0
            .upgrade()
            .map(|wb| crate::chat_attach::problems_of(wb.read(cx), path))
            .unwrap_or_default()
    }

    fn mcp_servers(&self, cx: &App) -> nv_agent_host::mcp::McpLoad {
        let user = match cx.try_global::<McpUserConfigGlobal>() {
            Some(g) => g.0.clone(),
            None => std::env::var_os("HOME")
                .map(|h| nv_agent_host::mcp::user_config_path(&PathBuf::from(h))),
        };
        let (folders, trusted) = match self.0.upgrade() {
            Some(wb) => {
                let wb = wb.read(cx);
                (
                    wb.folder.iter().cloned().collect(),
                    wb.is_workspace_trusted(),
                )
            }
            None => (Vec::new(), false),
        };
        nv_agent_host::mcp::load(user.as_deref(), &folders, trusted, &|k| {
            std::env::var(k).ok()
        })
    }

    fn open(&self, path: &Path, line: Option<u32>, window: &mut Window, cx: &mut App) {
        let Some(wb) = self.0.upgrade() else {
            return;
        };
        // Activates the editor where it is shown, or opens the file in the active group.
        let target = path.to_path_buf();
        wb.update(cx, |wb, cx| wb.open_path(target.clone(), window, cx));
        if let Some((_, ix)) = self.find(path, cx) {
            if let Some(line) = line {
                let view = wb.read(cx).documents[ix].cursor_view().clone();
                reveal_line(&view, line, cx);
            }
            return;
        }
        let Some(line) = line else {
            return;
        };
        // The file loads in the background: reveal the line once its editor exists (or stop
        // at the open error).
        let slot: Rc<RefCell<Option<Subscription>>> = Rc::default();
        let held = slot.clone();
        let error_key =
            crate::workbench::MessageSource::Open(crate::documents::absolute_clean(target.clone()))
                .key();
        let sub = cx.observe(&wb, move |wb, cx| {
            let found = wb
                .read(cx)
                .documents
                .iter()
                .find(|d| holds(d, &target))
                .map(|d| d.cursor_view().clone());
            let failed = wb.read(cx).has_open_error_key(&error_key);
            if let Some(view) = &found {
                reveal_line(view, line, cx);
            }
            if found.is_some() || failed {
                held.borrow_mut().take();
            }
        });
        *slot.borrow_mut() = Some(sub);
    }
}

// ---- commands ---------------------------------------------------------------------------

fn meta(id: &'static str, title: &'static str) -> CommandMeta {
    CommandMeta {
        id: CommandId(id),
        title,
        category: Some("Chat"),
    }
}

/// Run `f` on the active workbench's chat view, after the workbench update: the panel's
/// actions reach the editors through the workbench.
fn with_panel(
    cx: &mut App,
    f: impl FnOnce(&mut AgentPanel, &mut Window, &mut Context<AgentPanel>) + 'static,
) {
    Workbench::update_active(cx, move |wb, window, cx| {
        let panel = wb.agent_panel.clone();
        window.defer(cx, move |window, cx| {
            panel.update(cx, |p, cx| f(p, window, cx));
        });
    });
}

/// Show the secondary side bar and put the cursor in the chat input.
fn open_chat(cx: &mut App) {
    Workbench::update_active(cx, |wb, window, cx| wb.set_aux_visible(true, window, cx));
}

type PanelAction = fn(&mut AgentPanel, &mut Window, &mut Context<AgentPanel>);

pub fn register_chat_commands(reg: &mut Registry<AppHandler>) {
    reg.register(
        meta("workbench.action.chat.open", "Open Chat"),
        Rc::new(|_, _window, cx| open_chat(cx)),
    )
    .expect("unique");
    reg.register(
        meta("workbench.action.chat.focusInput", "Focus Chat Input"),
        Rc::new(|_, _window, cx| open_chat(cx)),
    )
    .expect("unique");
    let actions: [(&'static str, &'static str, PanelAction); 12] = [
        ("workbench.action.chat.submit", "Send", |p, _, cx| {
            p.submit(cx)
        }),
        (
            "workbench.action.chat.queueMessage",
            "Add to Queue",
            |p, _, cx| p.queue_message(cx),
        ),
        ("workbench.action.chat.cancel", "Cancel", |p, _, cx| {
            p.cancel(cx)
        }),
        ("workbench.action.chat.newChat", "New Chat", |p, w, cx| {
            p.new_chat(w, cx)
        }),
        (
            "workbench.action.chat.history",
            "Show Chats...",
            |p, _, cx| p.show_history(cx),
        ),
        ("workbench.action.chat.acceptTool", "Accept", |p, _, cx| {
            p.answer_permission(PermissionChoice::AllowOnce, cx)
        }),
        ("workbench.action.chat.skipTool", "Skip", |p, _, cx| {
            p.answer_permission(PermissionChoice::Reject, cx)
        }),
        ("chatEditing.acceptAllFiles", "Keep", |p, _, cx| {
            p.review(ReviewDecision::KeepAll, cx)
        }),
        ("chatEditing.discardAllFiles", "Undo", |p, w, cx| {
            p.undo_all(w, cx)
        }),
        (
            "workbench.action.chat.openModelPicker",
            "Open Model Picker",
            |p, _, cx| p.open_model_picker(cx),
        ),
        (
            "workbench.action.chat.openModePicker",
            "Open Mode Picker",
            |p, _, cx| p.open_mode_picker(cx),
        ),
        // Ours: VS Code has no session worktrees page.
        (
            "workbench.action.chat.worktrees",
            "Manage Worktrees",
            |p, _, cx| p.show_worktrees(cx),
        ),
    ];
    for (id, title, action) in actions {
        reg.register(
            meta(id, title),
            Rc::new(move |_, _window, cx| with_panel(cx, action)),
        )
        .expect("unique");
    }
}
