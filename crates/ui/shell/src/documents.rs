//! Open files and the editor groups showing them. Open (dialog, CLI, or path; pinned or
//! preview), untitled files, save and save as, close with the VS Code dirty prompt, the
//! dirty prompt on window close and quit, the window title and the status bar items. The
//! group and tab bookkeeping is `nv_workspace::EditorGroups`; this module owns the documents
//! (one editor view each) and keeps focus on the active group's editor.
mod stream_open;

use crate::hot_exit::ShutdownReason;
use crate::save_actions::SaveOptions;
use crate::{
    completion::{Completer, Completion, completion},
    labels::{tab_descriptions, tildify, untitled_name},
    statusbar::{Align, Kind, StatusEntry},
    workbench::{MessageSource, Workbench},
};
use gpui::{
    App, AppContext, AsyncWindowContext, Context, Entity, Focusable, PathPromptOptions,
    PromptLevel, Subscription, Task, WeakEntity, Window, WindowHandle,
};
use nv_editor::save_actions::SaveReason;
use nv_editor::{Editor, EditorOptions};
use nv_editor_view::{EditorEvent, EditorView};
use nv_fs::{FileMeta, FsError, Loaded};
use nv_settings::AutoSave;
use nv_text::{Buffer, LineEnding};
use nv_workspace::{GroupId, OpenMode};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// A document's identity for work that finishes later (a load, a save, a prompt): tabs move
/// and close meanwhile.
pub type DocId = u64;

/// Why an agent's write to a document was refused. `stale`: the file changed on disk since the
/// document read it, and the document should take the file's text.
pub(crate) struct AgentWriteRefused {
    pub message: String,
    pub stale: bool,
}

/// The editors that are not text: a view of their own in a tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaneKind {
    WorkspaceTrust,
    Settings,
    Keybindings,
    Welcome,
    Git,
    /// A page of an extension, by the name its host gave it.
    Page(String),
    /// What an extension is, by its key.
    Extension(String),
}

impl PaneKind {
    /// The tab's name.
    pub fn title(&self) -> &'static str {
        match self {
            PaneKind::WorkspaceTrust => crate::trust::strings::EDITOR_INPUT_NAME,
            PaneKind::Settings => crate::settings_commands::strings::EDITOR_TITLE,
            PaneKind::Keybindings => crate::keybindings_commands::strings::EDITOR_TITLE,
            PaneKind::Welcome => crate::welcome::strings::TITLE,
            PaneKind::Git => crate::git_tab::strings::TITLE,
            // Each has a name of its own.
            PaneKind::Page(_) => "Page",
            PaneKind::Extension(_) => "Extension",
        }
    }
}

/// What a pane tab shows.
#[derive(Clone)]
pub struct PaneDoc {
    pub kind: PaneKind,
    pub view: gpui::AnyView,
    /// What the view takes the keyboard with.
    pub focus: gpui::FocusHandle,
}

/// One editor view of a document: the editor of the group that shows it. All views of a
/// document share one buffer ([`nv_text::SharedBuffer`]); selections, scroll and decorations
/// are per view.
pub(crate) struct DocView {
    pub(crate) group: GroupId,
    pub(crate) view: Entity<EditorView>,
    /// The Markdown preview the group shows instead of the view.
    preview: Option<Entity<crate::markdown_preview::MarkdownPreview>>,
    _subscription: Subscription,
}

pub struct Document {
    pub id: DocId,
    /// The file on disk (or to be created), as it was opened or saved: VS Code keeps the
    /// path it was given, symlinks included. `None` for an untitled document never saved.
    pub path: Option<PathBuf>,
    /// `path` with symlinks, `..` and letter case resolved: one file under two names opens
    /// once. `None` until the file has loaded.
    pub(crate) key: Option<PathBuf>,
    /// N of an `Untitled-N` document, until it is saved.
    pub untitled: Option<u32>,
    /// Opened from a path that does not exist (`code missing.txt`). VS Code's untitled
    /// editor with an associated path: dirty until the first save creates the file.
    pub new_file: bool,
    /// The file is still being read; the editor is an empty read-only placeholder (or, for a
    /// streamed open, the head so far). While `true` no save, backup or LSP open may use it.
    pub loading: bool,
    /// Bumped whenever a load, stream or reload starts or is cancelled: results carrying an
    /// older epoch belong to a superseded read and are dropped.
    pub(crate) load_epoch: u64,
    /// The running tail stream once the head is shown (`None` before head and after finish).
    pub(crate) stream: Option<stream_open::StreamSession>,
    /// The large-file confirmation placeholder shown instead of this file's editor.
    pub large_file_prompt: Option<crate::large_file_confirmation::LargeFilePrompt>,
    /// The first view the document got. Text-level jobs (save, language server sync, agent
    /// and review edits, search and replace, workspace edits) go through it.
    primary: DocView,
    /// The views of the other groups that show the document.
    others: Vec<DocView>,
    /// The group whose view cursor-sensitive features (hover, completion, rename, peek,
    /// word highlights, ...) act on: the active group's, except while an event from the view
    /// of another group is handled (a pointer over an inactive group).
    cursor_group: Cell<GroupId>,
    /// A diff tab (its primary view is its modified pane): no path, never dirty, never saved.
    pub diff: Option<crate::diff_editor::DiffDoc>,
    /// A pane tab (Manage Workspace Trust): its own view instead of an editor (the primary view
    /// is an empty placeholder), no path, never dirty, never saved.
    pub pane: Option<PaneDoc>,
    /// A read-only document made of text, not of a file (Default Settings): its tab's name.
    /// No path, never dirty, never saved, not remembered by the session.
    pub virtual_name: Option<String>,
    pub meta: FileMeta,
    /// The file is gone from disk while its tab stays (VS Code's `ORPHAN` model state).
    pub deleted: bool,
    /// The file's stamp when this document last read or wrote it: a different one on disk
    /// means the file changed behind its back.
    pub(crate) disk: Option<nv_fs::DiskStamp>,
    /// A save found newer content on disk and the user kept their edits: auto save leaves
    /// the document alone until they save it themselves.
    conflict: bool,
    /// The file changed on disk while the document had unsaved edits: when it is clean
    /// again (undone), it reloads.
    changed_on_disk: bool,
    /// [`Editor::alternative_version`] of the text last written to (or read from) disk, so
    /// undoing back to it reads clean like VS Code.
    pub saved_version: u64,
    /// [`Editor::alternative_version`] after the agent's last edit to this document.
    pub(crate) agent_version: Option<u64>,
    /// The user edited the document after the agent did, and the agent's changes to it are
    /// not decided yet: VS Code's `allEditsAreFromUs`, which stays false even after the user
    /// saves. The agent's edits (and a review Undo) are then never saved for the user.
    pub(crate) user_edited: bool,
    /// The tab label, kept current by [`Workbench::refresh_name`].
    name: String,
    saves: Saves,
    /// Bumped by every edit; an `afterDelay` auto save only runs if it is unchanged.
    autosave_epoch: u64,
    /// The one timer that makes this document's next backup: an edit replaces it, a save,
    /// revert or close drops it.
    pub(crate) backup_timer: Option<Task<()>>,
    /// What Save with Encoding replaced (the encoding, the saved version): given back when
    /// the save is refused because the text does not fit, so the document is not left in an
    /// encoding that cannot hold it, dirty, with every later save failing.
    pub(crate) encoding_before_save: Option<(&'static str, u64)>,
    /// What this document was backed up under before its key or its backup folder changed
    /// (Save As, rename, Open Folder): those backups go once a write under the current ones
    /// completes, or the document is clean.
    pub(crate) stale_backups: Vec<crate::hot_exit::Located>,
    /// The indentation settings last applied to the editor.
    indentation: Option<IndentSettings>,
    /// The language the user chose in Change Language Mode: a rename or Save As keeps it
    /// instead of detecting one from the new name. `None` while the language is detected.
    pub language_override: Option<&'static str>,
}

/// The order a command closes several editors in (`doGetEditorsToClose`): most recently
/// used first for Close Others and Close Saved, left to right for the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CloseOrder {
    Tabs,
    Recent,
}

/// `editor.detectIndentation`, `editor.tabSize` and `editor.insertSpaces`. VS Code touches
/// an editor's indentation only when these change (`_setModelOptionsForModel`), so a
/// detected or chosen indentation survives other settings changes and theme switches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct IndentSettings {
    detect: bool,
    tab_size: u32,
    insert_spaces: bool,
}

impl IndentSettings {
    fn of(settings: &nv_settings::Settings) -> Self {
        Self {
            detect: settings.editor.detect_indentation,
            tab_size: settings.editor.tab_size,
            insert_spaces: settings.editor.insert_spaces,
        }
    }

    /// The editor's tab size and spaces: guessed from its text when detecting (the settings
    /// are the defaults), else the settings.
    fn resolve(self, rope: &nv_text::Rope) -> (u32, bool) {
        if self.detect {
            let guess = nv_editor::guess_indentation(rope, self.tab_size, self.insert_spaces);
            (guess.tab_size, guess.insert_spaces)
        } else {
            (self.tab_size, self.insert_spaces)
        }
    }
}

/// VS Code's `SaveSequentializer` (a `TaskSequentializer`) for one document: the write in
/// flight, and the save queued to run after it.
#[derive(Default)]
struct Saves {
    running: Option<RunningSave>,
    queued: Option<QueuedSave>,
    /// How many moves of the document's file are under way (the Explorer renames or moves it
    /// or a folder above it). While there are any, no write starts or restarts: it could
    /// land at the old path while the file is being copied away and be deleted with it. A
    /// save requested meanwhile queues, and runs when the move is over, at the new path or,
    /// if the move failed, the old one.
    moving: u32,
    /// The next write makes a read-only file writable first (the error's "Overwrite").
    unlock: bool,
}

struct RunningSave {
    version: u64,
    path: PathBuf,
    /// The document's path when the write started: if it differs when the write ends, the
    /// file was renamed or moved meanwhile.
    started_at: Option<PathBuf>,
    /// Set when the document was renamed or moved while the write runs: the write must not
    /// put the file back at its old path.
    abandon: Arc<AtomicBool>,
    /// Where `path` is now, once the file it targets has moved (set by
    /// [`Document::retarget_saves`]). `path` itself stays what the write was started with:
    /// that is where it wrote, and what a save joining it is compared with.
    moved_to: Option<PathBuf>,
    waiters: Vec<Completer<bool>>,
}

/// `TaskSequentializer.queue`: a later save replaces the queued one, and every caller gets
/// the result of the one that runs.
struct QueuedSave {
    path: PathBuf,
    waiters: Vec<Completer<bool>>,
}

impl Document {
    /// The first view the document got: text-level jobs (save, language server sync, agent
    /// and review edits, search and replace, workspace edits, rename on disk) use it.
    pub fn primary_view(&self) -> &Entity<EditorView> {
        &self.primary.view
    }

    /// The view cursor-sensitive features act on: the active group's view (see
    /// [`Workbench::active_view`]); the primary when that group does not show the document.
    pub fn cursor_view(&self) -> &Entity<EditorView> {
        self.view_in(self.cursor_group.get())
            .unwrap_or(&self.primary.view)
    }

    /// The view shown in `group`, if any.
    pub fn view_in(&self, group: GroupId) -> Option<&Entity<EditorView>> {
        self.views().find(|(g, _)| *g == group).map(|(_, v)| v)
    }

    /// The Markdown preview shown in `group` instead of the source.
    pub fn preview_in(
        &self,
        group: GroupId,
    ) -> Option<&Entity<crate::markdown_preview::MarkdownPreview>> {
        std::iter::once(&self.primary)
            .chain(&self.others)
            .find(|v| v.group == group)
            .and_then(|v| v.preview.as_ref())
    }

    /// Every Markdown preview of the document.
    pub(crate) fn previews(&self) -> Vec<Entity<crate::markdown_preview::MarkdownPreview>> {
        std::iter::once(&self.primary)
            .chain(&self.others)
            .filter_map(|v| v.preview.clone())
            .collect()
    }

    pub(crate) fn set_preview(
        &mut self,
        group: GroupId,
        preview: Option<Entity<crate::markdown_preview::MarkdownPreview>>,
    ) {
        if let Some(v) = std::iter::once(&mut self.primary)
            .chain(&mut self.others)
            .find(|v| v.group == group)
        {
            v.preview = preview;
        }
    }

    /// The view with entity id `id`, if it is one of the document's.
    pub fn view_by_id(&self, id: gpui::EntityId) -> Option<&Entity<EditorView>> {
        self.views().map(|(_, v)| v).find(|v| v.entity_id() == id)
    }

    /// Every view with the group that shows it, primary first.
    pub fn views(&self) -> impl Iterator<Item = (GroupId, &Entity<EditorView>)> {
        std::iter::once(&self.primary)
            .chain(&self.others)
            .map(|v| (v.group, &v.view))
    }

    /// Run `f` on every view (decoration state lives in each view).
    pub fn for_each_view(
        &self,
        cx: &mut App,
        mut f: impl FnMut(&mut EditorView, &mut Context<EditorView>),
    ) {
        for (_, view) in self.views() {
            view.update(cx, |v, cx| f(v, cx));
        }
    }

    /// Run `f` on the editor of every view (decoration state is per editor).
    pub fn for_each_editor(&self, cx: &mut App, mut f: impl FnMut(&mut Editor)) {
        for (_, view) in self.views() {
            view.update(cx, |v, cx| v.update_editor(cx, |ed| f(ed)));
        }
    }

    /// The group whose view `view` is.
    pub(crate) fn group_of_view(&self, view: gpui::EntityId) -> Option<GroupId> {
        self.views()
            .find(|(_, v)| v.entity_id() == view)
            .map(|(g, _)| g)
    }

    /// Keep the views whose group is in `shown` (the groups that show the document). When the
    /// primary's group is not among them another view becomes primary; when none is, the
    /// primary moves to the first shown group. Whether another view became primary.
    fn prune_views(&mut self, shown: &[GroupId]) -> bool {
        if shown.is_empty() {
            return false;
        }
        self.others.retain(|v| shown.contains(&v.group));
        if shown.contains(&self.primary.group) {
            return false;
        }
        if self.others.is_empty() {
            self.primary.group = shown[0];
            false
        } else {
            let promoted = self.others.remove(0);
            self.primary = promoted;
            true
        }
    }

    /// The tab label: the file name, or an untitled editor's first line or `Untitled-N`.
    pub fn file_name(&self) -> String {
        self.name.clone()
    }

    /// The path the tab's file icon is chosen by (none for an untitled document).
    pub fn icon_path(&self) -> &Path {
        self.file().unwrap_or(Path::new(""))
    }

    /// The file this tab shows: its own, or the one a diff tab compares.
    pub fn file(&self) -> Option<&Path> {
        self.path
            .as_deref()
            .or_else(|| self.diff.as_ref().map(|d| d.change.file.as_path()))
    }

    fn untitled_label(&self) -> Option<String> {
        self.untitled.map(|n| format!("Untitled-{n}"))
    }

    /// VS Code `getTitle(SHORT)`: the name, and for an untitled editor named after its first
    /// line, `name • Untitled-N`.
    pub fn short_title(&self) -> String {
        match self.untitled_label() {
            Some(label) if label != self.name && self.path.is_none() => {
                format!("{} \u{2022} {label}", self.name)
            }
            _ => self.name.clone(),
        }
    }

    /// VS Code's medium description, which tells same-name tabs apart: the file's folder
    /// (home as `~`), or an untitled editor's `Untitled-N` when its name differs.
    pub fn description(&self) -> Option<String> {
        match (self.file(), self.untitled_label()) {
            (None, Some(label)) => (label != self.name).then_some(label),
            (Some(path), _) => {
                let home = std::env::var_os("HOME").map(PathBuf::from);
                path.parent().map(|dir| tildify(dir, home.as_deref()))
            }
            (None, None) => None,
        }
    }

    /// VS Code `getCharacterCountInRange` summed over the selections: code points (a
    /// surrogate pair is one), each line break its own length (CRLF is two chars either way).
    fn selected_chars(&self, ed: &Editor) -> usize {
        let rope = ed.rope();
        ed.selections()
            .ranges()
            .iter()
            .map(|r| rope.byte_to_char(r.end()) - rope.byte_to_char(r.start()))
            .sum()
    }

    /// A write of this document is in flight (its `SaveSequentializer` is running).
    pub fn save_in_flight(&self) -> bool {
        self.saves.running.is_some()
    }

    /// A save is queued to run after the write in flight.
    pub fn save_queued(&self) -> bool {
        self.saves.queued.is_some()
    }

    /// `files.autoSave` may save it: VS Code never auto saves an untitled editor, including
    /// one opened for a path that does not exist yet.
    pub(crate) fn auto_saves(&self) -> bool {
        self.path.is_some() && !self.new_file && !self.conflict
    }

    /// The path this document has once `from` (or the entry that `from_key` identified
    /// before it moved) is at `to`; `None` when the document is not at or under it.
    pub(crate) fn path_after_move(
        &self,
        from: &Path,
        from_key: &Path,
        to: &Path,
    ) -> Option<PathBuf> {
        let by_path = self.path.as_deref().and_then(|p| p.strip_prefix(from).ok());
        let by_key = || {
            self.key
                .as_deref()
                .and_then(|k| k.strip_prefix(from_key).ok())
        };
        let rest = by_path.or_else(by_key)?;
        Some(if rest.as_os_str().is_empty() {
            to.to_path_buf()
        } else {
            to.join(rest)
        })
    }

    /// Whether the write in flight puts the document's own file back: it targets the
    /// document's path or something under the entry that moves. A Save As to some other
    /// file the user chose is not touched by the move.
    fn running_save_follows_file(&self, from: &Path) -> bool {
        self.saves
            .running
            .as_ref()
            .is_some_and(|r| Some(&r.path) == self.path.as_ref() || r.path.starts_with(from))
    }

    /// The file this document saves to is about to move: the write in flight must not
    /// replace it, or put it back at its old path. Called before the file moves.
    pub(crate) fn abandon_saves_for_move(&mut self, from: &Path) {
        if self.running_save_follows_file(from)
            && let Some(running) = &self.saves.running
        {
            running.abandon.store(true, Ordering::SeqCst);
        }
    }

    /// The document moved from `old_path` to `path` (`from` moved to `to`): a write in
    /// flight at the old place is dropped, and a queued save of the file goes to the new
    /// path. A queued Save As to some other file the user chose keeps its target.
    pub(crate) fn retarget_saves(
        &mut self,
        old_path: Option<&Path>,
        from: &Path,
        to: &Path,
        path: &Path,
    ) {
        self.abandon_saves_for_move(from);
        if let Some(running) = &mut self.saves.running {
            if Some(running.path.as_path()) == old_path {
                running.moved_to = Some(path.to_path_buf());
            } else if let Ok(rest) = running.path.strip_prefix(from) {
                running.moved_to = Some(to.join(rest));
            }
        }
        if let Some(queued) = &mut self.saves.queued {
            if Some(queued.path.as_path()) == old_path {
                queued.path = path.to_path_buf();
            } else if let Ok(rest) = queued.path.strip_prefix(from) {
                queued.path = to.join(rest);
            }
        }
    }

    /// The file is about to move: from now until [`Workbench::end_move`] no write of this
    /// document starts, and a save waits.
    pub(crate) fn hold_saves_for_move(&mut self) {
        self.saves.moving += 1;
    }

    /// The document has a move under way. For tests.
    #[doc(hidden)]
    pub fn moving(&self) -> bool {
        self.saves.moving > 0
    }

    /// The write in flight was dropped by a move. For tests.
    #[doc(hidden)]
    pub fn save_abandoned(&self) -> bool {
        self.saves
            .running
            .as_ref()
            .is_some_and(|r| r.abandon.load(Ordering::SeqCst))
    }

    /// Whether a backup timer is pending for this document. For tests.
    #[doc(hidden)]
    pub fn backup_timer_for_test(&self) -> bool {
        self.backup_timer.is_some()
    }

    /// The stamp of the file as this document last read or wrote it. For tests.
    #[doc(hidden)]
    pub fn disk_stamp(&self) -> Option<nv_fs::DiskStamp> {
        self.disk
    }

    /// The editor holds edits that were not read from or written to the file. Unlike
    /// [`Document::is_dirty`] it does not count a new file (opened for a path that does not
    /// exist) as edited before anyone has typed in it.
    pub fn has_unsaved_edits(&self, cx: &App) -> bool {
        !self.loading
            && self.diff.is_none()
            && self.pane.is_none()
            && self.primary_view().read(cx).editor().alternative_version() != self.saved_version
    }

    /// Makes the document dirty without a change of text (Save with Encoding on a clean file):
    /// no editor version equals the sentinel, until the next write sets the saved version.
    pub(crate) fn force_dirty(&mut self) {
        self.saved_version = u64::MAX;
    }

    pub fn is_dirty(&self, cx: &App) -> bool {
        let ed = self.primary_view().read(cx).editor();
        if self.loading || self.diff.is_some() || self.pane.is_some() || self.virtual_name.is_some()
        {
            false
        } else if self.new_file {
            true
        } else if self.path.is_none() {
            // An untitled editor is dirty unless it is empty.
            ed.rope().len_bytes() > 0
        } else {
            ed.alternative_version() != self.saved_version
        }
    }
}

/// VS Code's default `window.title` on macOS, `${activeEditorShort}${separator}${rootName}
/// ${separator}${profileName}`, where empty parts drop out with their separator
/// (`main.rs — ws`) and the default profile has no name; the product name when all are
/// empty. The dirty state is the window's edited dot ([`Workbench::edited`]), not a title
/// glyph.
pub fn window_title(active_editor_short: Option<&str>, root: Option<&str>) -> String {
    let parts: Vec<&str> = [active_editor_short, root]
        .into_iter()
        .flatten()
        .filter(|p| !p.trim().is_empty())
        .collect();
    if parts.is_empty() {
        return "notvscode".to_string();
    }
    parts.join(" \u{2014} ")
}

/// `workbench.action.quit`: each window backs up its dirty files (`files.hotExit`, and the
/// next start brings them back) and asks only about what could not be backed up, then closes;
/// the app quits once the last window has (`confirm_shutdown`).
pub fn quit(cx: &mut App) {
    // Before any question that may cancel the quit.
    crate::session::save_all_windows(cx);
    let windows: Vec<WindowHandle<Workbench>> = cx
        .windows()
        .into_iter()
        .filter_map(|w| w.downcast::<Workbench>())
        .collect();
    quit_windows(windows, cx);
}

/// Quit once the language servers have had [`nv_lsp::QUIT_WAIT`] to shut down; the
/// windows' own stops started when they closed.
fn finish_quit(cx: &mut App) {
    finish_quit_with(cx, |cx| cx.quit());
}

/// [`finish_quit`] with `quit` in place of ending the app (tests cannot end theirs).
#[doc(hidden)]
pub fn finish_quit_with(cx: &mut App, quit: impl FnOnce(&mut App)) {
    crate::folder::flush_storage(cx);
    // The windows are gone, and their agent panels with them: each agent was only told to
    // exit, with its kill scheduled seconds ahead. Finish it here, in one short grace (plan
    // 4's quit stop, which walks the panels, finds none left).
    nv_agent_host::stop_all_agents(nv_agent_host::QUIT_GRACE);
    nv_lsp::wait_for_stops(nv_lsp::QUIT_WAIT);
    quit(cx);
}

fn quit_windows(mut windows: Vec<WindowHandle<Workbench>>, cx: &mut App) {
    let Some(handle) = windows.pop() else {
        finish_quit(cx);
        return;
    };
    let result = handle.update(cx, |wb, window, cx| {
        wb.confirm_shutdown(ShutdownReason::Quit, window, cx, move |wb, window, cx| {
            // The answer went ahead: the windows as they are now are what comes back.
            wb.save_session_for_quit(window, cx);
            window.remove_window();
            cx.defer(move |cx| quit_windows(windows, cx));
        })
    });
    if result.is_err() {
        finish_quit(cx);
    }
}

impl Workbench {
    pub fn doc(&self, id: DocId) -> Option<&Document> {
        self.documents.iter().find(|d| d.id == id)
    }

    pub(crate) fn doc_mut(&mut self, id: DocId) -> Option<&mut Document> {
        self.documents.iter_mut().find(|d| d.id == id)
    }

    pub(crate) fn doc_for_path(&self, path: &Path) -> Option<DocId> {
        self.documents
            .iter()
            .find(|d| d.path.as_deref() == Some(path))
            .map(|d| d.id)
    }

    /// The active group's active document.
    pub fn active_document(&self) -> Option<&Document> {
        self.groups.active_doc().and_then(|id| self.doc(id))
    }

    /// The document an editor command bound to the editor's focus acts on (problem
    /// navigation, hover, smart select, format, code actions, go to, rename, parameter
    /// hints, word highlights): the active document, or none while the focus is in the
    /// Source Control input. VS Code runs those EditorActions on the focused editor, and the
    /// input has none of their contributions but the hover (its own; see `show_hover`).
    pub fn editor_command_target(&self, window: &Window, cx: &App) -> Option<&Document> {
        if self.scm_input_focused(window, cx) || self.active_markdown_preview().is_some() {
            return None;
        }
        self.active_document()
    }

    /// The active group's view of the active document (cursor-sensitive features).
    pub fn active_view(&self) -> Option<Entity<EditorView>> {
        let group = self.groups.active_group().id;
        self.active_document()
            .map(|d| d.view_in(group).unwrap_or(d.primary_view()).clone())
    }

    fn index_of(&self, id: DocId) -> Option<usize> {
        self.documents.iter().position(|d| d.id == id)
    }

    pub fn has_dirty(&self, cx: &App) -> bool {
        self.documents.iter().any(|d| d.is_dirty(cx))
    }

    /// `workbench.action.files.openFile`: the macOS open panel, files only, several at once.
    pub fn open_file_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            update_workbench(&this, cx, |wb, window, cx| {
                wb.open_paths_or_folder(paths, false, window, cx)
            })
            .await;
        })
        .detach();
    }

    /// Open `path` pinned in the active group (or switch to its tab).
    pub fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open_path_with(path, OpenMode::Pinned, window, cx);
    }

    /// Open `path` in the active group as a preview (replacing the group's preview tab) or
    /// pinned. A file already open is activated in the group that shows it.
    pub fn open_path_with(
        &mut self,
        path: PathBuf,
        mode: OpenMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_paths_with(vec![path], false, mode, window, cx);
    }

    /// Open several files pinned, like VS Code's `openEditors`; see
    /// [`Workbench::open_paths_with`].
    pub fn open_paths(
        &mut self,
        paths: Vec<PathBuf>,
        create_missing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_paths_with(paths, create_missing, OpenMode::Pinned, window, cx);
    }

    /// Each file gets a tab in the active group right away, to the right of the active one
    /// and in order, and the first is activated; a file already open is activated where it
    /// is shown. The text arrives when its load finishes; until then the tab's editor is
    /// empty and read-only. With `create_missing` (the command line), a path that does not
    /// exist opens as a new file that the first save creates.
    pub fn open_paths_with(
        &mut self,
        paths: Vec<PathBuf>,
        create_missing: bool,
        mode: OpenMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // `workbench.editor.enablePreview: false`: every open pins.
        let mode = if self.settings.settings().workbench.enable_preview {
            mode
        } else {
            OpenMode::Pinned
        };
        let mut first = None;
        for path in paths {
            let path = absolute_clean(path);
            if let Some(id) = self.doc_for_path(&path) {
                first.get_or_insert(id);
                continue;
            }
            let id = self.start_open(path, mode, create_missing, window, cx);
            first.get_or_insert(id);
        }
        if let Some(id) = first {
            self.show_document(id, mode, window, cx);
        }
    }

    /// A tab for `path` in the active group with its file being read; the text arrives
    /// when the load finishes ([`Workbench::finish_open`]). Does not activate it.
    fn start_open(
        &mut self,
        path: PathBuf,
        mode: OpenMode,
        create_missing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DocId {
        self.start_open_at_opts(path, mode, create_missing, (None, false), true, window, cx)
    }

    /// [`Workbench::start_open`] with the tab at `index` (`None`: right of the active one),
    /// pinned when `sticky`.
    pub(crate) fn start_open_at(
        &mut self,
        path: PathBuf,
        mode: OpenMode,
        create_missing: bool,
        (index, sticky): (Option<usize>, bool),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DocId {
        self.start_open_at_opts(
            path,
            mode,
            create_missing,
            (index, sticky),
            true,
            window,
            cx,
        )
    }

    /// [`Workbench::start_open_at`] with `confirm_large` for the
    /// `workbench.editorLargeFileConfirmation` gate (`false` for background workspace-edit
    /// opens and hot-exit backup restores). Above the limit the tab opens VS Code's
    /// confirmation placeholder without reading a byte of the file (`limits` unset, as
    /// VS Code's `FileEditorInput.ensureLimits`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start_open_at_opts(
        &mut self,
        path: PathBuf,
        mode: OpenMode,
        create_missing: bool,
        (index, sticky): (Option<usize>, bool),
        confirm_large: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DocId {
        let id = self.insert_loading_open(&path, mode, (index, sticky), window, cx);
        if confirm_large
            && let Some(size) =
                crate::large_file_confirmation::confirmation_for_file(&self.settings, &path)
        {
            let focus = cx.focus_handle();
            if let Some(doc) = self.doc_mut(id) {
                doc.large_file_prompt =
                    Some(crate::large_file_confirmation::LargeFilePrompt { size, focus });
            }
            self.refresh_name(id, cx);
            self.sync_editor_state(window, cx);
            return id;
        }
        self.spawn_open_load(id, path, create_missing, window, cx);
        id
    }

    fn insert_loading_open(
        &mut self,
        path: &Path,
        mode: OpenMode,
        (index, sticky): (Option<usize>, bool),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DocId {
        let options = EditorOptions {
            read_only: true,
            ..EditorOptions::default()
        };
        let editor = Editor::new(Buffer::new(""), None, options);
        let id = self.insert_document(
            Some(path.to_path_buf()),
            None,
            editor,
            FileMeta::new_utf8(LineEnding::Lf),
            window,
            cx,
        );
        if let Some(doc) = self.doc_mut(id) {
            doc.loading = true;
        }
        let replaced = self.groups.open_at(id, mode, None, index, sticky);
        self.drop_unshown(replaced);
        // A file that was closed lately comes back as it was left.
        let group = self.groups.active_group().id;
        if let Some(state) = self.view_memento.get(path, group).cloned() {
            self.queue_view_state(path.to_path_buf(), group, state);
        }
        id
    }

    pub(crate) fn spawn_open_load(
        &mut self,
        id: DocId,
        path: PathBuf,
        create_missing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let read_options = self.read_options(&path, None);
        self.spawn_load_with(id, path, create_missing, read_options, true, window, cx);
    }

    /// A loading document at `path` with no background read started (a test drives the
    /// result by hand through [`finish_open_for_test`]).
    #[doc(hidden)]
    pub fn start_open_without_load_for_test(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DocId {
        self.insert_loading_open(&path, OpenMode::Pinned, (None, false), window, cx)
    }

    /// Deliver the load result of a load begun at `requested_path`. For tests.
    #[doc(hidden)]
    pub fn finish_open_for_test(
        &mut self,
        id: DocId,
        requested_path: &Path,
        key: PathBuf,
        result: Result<Loaded, FsError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_open(id, requested_path, key, result, false, window, cx);
    }

    /// The document for `path` however it was opened (by name or by resolved key).
    pub fn doc_for_any_path(&self, path: &Path) -> Option<DocId> {
        let path = &nv_fs::clean_path(path);
        let key = dedupe_key(path);
        self.documents
            .iter()
            .find(|d| {
                d.path.as_deref() == Some(path)
                    || d.key.as_deref() == Some(path)
                    || d.key.as_deref() == Some(key.as_path())
            })
            .map(|d| d.id)
    }

    /// Load `path` as a document in the active group without leaving the editor the user is
    /// in (a workspace edit changes files nobody has open: they become tabs with unsaved
    /// changes, as VS Code's bulk edit leaves them in memory).
    pub(crate) fn open_background(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DocId {
        let path = absolute_clean(path);
        if let Some(id) = self.doc_for_any_path(&path) {
            return id;
        }
        let previous = self.groups.active_doc();
        let group = self.groups.active_index();
        let id = self.start_open_at_opts(
            path,
            OpenMode::Pinned,
            false,
            (None, false),
            false,
            window,
            cx,
        );
        if let Some(previous) = previous
            && let Some(tab) = self.groups.groups()[group].index_of(previous)
        {
            self.groups.activate(group, tab);
        }
        id
    }

    /// Activate the open document `id` where it is shown (pinning it for a pinned open).
    pub(crate) fn show_document(
        &mut self,
        id: DocId,
        mode: OpenMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Where it is shown: the active group when that has it, else the first that does.
        let group = Some(self.groups.active_index())
            .filter(|g| self.groups.groups()[*g].contains(id))
            .or_else(|| self.groups.groups().iter().position(|g| g.contains(id)))
            .unwrap_or(self.groups.active_index());
        let replaced = self.groups.open(id, mode, Some(group));
        self.drop_unshown(replaced);
        self.focus_active_editor(window, cx);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn insert_document(
        &mut self,
        path: Option<PathBuf>,
        untitled: Option<u32>,
        mut editor: Editor,
        meta: FileMeta,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DocId {
        let settings = self.settings.for_language(editor.language().id);
        crate::settings::apply_editor_options(&mut editor, &settings);
        let id = self.next_doc_id;
        self.next_doc_id += 1;
        let saved_version = editor.alternative_version();
        let group = self.groups.active_group().id;
        let primary = self.make_view(id, group, editor, window, cx);
        let mut doc = Document {
            id,
            path,
            key: None,
            untitled,
            new_file: false,
            loading: false,
            load_epoch: 0,
            stream: None,
            large_file_prompt: None,
            cursor_group: Cell::new(primary.group),
            primary,
            others: Vec::new(),
            diff: None,
            pane: None,
            virtual_name: None,
            meta,
            deleted: false,
            disk: None,
            conflict: false,
            changed_on_disk: false,
            saved_version,
            name: String::new(),
            saves: Saves::default(),
            autosave_epoch: 0,
            agent_version: None,
            user_edited: false,
            indentation: None,
            language_override: None,
            backup_timer: None,
            encoding_before_save: None,
            stale_backups: Vec::new(),
        };
        doc.name = doc_name(&doc, cx);
        self.documents.push(doc);
        id
    }

    /// A view of document `id` in `group` showing `editor`, styled by the settings of the
    /// editor's language and wired to the document's event handler.
    fn make_view(
        &mut self,
        id: DocId,
        group: GroupId,
        editor: Editor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DocView {
        let settings = self.settings.for_language(editor.language().id);
        let style = self.editor_style_for(&settings, cx);
        let blinks = crate::settings::cursor_blinks(&settings);
        let view = cx.new(|cx| {
            let mut view = EditorView::new(editor, style, window, cx);
            view.set_cursor_blinking(blinks, cx);
            view
        });
        let subscription = cx.subscribe_in(&view, window, move |wb, emitter, ev, window, cx| {
            wb.on_editor_event(id, emitter.entity_id(), ev.clone(), window, cx);
        });
        DocView {
            group,
            view,
            preview: None,
            _subscription: subscription,
        }
    }

    /// The view `doc` has in `group`, creating a sibling of the primary view on first use. The
    /// new view starts where the view the user is in stands (cursor and scroll), as VS Code's
    /// split does. A diff or pane tab has one view only.
    pub(crate) fn ensure_view(
        &mut self,
        doc: DocId,
        group: GroupId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<EditorView>> {
        let d = self.doc(doc)?;
        if let Some(view) = d.view_in(group) {
            return Some(view.clone());
        }
        if d.diff.is_some() || d.pane.is_some() {
            return Some(d.primary_view().clone());
        }
        let source = d
            .views()
            .map(|(_, v)| v)
            .find(|v| crate::workbench::editor_focused(Some(window), v, cx))
            .unwrap_or(d.primary_view())
            .clone();
        let (editor, scroll_x) = {
            let source = source.read(cx);
            (source.editor().sibling_here(), source.scroll_x())
        };
        let made = self.make_view(doc, group, editor, window, cx);
        let view = made.view.clone();
        // The owners of the decorations (semantic tokens, quick diff) keep every view's alike.
        let state = self.doc(doc)?.primary_view().read(cx).decoration_state();
        view.update(cx, |v, cx| {
            v.set_scroll_x(scroll_x, cx);
            v.set_decoration_state(state, cx);
        });
        self.doc_mut(doc)?.others.push(made);
        Some(view)
    }

    /// Drop the views of `doc` whose group no longer shows it; promote a view to primary if
    /// the primary's group dropped it.
    pub(crate) fn prune_views(&mut self, doc: DocId, cx: &mut Context<Self>) {
        let shown: Vec<GroupId> = self
            .groups
            .groups()
            .iter()
            .filter(|g| g.contains(doc))
            .map(|g| g.id)
            .collect();
        // The servers hear the edits the outgoing primary tracked before it goes.
        let promoting = self.doc(doc).is_some_and(|d| {
            !shown.is_empty() && !shown.contains(&d.primary.group) && !d.others.is_empty()
        });
        if promoting {
            self.lsp_changed(doc, cx);
        }
        let before_views: Vec<gpui::EntityId> = self
            .doc(doc)
            .map(|d| d.views().map(|(_, v)| v.entity_id()).collect())
            .unwrap_or_default();
        let promoted = self.doc_mut(doc).is_some_and(|d| d.prune_views(&shown));
        for view in before_views {
            let still_shown = self.doc(doc).and_then(|d| d.view_by_id(view)).is_some();
            if !still_shown {
                self.hover.view_pruned(view);
                self.word_highlight_view_pruned(view);
            }
        }
        if promoted {
            self.lsp_retrack(doc, cx);
        }
    }

    /// Every document has exactly one view per group that shows it.
    pub(crate) fn sync_views(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut shown: Vec<(DocId, GroupId)> = Vec::new();
        for g in self.groups.groups() {
            shown.extend(g.tabs().iter().map(|t| (t.doc, g.id)));
        }
        // Nothing to do while the groups show what they showed.
        if shown != self.synced_views {
            let mut docs: Vec<DocId> = shown.iter().map(|(d, _)| *d).collect();
            docs.sort_unstable();
            docs.dedup();
            for doc in docs {
                self.prune_views(doc, cx);
            }
            for &(doc, group) in &shown {
                self.ensure_view(doc, group, window, cx);
            }
            self.synced_views = shown;
        }
        self.follow_active_group();
    }

    /// Make `id` a diff tab.
    pub(crate) fn set_diff(&mut self, id: DocId, diff: crate::diff_editor::DiffDoc, cx: &App) {
        if let Some(doc) = self.doc_mut(id) {
            doc.diff = Some(diff);
        }
        self.refresh_name(id, cx);
    }

    /// Re-derive a document's tab label (an untitled editor follows its first line).
    pub(crate) fn refresh_name(&mut self, id: DocId, cx: &App) {
        if let Some(ix) = self.index_of(id) {
            let name = doc_name(&self.documents[ix], cx);
            self.documents[ix].name = name;
        }
    }

    /// Builds the editor for text read from `path` (shared by `install_loaded` and a
    /// stream's head): language from `meta` or first line, settings style and indentation,
    /// starting at a version after the placeholder's. With `stream_file_bytes` (a stream's
    /// file length) `large_file` is decided once from the file size instead of the head's.
    #[allow(clippy::too_many_arguments)]
    fn loaded_editor_for(
        &self,
        ix: usize,
        path: &Path,
        rope: nv_text::Rope,
        syntax_disabled: bool,
        read_only: bool,
        stream_file_bytes: Option<u64>,
        cx: &App,
    ) -> (Editor, IndentSettings, std::rc::Rc<nv_settings::Settings>) {
        let language = if syntax_disabled {
            None
        } else if let Some(id) = self.documents[ix].language_override {
            self.languages.by_id(id)
        } else {
            let first = rope.line_text(0);
            self.detect_language(Some(path), &first)
        };
        let settings = self
            .settings
            .for_language(language.as_ref().map_or("plaintext", |l| l.config.id));
        let indentation = IndentSettings::of(&settings);
        let (tab_size, insert_spaces) = indentation.resolve(&rope);
        let options = EditorOptions {
            read_only,
            tab_size,
            insert_spaces,
            large_file_optimizations: settings.editor.display.large_file_optimizations,
            trim_in_regex_and_strings: settings.files.trim_trailing_whitespace_in_regex_and_strings,
            ..EditorOptions::default()
        };
        let version = self.documents[ix]
            .primary_view()
            .read(cx)
            .editor()
            .version();
        let word_wrap_override = self.documents[ix]
            .primary_view()
            .read(cx)
            .editor()
            .word_wrap_override();
        let buffer = Buffer::from_rope(rope).starting_at_version(version + 1);
        let mut editor = match stream_file_bytes {
            Some(bytes) => {
                let optim = settings.editor.display.large_file_optimizations;
                let large = optim && bytes >= nv_fs::stream::STREAM_THRESHOLD;
                let heap = optim
                    && bytes > nv_editor::large_file::LARGE_FILE_HEAP_OPERATION_THRESHOLD as u64;
                Editor::new_streamed_large(buffer, language, options, large, heap)
            }
            None => Editor::new(buffer, language, options),
        };
        crate::settings::apply_editor_options(&mut editor, &settings);
        editor.set_word_wrap_override(word_wrap_override);
        (editor, indentation, settings)
    }

    /// Put freshly read content into document `ix`: a new editor (language, indentation and
    /// style from the settings) in its view, clean, with the stamp the file had.
    fn install_loaded(&mut self, ix: usize, path: &Path, loaded: Loaded, cx: &mut Context<Self>) {
        let (editor, indentation, settings) = self.loaded_editor_for(
            ix,
            path,
            loaded.rope,
            loaded.meta.syntax_disabled,
            loaded.meta.read_only,
            None,
            cx,
        );
        let style = self.editor_style_for(&settings, cx);
        let blinks = crate::settings::cursor_blinks(&settings);
        let doc = &mut self.documents[ix];
        doc.saved_version = editor.alternative_version();
        doc.meta = loaded.meta;
        doc.disk = loaded.stamp;
        doc.conflict = false;
        doc.changed_on_disk = false;
        doc.loading = false;
        doc.indentation = Some(indentation);
        // Every view takes the new text: the others get siblings of the primary's editor.
        let siblings: Vec<Editor> = (0..doc.others.len()).map(|_| editor.sibling()).collect();
        let mut editors = vec![editor];
        editors.extend(siblings);
        let views: Vec<_> = doc.views().map(|(_, v)| v.clone()).collect();
        for (view, editor) in views.into_iter().zip(editors) {
            view.update(cx, |v, cx| {
                v.set_editor(editor, cx);
                v.set_style(style.clone(), cx);
                v.set_cursor_blinking(blinks, cx);
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_open(
        &mut self,
        id: DocId,
        requested_path: &Path,
        key: PathBuf,
        result: Result<Loaded, FsError>,
        create_missing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // Closed while loading.
        let Some(ix) = self.index_of(id) else {
            return false;
        };
        // Renamed or moved while its file was being read: this result (or failure to read the
        // old path) belongs to the path the load began with, not to the document now. Drop it
        // and load the path the document points to now; never close the tab over the old path.
        if self.documents[ix].path.as_deref() != Some(requested_path)
            && let Some(current) = self.documents[ix].path.clone()
        {
            self.spawn_open_load(id, current, create_missing, window, cx);
            return false;
        }
        if self.merge_duplicate_open(id, &key, window, cx) {
            return true;
        }
        let keeps_backup = self
            .doc(id)
            .and_then(|d| d.path.as_deref())
            .is_some_and(|p| self.has_pending_backup(p));
        let (loaded, new_file) = match result {
            Ok(l) => (l, false),
            // A file that cannot be read (gone, unreadable, now a directory) still has the
            // unsaved text of its backup: it opens as a new file holding it, so the text is
            // there to be saved elsewhere, and is never dropped.
            Err(err) if keeps_backup => {
                tracing::warn!(%err, "open failed, restoring the backup into a new file");
                let loaded = Loaded {
                    rope: nv_text::Rope::from_str(""),
                    meta: self.new_file_meta(self.documents[ix].path.as_deref()),
                    stamp: None,
                };
                (loaded, true)
            }
            Err(FsError::Io { source, .. })
                if create_missing && source.kind() == std::io::ErrorKind::NotFound =>
            {
                let loaded = Loaded {
                    rope: nv_text::Rope::from_str(""),
                    meta: self.new_file_meta(self.documents[ix].path.as_deref()),
                    stamp: None,
                };
                (loaded, true)
            }
            Err(err) => {
                tracing::warn!(%err, "open failed");
                let path = self
                    .doc(id)
                    .and_then(|d| d.path.clone())
                    .unwrap_or_default();
                // A search result's selection waits for no file that failed to open.
                if self.pending_selection.as_ref().is_some_and(|p| p.0 == path) {
                    self.pending_selection = None;
                }
                if self
                    .pending_lsp_selection
                    .as_ref()
                    .is_some_and(|p| p.0 == path)
                {
                    self.pending_lsp_selection = None;
                }
                if self
                    .pending_marker_nav
                    .as_ref()
                    .is_some_and(|p| p.0 == path)
                {
                    self.pending_marker_nav = None;
                }
                if self.pending_peek.as_ref().is_some_and(|p| p.0 == path) {
                    self.pending_peek = None;
                }
                self.show_keyed_error(&MessageSource::Open(path), err.to_string());
                let was_active = self.groups.active_doc() == Some(id);
                self.forget_document(id);
                if was_active {
                    self.focus_active_editor(window, cx);
                } else {
                    self.sync_editor_state(window, cx);
                }
                return true;
            }
        };
        let path = self.documents[ix].path.clone().unwrap_or_default();
        self.documents[ix].key = Some(key);
        self.documents[ix].new_file = new_file;
        self.install_loaded(ix, &path, loaded, cx);
        self.finish_open_followups(id, window, cx);
        true
    }

    /// The same file under another name is already open: keep that tab and close `id`.
    fn merge_duplicate_open(
        &mut self,
        id: DocId,
        key: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(existing) = self
            .documents
            .iter()
            .find(|d| d.id != id && d.key.as_deref() == Some(key))
            .map(|d| d.id)
        else {
            return false;
        };
        let was_active = self.groups.active_doc() == Some(id);
        let preview = self
            .groups
            .groups()
            .iter()
            .any(|g| g.tabs().iter().any(|t| t.doc == id && t.preview));
        self.forget_document(id);
        if was_active {
            let mode = if preview {
                OpenMode::Preview
            } else {
                OpenMode::Pinned
            };
            self.show_document(existing, mode, window, cx);
        } else {
            self.sync_editor_state(window, cx);
        }
        true
    }

    /// The follow-ups after a document's text is installed (shared by `finish_open` and a
    /// stream finishing in place).
    fn finish_open_followups(&mut self, id: DocId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.doc(id) else { return };
        let path = doc.path.clone().unwrap_or_default();
        self.refresh_name(id, cx);
        self.lsp_open(id, cx);
        self.apply_restored_view_state(id, cx);
        self.apply_restored_backup(id, cx);
        self.clear_message(&MessageSource::Open(path));
        self.apply_pending_goto(cx);
        self.apply_pending_selection(cx);
        self.apply_pending_lsp_selection(cx);
        self.apply_pending_marker_nav(window, cx);
        self.apply_pending_peek(window, cx);
        self.sync_editor_state(window, cx);
    }

    /// `workbench.action.files.newUntitledFile`: an empty plain-text `Untitled-N` editor,
    /// N the lowest number not in use (VS Code `UntitledTextEditorService`), right of the
    /// active tab.
    pub fn new_untitled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let n = (1..)
            .find(|n| !self.documents.iter().any(|d| d.untitled == Some(*n)))
            .expect("a free number");
        let id = self.insert_document(
            None,
            Some(n),
            Editor::new(Buffer::new(""), None, EditorOptions::default()),
            self.new_file_meta(None),
            window,
            cx,
        );
        self.groups.open(id, OpenMode::Pinned, None);
        self.focus_active_editor(window, cx);
    }

    /// A read-only document of `text` named `name` (VS Code's `Default Settings`): language
    /// `language` (a language id), no file behind it. One open under `name` is shown again.
    pub fn open_virtual_document(
        &mut self,
        name: &str,
        text: String,
        language: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DocId {
        if let Some(id) = self
            .documents
            .iter()
            .find(|d| d.virtual_name.as_deref() == Some(name))
            .map(|d| d.id)
        {
            self.show_document(id, OpenMode::Pinned, window, cx);
            return id;
        }
        let editor = Editor::new(
            Buffer::new(&text),
            self.languages.by_id(language),
            EditorOptions {
                read_only: true,
                large_file_optimizations: self
                    .settings
                    .settings()
                    .editor
                    .display
                    .large_file_optimizations,
                ..EditorOptions::default()
            },
        );
        let id = self.insert_document(
            None,
            None,
            editor,
            FileMeta::new_utf8(LineEnding::Lf),
            window,
            cx,
        );
        if let Some(doc) = self.doc_mut(id) {
            doc.virtual_name = Some(name.to_string());
        }
        self.refresh_name(id, cx);
        let replaced = self.groups.open(id, OpenMode::Pinned, None);
        self.drop_unshown(replaced);
        self.focus_active_editor(window, cx);
        id
    }

    /// Forget a document no group shows any more (a replaced preview, a closed tab).
    pub(crate) fn drop_unshown(&mut self, id: Option<DocId>) {
        if let Some(id) = id
            && !self.groups.is_open(id)
        {
            self.lsp_closed(id);
            self.word_highlight_closed(id);
            self.git_blame_closed(id);
            self.quick_diffs.closed(id);
            self.discard_backup_of_closed(id);
            self.documents.retain(|d| d.id != id);
            self.mru.retain(|&d| d != id);
        }
    }

    /// Whether the next editor focus would be swallowed (a paste's open left it set). For tests.
    #[doc(hidden)]
    pub fn preserve_focus_pending(&self) -> bool {
        self.preserve_focus
    }

    /// Close `id` in every group that shows it, without asking.
    pub fn forget_document(&mut self, id: DocId) {
        self.sync_split_sizing();
        while let Some(group) = self.groups.groups().iter().position(|g| g.contains(id)) {
            self.groups.close(group, id);
        }
        self.drop_unshown(Some(id));
    }

    /// Focus the active group's editor (the workbench itself when the group is empty),
    /// reveal its tab, and refresh the title and status bar.
    pub fn focus_active_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // An editor opened or activated is to be seen (`onDidActivateGroup`).
        self.leave_aux_maximized(cx);
        self.sync_views(window, cx);
        self.leave_preview_for_a_place(cx);
        self.rename_views_changed(cx);
        if let Some(path) = self.active_document().and_then(|d| d.path.clone()) {
            let folder = self.folder.clone().unwrap_or_default();
            let already = crate::folder::storage(cx)
                .is_some_and(|s| s.editor_history(&folder).first() == Some(&path));
            if !already {
                crate::folder::update_storage(cx, |s| s.add_editor_history(&folder, path));
            }
        }
        if std::mem::take(&mut self.preserve_focus) {
            // A single click in the tree: the editor shows, the tree keeps focus.
        } else {
            let group = self.groups.active_group().id;
            let pane = self.active_document().and_then(|d| {
                d.large_file_prompt
                    .as_ref()
                    .map(|p| p.focus.clone())
                    .or_else(|| d.pane.as_ref().map(|p| p.focus.clone()))
                    .or_else(|| d.preview_in(group).map(|p| p.focus_handle(cx)))
            });
            match (pane, self.active_view()) {
                (Some(handle), _) => window.focus(&handle, cx),
                (None, Some(view)) => window.focus(&view.focus_handle(cx), cx),
                (None, None) => window.focus(&self.focus_handle, cx),
            }
        }
        // `explorer.autoReveal`: the tree follows the active editor when it changes.
        let active = self
            .active_document()
            .and_then(|d| Some((d.id, d.path.clone()?)));
        if active.is_some() && active != self.revealed_editor {
            self.revealed_editor = active.clone();
            if let Some((_, path)) = &active {
                self.problems_auto_reveal(path);
            }
            let auto_reveal = self.settings.settings().explorer.auto_reveal;
            if auto_reveal != nv_settings::AutoReveal::Off
                && let Some((_, path)) = active
                && self
                    .explorer
                    .as_ref()
                    .is_some_and(|e| e.tree.selected() != Some(path.as_path()))
            {
                self.reveal_without_scroll = auto_reveal == nv_settings::AutoReveal::FocusNoScroll;
                self.reveal_in_explorer(path, window, cx);
                if self
                    .explorer
                    .as_ref()
                    .is_none_or(|e| e.pending_reveal.is_none())
                {
                    self.reveal_without_scroll = false;
                }
            }
        }
        if let Some(id) = self.groups.active_doc() {
            self.mru.retain(|&d| d != id);
            self.mru.push(id);
        }
        self.reveal_active_tab();
        self.apply_pending_goto(cx);
        self.apply_pending_selection(cx);
        self.apply_pending_lsp_selection(cx);
        self.apply_pending_marker_nav(window, cx);
        self.apply_pending_peek(window, cx);
        self.sync_editor_state(window, cx);
    }

    /// Click on tab `tab` of group `group`.
    pub fn activate(
        &mut self,
        group: usize,
        tab: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.groups.activate(group, tab);
        self.focus_active_editor(window, cx);
    }

    /// `workbench.action.nextEditor` / `previousEditor`: the neighbouring tab, then the next
    /// group's, wrapping around like VS Code.
    pub fn activate_relative(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        self.groups.cycle_editor(delta > 0);
        self.focus_active_editor(window, cx);
    }

    /// `workbench.action.files.save`. An untitled editor asks where, like Save As.
    pub fn save_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.groups.active_doc() {
            self.save_document(id, false, window, cx).detach();
        }
    }

    /// `workbench.action.files.saveAll`: every dirty editor.
    pub fn save_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dirty: Vec<DocId> = self
            .documents
            .iter()
            .filter(|d| d.is_dirty(cx))
            .map(|d| d.id)
            .collect();
        for id in dirty {
            self.save_document(id, false, window, cx).detach();
        }
    }

    /// `files.autoSave` on a window change: VS Code's `saveAllDirtyAutoSaveables`, every
    /// dirty editor except untitled ones, which have nowhere to go without asking.
    pub(crate) fn auto_save_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dirty: Vec<DocId> = self
            .documents
            .iter()
            .filter(|d| d.auto_saves() && d.is_dirty(cx) && self.auto_save_allowed(d.id))
            .map(|d| d.id)
            .collect();
        for id in dirty {
            self.save_document_with(
                id,
                false,
                SaveOptions::auto(SaveReason::WindowChange),
                window,
                cx,
            )
            .detach();
        }
    }

    /// `workbench.action.openSettingsJson`: the user's `settings.json`, created with VS
    /// Code's `{}` content first when it does not exist.
    pub fn open_user_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = crate::settings::user_settings_file(cx) else {
            self.show_error("Unable to open settings: no home directory");
            cx.notify();
            return;
        };
        if let Err(err) = crate::settings::create_if_not_exists(&path) {
            tracing::warn!(path = %path.display(), %err, "cannot create user settings");
            self.show_error(format!("Unable to create '{}' ({err}).", path.display()));
            cx.notify();
            return;
        }
        self.open_path(path, window, cx);
    }

    /// Where Save As starts: VS Code `defaultFilePath`, the folder of the most recently
    /// active file, else the home folder.
    pub(crate) fn default_save_dir(&self) -> PathBuf {
        self.mru
            .iter()
            .rev()
            .filter_map(|&id| self.documents.iter().find(|d| d.id == id))
            .find_map(|d| {
                d.path
                    .as_ref()
                    .and_then(|p| p.parent())
                    .map(Path::to_path_buf)
            })
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("/"))
    }

    /// The next write of document `id` makes a read-only file writable first.
    pub(crate) fn unlock_next_write(&mut self, id: DocId) {
        if let Some(doc) = self.doc_mut(id) {
            doc.saves.unlock = true;
        }
    }

    /// An explicit save of document `id`; see [`Workbench::save_document_for`].
    pub(crate) fn save_document(
        &mut self,
        id: DocId,
        save_as: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        self.save_document_with(id, save_as, SaveOptions::explicit(), window, cx)
    }

    /// Write document `id` on a background thread; the task yields whether it was written.
    /// With `save_as`, or for an untitled document, the save panel picks the path first.
    /// Unless `options` skip them, the save participants run first (see `save_actions`).
    pub(crate) fn save_document_with(
        &mut self,
        id: DocId,
        save_as: bool,
        options: SaveOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        let Some(ix) = self.index_of(id) else {
            return Task::ready(false);
        };
        let dir = self.default_save_dir();
        let doc = &self.documents[ix];
        if doc.loading || doc.diff.is_some() || doc.pane.is_some() || doc.virtual_name.is_some() {
            return Task::ready(false);
        }
        self.documents[ix].conflict = false;
        let doc = &self.documents[ix];
        let target = doc.path.clone().filter(|_| !save_as);
        let suggested = match &doc.path {
            Some(p) => p.file_name().map(|n| n.to_string_lossy().into_owned()),
            None => Some(doc.file_name()),
        };
        let dir = doc
            .path
            .as_ref()
            .and_then(|p| p.parent())
            .map_or(dir, Path::to_path_buf);
        // VS Code pushes an undo stop on save, so later typing is a new step and undoing it
        // returns to exactly the saved text.
        doc.primary_view().update(cx, |view, cx| {
            view.update_editor(cx, |ed| ed.push_undo_stop())
        });
        let prompt = target
            .is_none()
            .then(|| cx.prompt_for_new_path(&dir, suggested.as_deref()));
        cx.spawn_in(window, async move |this, cx| {
            let path = match (target, prompt) {
                (Some(path), _) => path,
                (None, Some(rx)) => match rx.await {
                    Ok(Ok(Some(path))) => path,
                    _ => return false,
                },
                (None, None) => return false,
            };
            if !options.skip_participants {
                let reason = options.reason;
                let run =
                    move |wb: &mut Workbench, window: &mut Window, cx: &mut Context<Workbench>| {
                        // The save's undo stop before the participants' edits (the one after
                        // them is pushed when they are done).
                        wb.run_save_participants(id, reason, window, cx)
                    };
                if let Some(participants) = update_workbench(&this, cx, run).await.flatten() {
                    participants.await;
                }
            }
            let write = |wb: &mut Workbench, window: &mut Window, cx: &mut Context<Workbench>| {
                wb.write(id, path, window, cx)
            };
            let Some(done) = update_workbench(&this, cx, write).await else {
                return false;
            };
            done.await.unwrap_or(false)
        })
    }

    /// An edit reached document `id`'s editor: unless it is the agent's own (its version is
    /// the one the agent's last edit left), the user made it.
    fn note_user_edit(&mut self, id: DocId, cx: &App) {
        let Some(doc) = self.doc_mut(id) else { return };
        if doc.loading || doc.agent_version.is_none() {
            return;
        }
        let version = doc.primary_view().read(cx).editor().alternative_version();
        if Some(version) != doc.agent_version && version != doc.saved_version {
            doc.user_edited = true;
        }
    }

    /// Whether an agent may write document `id`'s file through its editor: not while a save
    /// or an Explorer move of the file is under way, and not when the file changed on disk
    /// since the document read or wrote it (the editor's text is not what the agent saw).
    /// `Err` says why not.
    pub(crate) fn check_agent_write(
        &self,
        id: DocId,
        by_user: bool,
    ) -> Result<(), AgentWriteRefused> {
        let refuse = |message: String, stale: bool| Err(AgentWriteRefused { message, stale });
        let Some(doc) = self.doc(id) else {
            return refuse("the file is not open".to_string(), false);
        };
        let name = doc.file_name();
        let moving = doc.saves.moving > 0
            || [doc.path.as_deref(), doc.key.as_deref()]
                .into_iter()
                .flatten()
                .any(|p| self.is_moving(p));
        if doc.loading {
            return refuse(format!("{name} is still loading"), false);
        }
        if moving || doc.save_in_flight() || doc.save_queued() {
            return refuse(format!("{name} is being saved or moved; try again"), false);
        }
        if let (Some(path), false) = (&doc.path, doc.new_file)
            && let Some(now) = nv_fs::stamp(path)
            && Some(now) != doc.disk
        {
            // The agent is told to read the file again; the user, to repeat their Undo.
            let advice = if by_user {
                "Undo again to revert the agent's changes to what is there now"
            } else {
                "read it again"
            };
            return refuse(
                format!("{name} changed on disk since it was opened; it was reloaded, {advice}"),
                true,
            );
        }
        Ok(())
    }

    /// Write document `id` right now after an agent's edit to its editor, the way a save
    /// does: the file must still be as the document last read or wrote it, the stamp it
    /// leaves is the document's, and the servers hear of the save. The edit stays in the
    /// editor if the write fails (the document is then dirty, with the error in the status
    /// bar), as VS Code keeps agent edits in the model when the save fails.
    pub(crate) fn save_agent_edit(&mut self, id: DocId, cx: &mut Context<Self>) {
        let Some(ix) = self.index_of(id) else { return };
        let doc = &self.documents[ix];
        if doc.loading {
            return;
        }
        let Some(path) = doc.path.clone() else { return };
        let ed = doc.primary_view().read(cx).editor();
        let (rope, version) = (ed.rope().clone(), ed.alternative_version());
        match nv_fs::save_checked(&path, &rope, &doc.meta, doc.disk) {
            Ok(stamp) => {
                let d = &mut self.documents[ix];
                d.saved_version = version;
                d.disk = stamp;
                d.conflict = false;
                d.changed_on_disk = false;
                d.new_file = false;
                self.clear_message(&MessageSource::Save(id));
                self.lsp_saved(id, cx);
                if Some(&path) == crate::settings::user_settings_file(cx).as_ref() {
                    cx.defer(crate::settings::reload_user_settings);
                }
            }
            Err(err) => {
                tracing::warn!(%err, "saving an agent edit failed");
                self.show_keyed_error(&MessageSource::Save(id), err.to_string());
            }
        }
        cx.notify();
    }

    /// Document `id`'s editor now holds what was read from its file (`meta`, `stamp`), the
    /// agent having changed it on disk: the document is clean at that text.
    pub(crate) fn adopt_disk_text(
        &mut self,
        id: DocId,
        version: u64,
        meta: FileMeta,
        stamp: Option<nv_fs::DiskStamp>,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = self.doc_mut(id) else { return };
        d.saved_version = version;
        d.meta = meta;
        d.disk = stamp;
        d.conflict = false;
        d.changed_on_disk = false;
        // The one rule for a text replaced from disk: the servers open it again.
        self.lsp_open(id, cx);
        cx.notify();
    }

    /// VS Code `doSave` through the document's `SaveSequentializer`: a save of the text
    /// already being written to the same path joins that write; while another is being
    /// written, this one queues after it and snapshots the text when it runs. Resolves to
    /// whether the write that covers this save succeeded.
    fn write(
        &mut self,
        id: DocId,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Completion<bool> {
        let (done, completion) = completion();
        let Some(ix) = self.index_of(id) else {
            return completion;
        };
        if self.documents[ix].loading {
            done.send(false);
            return completion;
        }
        let doc = &mut self.documents[ix];
        let version = doc.primary_view().read(cx).editor().alternative_version();
        match (&mut doc.saves.running, &mut doc.saves.queued) {
            (Some(r), _) if r.version == version && r.path == path => r.waiters.push(done),
            (Some(_), Some(q)) => {
                q.path = path;
                q.waiters.push(done);
            }
            (Some(_), None) => {
                doc.saves.queued = Some(QueuedSave {
                    path,
                    waiters: vec![done],
                })
            }
            // The file is on its way somewhere else: wait for the move to end.
            (None, Some(q)) if doc.saves.moving > 0 => {
                q.path = path;
                q.waiters.push(done);
            }
            (None, None) if doc.saves.moving > 0 => {
                doc.saves.queued = Some(QueuedSave {
                    path,
                    waiters: vec![done],
                })
            }
            (None, _) => self.start_write(id, path, vec![done], false, window, cx),
        }
        completion
    }

    /// Write the document's current text in the background; the only write in flight for it.
    /// Unless `force`, the file must still be as this document last read or wrote it.
    fn start_write(
        &mut self,
        id: DocId,
        path: PathBuf,
        waiters: Vec<Completer<bool>>,
        force: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.index_of(id) else { return };
        if self.documents[ix].loading {
            for w in waiters {
                w.send(false);
            }
            return;
        }
        let doc = &mut self.documents[ix];
        let meta = doc.meta.clone();
        let expected = (!force && doc.path.as_ref() == Some(&path))
            .then_some(doc.disk)
            .flatten();
        let ed = doc.primary_view().read(cx).editor();
        let (rope, version) = (ed.rope().clone(), ed.alternative_version());
        let abandon = Arc::new(AtomicBool::new(false));
        let unlock = std::mem::take(&mut doc.saves.unlock);
        doc.saves.running = Some(RunningSave {
            version,
            started_at: doc.path.clone(),
            path: path.clone(),
            abandon: abandon.clone(),
            moved_to: None,
            waiters,
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    nv_fs::save_checked_unless(&path, &rope, &meta, expected, unlock, &|| {
                        abandon.load(Ordering::SeqCst)
                    })
                    .map(|stamp| {
                        let key = dedupe_key(&path);
                        (path, key, stamp)
                    })
                })
                .await;
            update_workbench(&this, cx, |wb, window, cx| {
                wb.finish_write(id, version, result, window, cx)
            })
            .await;
        })
        .detach();
    }

    /// The save found the file newer than this document's last read or write: ask, as VS
    /// Code's `FILE_MODIFIED_SINCE` error does (nls 17918, with Overwrite 17905 and Revert
    /// 17914; Compare 17900 needs a diff editor this app does not have). The writes waiting
    /// stay waiting until the answer.
    fn ask_save_conflict(&mut self, id: DocId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.doc(id).map(|d| d.file_name()) else {
            return;
        };
        let message = format!(
            "Failed to save '{name}': The content of the file is newer. Please compare your version with the file contents or overwrite the content of the file with your changes."
        );
        let answer = window.prompt(
            PromptLevel::Warning,
            &message,
            None,
            &["Overwrite", "Revert", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer.await.unwrap_or(2);
            update_workbench(&this, cx, |wb, window, cx| {
                wb.resolve_save_conflict(id, choice, window, cx)
            })
            .await;
        })
        .detach();
    }

    fn resolve_save_conflict(
        &mut self,
        id: DocId,
        choice: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.index_of(id) else { return };
        let saves = &mut self.documents[ix].saves;
        let Some(running) = saves.running.take() else {
            return;
        };
        if choice == 0 {
            // The write goes on, now allowed to replace what is there: the document's file as
            // it is named now, which is not the one the question was about if it was renamed
            // while the question was up.
            let path = self.documents[ix].path.clone().unwrap_or(running.path);
            if self.documents[ix].saves.moving > 0 {
                // Held back by a move: the answer is kept as the queued save.
                let saves = &mut self.documents[ix].saves;
                let mut waiters = running.waiters;
                if let Some(q) = saves.queued.take() {
                    waiters.extend(q.waiters);
                }
                saves.queued = Some(QueuedSave { path, waiters });
                return;
            }
            self.start_write(id, path, running.waiters, true, window, cx);
            return;
        }
        let queued = saves.queued.take();
        for done in running
            .waiters
            .into_iter()
            .chain(queued.into_iter().flat_map(|q| q.waiters))
        {
            done.send(false);
        }
        if choice == 1 {
            self.reload_document(id, true, window, cx);
        } else {
            self.documents[ix].conflict = true;
        }
    }

    /// Read document `id`'s file again and show it. Unless `discard`, only a document that is
    /// still clean (and not being written) takes it, so typing meanwhile is never lost; the
    /// cursor and scroll stay where they were as far as the new text allows.
    pub(crate) fn reload_document(
        &mut self,
        id: DocId,
        discard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let encoding = self.doc(id).map(|d| d.meta.encoding);
        self.reload_document_as(id, discard, encoding, window, cx);
    }

    /// [`reload_document`](Self::reload_document) reading the file in `encoding` (a document
    /// remembers the encoding it has: a reload does not guess again).
    pub(crate) fn reload_document_as(
        &mut self,
        id: DocId,
        discard: bool,
        encoding: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.doc(id).is_some_and(|d| d.large_file_prompt.is_some()) {
            return;
        }
        let Some(path) = self.doc(id).and_then(|d| d.path.clone()) else {
            return;
        };
        let read = path.clone();
        // What the document had read or written when this reload was planned.
        let planned = self.doc(id).and_then(|d| d.disk);
        let was_loading = self.doc(id).is_some_and(|d| d.loading);
        let epoch = {
            let Some(doc) = self.doc_mut(id) else { return };
            // Revert or Reopen with Encoding cancels a stream at once; a loading document
            // stays `loading` until the full read lands so half text is never written.
            doc.stream = None;
            doc.load_epoch += 1;
            doc.load_epoch
        };
        let options = self.read_options(&path, encoding);
        let requested_path = path.clone();
        let task = cx
            .background_executor()
            .spawn(async move { (dedupe_key(&read), options.load(&read)) });
        cx.spawn_in(window, async move |this, cx| {
            let (key, result) = task.await;
            update_workbench(&this, cx, |wb, window, cx| {
                if was_loading {
                    if !wb.doc(id).is_some_and(|d| d.load_epoch == epoch) {
                        return;
                    }
                    if wb.finish_open(id, &requested_path, key, result, false, window, cx) {
                        wb.apply_pending_reverts(id, window, cx);
                    }
                    if let Some(lsp) = &mut wb.lsp {
                        lsp.edits.loaded();
                    }
                } else {
                    wb.finish_reload(id, discard, planned, result, window, cx);
                }
            })
            .await;
        })
        .detach();
    }

    /// Make loaded document `id` look as if its text had not arrived (`hold`), or let it
    /// arrive, which wakes a workspace edit that waits for it: a gate on the load that a
    /// test opens by hand. For tests.
    #[doc(hidden)]
    pub fn hold_load_for_test(&mut self, id: DocId, hold: bool) {
        if let Some(doc) = self.doc_mut(id) {
            doc.loading = hold;
        }
        if !hold && let Some(lsp) = &mut self.lsp {
            lsp.edits.loaded();
        }
    }

    /// Revert document `id` to its file, as the conflict dialog's Revert does. For tests.
    #[doc(hidden)]
    pub fn revert_document_for_test(
        &mut self,
        id: DocId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reload_document(id, true, window, cx);
    }

    /// [`reload_document`](Self::reload_document)'s result arriving. For tests, with the
    /// stamp the reload was planned from and the text it read.
    #[doc(hidden)]
    pub fn finish_reload_for_test(
        &mut self,
        id: DocId,
        planned: Option<nv_fs::DiskStamp>,
        loaded: Loaded,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_reload(id, false, planned, Ok(loaded), window, cx);
    }

    fn finish_reload(
        &mut self,
        id: DocId,
        discard: bool,
        planned: Option<nv_fs::DiskStamp>,
        result: Result<Loaded, FsError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.index_of(id) else { return };
        let doc = &self.documents[ix];
        // A save, another reload or a revert got in between: what was read is older than
        // what the document has now, and says nothing about its file. Checked first, so a
        // result nobody wants never marks the document as changed on disk.
        if !discard && doc.disk != planned {
            return;
        }
        if !discard && doc.is_dirty(cx) {
            // Its save reports the conflict; undone to clean, it reloads.
            self.documents[ix].changed_on_disk = true;
            return;
        }
        if doc.loading || doc.save_in_flight() {
            return;
        }
        let loaded = match result {
            Ok(l) => l,
            Err(err) => {
                // Gone or unreadable now: the buffer stays as it is. A revert says so
                // (nls "Failed to revert '{0}': {1}").
                tracing::warn!(%err, "reload failed");
                if discard {
                    let name = self.documents[ix].file_name();
                    self.show_error(format!("Failed to revert '{name}': {err}"));
                    cx.notify();
                }
                return;
            }
        };
        let path = doc.path.clone().unwrap_or_default();
        // Each view keeps its own cursor, folds, wrap and top line. The top is a text position,
        // not a scroll row: the new editor's rows are not the old one's until it is wrapped
        // and folded the same way (VS Code saves `firstPosition`, a model position).
        let kept: Vec<_> = doc
            .views()
            .map(|(_, view)| {
                let v = view.read(cx);
                let ed = v.editor();
                (
                    ed.selections().primary().range(),
                    (ed.view_top(), ed.display_carry(), ed.rope().clone()),
                    v.scroll_x(),
                )
            })
            .collect();
        self.install_loaded(ix, &path, loaded, cx);
        // `install_loaded` keeps the views in order and in place.
        let views: Vec<_> = self.documents[ix].views().map(|(_, v)| v.clone()).collect();
        for (view, (selection, (top, mut carry, old_text), scroll_x)) in views.into_iter().zip(kept)
        {
            view.update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    // Folds are lines of the old text; only those the change left alone stay.
                    let lines = nv_editor::LineMap::between(&old_text, &ed.rope());
                    carry.map_folds(|l| lines.map(l));
                    ed.apply_display_carry(&carry);
                    let rope = ed.rope();
                    let len = rope.len_bytes();
                    let clip = |o: usize| rope.clip(o.min(len), nv_text::Bias::Left);
                    let (a, b) = (clip(selection.start), clip(selection.end));
                    ed.set_selections(nv_text::Selections::single(nv_text::SelRange::new(a, b)));
                    ed.set_view_top(top);
                });
                v.set_scroll_x(scroll_x, cx);
            });
        }
        // The editor is a new one: the servers close the old text and open the new, with
        // change tracking on (the one rule for every replacement of a document's text).
        self.lsp_open(id, cx);
        self.discard_backup(id, cx);
        self.clear_message(&MessageSource::Save(id));
        self.sync_editor_state(window, cx);
    }

    /// Compare the open documents' files (all, or those among `only`) with what each last
    /// read or wrote; a clean document whose file differs reloads. A dirty one is left alone:
    /// its save reports the conflict.
    #[doc(hidden)]
    pub fn check_documents_on_disk(
        &mut self,
        only: Option<&[PathBuf]>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let watched: Vec<(DocId, PathBuf, Option<nv_fs::DiskStamp>)> = self
            .documents
            .iter()
            .filter(|d| !d.loading && !d.new_file && !d.save_in_flight())
            .filter_map(|d| Some((d.id, d.path.clone()?, d.disk)))
            .filter(|(id, path, _)| {
                only.is_none_or(|only| {
                    let key = self.doc(*id).and_then(|d| d.key.as_ref());
                    only.iter().any(|p| p == path || Some(p) == key)
                })
            })
            .collect();
        if watched.is_empty() {
            return;
        }
        let task = cx.background_executor().spawn(async move {
            watched
                .into_iter()
                .map(|(id, path, known)| (id, known, nv_fs::stamp(&path)))
                .collect::<Vec<_>>()
        });
        cx.spawn_in(window, async move |this, cx| {
            let stamps = task.await;
            update_workbench(&this, cx, |wb, window, cx| {
                for (id, known, now) in stamps {
                    // Still the same read or write; gone files keep their buffer.
                    let moved_on = wb.doc(id).is_none_or(|d| d.disk != known);
                    if moved_on {
                        continue;
                    }
                    match now {
                        // A file that had been read and is gone: the tab stays, marked
                        // (`ORPHAN`), unless `workbench.editor.closeOnFileDelete` closes it.
                        None => {
                            if known.is_some() {
                                wb.mark_deleted(id, window, cx);
                            }
                            continue;
                        }
                        Some(_) => wb.mark_restored(id, cx),
                    }
                    if now == known {
                        continue;
                    }
                    wb.reload_document(id, false, window, cx);
                }
            })
            .await;
        })
        .detach();
    }

    /// The file of `id` is gone from disk: its tab keeps the document, struck through. With
    /// `workbench.editor.closeOnFileDelete` (default off) a clean document closes instead.
    fn mark_deleted(&mut self, id: DocId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.doc_mut(id) else { return };
        if !doc.deleted {
            doc.deleted = true;
            cx.notify();
        }
        let close = self
            .settings
            .value(concat!("workbench.editor.", "closeOnFileDelete"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if close && self.doc(id).is_some_and(|d| !d.is_dirty(cx)) {
            for gi in (0..self.groups.len()).rev() {
                if self.groups.groups()[gi].contains(id) {
                    self.close(gi, id, window, cx);
                }
            }
        }
    }

    /// The file of `id` is on disk again: the "(deleted)" marker goes.
    fn mark_restored(&mut self, id: DocId, cx: &mut Context<Self>) {
        if let Some(doc) = self.doc_mut(id)
            && doc.deleted
        {
            doc.deleted = false;
            cx.notify();
        }
    }

    fn finish_write(
        &mut self,
        id: DocId,
        version: u64,
        result: Result<(PathBuf, PathBuf, Option<nv_fs::DiskStamp>), FsError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(FsError::Stale(_)) = &result {
            // `files.saveConflictResolution: overwriteFileOnDisk` writes over the newer file
            // without asking; otherwise the waiting saves stay queued behind the question.
            if self.settings.settings().files.save_conflict_resolution
                == nv_settings::SaveConflictResolution::OverwriteFileOnDisk
            {
                self.resolve_save_conflict(id, 0, window, cx);
            } else {
                self.ask_save_conflict(id, window, cx);
            }
            return;
        }
        let ok = result.is_ok();
        // Set when a write dropped for a move that did not happen starts over.
        let mut restart = None;
        let abandoned = matches!(result, Err(FsError::Abandoned(_)));
        match result {
            // Renamed before the file was replaced: nothing was written, the document is
            // still dirty at its new path. When the document was not repointed and its file
            // is still there, the rename or move failed: the save was only held up.
            Err(FsError::Abandoned(_)) => {
                restart = self.doc(id).and_then(|d| {
                    let r = d.saves.running.as_ref()?;
                    (d.saves.moving == 0
                        && d.path == r.started_at
                        && std::fs::symlink_metadata(&r.path).is_ok())
                    .then(|| r.path.clone())
                });
            }
            Ok((path, key, stamp)) => {
                if Some(&path) == crate::settings::user_settings_file(cx).as_ref() {
                    crate::settings::reload_user_settings(cx);
                }
                if self
                    .folder
                    .as_deref()
                    .map(nv_settings::workspace_settings_path)
                    == Some(path.clone())
                {
                    self.reload_workspace_settings(window, cx);
                }
                if let Some(ix) = self.index_of(id) {
                    let d = &mut self.documents[ix];
                    // Renamed or moved while the write ran: the document keeps its new
                    // path (the write finished at the old one).
                    // A Save As to another file the user chose is no rename of this one.
                    let renamed = d.saves.running.as_ref().is_some_and(|r| {
                        r.started_at != d.path && r.started_at.as_ref() == Some(&path)
                    });
                    // The text went to a path the document no longer has, or into the
                    // renamed file at an unknown moment: the document stays dirty, and the
                    // next save writes it to its new path.
                    if renamed {
                        d.disk = None;
                    } else {
                        d.saved_version = version;
                    }
                    d.conflict = false;
                    d.changed_on_disk = false;
                    d.encoding_before_save = None;
                    let was_named = d.path.clone();
                    let old_backup_key = self.backup_key(id);
                    let d = &mut self.documents[ix];
                    if !renamed {
                        d.disk = stamp;
                        d.path = Some(path.clone());
                        d.key = Some(key);
                        d.untitled = None;
                        d.new_file = false;
                    }
                    // Save As to a new name: the language follows it (unless the user chose one).
                    if !renamed && was_named.as_ref() != Some(&path) {
                        self.redetect_language(id, cx);
                    }
                    if !renamed {
                        // A document typed into while the write ran is still dirty: its
                        // backup stays (and is rewritten), only a clean one has none. A
                        // save under another key (Save As) retires the old key's backup.
                        if self.documents[ix].is_dirty(cx) {
                            self.backup_key_changed(id, old_backup_key, cx);
                            self.schedule_backup(id, window, cx);
                        } else {
                            self.discard_backup(id, cx);
                            if let Some(old) = old_backup_key {
                                let dir = self.backup_id();
                                if let Some(store) = self.backup_store(cx) {
                                    store.discard(&dir, &old);
                                }
                            }
                        }
                    }
                    self.refresh_name(id, cx);
                    self.lsp_saved(id, cx);
                    // Saved over a file another tab shows (the save panel asked about the
                    // overwrite): one document holds a file, so that tab goes.
                    let key = self.documents[ix].key.clone();
                    let others: Vec<DocId> = self
                        .documents
                        .iter()
                        .filter(|o| o.id != id && o.key.is_some() && o.key == key)
                        .map(|o| o.id)
                        .collect();
                    for other in others {
                        self.forget_document(other);
                    }
                }
                self.clear_message(&MessageSource::Save(id));
                self.sync_editor_state(window, cx);
            }
            Err(err) => {
                tracing::warn!(%err, "save failed");
                if matches!(err, FsError::Unencodable { .. })
                    && let Some(d) = self.doc_mut(id)
                    && let Some((encoding, saved)) = d.encoding_before_save.take()
                {
                    d.meta.encoding = encoding;
                    if d.saved_version == u64::MAX {
                        d.saved_version = saved;
                    }
                }
                self.show_save_error(id, &err, cx);
                cx.notify();
            }
        }
        let Some(ix) = self.index_of(id) else { return };
        let saves = &mut self.documents[ix].saves;
        let running = saves.running.take();
        let mut queued = saves.queued.take();
        let moving = saves.moving > 0;
        // Where the write that was dropped belongs now: the new path of its file when the
        // document was repointed since it started, never the old name.
        let run_path = running
            .as_ref()
            .map(|r| r.moved_to.clone().unwrap_or_else(|| r.path.clone()));
        let mut waiting = running.map(|r| r.waiters).unwrap_or_default();
        if moving {
            // A move is under way. A write it dropped is not restarted (it could land at the
            // file's old place, where the move is about to delete it): its callers wait with
            // whatever is queued, to run when the move is over. Nothing queued starts now.
            if abandoned && let Some(path) = queued.as_ref().map(|q| q.path.clone()).or(run_path) {
                waiting.extend(queued.take().into_iter().flat_map(|q| q.waiters));
                self.documents[ix].saves.queued = Some(QueuedSave {
                    path,
                    waiters: waiting,
                });
            } else {
                self.documents[ix].saves.queued = queued;
                let answer = ok && !abandoned;
                for done in waiting {
                    done.send(answer);
                }
            }
            return;
        }
        if let Some(path) = restart {
            // The queued save, when there is one, is the later request and carries the
            // text: it runs, answering both.
            let (path, extra) = match queued {
                Some(q) => (q.path, q.waiters),
                None => (path, Vec::new()),
            };
            waiting.extend(extra);
            self.start_write(id, path, waiting, false, window, cx);
            return;
        }
        for done in waiting {
            done.send(ok);
        }
        if let Some(q) = queued {
            self.start_write(id, q.path, q.waiters, false, window, cx);
        }
    }

    /// The moves of the documents `ids` are over, repointed or failed: a save that waited
    /// for them runs now, at the path the document has.
    pub(crate) fn end_move(&mut self, ids: &[DocId], window: &mut Window, cx: &mut Context<Self>) {
        for id in ids {
            let Some(ix) = self.index_of(*id) else {
                continue;
            };
            let saves = &mut self.documents[ix].saves;
            saves.moving = saves.moving.saturating_sub(1);
            if saves.moving == 0
                && saves.running.is_none()
                && let Some(q) = saves.queued.take()
            {
                self.start_write(*id, q.path, q.waiters, false, window, cx);
            }
        }
    }

    /// Close `id`'s tab in `group` (the active one, or one whose close button was clicked).
    pub fn close(&mut self, group: usize, id: DocId, window: &mut Window, cx: &mut Context<Self>) {
        self.close_docs(group, vec![id], window, cx);
    }

    /// Close tabs of `group`. Each dirty one asks first, in the order of `ids`, and nothing
    /// closes until every question is answered, like VS Code: Save saves it at once,
    /// Don't Save lets it close with the rest, Cancel on any of them keeps every tab open
    /// (an earlier Save stays saved). Text typed while a save is writing keeps the tabs
    /// open too.
    pub fn close_docs(
        &mut self,
        group: usize,
        ids: Vec<DocId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_docs_in(group, ids, CloseOrder::Tabs, window, cx);
    }

    /// [`Workbench::close_docs`] with `ids` in the order the editors are asked about, and
    /// closed in `order` (the active editor always last, as `doCloseEditors` does): the order
    /// decides the index each closed tab is remembered at.
    pub(crate) fn close_docs_in(
        &mut self,
        group: usize,
        ids: Vec<DocId>,
        order: CloseOrder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(gid) = self.groups.groups().get(group).map(|g| g.id) else {
            return;
        };
        let asking: Vec<DocId> = ids
            .iter()
            .copied()
            .filter(|id| self.closing_loses_edits(gid, *id, cx))
            .collect();
        let ids = self.closing_order(group, ids, order);
        self.confirm_close(gid, ids, asking, Vec::new(), window, cx);
    }

    /// `ids` of `group` in the order they close: by tab or as given, the active tab last.
    pub(crate) fn closing_order(
        &self,
        group: usize,
        mut ids: Vec<DocId>,
        order: CloseOrder,
    ) -> Vec<DocId> {
        let Some(g) = self.groups.groups().get(group) else {
            return ids;
        };
        if order == CloseOrder::Tabs {
            ids.sort_by_key(|d| g.index_of(*d));
        }
        if let Some(active) = g.active_doc()
            && let Some(at) = ids.iter().position(|d| *d == active)
        {
            let active = ids.remove(at);
            ids.push(active);
        }
        ids
    }

    /// `ids` close in group `gid` once every document of `asking` that is still unsaved has
    /// been answered for. `declined` are those answered "Don't Save", with the editor's
    /// version at the answer. A tab that is unsaved by then and was not answered for (edited
    /// during a slow save, say), or was edited after its answer, is asked about too: nothing
    /// closes with an edit nobody agreed to lose.
    fn confirm_close(
        &mut self,
        gid: GroupId,
        ids: Vec<DocId>,
        mut asking: Vec<DocId>,
        declined: Vec<(DocId, u64)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        asking.retain(|id| self.closing_loses_edits(gid, *id, cx));
        if asking.is_empty() {
            let version = |wb: &Self, id: DocId| {
                wb.doc(id)
                    .map(|d| d.primary_view().read(cx).editor().alternative_version())
            };
            asking = ids
                .iter()
                .copied()
                .filter(|id| {
                    !declined
                        .iter()
                        .any(|(d, v)| d == id && version(self, *id) == Some(*v))
                })
                .filter(|id| self.closing_loses_edits(gid, *id, cx))
                .collect();
        }
        let Some(group) = self.groups.index_of_group(gid) else {
            self.focus_active_editor(window, cx);
            return;
        };
        if asking.is_empty() {
            for id in ids {
                self.remove_from_group(gid, id, cx);
            }
            self.focus_active_editor(window, cx);
            return;
        }
        let first = asking.remove(0);
        // VS Code shows the editor it asks about (`doHandleCloseConfirmation`).
        if let Some(tab) = self
            .groups
            .groups()
            .get(group)
            .and_then(|g| g.index_of(first))
        {
            self.groups.activate(group, tab);
        }
        let Some(doc) = self.doc(first) else { return };
        let message = format!(
            "Do you want to save the changes you made to {}?",
            doc.file_name()
        );
        let answer = window.prompt(
            PromptLevel::Warning,
            &message,
            Some("Your changes will be lost if you don't save them."),
            &["Save", "Don't Save", "Cancel"],
            cx,
        );
        self.focus_active_editor(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let Ok(choice) = answer.await else { return };
            let ids_after = ids.clone();
            let asking_after = asking.clone();
            let declined_after = declined.clone();
            let saved = update_workbench(&this, cx, move |wb, window, cx| match choice {
                0 => Some(wb.save_document(first, false, window, cx)),
                1 => {
                    let mut declined = declined;
                    if let Some(v) = wb
                        .doc(first)
                        .map(|d| d.primary_view().read(cx).editor().alternative_version())
                    {
                        declined.push((first, v));
                    }
                    wb.confirm_close(gid, ids, asking, declined, window, cx);
                    None
                }
                _ => {
                    wb.focus_active_editor(window, cx);
                    None
                }
            })
            .await;
            let Some(Some(saved)) = saved else { return };
            let saved = saved.await;
            update_workbench(&this, cx, move |wb, window, cx| {
                if saved && wb.doc(first).is_some_and(|d| !d.is_dirty(cx)) {
                    wb.confirm_close(gid, ids_after, asking_after, declined_after, window, cx);
                } else {
                    wb.focus_active_editor(window, cx);
                }
            })
            .await;
        })
        .detach();
    }

    /// Closing `id`'s tab in group `gid` throws away unsaved edits: it is dirty and no other
    /// group shows it (VS Code asks only when the last editor of a dirty working copy goes).
    fn closing_loses_edits(&self, gid: GroupId, id: DocId, cx: &App) -> bool {
        self.doc(id).is_some_and(|d| d.is_dirty(cx))
            && !self
                .groups
                .groups()
                .iter()
                .any(|g| g.id != gid && g.contains(id))
    }

    pub(crate) fn remove_from_group(&mut self, gid: GroupId, id: DocId, cx: &mut Context<Self>) {
        if let Some(group) = self.groups.index_of_group(gid) {
            self.record_closed(gid, id, cx);
            self.sync_split_sizing();
            self.groups.close(group, id);
            self.drop_unshown(Some(id));
            self.prune_views(id, cx);
        }
    }

    /// Before the window closes or the app quits: VS Code's `showSaveConfirm` over every
    /// dirty document. Save saves them all (an untitled one asks where) and goes on if they
    /// all saved; Don't Save goes on; Cancel stops. `proceed` runs when it may go on.
    pub fn confirm_dirty(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        proceed: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.confirm_dirty_in(None, window, cx, proceed);
    }

    /// [`Workbench::confirm_dirty`] over the documents in `scope` only (all of them when
    /// `None`): closing some editors asks about those, not about the ones that stay.
    pub(crate) fn confirm_dirty_in(
        &mut self,
        scope: Option<Vec<DocId>>,
        window: &mut Window,
        cx: &mut Context<Self>,
        proceed: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let in_scope = Rc::new(move |id: DocId| scope.as_ref().is_none_or(|s| s.contains(&id)));
        let dirty: Vec<(DocId, String)> = self
            .documents
            .iter()
            .filter(|d| in_scope(d.id) && d.is_dirty(cx))
            .map(|d| (d.id, d.file_name()))
            .collect();
        if dirty.is_empty() {
            proceed(self, window, cx);
            return;
        }
        let (message, detail, save) = save_confirm_text(&dirty);
        let asked: Vec<DocId> = dirty.iter().map(|(id, _)| *id).collect();
        let answer = window.prompt(
            PromptLevel::Warning,
            &message,
            Some(&detail),
            &[save, "Don't Save", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let Ok(choice) = answer.await else { return };
            match choice {
                0 => {
                    for (id, _) in &dirty {
                        let save =
                            |wb: &mut Workbench,
                             window: &mut Window,
                             cx: &mut Context<Workbench>| {
                                wb.save_document(*id, false, window, cx)
                            };
                        let Some(task) = update_workbench(&this, cx, save).await else {
                            return;
                        };
                        if !task.await {
                            return;
                        }
                    }
                    update_workbench(&this, cx, move |wb, window, cx| {
                        let unsaved = wb
                            .documents
                            .iter()
                            .any(|d| in_scope(d.id) && d.is_dirty(cx));
                        if !unsaved {
                            proceed(wb, window, cx);
                        }
                    })
                    .await;
                }
                1 => {
                    // What became unsaved while the question was up was not part of it: ask
                    // about that on its own before anything is discarded.
                    update_workbench(&this, cx, move |wb, window, cx| {
                        let late: Vec<DocId> = wb
                            .documents
                            .iter()
                            .filter(|d| in_scope(d.id) && !asked.contains(&d.id) && d.is_dirty(cx))
                            .map(|d| d.id)
                            .collect();
                        if late.is_empty() {
                            proceed(wb, window, cx);
                        } else {
                            wb.confirm_dirty_in(Some(late), window, cx, proceed);
                        }
                    })
                    .await;
                }
                _ => {}
            }
        })
        .detach();
    }

    /// The window's close button: a window with dirty documents asks first
    /// ([`Workbench::confirm_dirty`]) and closes when the answer allows it.
    pub fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.close_confirmed || !self.has_dirty(cx) {
            self.record_window_closed(window, cx);
            return true;
        }
        self.confirm_shutdown(ShutdownReason::Close, window, cx, |wb, window, cx| {
            wb.close_confirmed = true;
            wb.record_window_closed(window, cx);
            window.remove_window();
        });
        false
    }

    /// `workbench.action.closeWindow`: close this window, asking about dirty editors first
    /// (the same prompt as its close button).
    pub fn close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.should_close(window, cx) {
            window.remove_window();
        }
    }

    /// An open editor changed, gained or lost focus: its tab label, title and status bar, a
    /// preview tab becoming dirty is pinned (VS Code), then `files.autoSave` (`afterDelay`
    /// saves once edits pause for `files.autoSaveDelay`, `onFocusChange` saves when the
    /// editor, its find widget included, loses focus). Focusing an editor makes its group
    /// active.
    fn on_editor_event(
        &mut self,
        id: DocId,
        from: gpui::EntityId,
        ev: EditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A pointer over an inactive group's view acts on that view for this event only.
        if let Some(doc) = self.doc(id)
            && let Some(group) = doc.group_of_view(from)
        {
            doc.cursor_group.set(group);
        }
        if self.on_display_event(id, from, &ev, window, cx) {
            return;
        }
        self.handle_editor_event(id, from, ev, window, cx);
        self.follow_active_group();
    }

    /// Cursor-sensitive features act on the active group's view of each document.
    fn follow_active_group(&self) {
        let group = self.groups.active_group().id;
        for doc in &self.documents {
            if doc.view_in(group).is_some() {
                doc.cursor_group.set(group);
            }
        }
    }

    /// Alt+Z belongs to the document (VS Code keeps it as a transient model property and every
    /// editor of the model applies it): every view of `from`'s document takes its state.
    pub(crate) fn share_word_wrap(&mut self, from: &Entity<EditorView>, cx: &mut Context<Self>) {
        let state = from.read(cx).editor().word_wrap_override();
        // The document holding `from`, not the active one: a diff tab's original pane is no
        // view of any document, and its state stays its own.
        let Some(doc) = self
            .documents
            .iter()
            .find(|d| d.views().any(|(_, v)| v.entity_id() == from.entity_id()))
        else {
            return;
        };
        let others: Vec<_> = doc
            .views()
            .map(|(_, v)| v.clone())
            .filter(|v| v.entity_id() != from.entity_id())
            .collect();
        for view in others {
            view.update(cx, |v, cx| {
                v.update_editor(cx, |ed| ed.set_word_wrap_override(state));
                cx.notify();
            });
        }
    }

    /// The other views of document `id` follow what view `from` changed in the shared text.
    fn catch_up_views(&mut self, id: DocId, from: gpui::EntityId, cx: &mut Context<Self>) {
        let Some(doc) = self.doc(id) else { return };
        let others: Vec<_> = doc
            .views()
            .map(|(_, v)| v.clone())
            .filter(|v| v.entity_id() != from)
            .collect();
        for view in others {
            view.update(cx, |v, cx| v.catch_up(cx));
        }
    }

    fn handle_editor_event(
        &mut self,
        id: DocId,
        from: gpui::EntityId,
        ev: EditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ev == EditorEvent::Changed {
            self.catch_up_views(id, from, cx);
            self.diffs_follow_edit(id, window, cx);
            self.nav_editor_changed(id, from, cx);
        }
        if let EditorEvent::ContextMenu(position) = ev {
            self.show_editor_context_menu(id, from, position, window, cx);
            return;
        }
        match ev {
            EditorEvent::LinkHover(offset) => {
                return self.link_hover(id, from, offset, window, cx);
            }
            EditorEvent::LinkClick(offset) => {
                return self.link_click(id, from, offset, window, cx);
            }
            EditorEvent::Typed => {
                self.hover_hide(cx);
                self.parameter_hints_typed(id, window, cx);
                self.format_on_type_typed(id, cx);
                return self.suggest_typed(id, window, cx);
            }
            EditorEvent::Pasted(range) => {
                return self.format_on_paste(id, range, window, cx);
            }
            EditorEvent::MouseHover(offset) => {
                return self.hover_mouse(id, from, offset, window, cx);
            }
            EditorEvent::Scrolled => {
                self.scroll_markdown_previews(id, from, cx);
                return self.scrolled(id, window, cx);
            }
            EditorEvent::SyntaxParsed => {
                self.refresh_breadcrumbs(cx);
                self.git_authors_sync(cx);
                return cx.notify();
            }
            EditorEvent::InlineHover { item, offset, .. } => {
                if self.git_blame_hover(id, from, item, offset, window, cx) {
                    return;
                }
                return self.inlay_hint_hover(id, from, item, offset, window, cx);
            }
            EditorEvent::Blurred => {
                self.suggest_cancel(cx);
                self.hover_hide(cx);
                self.parameter_hints_cancel(cx);
                self.code_action_blurred(id, cx);
                self.code_lens_blurred(id);
                self.word_highlight_stop(cx);
            }
            _ => {}
        }
        if ev == EditorEvent::Changed {
            self.schedule_backup(id, window, cx);
            self.note_user_edit(id, cx);
            self.hover_hide(cx);
            self.lsp_changed(id, cx);
            self.suggest_changed(id, window, cx);
            self.suggest_choice_changed(id, cx);
            self.parameter_hints_changed(id, window, cx);
            self.code_action_changed(id, window, cx);
            self.word_highlight_changed(id, from, window, cx);
            self.marker_cursor_moved(id, cx);
            self.rename_editor_changed(id, window, cx);
            self.refresh_name(id, cx);
            self.schedule_quick_diff(id, window, cx);
            if self.doc(id).is_some_and(|d| d.is_dirty(cx)) {
                self.groups.pin(id);
            } else if let Some(d) = self.doc_mut(id)
                && std::mem::take(&mut d.changed_on_disk)
            {
                // Undone back to what was saved, and the file changed meanwhile.
                self.reload_document(id, false, window, cx);
            }
        }
        if ev == EditorEvent::Focused {
            self.word_highlight_focused(id, from, window, cx);
            self.code_lens_focused(id, cx);
        }
        if ev == EditorEvent::Focused
            && let Some(group) = self
                .doc(id)
                .and_then(|d| d.group_of_view(from))
                .and_then(|g| self.groups.index_of_group(g))
        {
            self.groups.focus_group(group);
        }
        self.sync_editor_state(window, cx);
        let Some(ix) = self.index_of(id) else { return };
        if !self.documents[ix].auto_saves() || !self.documents[ix].is_dirty(cx) {
            return;
        }
        let files = &self.settings.settings().files;
        let (mode, delay) = (files.auto_save, files.auto_save_delay);
        match (ev, mode) {
            (EditorEvent::Changed, AutoSave::AfterDelay) => {
                let doc = &mut self.documents[ix];
                doc.autosave_epoch += 1;
                let epoch = doc.autosave_epoch;
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(delay))
                        .await;
                    update_workbench(&this, cx, |wb, window, cx| {
                        let Some(ix) = wb.index_of(id) else { return };
                        let doc = &wb.documents[ix];
                        if doc.autosave_epoch == epoch
                            && doc.auto_saves()
                            && doc.is_dirty(cx)
                            && wb.auto_save_allowed(id)
                        {
                            wb.save_document_with(
                                id,
                                false,
                                SaveOptions::auto(SaveReason::AutoAfterDelay),
                                window,
                                cx,
                            )
                            .detach();
                        }
                    })
                    .await;
                })
                .detach();
            }
            // VS Code `maybeTriggerAutoSave`: focus leaving an editor saves it only for
            // `onFocusChange`; `onWindowChange` waits for the window to lose focus.
            (EditorEvent::Blurred, AutoSave::OnFocusChange) if self.auto_save_allowed(id) => {
                self.save_document_with(
                    id,
                    false,
                    SaveOptions::auto(SaveReason::FocusChange),
                    window,
                    cx,
                )
                .detach();
            }
            _ => {}
        }
    }

    /// [`crate::settings::editor_style`] with Zen Mode's override: `toggleZenMode` sets
    /// `lineNumbers: "off"` on the visible editors while `zenMode.hideLineNumbers` holds.
    pub(crate) fn editor_style_for(
        &self,
        settings: &nv_settings::Settings,
        cx: &mut App,
    ) -> nv_editor_view::EditorStyle {
        crate::settings::editor_style_zen(settings, self.zen_hides_line_numbers(), cx)
    }

    /// Give every open editor a fresh style (Zen Mode entered or left).
    pub(crate) fn restyle_editors(&mut self, cx: &mut Context<Self>) {
        for doc in &self.documents {
            let language = doc.primary_view().read(cx).editor().language().id;
            let settings = self.settings.for_language(language);
            let style = self.editor_style_for(&settings, cx);
            doc.for_each_view(cx, |v, cx| v.set_style(style.clone(), cx));
        }
    }

    /// `window.zoomLevel` (a number; anything else is 0): the level a window starts at and
    /// `workbench.action.zoomReset` returns to.
    pub(crate) fn configured_window_zoom(&self) -> f64 {
        self.settings
            .value("window.zoomLevel")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
    }

    /// `onDidChangeConfiguredWindowZoomLevel`: a window without a level of its own starts at the
    /// configured one, and a changed `window.zoomLevel` is applied to the window; an unchanged
    /// value (any other setting changing) leaves a zoomed window alone.
    fn apply_window_zoom_setting(&mut self, window: &Window, cx: &mut Context<Self>) {
        use gpui::BorrowAppContext as _;
        use nv_editor_view::zoom::WindowZoom;
        let configured = self.configured_window_zoom();
        let id = window.window_handle().window_id();
        let changed = self.zoom_configured_seen != Some(configured);
        let first = self.zoom_configured_seen.is_none();
        self.zoom_configured_seen = Some(configured);
        let per_window =
            self.settings.value("window.zoomPerWindow") != Some(serde_json::Value::Bool(false));
        cx.default_global::<WindowZoom>();
        if cx.global::<WindowZoom>().configured() != configured
            || cx.global::<WindowZoom>().per_window() != per_window
        {
            cx.update_global::<WindowZoom, _>(|z, _| z.set_config(per_window, configured));
        }
        let has = cx.try_global::<WindowZoom>().is_some_and(|z| z.has(id));
        if (first && !has) || (!first && changed) {
            cx.default_global::<WindowZoom>();
            cx.update_global::<WindowZoom, _>(|z, _| z.set(id, configured));
        }
    }

    /// Re-apply the merged settings (and the current theme) to every open editor.
    pub fn apply_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_applied += 1;
        self.apply_git_settings();
        self.git_blame_sync(cx);
        self.outline_sync(false, cx);
        self.timeline_settings_changed(cx);
        self.autofetch_setting_applied();
        self.autofetch_sync(window, cx);
        self.refresh_output_font(cx);
        self.problems_settings_changed();
        self.sync_chrome_settings();
        self.apply_zen_settings(window, cx);
        self.apply_window_zoom_setting(window, cx);
        self.sync_split_sizing();
        // The languages follow `files.associations` (VS Code re-evaluates its language
        // selection when the associations change), not every settings change.
        let associations = self.settings.value(crate::pickers::FILES_ASSOCIATIONS);
        if associations != self.associations_seen {
            self.associations_seen = associations;
            self.redetect_languages(cx);
        }
        let zen_numbers_off = self.zen_hides_line_numbers();
        for doc in &mut self.documents {
            let language = doc.primary_view().read(cx).editor().language().id;
            let settings = self.settings.for_language(language);
            let style = crate::settings::editor_style_zen(&settings, zen_numbers_off, cx);
            let blinks = crate::settings::cursor_blinks(&settings);
            let indentation = IndentSettings::of(&settings);
            let reindent = !doc.loading && doc.indentation != Some(indentation);
            if reindent {
                doc.indentation = Some(indentation);
            }
            doc.for_each_view(cx, |v, cx| {
                v.set_style(style.clone(), cx);
                v.set_cursor_blinking(blinks, cx);
                v.update_editor(cx, |ed| {
                    crate::settings::apply_editor_options(ed, &settings);
                    if reindent {
                        let (tab_size, insert_spaces) = indentation.resolve(&ed.rope());
                        ed.set_tab_size(tab_size);
                        ed.options.insert_spaces = insert_spaces;
                    }
                });
            });
        }
        self.apply_terminal_settings(cx);
        self.scm_input_settings_changed(cx);
        self.semantic_tokens_restyle(cx);
        self.inlay_hints_settings_changed(cx);
        self.code_lens_settings_changed(cx);
        self.document_links_settings_changed(cx);
        self.folding_provider_settings_changed(cx);
        self.refilter_explorer();
        self.apply_explorer_view_settings(true, window, cx);
        self.sync_settings_editor(cx);
        self.breadcrumbs_settings_applied(window, cx);
        cx.notify();
    }

    /// Window title, edited dot and status bar after any editor change. (Context keys are
    /// read from the focused editor on each keystroke, see [`Workbench::context`].)
    pub fn sync_editor_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_views(window, cx);
        let short = self.active_document().map(|d| d.short_title());
        let root = self.folder.as_deref().map(crate::folder::folder_name);
        let title = window_title(short.as_deref(), root.as_deref());
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
        // VS Code `updateDocumentEdited`: any dirty working copy, not only the active one.
        let edited = self.has_dirty(cx);
        if edited != self.edited {
            window.set_window_edited(edited);
            self.edited = edited;
        }
        self.refresh_breadcrumbs(cx);
        self.nav_sync(cx);
        self.git_blame_sync(cx);
        self.exthost_editors(cx);
        self.note_session_dirty(cx);
        cx.notify();
    }

    /// Each tab's description in group `group` (empty unless another tab of the group has
    /// the same name).
    pub fn tab_descriptions(&self, group: usize) -> Vec<String> {
        let tabs: Vec<(String, Option<String>)> = self
            .group_docs(group)
            .into_iter()
            .filter_map(|id| self.doc(id))
            .map(|d| (d.file_name(), d.description()))
            .collect();
        tab_descriptions(&tabs)
    }

    /// VS Code's editor status bar items, left to right: the labels of
    /// [`Workbench::editor_status_entries`].
    pub fn status_items(&self, cx: &gpui::App) -> Vec<String> {
        self.editor_status_entries(cx)
            .into_iter()
            .map(|e| e.text)
            .collect()
    }

    /// The active text editor's status bar entries (`EditorStatus`): selection, indentation,
    /// encoding, end of line and language, by the ids, priorities, commands and tooltips of the
    /// bundle (`updateElement(..., "status.editor.selection", 1, 100.5)` and its siblings).
    pub fn editor_status_entries(&self, cx: &gpui::App) -> Vec<StatusEntry> {
        // A preview has no cursor, indentation or encoding to tell.
        if self.active_markdown_preview().is_some() {
            return Vec::new();
        }
        let (Some(doc), Some(view)) = (self.active_document(), self.active_view()) else {
            return Vec::new();
        };
        let ed = view.read(cx).editor();
        let (line, col) = ed.cursor_position();
        let selected = doc.selected_chars(ed);
        // VS Code `getSelectionLabel`.
        let position = match (ed.selections().len(), selected) {
            (1, 0) => format!("Ln {line}, Col {col}"),
            (1, n) => format!("Ln {line}, Col {col} ({n} selected)"),
            (count, 0) => format!("{count} selections"),
            (count, n) => format!("{count} selections ({n} characters selected)"),
        };
        let indent = indentation_label(&ed.options);
        let eol = match ed.line_ending() {
            LineEnding::CrLf => "CRLF",
            LineEnding::Cr => "CR",
            LineEnding::Lf => "LF",
        };
        let entry = |id, name, priority, text: String, tooltip, command| StatusEntry {
            id,
            name,
            align: Align::Right,
            priority,
            text,
            tooltip: Some(String::from(tooltip)),
            command: Some(command),
            kind: Kind::Standard,
        };
        let modes = cx
            .try_global::<crate::pickers::EditorModes>()
            .copied()
            .unwrap_or_default();
        let prominent = |id, name, priority, text: &str, tooltip: &str, command| StatusEntry {
            id,
            name,
            align: Align::Right,
            priority,
            text: text.to_string(),
            tooltip: Some(tooltip.to_string()),
            command: Some(command),
            kind: Kind::Prominent,
        };
        let mut entries = vec![
            entry(
                "status.editor.selection",
                "Editor Selection",
                100.5,
                position,
                "Go to Line/Column",
                "workbench.action.gotoLine",
            ),
            entry(
                "status.editor.indentation",
                "Editor Indentation",
                100.4,
                indent,
                "Select Indentation",
                "changeEditorIndentation",
            ),
            entry(
                "status.editor.encoding",
                "Editor Encoding",
                100.3,
                nv_fs::encoding::info(doc.meta.encoding)
                    .map_or("UTF-8", |e| e.label_short)
                    .to_string(),
                "Select Encoding",
                "workbench.action.editor.changeEncoding",
            ),
            entry(
                "status.editor.eol",
                "Editor End of Line",
                100.2,
                eol.to_string(),
                "Select End of Line Sequence",
                "workbench.action.editor.changeEOL",
            ),
            entry(
                "status.editor.mode",
                "Editor Language",
                100.1,
                ed.language().name.to_string(),
                "Select Language Mode",
                "workbench.action.editor.changeLanguageMode",
            ),
        ];
        // Shown only while the mode is on (`updateColumnSelectionModeElement` and siblings).
        if modes.column_selection {
            entries.push(prominent(
                "status.editor.columnSelectionMode",
                "Column Selection Mode",
                100.8,
                "Column Selection",
                "Disable Column Selection Mode",
                "editor.action.toggleColumnSelection",
            ));
        }
        if modes.tab_focus {
            entries.push(prominent(
                "status.editor.tabFocusMode",
                "Accessibility Mode",
                100.7,
                "Tab Moves Focus",
                "Disable Accessibility Mode",
                "editor.action.toggleTabFocusMode",
            ));
        }
        if modes.overtype {
            entries.push(prominent(
                "status.editor.inputMode",
                "Enable Insert Mode",
                100.6,
                "OVR",
                "Enable Insert Mode",
                "editor.action.toggleOvertypeInsertMode",
            ));
        }
        entries
    }
}

/// The indentation status entry's text: `Spaces: 4`, `Spaces: 4 (Tab Size: 8)` when one
/// indent is not a tab, `Tab Size: 4` when indenting with tabs.
pub fn indentation_label(options: &nv_editor::EditorOptions) -> String {
    let tab = options.tab_size;
    if !options.insert_spaces {
        return format!("Tab Size: {tab}");
    }
    match options.indent_size {
        Some(indent) if indent != tab => format!("Spaces: {indent} (Tab Size: {tab})"),
        _ => format!("Spaces: {tab}"),
    }
}

/// A document's tab label: the file name; for an untitled editor, its first line's words
/// (VS Code `workbench.editor.untitled.labelFormat: content`) or `Untitled-N`.
fn doc_name(doc: &Document, cx: &App) -> String {
    if let Some(diff) = &doc.diff {
        return diff.change.title.clone();
    }
    if let Some(pane) = &doc.pane {
        let own = doc.virtual_name.clone();
        return own.unwrap_or_else(|| pane.kind.title().to_string());
    }
    if let Some(name) = &doc.virtual_name {
        return name.clone();
    }
    if let Some(path) = &doc.path {
        return path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
    }
    let rope = doc.primary_view().read(cx).editor().rope();
    // 400 UTF-16 units are at most 1600 bytes.
    let line = rope.line_range(0);
    let first_line = rope.slice(line.start..line.end.min(line.start + 1600));
    untitled_name(&first_line)
        .or_else(|| doc.untitled_label())
        .unwrap_or_default()
}

/// VS Code `doShowSaveConfirm`: the message, the detail (up to 10 names for several files)
/// and the Save button's label.
fn save_confirm_text(dirty: &[(DocId, String)]) -> (String, String, &'static str) {
    let names: Vec<String> = dirty.iter().map(|(_, n)| n.clone()).collect();
    let text = crate::hot_exit::save_confirm_text(&names);
    (text.message, text.detail, text.save_label)
}

/// A document's identity: the path with symlinks, `..` and letter case resolved (the path
/// itself while the file does not exist).
pub(crate) fn dedupe_key(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The identity of the Explorer entry at `path` itself, comparable with [`dedupe_key`]s:
/// resolved like one, except that a symlink stays the link (only its folders are resolved),
/// so deleting or moving a link never stands for its target. An entry that is gone (just
/// moved away) is its resolved folder and its name.
pub(crate) fn entry_key(path: &Path) -> PathBuf {
    match std::fs::symlink_metadata(path) {
        Ok(m) if !m.file_type().is_symlink() => dedupe_key(path),
        _ => match (path.parent(), path.file_name()) {
            (Some(parent), Some(name)) => dedupe_key(parent).join(name),
            _ => path.to_path_buf(),
        },
    }
}

/// `this.update_in` for work that finishes later (a load, a write, a prompt's answer) and
/// must not be lost. AppKit runs the main queue inside nested run loops (an activation, a
/// window animation) while gpui is updating the app, and an update from a task fails then
/// although the workbench is fine: a dropped load would leave its tab on the placeholder
/// and a dropped write its save in flight, for good. Tries again on a timer every
/// [`BUSY_RETRY`](nv_widgets::busy::BUSY_RETRY) (16ms, not a frame callback, so it also runs
/// for a window macOS is not drawing) until the update runs, or until the workbench or its
/// window is gone (`None`): a task whose window closed ends instead of retrying forever.
pub(crate) async fn update_workbench<R>(
    this: &WeakEntity<Workbench>,
    cx: &mut AsyncWindowContext,
    update: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) -> R,
) -> Option<R> {
    let window = cx.window_handle();
    let ran = nv_widgets::busy::update_window_when_free(window, cx, |window, app| {
        this.update(app, |wb, cx| update(wb, window, cx)).ok()
    })
    .await
    .flatten();
    if ran.is_none() {
        tracing::debug!(
            "an update of the workbench was dropped: its window or the workbench is gone"
        );
    }
    ran
}

/// [`update_workbench`] for a task that has no window of its own (a timer or a reply
/// started where only the app context was at hand). `WeakEntity::update` on an `AsyncApp`
/// panics while the app is borrowed; this goes through the workbench's window, which fails
/// instead, and tries again every [`BUSY_RETRY`](nv_widgets::busy::BUSY_RETRY) until the
/// update runs or the workbench is gone (`None`).
pub(crate) async fn update_workbench_app<R>(
    this: &WeakEntity<Workbench>,
    window: gpui::AnyWindowHandle,
    cx: &mut gpui::AsyncApp,
    update: impl FnOnce(&mut Workbench, &mut Context<Workbench>) -> R,
) -> Option<R> {
    nv_widgets::busy::update_when_free(window, this, cx, update).await
}

/// [`update_workbench`] for the workbench of `window`, from a task that has only that
/// window's handle (another window's save, a timer started without a window context).
pub(crate) async fn update_window_workbench<R>(
    window: gpui::AnyWindowHandle,
    cx: &mut gpui::AsyncApp,
    update: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) -> R,
) -> Option<R> {
    nv_widgets::busy::update_window_when_free(window, cx, |window, cx| {
        let wb = window.root::<Workbench>().flatten()?;
        Some(wb.update(cx, |wb, cx| update(wb, window, cx)))
    })
    .await
    .flatten()
}

impl Workbench {
    /// [`Self::busy_update_probe_for_test`] for [`update_workbench`] (a task with its own
    /// window: the revert, the scroll timer, loads and writes).
    #[doc(hidden)]
    pub fn busy_update_workbench_probe_for_test(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (
        std::rc::Rc<std::cell::Cell<Option<bool>>>,
        Entity<Workbench>,
    ) {
        let ended = std::rc::Rc::new(std::cell::Cell::new(None));
        let out = ended.clone();
        cx.spawn_in(window, async move |this, cx| {
            let ran = update_workbench(&this, cx, |_, _, _| ()).await;
            out.set(Some(ran.is_some()));
        })
        .detach();
        (ended, cx.entity())
    }

    /// Starts a task that waits for [`update_workbench_app`] to run an empty update, and
    /// returns what it ended with (`Some(true)` ran, `Some(false)` gave up) and this
    /// workbench, so a test can keep it alive after its window is gone.
    #[doc(hidden)]
    pub fn busy_update_probe_for_test(
        &mut self,
        cx: &mut Context<Self>,
    ) -> (
        std::rc::Rc<std::cell::Cell<Option<bool>>>,
        Entity<Workbench>,
    ) {
        let ended = std::rc::Rc::new(std::cell::Cell::new(None));
        let (window, out) = (self.window, ended.clone());
        cx.spawn(async move |this: WeakEntity<Workbench>, cx| {
            let ran = update_workbench_app(&this, window, cx, |_, _| ()).await;
            out.set(Some(ran.is_some()));
        })
        .detach();
        (ended, cx.entity())
    }
}

/// An absolute path with its `.` and `..` components resolved lexically: a document is named by
/// the folder it is in, so `/ws/../u/x.rs` is `/u/x.rs` (the trust of the language servers is
/// decided by it).
pub(crate) fn absolute_clean(path: PathBuf) -> PathBuf {
    nv_fs::clean_path(&std::path::absolute(&path).unwrap_or(path))
}
