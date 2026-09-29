use crate::{
    globals::{KeymapGlobal, ThemeExt},
    theme_ext::color,
};
use gpui::{
    AnyWindowHandle, App, Context, FocusHandle, Focusable, Global, MouseButton, Render, WeakEntity,
    Window, div, prelude::*, px,
};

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
}

impl Workbench {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.set_global(ActiveWorkbench {
            window: window.window_handle(),
            workbench: cx.entity().downgrade(),
        });
        Self {
            focus_handle: cx.focus_handle(),
            sidebar_visible: true,
            panel_visible: false,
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

impl Focusable for Workbench {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Workbench {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let pending = cx
            .global::<KeymapGlobal>()
            .pending
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(" ");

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
            .child("notvscode")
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

        let editor_area = div()
            .flex_1()
            .bg(color(t, "editor.background"))
            .flex()
            .items_center()
            .justify_center()
            .text_color(color(t, "editorGhostText.foreground"))
            .child("Cmd+Shift+P for commands");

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
            .px_2()
            .child(if pending.is_empty() {
                "Ready".to_string()
            } else {
                format!("({pending}) was pressed. Waiting for second key of chord...")
            });

        div()
            .id("workbench")
            .track_focus(&self.focus_handle)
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
                            .flex()
                            .flex_col()
                            .child(editor_area)
                            .when(self.panel_visible, |d| d.child(panel)),
                    ),
            )
            .child(status_bar)
    }
}
