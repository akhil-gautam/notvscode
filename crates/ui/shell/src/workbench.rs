use crate::documents::{DocId, Document};
use crate::{
    globals::{ContextKeysGlobal, ThemeExt},
    layout::ShellColors,
};
use gpui::{
    AnyWindowHandle, App, Context, Entity, FocusHandle, Focusable, Global, ScrollHandle,
    WeakEntity, Window, WindowVisibility, prelude::*,
};
use nv_agent_panel::AgentPanel;
use nv_keymap::ContextKeys;
use nv_settings::SettingsStore;
use nv_syntax::LanguageRegistry;
use nv_workspace::{EditorGroups, GroupId};
use std::{collections::HashMap, path::PathBuf};

/// The workbench (and its window) that commands act on. Set when a workbench is created and
/// re-pointed at the window that received each keystroke, so it follows the user's focus.
pub struct ActiveWorkbench {
    pub window: AnyWindowHandle,
    pub workbench: WeakEntity<Workbench>,
}
impl Global for ActiveWorkbench {}

/// Commands run from the palette, most recent first (VS Code `CommandsHistory`, 50 entries;
/// kept for the session).
#[derive(Default)]
pub struct CommandHistory(pub Vec<&'static str>);
impl Global for CommandHistory {}

impl CommandHistory {
    /// `limit` is `workbench.commandPalette.history`.
    pub fn push(&mut self, id: &'static str, limit: usize) {
        self.0.retain(|&r| r != id);
        self.0.insert(0, id);
        self.0.truncate(limit);
    }

    pub fn remove(&mut self, id: &str) {
        self.0.retain(|&r| r != id);
    }
}

/// What each Quick Access provider last accepted, by prefix, for
/// `workbench.commandPalette.preserveInput` (VS Code `lastAcceptedPickerValues`; kept for the
/// session).
#[derive(Default)]
pub struct LastAcceptedInput(pub std::collections::HashMap<String, String>);
impl Global for LastAcceptedInput {}

pub struct Workbench {
    pub focus_handle: FocusHandle,
    pub sidebar_visible: bool,
    pub panel_visible: bool,
    /// The sizes of the side bar, secondary side bar and panel as the user set them (the
    /// window's defaults for a part in no `sized`). What is drawn is `eff_sizes`.
    pub sizes: crate::part_sizes::PartSizes,
    pub(crate) sized: std::collections::HashSet<crate::part_sizes::Part>,
    pub(crate) eff_sizes: crate::part_sizes::PartSizes,
    /// The panel's width was set by the user (or restored), so the window's quarter no longer
    /// replaces it; the height's twin is `sized` holding `Part::Panel`.
    pub(crate) panel_width_sized: bool,
    /// Where the panel sits. Runtime state kept with the window.
    pub(crate) panel_position: crate::layout::PanelPosition,
    /// Which side the primary side bar and the activity bar are on, and the setting's value
    /// last seen (only a change of the setting moves the bar after a command did).
    pub(crate) sidebar_position: crate::layout::SideBarPosition,
    pub(crate) sidebar_seen: crate::layout::SideBarPosition,
    /// Alt is down (the editor title's split button shows its alternate action).
    pub(crate) alt_held: bool,
    /// Test gate for the next streamed open: pre-armed pause handle given to its reader.
    pub(crate) stream_pause_arm: Option<nv_fs::stream::StreamPauseHandle>,
    /// Whether the side bar's and the panel's "..." have no rows, by registry size
    /// (`usize::MAX` before the first scan).
    pub(crate) overflow_cache: std::cell::Cell<(usize, bool, bool)>,
    /// Where the "..." buttons were last drawn (the menus open under them).
    pub(crate) chrome_bounds: crate::overflow_menus::ChromeBounds,
    /// The panel's active view.
    pub panel_view: crate::panel::PanelView,
    /// The panel fills the editor area.
    pub panel_maximized: bool,
    /// Views whose tab is not pinned to the panel (VS Code's `CompositeBar` pinned state):
    /// their tab shows only while the view is the active one.
    pub(crate) panel_unpinned: Vec<crate::panel::PanelView>,
    /// Where each panel tab was last drawn, for the menu that opens under it.
    pub(crate) panel_tab_bounds: crate::panel::TabBounds,
    /// A right press the context menu's block took: replayed once the block is gone.
    pub(crate) replay_press: Option<gpui::MouseDownEvent>,
    /// Focus inside the panel (VS Code's `workbench.parts.panel` focus).
    pub panel_focus: FocusHandle,
    /// The focus is in the panel (`panelFocus`).
    pub(crate) panel_focused: bool,
    /// The Terminal view's terminals.
    pub terminals: crate::terminal_panel::Terminals,
    /// The open folder's Git repository.
    pub scm: crate::scm::Scm,
    pub quick_diffs: crate::quick_diff::QuickDiffs,
    /// Who wrote each function, shown above it, by document.
    pub(crate) git_authors: std::collections::HashMap<DocId, crate::git_annotate::Authors>,
    pub(crate) git_blame: crate::git_blame::BlameState,
    pub(crate) git_ai: crate::git_ai::GitAi,
    /// `toggle.diff.renderSideBySide` this session, over `diffEditor.renderSideBySide`.
    pub diff_side_by_side: Option<bool>,
    /// The secondary side bar (VS Code 1.139 opens it by default, holding the chat view).
    pub aux_visible: bool,
    /// What showed before the secondary side bar was maximized; `None` while it is not.
    pub(crate) aux_maximized: Option<nv_workspace::session::AuxMaximized>,
    /// Centered Layout as asked for (`MAIN_EDITOR_CENTERED`); [`Workbench::is_centered`] is
    /// the flag after the auto-resize rule.
    pub(crate) centered: bool,
    /// The margins a drag stored.
    pub centered_layout: crate::centered_layout::CenteredLayout,
    /// The window is in full screen (`isFullscreen`), as of the last render or toggle.
    pub(crate) fullscreen: bool,
    /// Zen Mode, while it is on.
    pub(crate) zen: Option<crate::zen::ZenState>,
    /// `workbench.activityBar.location` as last applied (or toggled), and the last visible
    /// one, which Toggle Activity Bar Visibility brings back.
    pub(crate) activity_bar_location: crate::layout::ActivityBarLocation,
    pub(crate) remembered_activity_bar: crate::layout::ActivityBarLocation,
    /// The setting's value the last apply saw: only a change of it moves the location.
    pub(crate) activity_bar_seen: crate::layout::ActivityBarLocation,
    /// The location setting changed since Zen Mode last looked.
    pub(crate) activity_setting_changed: bool,
    /// The settings the chrome reads each frame, and the settings revision they were read at.
    pub(crate) chrome: crate::zen::ChromeSettings,
    pub(crate) chrome_revision: u64,
    /// Open documents, each shown in one editor group.
    pub documents: Vec<Document>,
    /// Document ids, least recently active first (VS Code's MRU editor order).
    pub mru: Vec<DocId>,
    pub(crate) next_doc_id: DocId,
    /// The editor groups side by side and their tabs.
    pub groups: EditorGroups<DocId>,
    /// Each group's tab strip scroll position (tabs overflow and scroll horizontally).
    pub(crate) tab_scroll: HashMap<GroupId, ScrollHandle>,
    /// While a tab is dragged: where each tab (group index, tab index) was drawn, and the
    /// pointer over a group's tab strip. The drop goes before or after the tab under it.
    pub(crate) tab_bounds: HashMap<(usize, usize), gpui::Bounds<gpui::Pixels>>,
    pub(crate) tab_drag_pointer: Option<(usize, gpui::Point<gpui::Pixels>)>,
    pub languages: LanguageRegistry,
    /// Last window title set, e.g. `main.rs`.
    pub title: String,
    /// Last macOS edited dot set on the window's close button (any dirty document).
    pub edited: bool,
    /// The dirty prompt allowed this window to close.
    pub(crate) close_confirmed: bool,
    /// What the window keeps between launches (`storage.json`'s session).
    pub(crate) session: crate::session::WindowState,
    /// The status bar's own state (`workbench.statusBar.visible`).
    pub(crate) status: crate::statusbar::StatusState,
    /// The last `keybindings.json` load's skipped-entries notice, shown when there is no
    /// error, until the file is loaded again.
    pub(crate) keybindings_message: Option<String>,
    /// This window's context keys (`inQuickOpen`), between the application's keys and the
    /// focused editor's; see [`Workbench::context`].
    pub context: ContextKeys,
    /// Frames this workbench has rendered (tests check that a reveal redraws).
    pub(crate) renders: u64,
    /// The window this workbench lives in, for its tasks' and timers' updates
    /// ([`nv_widgets::busy`]).
    pub(crate) window: AnyWindowHandle,
    /// Default, user and (with a folder open) workspace settings, merged.
    pub settings: SettingsStore,
    /// Whether the window is trusted (Workspace Trust); restricted until decided.
    pub(crate) trust: crate::trust::TrustModel,
    /// The trust prompts on screen and who waits on them.
    pub(crate) trust_prompts: crate::trust::TrustPrompts,
    /// Waiting for the window to be focused to show the startup trust dialog.
    pub(crate) startup_modal_wait: Option<gpui::Subscription>,
    /// What the agent launcher reads: the window's trust, for the thread that starts agents.
    pub(crate) trust_flag: crate::trust::TrustFlag,
    /// The files the window was started with, for the trust of an empty window.
    pub(crate) startup_files: Vec<PathBuf>,
    /// The window's trust is settled (its startup files applied): from now on an empty
    /// window's computed trust is stored as its decision.
    pub(crate) trust_settled: bool,
    /// How many times the settings were applied. For tests.
    pub(crate) settings_applied: u64,
    /// The `window.zoomLevel` last applied: the setting re-applies only when its value changes.
    pub(crate) zoom_configured_seen: Option<f64>,
    /// `files.associations` as the languages were last matched against it.
    pub(crate) associations_seen: Option<serde_json::Value>,
    /// The modal dialog on screen, and those waiting for it.
    pub(crate) dialog: Option<crate::dialog::ActiveDialog>,
    pub(crate) dialog_queue: crate::dialog::DialogQueue,
    /// The open folder (VS Code's single-folder workspace).
    pub folder: Option<PathBuf>,
    pub(crate) workspace_watcher: Option<crate::settings::SettingsWatch>,
    /// The open quick input (Open Recent, Quick Open, pickers).
    pub quick: Option<crate::quick_input::QuickInput>,
    /// Quick Open's index of the folder's files.
    pub(crate) file_index: Option<crate::quick_open::FileIndexState>,
    /// The reveal in progress follows `explorer.autoReveal: "focusNoScroll"`.
    pub(crate) reveal_without_scroll: bool,
    /// A `file:line:column` picked in Quick Open, applied once the file is active.
    pub(crate) pending_goto: Option<crate::quick_open::PendingGoto>,
    /// `selectForCompare`: the file "Compare with Selected" compares with.
    pub(crate) compare_selected: Option<std::path::PathBuf>,
    /// A diff refresh after an edit is scheduled.
    /// Bumped by each edit a diff tab follows: only the last one's timer refreshes.
    pub(crate) diff_follow_generation: u64,
    /// The documents edited since the diff tabs last followed.
    pub(crate) diff_edited: Vec<DocId>,
    /// The watermark's rows, until the keymap or the folder changes.
    pub(crate) watermark_cache: std::cell::RefCell<Option<crate::watermark::WatermarkCache>>,
    /// The Explorer's folder tree (with a folder open).
    pub explorer: Option<crate::explorer::Explorer>,
    pub explorer_focus: FocusHandle,
    /// The Problems tree and the terminal tabs list take the keyboard focus like the Explorer
    /// (their `list.*` commands act on them: see `lists.rs`).
    pub(crate) problems_focus: FocusHandle,
    pub(crate) problems_focused: bool,
    pub(crate) tabs_focus: FocusHandle,
    pub(crate) tabs_focused: bool,
    /// The terminal tabs row that has the list's focus (by instance id).
    pub tabs_cursor: Option<u32>,
    /// The Open Editors view above the Folders view.
    pub(crate) open_editors: crate::open_editors::OpenEditors,
    pub(crate) outline: crate::outline_view::OutlineView,
    pub(crate) timeline: crate::timeline_view::TimelineView,
    pub(crate) panes: crate::panes::Panes,
    /// The Explorer's pane area height as last measured.
    pub(crate) panes_height: std::rc::Rc<std::cell::Cell<f32>>,
    /// The same of the panel, for a container of an extension.
    pub(crate) panel_panes_height: std::rc::Rc<std::cell::Cell<f32>>,
    /// The containers extensions have in the panel now.
    pub(crate) panel_extras: Vec<crate::panel::PanelView>,
    /// Tab decorations by document, recomputed when their inputs change.
    pub(crate) decorations: std::cell::RefCell<crate::tab_decorations::DecorationCache>,
    /// The Explorer's file decorations, rebuilt when their inputs change.
    pub(crate) explorer_decorations: std::cell::RefCell<crate::decorations::FileDecorations>,
    /// The editor grid's drawn geometry and the grid revision it was read at.
    pub(crate) grid_geometry:
        std::cell::RefCell<Option<(u64, std::rc::Rc<crate::grid_view::GridGeometry>)>>,
    /// The Restricted Mode banner's height while it is shown (it sits above the title bar).
    pub(crate) banner_height: f32,
    /// The tree has keyboard focus (drives `listFocus` and the selection colors).
    pub(crate) explorer_focused: bool,
    /// The pointer is over the Explorer (its title actions show).
    pub(crate) explorer_hovered: bool,
    /// What Cut or Copy took in the Explorer.
    pub(crate) explorer_clipboard: Option<crate::explorer_clipboard::ExplorerClipboard>,
    /// The entries an Explorer rename or move is working on right now, from before the file
    /// changes places until the documents are repointed (or the move failed). Nothing
    /// writes to a file at or under one of them.
    pub(crate) moving_entries: Vec<std::path::PathBuf>,
    /// Whether the selected path is read-only, with the selection epoch and path it was asked for.
    pub(crate) read_only_lookups: std::cell::Cell<usize>,
    pub(crate) read_only_cache: std::cell::RefCell<Option<(u64, std::path::PathBuf, bool)>>,
    /// The next editor to open does not take focus (a single click in the tree).
    pub(crate) preserve_focus: bool,
    /// The (document, group) pairs the groups showed when the documents' views were last
    /// brought in line with them ([`Workbench::sync_views`]).
    pub(crate) synced_views: Vec<(DocId, nv_workspace::GroupId)>,
    /// The tab whose pin button the pointer is on (a dirty pinned tab shows the plain pin).
    pub(crate) pin_hover: Option<DocId>,
    /// The active editor the tree last revealed: `explorer.autoReveal` follows changes of
    /// the active editor, not every focus of it.
    pub(crate) revealed_editor: Option<(DocId, PathBuf)>,
    /// The navigation history (Back, Forward, Last Edit Location).
    pub nav: nv_workspace::nav_history::NavStacks<crate::navigation::NavId>,
    /// Why the next selection change the shell makes happens; read and reset by the event.
    pub(crate) selection_source: crate::navigation::SelectionSource,
    /// What the history last saw of the tabs and the text.
    pub(crate) nav_tracking: crate::navigation::NavTracking,
    /// The facts the menu bar's states were last computed from (`sync_menu_state`).
    pub(crate) menu_mask: (u32, u64),
    /// When each tab was last active, for the editor switcher's recency order.
    pub(crate) activations: crate::editor_picker::Activations,
    /// The editors closed lately, for Reopen Closed Editor.
    pub(crate) recently_closed: nv_workspace::recently_closed::RecentlyClosed,
    /// What closed files showed (cursor, scroll), to put back when they open again.
    pub(crate) view_memento: nv_workspace::view_memento::ViewMemento,
    /// The source the pending LSP selection is shown with.
    pub(crate) pending_lsp_source: crate::navigation::SelectionSource,
    /// Which view the side bar shows.
    pub sidebar_view: crate::search_view::SidebarView,
    /// The Search view (created when first shown).
    pub search: Option<crate::search_view::SearchView>,
    /// A search match to select once its file is the active editor (path, line, range).
    pub(crate) pending_selection: Option<(PathBuf, u32, std::ops::Range<usize>)>,
    /// Each visible editor's symbol path at the cursor (the breadcrumbs).
    pub(crate) breadcrumb_symbols: HashMap<DocId, crate::breadcrumbs::CrumbSymbols>,
    pub(crate) breadcrumbs_was_enabled: bool,
    /// The editors whose outline is behind their text, and the pause after which it is
    /// built again.
    pub(crate) breadcrumb_debounce: Option<crate::breadcrumbs::SymbolsDebounce>,
    /// Each group's breadcrumb row scroll.
    pub(crate) breadcrumb_scroll:
        std::cell::RefCell<HashMap<usize, crate::breadcrumbs::CrumbScroll>>,
    /// The open breadcrumb picker.
    pub breadcrumb_picker: Option<crate::breadcrumb_picker::BreadcrumbPicker>,
    pub picker_focus: FocusHandle,
    pub(crate) picker_focused: bool,
    /// The open right-click menu.
    pub(crate) context_menu: Option<crate::context_menus::OpenMenu>,
    /// The crumb whose press just closed its own picker: its click does not open it again.
    pub(crate) picker_ignore_once: Option<(usize, usize)>,
    /// The chat view, in the secondary side bar.
    pub agent_panel: Entity<AgentPanel>,
    /// Non-recursive watchers for attached chat files/folders (m-2; VS Code `_watchAttachment`).
    pub(crate) attachment_watchers: crate::chat_attach::AttachmentWatchers,
    /// The window's language servers (none without [`crate::lsp::LspConfig`]).
    pub(crate) lsp: Option<crate::lsp::LspState>,
    pub(crate) exthost: crate::exthost::ExtensionHost,
    /// What extensions have in the side bar.
    pub(crate) trees: crate::extension_trees::Trees,
    pub(crate) pages: crate::exthost_pages::Pages,
    /// Secrets of extensions, where there is no keychain.
    pub(crate) secrets: crate::exthost_accounts::Held,
    /// A range (from a server, or the Problems view) to select once its file is active.
    pub(crate) pending_lsp_selection: Option<(PathBuf, nv_lsp::lsp::Range)>,
    pub problems: crate::problems::ProblemsView,
    pub(crate) problems_filter_box: crate::problems_filter::ProblemsFilterBox,
    /// The Output panel's channels (shared with the threads that log into them).
    pub(crate) output_hub: crate::output_view::SharedHub,
    pub output: crate::output_view::OutputState,
    /// The problem navigator (F8), if it was opened.
    pub(crate) marker_nav: Option<crate::marker_widget::MarkerSession>,
    /// F8 opened another file at a problem: its path, and the walk's direction and scope.
    pub(crate) pending_marker_nav: Option<(PathBuf, bool, bool)>,
    /// Bumped by each cmd+hover: a definition reply for an older one is dropped.
    pub(crate) link_request: u64,
    /// The cmd+hover lookup in flight: dropping it cancels the request at the server.
    pub(crate) link_task: Option<gpui::Task<()>>,
    /// The word the last cmd+hover lookup was for.
    pub(crate) link_word: Option<(
        crate::documents::DocId,
        gpui::EntityId,
        std::ops::Range<usize>,
        String,
    )>,
    /// The peek (Peek Definition, Go to References), if it is open.
    pub(crate) peek: Option<crate::peek::PeekSession>,
    /// Reverts of diff-tab files that were not open: (document, the text the tab showed, the
    /// reverted text), applied when the document's text arrives.
    pub(crate) pending_reverts: Vec<(crate::documents::DocId, String, String)>,
    /// F4 opened another file: the peek opens there with these locations.
    pub(crate) pending_peek: Option<(PathBuf, nv_lsp::ReferencesModel, &'static str)>,
    /// The References view (Find All References), once used.
    pub(crate) references: Option<crate::references_view::ReferencesView>,
    pub(crate) extensions: Option<crate::extensions_view::ExtensionsView>,
    /// The suggest widget's session, while one is asked for or shows.
    pub(crate) suggest: Option<crate::suggest::SuggestSession>,
    /// Numbers completion requests: a reply for an older one is dropped.
    pub(crate) suggest_epoch: u64,
    /// Bytes sliced from the current line for the most recent snippet completion request (R3).
    pub(crate) last_snippet_window_bytes: usize,
    /// The snippet choice whose options were listed last: the document and where its
    /// placeholder starts. It lists once, not again after one is picked.
    pub(crate) choice_listed: Option<(DocId, usize)>,
    /// The completion request in flight: dropping it cancels the request at the server.
    pub(crate) suggest_task: Option<gpui::Task<()>>,
    /// Resolves of the suggest widget's items in flight, by (session epoch, item index);
    /// an accept that comes meanwhile leaves where its edits go.
    /// How many times the details panel's content was built (a test reads it).
    pub(crate) suggest_details_builds: usize,
    pub(crate) suggest_resolving:
        std::collections::HashMap<(u64, usize), Option<crate::suggest_accept::LateEdits>>,
    /// The hover shown, or being worked out.
    pub(crate) hover: crate::hover::HoverState,
    /// Signature help, asked for or shown.
    pub(crate) parameter_hints: crate::parameter_hints::ParameterHintsState,
    /// The rename box, while it shows.
    pub(crate) rename: Option<crate::rename::RenameSession>,
    /// The rename request the server has not answered, while nothing has cancelled it.
    pub(crate) rename_flight: Option<crate::rename::RenameFlight>,
    /// The save participants running now.
    pub(crate) save_participants: crate::save_actions::SaveParticipants,
    /// Hot exit: the backup store last seen and restored backups waiting for their text.
    pub(crate) hot_exit: crate::hot_exit::HotExitState,
    /// The code action list and light bulb.
    pub(crate) code_actions: crate::code_actions::CodeActionState,
    /// The occurrences of the word at the cursor.
    pub(crate) word_highlight: crate::word_highlights::WordHighlightState,
    /// Each document's server's semantic tokens.
    pub(crate) semantic_tokens: crate::semantic_tokens::SemanticTokensState,
    pub(crate) inlay_hints: crate::inlay_hints::InlayHintsState,
    pub(crate) code_lens: crate::code_lens::CodeLensState,
    pub(crate) scroll_coalesce: crate::code_lens::ScrollCoalesce,
    pub(crate) document_links: crate::document_links::DocumentLinksState,
    pub(crate) folding_provider: crate::folding_provider::FoldingProviderState,
    pub(crate) smart_select: crate::smart_select::SmartSelectState,
    pub(crate) format_on_type: crate::format_on_type::FormatOnTypeState,
    /// Go to Symbol in Workspace's last answer.
    pub(crate) workspace_symbols: crate::workspace_symbols::WorkspaceSymbolState,
    /// Notifications: the model, the toasts, the center and the bell's counters.
    pub(crate) notif: crate::notifications::NotificationsState,
    _focus_subscriptions: Vec<gpui::Subscription>,
}

/// What set an error notification, so a later success closes only the error it supersedes: the
/// notification's key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MessageSource {
    /// Opening this path failed.
    Open(std::path::PathBuf),
    /// Saving this document failed.
    Save(crate::documents::DocId),
    /// The open folder's `.vscode/settings.json` could not be applied; applying it clears it.
    WorkspaceSettings,
    /// The user's `settings.json` could not be applied; applying it clears it.
    UserSettings,
    /// The color theme file in use could not be loaded; loading it clears it.
    ColorTheme,
}

impl MessageSource {
    /// The key of the notification: `open:{path}`, `save:{doc}`, `settings:workspace` or
    /// `settings:user`.
    pub(crate) fn key(&self) -> String {
        match self {
            Self::Open(path) => format!("open:{}", path.display()),
            Self::Save(id) => format!("save:{id:?}"),
            Self::WorkspaceSettings => "settings:workspace".into(),
            Self::UserSettings => "settings:user".into(),
            Self::ColorTheme => "theme:color".into(),
        }
    }
}

impl Workbench {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.set_global(ActiveWorkbench {
            window: window.window_handle(),
            workbench: cx.entity().downgrade(),
        });
        crate::settings::register_window(window.window_handle(), cx);
        // VS Code leaves chord mode when the window loses focus.
        // The shell's colours follow window activation; VS Code also leaves chord mode.
        // Both also redraw everything (`refresh`, past any cached view): macOS presents no
        // frames for a window it is not showing (covered, or in Stage Manager's strip), and
        // one revealed or activated later must not keep a stale frame, such as the loading
        // placeholder of a file that loaded meanwhile.
        // The theme follows the window in front and the system's color mode.
        cx.observe_window_appearance(window, |wb: &mut Self, window, cx| {
            wb.appearance_changed(window, cx);
        })
        .detach();
        cx.observe_window_activation(window, |wb: &mut Self, window, cx| {
            // A toast whose purge timer fired meanwhile starts a new timeout now
            // (`hostService.onDidChangeFocus(true)` in the bundle's `purgeNotification`).
            wb.notif.window_active = window.is_window_active();
            if wb.notif.window_active {
                wb.purge_toasts(cx);
            }
            // `git.autofetch` waits for focus (`whenIdleAndFocused`).
            wb.wake_autofetch();
            if !window.is_window_active() {
                crate::keys::clear_pending_chord(cx);
                // A menu goes away when the window loses focus.
                wb.dismiss_context_menu(window, cx);
                // `files.autoSave` `onFocusChange` and `onWindowChange` save on window change.
                if matches!(
                    wb.settings.settings().files.auto_save,
                    nv_settings::AutoSave::OnFocusChange | nv_settings::AutoSave::OnWindowChange
                ) {
                    wb.auto_save_all(window, cx);
                }
            } else {
                // The window that comes to the front shows its own workspace's theme.
                wb.apply_color_theme(window, false, cx);
                // Files outside the watched folder are looked at when the user comes back.
                wb.check_documents_on_disk(None, window, cx);
                // VS Code's Git extension reads the status again when the window gets focus.
                wb.refresh_scm(window, cx);
            }
            // A key released while another window had the focus is never seen here.
            wb.alt_held = false;
            window.refresh();
            cx.notify();
        })
        .detach();
        // A moved or resized window is a changed session.
        // (Entering or leaving full screen resizes the window: that is where it is noticed.)
        cx.observe_window_bounds(window, |wb: &mut Self, window, cx| {
            wb.note_full_screen(window, cx);
            wb.note_session_dirty(cx);
        })
        .detach();
        window
            .observe_window_visibility(|visibility, window, _| {
                if visibility == WindowVisibility::Visible {
                    window.refresh();
                }
            })
            .detach();
        let this = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            this.update(cx, |wb, cx| wb.should_close(window, cx))
                .unwrap_or(true)
        });
        let explorer_focus = cx.focus_handle();
        let problems_focus = cx.focus_handle();
        let tabs_focus = cx.focus_handle();
        let open_editors = crate::open_editors::OpenEditors::new(cx);
        let open_editors_focus = open_editors.focus.clone();
        let outline = crate::outline_view::OutlineView::new(cx);
        let outline_focus = outline.focus.clone();
        let timeline = crate::timeline_view::TimelineView::new(cx);
        let timeline_focus = timeline.focus.clone();
        let mut panes = crate::panes::Panes::default();
        crate::panes::register_explorer_panes(&mut panes);
        let picker_focus = cx.focus_handle();
        let panel_focus = cx.focus_handle();
        let focus_subscriptions = vec![
            cx.observe_global::<crate::extensions::Extensions>(|wb: &mut Self, _| {
                wb.exthost.changed();
            }),
            cx.on_focus_in(&panel_focus, window, |wb: &mut Self, _, cx| {
                wb.panel_focused = true;
                cx.notify();
            }),
            cx.on_focus_out(&panel_focus, window, |wb: &mut Self, _, _, cx| {
                wb.panel_focused = false;
                cx.notify();
            }),
            cx.on_focus(&picker_focus, window, |wb: &mut Self, _, cx| {
                wb.picker_focused = true;
                cx.notify();
            }),
            // The tree's focus (its find input can have it instead).
            cx.on_blur(&picker_focus, window, |wb: &mut Self, _, cx| {
                wb.picker_focused = false;
                cx.notify();
            }),
            // VS Code's picker closes when the focus leaves it.
            cx.on_focus_out(&picker_focus, window, |wb: &mut Self, _, window, cx| {
                if !wb.input_menu_open() {
                    wb.close_breadcrumb_picker(false, window, cx);
                }
            }),
            cx.on_focus(&explorer_focus, window, |wb: &mut Self, _, cx| {
                wb.explorer_focused = true;
                cx.notify();
            }),
            cx.on_blur(&explorer_focus, window, |wb: &mut Self, _, cx| {
                wb.explorer_focused = false;
                cx.notify();
            }),
            cx.on_focus(&problems_focus, window, |wb: &mut Self, _, cx| {
                wb.problems_focused = true;
                cx.notify();
            }),
            cx.on_blur(&problems_focus, window, |wb: &mut Self, _, cx| {
                wb.problems_focused = false;
                cx.notify();
            }),
            cx.on_focus(&tabs_focus, window, |wb: &mut Self, _, cx| {
                wb.tabs_focused = true;
                cx.notify();
            }),
            cx.on_blur(&tabs_focus, window, |wb: &mut Self, _, cx| {
                wb.tabs_focused = false;
                cx.notify();
            }),
            cx.on_focus(&open_editors_focus, window, |wb: &mut Self, _, cx| {
                wb.open_editors.focused = true;
                cx.notify();
            }),
            cx.on_blur(&open_editors_focus, window, |wb: &mut Self, _, cx| {
                wb.open_editors.focused = false;
                cx.notify();
            }),
            cx.on_focus(&outline_focus, window, |wb: &mut Self, _, cx| {
                wb.outline.focused = true;
                cx.notify();
            }),
            cx.on_blur(&outline_focus, window, |wb: &mut Self, _, cx| {
                wb.outline.focused = false;
                cx.notify();
            }),
            cx.on_focus(&timeline_focus, window, |wb: &mut Self, _, cx| {
                wb.timeline.focused = true;
                cx.notify();
            }),
            cx.on_blur(&timeline_focus, window, |wb: &mut Self, _, cx| {
                wb.timeline.focused = false;
                cx.notify();
            }),
        ];
        let mut context = ContextKeys::new();
        context.set("workbenchState", "empty");
        context.set("workspaceFolderCount", 0.0);
        let mut lsp = crate::lsp::LspState::new(window, cx);
        let mut settings = crate::extension_data::new_settings(cx);
        if let Err(err) = settings.set_user(crate::settings::user_settings_text(cx).as_deref()) {
            tracing::warn!(%err, "user settings not applied");
        }
        let mut notif = crate::notifications::NotificationsState::load(cx);
        if let Some(text) = cx
            .try_global::<crate::settings::UserSettings>()
            .and_then(|u| u.error.clone())
        {
            let mut spec = nv_workspace::notifications::NotificationSpec {
                severity: Some(nv_workspace::notifications::Severity::Error),
                message: text,
                ..Default::default()
            };
            spec.id = Some(MessageSource::UserSettings.key());
            notif.model.notify(spec);
            notif.dirty = true;
        }
        // Trust is decided before anything workspace-controlled starts. A window has no folder
        // yet, so this is the empty-window rule; opening a folder decides again.
        let trust = Self::initial_trust(&settings, cx);
        settings.set_workspace_trusted(trust.is_trusted());
        let trust_flag = crate::trust::TrustFlag::new(trust.is_trusted());
        if let Some(lsp) = &mut lsp {
            // The hub starts blocked (`LspState::new`); only a trusted window opens it.
            lsp.hub.set_trusted(trust.is_trusted());
        }
        if let Some(lsp) = &lsp {
            let all = !trust.is_enabled() || trust.forced() == Some(true);
            let store = crate::folder::storage(cx)
                .map(|s| s.workspace_trust.clone())
                .unwrap_or_default();
            lsp.root_trust.set(all, store);
        }
        let agent_panel = crate::chat::new_panel(window, cx, trust_flag.clone());
        let activity_bar = crate::layout::ActivityBarLocation::parse(
            settings.value("workbench.activityBar.location").as_ref(),
        );
        let sidebar_position = crate::layout::SideBarPosition::parse(
            settings.value("workbench.sideBar.location").as_ref(),
        );
        context.set_bool("isWorkspaceTrustEnabled", trust.is_enabled());
        context.set_bool("isWorkspaceTrusted", trust.is_trusted());
        Self {
            status: Default::default(),
            focus_handle: cx.focus_handle(),
            sidebar_visible: true,
            panel_visible: false,
            sizes: crate::part_sizes::PartSizes::defaults(crate::layout::REFERENCE_WINDOW),
            sized: Default::default(),
            eff_sizes: crate::part_sizes::PartSizes::defaults(crate::layout::REFERENCE_WINDOW),
            panel_width_sized: false,
            panel_position: crate::layout::PanelPosition::parse(
                settings.value("workbench.panel.defaultLocation").as_ref(),
            ),
            sidebar_position,
            sidebar_seen: sidebar_position,
            alt_held: false,
            stream_pause_arm: None,
            overflow_cache: std::cell::Cell::new((usize::MAX, false, false)),
            chrome_bounds: Default::default(),
            panel_view: Default::default(),
            panel_maximized: false,
            panel_unpinned: Vec::new(),
            panel_tab_bounds: Default::default(),
            replay_press: None,
            panel_focus,
            panel_focused: false,
            terminals: Default::default(),
            scm: Default::default(),
            quick_diffs: Default::default(),
            git_authors: Default::default(),
            git_blame: Default::default(),
            git_ai: Default::default(),
            diff_side_by_side: None,
            aux_visible: true,
            aux_maximized: None,
            centered: false,
            centered_layout: Default::default(),
            // The window may already be full screen (a restored one, or a second workbench).
            fullscreen: window.is_fullscreen(),
            zen: None,
            activity_bar_location: activity_bar,
            remembered_activity_bar: if activity_bar == crate::layout::ActivityBarLocation::Hidden {
                crate::layout::ActivityBarLocation::Default
            } else {
                activity_bar
            },
            activity_bar_seen: activity_bar,
            activity_setting_changed: false,
            chrome: crate::zen::ChromeSettings::read(&settings),
            chrome_revision: settings.revision(),
            documents: Vec::new(),
            mru: Vec::new(),
            next_doc_id: 1,
            groups: EditorGroups::new(),
            tab_scroll: HashMap::new(),
            tab_bounds: HashMap::new(),
            tab_drag_pointer: None,
            languages: LanguageRegistry::builtin(),
            title: "notvscode".to_string(),
            edited: false,
            close_confirmed: false,
            session: crate::session::WindowState::new(),
            keybindings_message: cx
                .try_global::<crate::user::UserKeybindingsMessage>()
                .and_then(|m| m.0.clone()),
            context,
            renders: 0,
            window: window.window_handle(),
            settings,
            trust,
            trust_flag,
            trust_prompts: Default::default(),
            startup_modal_wait: None,
            startup_files: Vec::new(),
            trust_settled: false,
            settings_applied: 0,
            zoom_configured_seen: None,
            associations_seen: None,
            dialog: None,
            dialog_queue: Default::default(),
            folder: None,
            workspace_watcher: None,
            quick: None,
            file_index: None,
            reveal_without_scroll: false,
            pending_goto: None,
            compare_selected: None,
            diff_follow_generation: 0,
            diff_edited: Vec::new(),
            watermark_cache: std::cell::RefCell::new(None),
            explorer: None,
            explorer_focus,
            problems_focus,
            problems_focused: false,
            tabs_focus,
            tabs_focused: false,
            tabs_cursor: None,
            open_editors,
            outline,
            timeline,
            panes,
            panes_height: Default::default(),
            panel_panes_height: Default::default(),
            panel_extras: Vec::new(),
            decorations: Default::default(),
            explorer_decorations: Default::default(),
            grid_geometry: Default::default(),
            banner_height: 0.,
            explorer_focused: false,
            explorer_hovered: false,
            explorer_clipboard: None,
            moving_entries: Vec::new(),
            read_only_lookups: Default::default(),
            read_only_cache: Default::default(),
            preserve_focus: false,
            synced_views: Vec::new(),
            pin_hover: None,
            revealed_editor: None,
            nav: Default::default(),
            selection_source: Default::default(),
            nav_tracking: Default::default(),
            menu_mask: (0, u64::MAX),
            activations: Default::default(),
            recently_closed: Default::default(),
            view_memento: Default::default(),
            pending_lsp_source: crate::navigation::SelectionSource::Navigation,
            sidebar_view: Default::default(),
            search: None,
            pending_selection: None,
            breadcrumb_symbols: HashMap::new(),
            breadcrumbs_was_enabled: true,
            breadcrumb_debounce: None,
            breadcrumb_scroll: Default::default(),
            breadcrumb_picker: None,
            picker_focus,
            picker_focused: false,
            context_menu: None,
            picker_ignore_once: None,
            lsp,
            exthost: crate::exthost::ExtensionHost::new(window, cx),
            trees: Default::default(),
            pages: Default::default(),
            secrets: Default::default(),
            pending_lsp_selection: None,
            problems: Default::default(),
            problems_filter_box: crate::problems_filter::ProblemsFilterBox::new(window, cx),
            output_hub: crate::output_view::new_hub(),
            output: crate::output_view::OutputState::new(window, cx),
            marker_nav: None,
            pending_marker_nav: None,
            link_request: 0,
            link_task: None,
            link_word: None,
            peek: None,
            pending_reverts: Vec::new(),
            pending_peek: None,
            references: None,
            extensions: None,
            suggest: None,
            suggest_epoch: 0,
            last_snippet_window_bytes: 0,
            choice_listed: None,
            suggest_task: None,
            suggest_details_builds: 0,
            suggest_resolving: std::collections::HashMap::new(),
            hover: Default::default(),
            parameter_hints: Default::default(),
            rename: None,
            rename_flight: None,
            save_participants: Default::default(),
            hot_exit: Default::default(),
            code_actions: Default::default(),
            word_highlight: Default::default(),
            semantic_tokens: Default::default(),
            inlay_hints: Default::default(),
            code_lens: Default::default(),
            scroll_coalesce: Default::default(),
            document_links: Default::default(),
            folding_provider: Default::default(),
            smart_select: Default::default(),
            format_on_type: Default::default(),
            workspace_symbols: Default::default(),
            notif,
            _focus_subscriptions: focus_subscriptions,
            agent_panel,
            attachment_watchers: Default::default(),
        }
    }

    /// How many times the settings were applied (a test counts them).
    #[doc(hidden)]
    pub fn settings_applied(&self) -> u64 {
        self.settings_applied
    }

    /// How many frames this workbench has rendered. For tests only (nv_shell has no
    /// test-support feature to gate it behind).
    #[doc(hidden)]
    pub fn render_count(&self) -> u64 {
        self.renders
    }

    /// The newest error's text, else the keybindings notice. Errors are notifications now; the
    /// accessor stays for what read them as the status bar's text.
    pub fn status_message(&self) -> Option<String> {
        self.newest_error()
            .or_else(|| self.keybindings_message.clone())
    }

    /// The user's `settings.json` could not be applied: an error that applying it clears.
    pub(crate) fn show_user_settings_error(&mut self, text: &str) {
        self.show_keyed_error(&MessageSource::UserSettings, text.to_string());
    }

    /// Run `f` against the active workbench and its window.
    ///
    /// `f` always runs after the current update finishes (it is deferred), so it is safe to
    /// call from inside a window or workbench update, and it must be `'static`. If there is
    /// no active workbench, it was dropped, or its window is gone, `f` is dropped and a
    /// warning is logged.
    pub fn update_active(
        cx: &mut App,
        f: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
    ) {
        cx.defer(move |cx| {
            let Some((handle, weak)) = cx
                .try_global::<ActiveWorkbench>()
                .map(|a| (a.window, a.workbench.clone()))
            else {
                tracing::warn!("update_active: no active workbench");
                return;
            };
            let Some(entity) = weak.upgrade() else {
                tracing::warn!("update_active: active workbench was dropped");
                return;
            };
            let result = handle.update(cx, |_, window, cx| {
                entity.update(cx, |wb, cx| f(wb, window, cx));
            });
            if let Err(err) = result {
                tracing::warn!(%err, "update_active: active window is unavailable");
            }
        });
    }
}

/// `view` has the keyboard focus: read from `window` when there is one (the focus now), else
/// the view's flag from the last frame. A key or a command can come before the frame that
/// follows a `window.focus(..)`, when the flag is still the old focus's.
pub(crate) fn editor_focused(
    window: Option<&Window>,
    view: &Entity<nv_editor_view::EditorView>,
    cx: &App,
) -> bool {
    match window {
        Some(window) => view.read(cx).contains_focus_in(window, cx),
        None => view.read(cx).contains_focus(),
    }
}

/// `view`'s text has the keyboard focus (not its find widget), read as [`editor_focused`]
/// reads it.
pub(crate) fn editor_text_focused(
    window: Option<&Window>,
    view: &Entity<nv_editor_view::EditorView>,
    cx: &App,
) -> bool {
    match window {
        Some(window) => view.read(cx).text_focused_in(window, cx),
        None => view.read(cx).is_focused(),
    }
}

/// `view`'s context keys, with its focus read the way [`editor_focused`] reads it: the keys
/// of the editor that was chosen as focused say that it is (a right click focuses an editor
/// and builds its menu before the frame that tells the editor).
pub(crate) fn write_editor_context(
    window: Option<&Window>,
    view: &Entity<nv_editor_view::EditorView>,
    ctx: &mut ContextKeys,
    cx: &App,
) {
    match window {
        Some(window) => view.read(cx).write_context_in(window, cx, ctx),
        None => view.read(cx).write_context(ctx),
    }
}

impl Workbench {
    /// [`Self::context_in`] without a window: the focused editor is the one whose flag says
    /// so at the last frame (for what runs outside a window, such as the app menu's state).
    pub fn context(&self, cx: &App) -> ContextKeys {
        self.context_for(None, cx)
    }

    /// The context keys a keystroke in this window is resolved against: the application's
    /// keys, then this window's, then the chat view's, then the focused editor's (VS Code's
    /// context hierarchy). The focused editor is read from `window`.
    pub fn context_in(&self, window: &Window, cx: &App) -> ContextKeys {
        self.context_for(Some(window), cx)
    }

    fn context_for(&self, window: Option<&Window>, cx: &App) -> ContextKeys {
        let mut chat = ContextKeys::new();
        self.agent_panel.read(cx).write_context(&mut chat, cx);
        let mut view = ContextKeys::new();
        crate::groups::write_group_context(self, &mut view);
        self.write_explorer_context(&mut view, cx);
        self.write_search_context(&mut view, cx);
        self.write_panel_context(&mut view);
        self.write_output_context(&mut view);
        self.write_problems_context(&mut view);
        self.write_terminal_context(&mut view, cx);
        self.write_scm_context(&mut view);
        self.write_peek_context(&mut view, window, cx);
        self.write_references_context(&mut view);
        self.write_extensions_context(&mut view, cx);
        self.write_nav_context(&mut view);
        self.write_part_context(&mut view);
        self.write_layout_context(&mut view, chat.is_true("inChat"));
        self.write_settings_context(&mut view, cx);
        view.set_bool("config.breadcrumbs.enabled", self.breadcrumbs_enabled());
        self.write_notification_context(&mut view);
        self.write_open_editors_context(&mut view);
        self.write_outline_context(&mut view);
        self.write_timeline_context(&mut view);
        self.write_list_context(&mut view, cx);
        self.write_keybindings_context(&mut view, cx);
        if let Some((doc, focused)) = self.documents.iter().find_map(|d| {
            d.views()
                .map(|(_, v)| v)
                .find(|v| editor_focused(window, v, cx))
                .map(|v| (d, v))
        }) {
            write_editor_context(window, focused, &mut view, cx);
            self.write_lsp_context(doc.id, &mut view, cx);
            // The widgets' keys hold only in the editor that shows them (VS Code binds each
            // in that editor's scoped context).
            self.write_suggest_context(doc.id, focused, &mut view, cx);
            self.write_parameter_hints_context(focused, &mut view);
            self.write_code_action_context(focused, &mut view);
            self.write_word_highlight_context(focused, &mut view);
            view.set_bool(
                "cancellableOperation",
                self.rename_cancellable_in(focused.entity_id()),
            );
            view.set_bool(
                "markersNavigationVisible",
                self.markers_navigation_visible_in(focused),
            );
            crate::inline_review::write_context(self, doc, focused, &mut view, cx);
        } else if let Some(input) = self.scm_input()
            && editor_focused(window, input, cx)
        {
            // The Source Control input: the editor's keys, and its own scoped ones.
            write_editor_context(window, input, &mut view, cx);
            self.write_scm_input_context(&mut view, cx);
        }
        self.write_diff_context(window, &mut view, cx);
        view.set_bool(
            "resourceSelectedForCompare",
            self.compare_selected.is_some(),
        );
        // The active editor's pane id (`activeEditor`) and its resource's scheme, for the commands
        // that act on "the active file". A pane has no file resource.
        if let Some(d) = self.active_document() {
            let previewed = d.preview_in(self.groups.active_group().id).is_some();
            let editor = if previewed {
                crate::markdown_preview::PANE_ID
            } else if d.large_file_prompt.is_some() {
                crate::large_file_confirmation::ERROR_EDITOR_PANE_ID
            } else {
                match (&d.pane, &d.diff) {
                    (Some(p), _) => match p.kind {
                        crate::documents::PaneKind::WorkspaceTrust => {
                            "workbench.editor.workspaceTrust"
                        }
                        crate::documents::PaneKind::Settings => "workbench.editor.settings2",
                        crate::documents::PaneKind::Keybindings => "workbench.editor.keybindings",
                        crate::documents::PaneKind::Welcome => "gettingStartedPage",
                        crate::documents::PaneKind::Git => "notvscode.git",
                        crate::documents::PaneKind::Page(_) => "WebviewEditor",
                        crate::documents::PaneKind::Extension(_) => "workbench.editor.extension",
                    },
                    (None, Some(_)) => "workbench.editors.textDiffEditor",
                    (None, None) => "workbench.editors.files.textFileEditor",
                }
            };
            view.set("activeEditor", editor);
            if previewed {
                view.set("activeCustomEditorId", crate::markdown_preview::EDITOR_ID);
            }
            if d.pane.is_none() {
                view.set(
                    "resourceLangId",
                    d.primary_view().read(cx).editor().language().id,
                );
                view.set(
                    "resourceScheme",
                    // The modified side of a staged or commit diff is a `git:` document.
                    if d.diff.as_ref().is_some_and(|x| {
                        matches!(
                            x.change.modified,
                            crate::diff_editor::Side::Index
                                | crate::diff_editor::Side::Head
                                | crate::diff_editor::Side::Commit(_)
                        )
                    }) {
                        "git"
                    } else if d.path.is_some() || d.diff.is_some() {
                        "file"
                    } else {
                        "untitled"
                    },
                );
                if let (Some(path), None) = (&d.path, &d.diff) {
                    let editor = d.primary_view().read(cx).editor();
                    crate::context_menus::write_resource(path, Some(editor), &mut view, cx);
                }
            }
        }
        ContextKeys::layered(&[
            &cx.global::<ContextKeysGlobal>().0,
            &self.context,
            &chat,
            &view,
        ])
    }

    /// Chrome colours for this window's activation state.
    pub fn shell_colors(&self, window: &Window, cx: &App) -> ShellColors {
        ShellColors::resolve(cx.theme(), window.is_window_active())
    }

    /// `workbench.action.acceptSelectedQuickOpenItem`.
    pub fn accept_palette(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.accept_quick(cx);
    }
}

impl Workbench {
    /// How many tab strip scroll positions are kept. For tests.
    #[doc(hidden)]
    pub fn tab_scroll_groups(&self) -> usize {
        self.tab_scroll.len()
    }

    #[doc(hidden)]
    pub fn tab_scroll_max_x(&self, gi: usize) -> f32 {
        self.groups
            .groups()
            .get(gi)
            .and_then(|g| self.tab_scroll.get(&g.id))
            .map_or(0., |s| s.max_offset().x.as_f32())
    }

    /// Scroll the active group's tab strip so its active tab is visible, and forget the
    /// scroll positions of groups that closed.
    pub(crate) fn reveal_active_tab(&mut self) {
        let groups = &self.groups;
        self.tab_scroll
            .retain(|id, _| groups.index_of_group(*id).is_some());
        let group = self.groups.active_group();
        if let Some(tab) = group.active_index() {
            self.tab_scroll
                .entry(group.id)
                .or_default()
                .scroll_to_item(tab);
        }
    }
}

impl Focusable for Workbench {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
