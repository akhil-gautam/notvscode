use crate::documents::Document;
use crate::{
    globals::{Commands, ContextKeysGlobal, KeymapGlobal, ThemeExt, dispatch_command},
    theme_ext::color,
};
use gpui::{
    AnyWindowHandle, App, Context, Entity, FocusHandle, Focusable, Global, KeyDownEvent,
    MouseButton, Render, WeakEntity, Window, div, prelude::*, px,
};
use nv_keymap::ContextKeys;
use nv_palette::{CommandPalette, PaletteItem, PaletteStyle};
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
    pub palette: Option<Entity<CommandPalette>>,
    /// Tabs of the single editor group, in tab order.
    pub documents: Vec<Document>,
    pub active: Option<usize>,
    pub languages: LanguageRegistry,
    /// Last window title set, e.g. `● main.rs — notvscode`.
    pub title: String,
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
        cx.observe_window_activation(window, |_, window, cx| {
            if !window.is_window_active() && crate::keys::clear_pending_chord(cx) {
                window.refresh();
            }
        })
        .detach();
        Self {
            focus_handle: cx.focus_handle(),
            sidebar_visible: true,
            panel_visible: false,
            palette: None,
            documents: Vec::new(),
            active: None,
            languages: LanguageRegistry::builtin(),
            title: "notvscode".to_string(),
            message: None,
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

    pub fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items: Vec<PaletteItem> = {
            let commands = cx.global::<Commands>();
            let keymap = &cx.global::<KeymapGlobal>().keymap;
            commands
                .0
                .iter()
                .map(|e| PaletteItem {
                    id: e.meta.id.0,
                    label: e.meta.display_title(),
                    keybinding: keymap.bindings_for(e.meta.id.0).into_iter().next(),
                })
                .collect()
        };
        let t = cx.theme();
        let style = PaletteStyle {
            background: color(t, "quickInput.background"),
            border: color(t, "widget.border"),
            foreground: color(t, "quickInput.foreground"),
            selected_background: color(t, "quickInputList.focusBackground"),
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
        self.palette = Some(palette);
        self.context.set_bool("inQuickOpen", true);
        cx.notify();
    }

    /// Closing quick open returns focus to the active editor, like VS Code.
    pub fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        self.context.set_bool("inQuickOpen", false);
        match self.active_view() {
            Some(view) => window.focus(&view.focus_handle(cx), cx),
            None => window.focus(&self.focus_handle, cx),
        }
        cx.notify();
    }

    pub fn accept_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self
            .palette
            .as_ref()
            .and_then(|p| p.read(cx).selected_item().map(|i| i.id))
        else {
            return;
        };
        self.close_palette(window, cx);
        dispatch_command(id, &nv_command::Args::none(), window, cx);
    }

    /// Enter/Up/Down are not in the default keymap for quick open (VS Code handles them inside
    /// the quick-input widget), and `TextInput` lets them bubble, so the open palette takes them here.
    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(palette) = self.palette.clone() else {
            return;
        };
        let m = ev.keystroke.modifiers;
        if m.control || m.alt || m.platform || m.function || m.shift {
            return;
        }
        match ev.keystroke.key.as_str() {
            "enter" => self.accept_palette(window, cx),
            "down" => palette.update(cx, |p, cx| p.select_next(cx)),
            "up" => palette.update(cx, |p, cx| p.select_previous(cx)),
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Workbench {
    /// One tab per document: VS Code tab colours, a ● on dirty tabs, click to activate.
    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let tabs: Vec<_> = self
            .documents
            .iter()
            .enumerate()
            .map(|(ix, doc)| {
                let active = self.active == Some(ix);
                let (bg, fg) = if active {
                    ("tab.activeBackground", "tab.activeForeground")
                } else {
                    ("tab.inactiveBackground", "tab.inactiveForeground")
                };
                div()
                    .id(("tab", ix))
                    .relative()
                    .h_full()
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .bg(color(t, bg))
                    .text_color(color(t, fg))
                    .border_r_1()
                    .border_color(color(t, "tab.border"))
                    .when(active, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .right_0()
                                .h(px(1.))
                                .bg(color(t, "tab.activeBorderTop")),
                        )
                    })
                    .child(doc.file_name())
                    .child(if doc.is_dirty(cx) { "●" } else { " " })
                    .on_click(cx.listener(move |wb, _, window, cx| wb.activate(ix, window, cx)))
            })
            .collect();
        div()
            .id("tabs")
            .h(px(35.))
            .w_full()
            .flex()
            .flex_row()
            .bg(color(t, "editorGroupHeader.tabsBackground"))
            .text_size(px(13.))
            .children(tabs)
    }
}

impl Focusable for Workbench {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Workbench {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = self.render_tabs(cx).into_any_element();
        let t = cx.theme();
        let status = crate::keys::pending_chord_status(&cx.global::<KeymapGlobal>().pending)
            .or_else(|| self.message.clone())
            .unwrap_or_default();
        let status_items = self.status_items(cx);

        let title_bar = div()
            .id("title-bar")
            .h(px(28.))
            .w_full()
            .bg(color(t, "titleBar.activeBackground"))
            .border_b_1()
            .border_color(color(t, "titleBar.border"))
            .flex()
            .items_center()
            .justify_center()
            .text_color(color(t, "titleBar.activeForeground"))
            .text_size(px(12.))
            .child(self.title.clone())
            .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move());

        let activity_bar = div()
            .w(px(48.))
            .h_full()
            .bg(color(t, "activityBar.background"))
            .border_r_1()
            .border_color(color(t, "activityBar.border"));

        let sidebar = div()
            .w(px(300.))
            .h_full()
            .bg(color(t, "sideBar.background"))
            .border_r_1()
            .border_color(color(t, "sideBar.border"))
            .text_color(color(t, "sideBarTitle.foreground"))
            .text_size(px(11.))
            .p_2()
            .child("EXPLORER");

        let editor_area = match self.active_view() {
            Some(view) => div()
                .flex_1()
                .flex()
                .flex_col()
                .bg(color(t, "editor.background"))
                .child(tabs)
                .child(div().flex_1().child(view)),
            None => div()
                .flex_1()
                .bg(color(t, "editor.background"))
                .flex()
                .items_center()
                .justify_center()
                .text_color(color(t, "editorGhostText.foreground"))
                .child("Cmd+Shift+P for commands"),
        };

        let panel = div()
            .h(px(200.))
            .w_full()
            .bg(color(t, "panel.background"))
            .border_t_1()
            .border_color(color(t, "panel.border"))
            .text_color(color(t, "panelTitle.inactiveForeground"))
            .text_size(px(11.))
            .p_2()
            .child("TERMINAL");

        let status_bar = div()
            .h(px(22.))
            .w_full()
            .bg(color(t, "statusBar.background"))
            .border_t_1()
            .border_color(color(t, "statusBar.border"))
            .text_color(color(t, "statusBar.foreground"))
            .text_size(px(12.))
            .flex()
            .items_center()
            .justify_between()
            .px_2()
            .child(status)
            .child(
                div()
                    .flex()
                    .gap_4()
                    .children(status_items.into_iter().map(|item| div().child(item))),
            );

        div()
            .id("workbench")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .size_full()
            .flex()
            .flex_col()
            .font_family(".SystemUIFont")
            .text_size(px(13.))
            .child(title_bar)
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_row()
                    .child(activity_bar)
                    .when(self.sidebar_visible, |d| d.child(sidebar))
                    .child(
                        div()
                            .flex_1()
                            .relative()
                            .flex()
                            .flex_col()
                            .child(editor_area)
                            .when(self.panel_visible, |d| d.child(panel))
                            .children(self.palette.clone().map(|p| {
                                div()
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .right_0()
                                    .flex()
                                    .justify_center()
                                    .pt_2()
                                    .child(p)
                            })),
                    ),
            )
            .child(status_bar)
    }
}
