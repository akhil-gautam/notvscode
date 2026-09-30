use crate::documents::{DocId, Document};
use crate::{
    globals::{Commands, ContextKeysGlobal, KeymapGlobal, ThemeExt, dispatch_command},
    layout::ShellColors,
    theme_ext::color,
};
use gpui::{
    AnyWindowHandle, App, Context, Entity, FocusHandle, Focusable, Global, ScrollHandle,
    Subscription, WeakEntity, Window, WindowVisibility, prelude::*,
};
use nv_keymap::ContextKeys;
use nv_palette::{
    COMMANDS_PREFIX, CommandPalette, KeybindingLabelStyle, PaletteEvent, PaletteItem, PaletteStyle,
};
use nv_settings::SettingsStore;
use nv_syntax::LanguageRegistry;
use nv_widgets::TextInputStyle;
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
    pub const LENGTH: usize = 50;

    pub fn push(&mut self, id: &'static str) {
        self.0.retain(|&r| r != id);
        self.0.insert(0, id);
        self.0.truncate(Self::LENGTH);
    }
}

pub struct Workbench {
    pub focus_handle: FocusHandle,
    pub sidebar_visible: bool,
    pub panel_visible: bool,
    /// The secondary side bar (VS Code 1.139 opens it by default, holding the chat view).
    pub aux_visible: bool,
    pub palette: Option<Entity<CommandPalette>>,
    palette_subscription: Option<Subscription>,
    /// Open documents, each shown in one editor group.
    pub documents: Vec<Document>,
    /// Document ids, least recently active first (VS Code's MRU editor order).
    pub mru: Vec<DocId>,
    pub(crate) next_doc_id: DocId,
    /// The editor groups side by side and their tabs.
    pub groups: EditorGroups<DocId>,
    /// Each group's tab strip scroll position (tabs overflow and scroll horizontally).
    pub(crate) tab_scroll: HashMap<GroupId, ScrollHandle>,
    pub languages: LanguageRegistry,
    /// Last window title set, e.g. `main.rs`.
    pub title: String,
    /// Last macOS edited dot set on the window's close button (any dirty document).
    pub edited: bool,
    /// The dirty prompt allowed this window to close.
    pub(crate) close_confirmed: bool,
    /// Last open/save error, shown in the status bar until the same file opens or the same
    /// document saves.
    pub(crate) message: Option<StatusMessage>,
    /// The last `keybindings.json` load's skipped-entries notice, shown when there is no
    /// error, until the file is loaded again.
    pub(crate) keybindings_message: Option<String>,
    /// This window's context keys (`inQuickOpen`), between the application's keys and the
    /// focused editor's; see [`Workbench::context`].
    pub context: ContextKeys,
    /// Frames this workbench has rendered (tests check that a reveal redraws).
    pub(crate) renders: u64,
    /// Default, user and (with a folder open) workspace settings, merged.
    pub settings: SettingsStore,
    /// The open folder (VS Code's single-folder workspace).
    pub folder: Option<PathBuf>,
    pub(crate) workspace_watcher: Option<nv_fs::watch::Watcher>,
    /// The open quick input (Open Recent, Quick Open, pickers).
    pub quick: Option<crate::quick_input::QuickInput>,
}

/// What set a status bar error, so a later success clears only the error it supersedes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MessageSource {
    /// Opening this path failed.
    Open(std::path::PathBuf),
    /// Saving this document failed.
    Save(crate::documents::DocId),
    /// Anything else (settings, file operations): the next open or save clears it.
    Other,
}

#[derive(Clone, Debug)]
pub(crate) struct StatusMessage {
    pub text: String,
    pub source: MessageSource,
}

impl Workbench {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.set_global(ActiveWorkbench {
            window: window.window_handle(),
            workbench: cx.entity().downgrade(),
        });
        // VS Code leaves chord mode when the window loses focus.
        // The shell's colours follow window activation; VS Code also leaves chord mode.
        // Both also redraw everything (`refresh`, past any cached view): macOS presents no
        // frames for a window it is not showing (covered, or in Stage Manager's strip), and
        // one revealed or activated later must not keep a stale frame, such as the loading
        // placeholder of a file that loaded meanwhile.
        cx.observe_window_activation(window, |wb: &mut Self, window, cx| {
            if !window.is_window_active() {
                crate::keys::clear_pending_chord(cx);
                // `files.autoSave` `onFocusChange` and `onWindowChange` save on window change.
                if matches!(
                    wb.settings.settings().files.auto_save,
                    nv_settings::AutoSave::OnFocusChange | nv_settings::AutoSave::OnWindowChange
                ) {
                    wb.save_all(window, cx);
                }
            }
            window.refresh();
            cx.notify();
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
        let mut context = ContextKeys::new();
        context.set("workbenchState", "empty");
        let mut settings = SettingsStore::new();
        if let Err(err) = settings.set_user(crate::settings::user_settings_text(cx).as_deref()) {
            tracing::warn!(%err, "user settings not applied");
        }
        Self {
            focus_handle: cx.focus_handle(),
            sidebar_visible: true,
            panel_visible: false,
            aux_visible: true,
            palette: None,
            palette_subscription: None,
            documents: Vec::new(),
            mru: Vec::new(),
            next_doc_id: 1,
            groups: EditorGroups::new(),
            tab_scroll: HashMap::new(),
            languages: LanguageRegistry::builtin(),
            title: "notvscode".to_string(),
            edited: false,
            close_confirmed: false,
            message: None,
            keybindings_message: cx
                .try_global::<crate::user::UserKeybindingsMessage>()
                .and_then(|m| m.0.clone()),
            context,
            renders: 0,
            settings,
            folder: None,
            workspace_watcher: None,
            quick: None,
        }
    }

    /// How many frames this workbench has rendered. For tests only (nv_shell has no
    /// test-support feature to gate it behind).
    #[doc(hidden)]
    pub fn render_count(&self) -> u64 {
        self.renders
    }

    /// The status bar's message: the last open/save error, else the keybindings notice.
    pub fn status_message(&self) -> Option<String> {
        self.message
            .as_ref()
            .map(|m| m.text.clone())
            .or_else(|| self.keybindings_message.clone())
    }

    /// Clear the error `source` set, if it is the one shown.
    pub(crate) fn clear_message(&mut self, source: &MessageSource) {
        if self
            .message
            .as_ref()
            .is_some_and(|m| &m.source == source || m.source == MessageSource::Other)
        {
            self.message = None;
        }
    }

    /// Show `text` in the status bar until the next open or save (VS Code shows an error
    /// notification).
    pub(crate) fn show_error(&mut self, text: impl Into<String>) {
        self.message = Some(StatusMessage {
            text: text.into(),
            source: MessageSource::Other,
        });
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

impl Workbench {
    /// The context keys a keystroke in this window is resolved against: the application's
    /// keys, then this window's, then the focused editor's (VS Code's context hierarchy).
    pub fn context(&self, cx: &App) -> ContextKeys {
        let mut view = ContextKeys::new();
        crate::groups::write_group_context(self, &mut view);
        if let Some(doc) = self.documents.iter().find(|d| d.view.read(cx).is_focused()) {
            doc.view.read(cx).write_context(&mut view);
        }
        ContextKeys::layered(&[&cx.global::<ContextKeysGlobal>().0, &self.context, &view])
    }

    /// Chrome colours for this window's activation state.
    pub fn shell_colors(&self, window: &Window, cx: &App) -> ShellColors {
        ShellColors::resolve(cx.theme(), window.is_window_active())
    }

    /// `workbench.action.showCommands`: Quick Open with the `>` prefix.
    pub fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_quick_open(COMMANDS_PREFIX, window, cx);
    }

    /// Quick Open showing `value`: `>` lists commands; no prefix is the files mode (its
    /// provider comes with the workspace).
    pub fn open_quick_open(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        // Key caps as VS Code's `lookupKeybinding` shows them: in this window's context.
        let ctx = self.context(cx);
        let items: Vec<PaletteItem> = {
            let commands = cx.global::<Commands>();
            let keymap = &cx.global::<KeymapGlobal>().keymap;
            commands
                .0
                .iter()
                .filter(|e| {
                    !HIDDEN_FROM_PALETTE.contains(&e.meta.id.0)
                        && !crate::groups::HIDDEN_GROUP_COMMANDS.contains(&e.meta.id.0)
                })
                .map(|e| PaletteItem {
                    id: e.meta.id.0,
                    label: e.meta.display_title(),
                    category: e.meta.category,
                    keybinding: keymap
                        .primary_binding_for(e.meta.id.0, &ctx)
                        .map(|k| nv_keymap::mac_label(&k)),
                })
                .collect()
        };
        let recent = cx
            .try_global::<CommandHistory>()
            .map(|h| h.0.clone())
            .unwrap_or_default();
        let t = cx.theme();
        let style = PaletteStyle {
            background: color(t, "quickInput.background"),
            foreground: color(t, "quickInput.foreground"),
            border: color(t, "widget.border"),
            focus_background: color(t, "quickInputList.focusBackground"),
            focus_foreground: color(t, "quickInputList.focusForeground"),
            focus_highlight: color(t, "quickInputList.focusHighlightForeground"),
            hover_background: color(t, "list.hoverBackground"),
            hover_foreground: color(t, "list.hoverForeground"),
            highlight: color(t, "list.highlightForeground"),
            group_foreground: color(t, "pickerGroup.foreground"),
            group_border: color(t, "pickerGroup.border"),
            keybinding: KeybindingLabelStyle {
                background: color(t, "keybindingLabel.background"),
                foreground: color(t, "keybindingLabel.foreground"),
                border: color(t, "keybindingLabel.border"),
                bottom_border: color(t, "keybindingLabel.bottomBorder"),
            },
            input: TextInputStyle {
                background: color(t, "input.background"),
                foreground: color(t, "input.foreground"),
                placeholder: color(t, "input.placeholderForeground"),
                selection: color(t, "editor.selectionBackground"),
                cursor: color(t, "editorCursor.foreground"),
            },
        };
        self.quick = None;
        let palette = cx.new(|cx| CommandPalette::new(items, recent, value, style, window, cx));
        self.palette_subscription = Some(cx.subscribe_in(
            &palette,
            window,
            |wb, emitter, ev: &PaletteEvent, window, cx| {
                // A late event from a palette that was already replaced or closed is stale.
                if wb.palette.as_ref() != Some(emitter) {
                    return;
                }
                match ev {
                    PaletteEvent::Accepted(id) => {
                        cx.default_global::<CommandHistory>().push(id);
                        wb.close_palette(window, cx);
                        dispatch_command(id, &nv_command::Args::none(), window, cx);
                    }
                    PaletteEvent::Dismissed => wb.close_palette(window, cx),
                    PaletteEvent::ModeChanged(_) => {}
                }
            },
        ));
        self.palette = Some(palette);
        self.context.set_bool("inQuickOpen", true);
        cx.notify();
    }

    /// Closing quick open returns focus to the active editor, like VS Code.
    pub fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        self.palette_subscription = None;
        self.context.set_bool("inQuickOpen", false);
        match self.active_view() {
            Some(view) => window.focus(&view.focus_handle(cx), cx),
            None => window.focus(&self.focus_handle, cx),
        }
        cx.notify();
    }

    /// `workbench.action.acceptSelectedQuickOpenItem`: the palette emits `Accepted`.
    pub fn accept_palette(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &self.palette {
            p.update(cx, |p, cx| p.accept(cx));
        }
        self.accept_quick(cx);
    }
}

/// Quick-input plumbing commands. VS Code registers them without a command palette entry, so
/// they are dispatchable (by keybinding) but never listed.
pub const HIDDEN_FROM_PALETTE: [&str; 4] = [
    "workbench.action.closeQuickOpen",
    "workbench.action.quickOpenSelectNext",
    "workbench.action.quickOpenSelectPrevious",
    "workbench.action.acceptSelectedQuickOpenItem",
];

impl Workbench {
    /// Scroll the active group's tab strip so its active tab is visible.
    pub(crate) fn reveal_active_tab(&mut self) {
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
