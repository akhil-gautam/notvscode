use crate::{
    globals::{KeymapGlobal, ThemeExt},
    theme_ext::color,
};
use gpui::{
    App, Context, FocusHandle, Focusable, Global, MouseButton, Render, WeakEntity, Window, div,
    prelude::*, px,
};

/// Weak handle to the workbench of the most recently opened window; commands act on it.
pub struct ActiveWorkbench(pub WeakEntity<Workbench>);
impl Global for ActiveWorkbench {}

pub struct Workbench {
    pub focus_handle: FocusHandle,
    pub sidebar_visible: bool,
    pub panel_visible: bool,
}

impl Workbench {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.set_global(ActiveWorkbench(cx.entity().downgrade()));
        Self {
            focus_handle: cx.focus_handle(),
            sidebar_visible: true,
            panel_visible: false,
        }
    }

    /// Run `f` against the active workbench. Command handlers run inside a window update
    /// (the keystroke interceptor), and gpui has that window checked out, so a nested
    /// `window.update` fails. In that case `f` is deferred until the current update ends.
    pub fn update_active(
        cx: &mut App,
        f: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
    ) {
        let mut f = Some(f);
        Self::try_update_active(cx, &mut f);
        if let Some(f) = f {
            cx.defer(move |cx| {
                let mut f = Some(f);
                Self::try_update_active(cx, &mut f);
            });
        }
    }

    /// Takes `f` out of the option only if a window update actually ran it.
    fn try_update_active(
        cx: &mut App,
        f: &mut Option<impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>)>,
    ) {
        let Some(weak) = cx.try_global::<ActiveWorkbench>().map(|w| w.0.clone()) else {
            return;
        };
        let Some(entity) = weak.upgrade() else { return };
        for window in cx.windows() {
            let entity = entity.clone();
            let done = window
                .update(cx, |_, window, cx| {
                    entity.update(cx, |wb, cx| {
                        if let Some(f) = f.take() {
                            f(wb, window, cx)
                        }
                    });
                })
                .is_ok();
            if done {
                return;
            }
        }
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
