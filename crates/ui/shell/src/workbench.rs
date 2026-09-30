use crate::documents::Document;
use crate::{
    globals::{Commands, ContextKeysGlobal, KeymapGlobal, ThemeExt, dispatch_command},
    layout::ShellColors,
    theme_ext::color,
};
use gpui::{
    AnyWindowHandle, App, Context, Entity, FocusHandle, Focusable, Global, Subscription,
    WeakEntity, Window, prelude::*,
};
use nv_keymap::ContextKeys;
use nv_palette::{CommandPalette, PaletteEvent, PaletteItem, PaletteStyle};
use nv_syntax::LanguageRegistry;
use nv_widgets::TextInputStyle;

/// The workbench (and its window) that commands act on. Set when a workbench is created and
/// re-pointed at the window that received each keystroke, so it follows the user's focus.
pub struct ActiveWorkbench {
    pub window: AnyWindowHandle,
    pub workbench: WeakEntity<Workbench>,
}
impl Global for ActiveWorkbench {}

pub struct Workbench {
    pub focus_handle: FocusHandle,
    pub sidebar_visible: bool,
    pub panel_visible: bool,
    /// The secondary side bar (VS Code 1.139 opens it by default, holding the chat view).
    pub aux_visible: bool,
    pub palette: Option<Entity<CommandPalette>>,
    palette_subscription: Option<Subscription>,
    /// Tabs of the single editor group, in tab order.
    pub documents: Vec<Document>,
    pub active: Option<usize>,
    /// Document ids, least recently active first (VS Code's MRU editor order).
    pub mru: Vec<crate::documents::DocId>,
    pub(crate) next_doc_id: crate::documents::DocId,
    pub languages: LanguageRegistry,
    /// Last window title set, e.g. `main.rs`.
    pub title: String,
    /// Last macOS edited dot set on the window's close button (any dirty document).
    pub edited: bool,
    /// The dirty prompt allowed this window to close.
    pub(crate) close_confirmed: bool,
    /// Last open/save error, shown in the status bar until the next success.
    pub message: Option<String>,
    /// This window's context keys (`inQuickOpen`), between the application's keys and the
    /// focused editor's; see [`Workbench::context`].
    pub context: ContextKeys,
}

impl Workbench {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.set_global(ActiveWorkbench {
            window: window.window_handle(),
            workbench: cx.entity().downgrade(),
        });
        // VS Code leaves chord mode when the window loses focus.
        // The shell's colours follow window activation; VS Code also leaves chord mode.
        cx.observe_window_activation(window, |_, window, cx| {
            if !window.is_window_active() {
                crate::keys::clear_pending_chord(cx);
            }
            cx.notify();
        })
        .detach();
        let this = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            this.update(cx, |wb, cx| wb.should_close(window, cx))
                .unwrap_or(true)
        });
        Self {
            focus_handle: cx.focus_handle(),
            sidebar_visible: true,
            panel_visible: false,
            aux_visible: true,
            palette: None,
            palette_subscription: None,
            documents: Vec::new(),
            active: None,
            mru: Vec::new(),
            next_doc_id: 1,
            languages: LanguageRegistry::builtin(),
            title: "notvscode".to_string(),
            edited: false,
            close_confirmed: false,
            message: cx
                .try_global::<crate::user::UserKeybindingsMessage>()
                .and_then(|m| m.0.clone()),
            context: ContextKeys::new(),
        }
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
        if let Some(doc) = self.documents.iter().find(|d| d.view.read(cx).is_focused()) {
            doc.view.read(cx).write_context(&mut view);
        }
        ContextKeys::layered(&[&cx.global::<ContextKeysGlobal>().0, &self.context, &view])
    }

    /// Chrome colours for this window's activation state.
    pub fn shell_colors(&self, window: &Window, cx: &App) -> ShellColors {
        ShellColors::resolve(cx.theme(), window.is_window_active())
    }

    pub fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items: Vec<PaletteItem> = {
            let commands = cx.global::<Commands>();
            let keymap = &cx.global::<KeymapGlobal>().keymap;
            commands
                .0
                .iter()
                .filter(|e| !HIDDEN_FROM_PALETTE.contains(&e.meta.id.0))
                .map(|e| PaletteItem {
                    id: e.meta.id.0,
                    label: e.meta.display_title(),
                    keybinding: keymap
                        .bindings_for(e.meta.id.0)
                        .first()
                        .map(|k| nv_keymap::mac_label(k)),
                })
                .collect()
        };
        let t = cx.theme();
        let style = PaletteStyle {
            background: color(t, "quickInput.background"),
            border: color(t, "widget.border"),
            foreground: color(t, "quickInput.foreground"),
            selected_background: color(t, "quickInputList.focusBackground"),
            hover_background: color(t, "list.hoverBackground"),
            keybinding_foreground: color(t, "descriptionForeground"),
            input: TextInputStyle {
                background: color(t, "input.background"),
                foreground: color(t, "input.foreground"),
                placeholder: color(t, "input.placeholderForeground"),
                selection: color(t, "editor.selectionBackground"),
                cursor: color(t, "editorCursor.foreground"),
            },
        };
        let palette = cx.new(|cx| CommandPalette::new(items, style, window, cx));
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
                        wb.close_palette(window, cx);
                        dispatch_command(id, &nv_command::Args::none(), window, cx);
                    }
                    PaletteEvent::Dismissed => wb.close_palette(window, cx),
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

impl Focusable for Workbench {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
