//! Events and commands of the display features (sticky scroll, and later the overview ruler
//! and the render toggles) that need the app's settings, not just the view.
use crate::{
    context_menus::{MenuRequest, MenuTarget, Restore, STICKY_SCROLL_CONTEXT, pointer_anchor},
    documents::DocId,
    workbench::Workbench,
};
use gpui::{Context, EntityId, Focusable, Window};
use nv_editor_view::EditorEvent;

impl Workbench {
    /// A display event of a view. True when it is used up.
    pub(crate) fn on_display_event(
        &mut self,
        id: DocId,
        from: EntityId,
        ev: &EditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match ev {
            EditorEvent::StickyScrollToggleRequested => {
                self.toggle_sticky_scroll(Some(from), window, cx);
                true
            }
            EditorEvent::LargeFileNotice => {
                self.warn_large_file(id, cx);
                true
            }
            EditorEvent::ReplaceAllTooLarge => {
                self.notify_warning(crate::large_file::REPLACE_ALL_TOO_LARGE, cx);
                true
            }
            EditorEvent::ScrollbarContextMenu(position) => {
                self.show_scrollbar_context_menu(id, from, *position, window, cx);
                true
            }
            EditorEvent::StickyScrollContextMenu(position) => {
                self.show_sticky_scroll_context_menu(id, from, *position, window, cx);
                true
            }
            _ => false,
        }
    }

    /// `StickyScrollController._onContextMenu`: the widget's two toggles at the pointer. The
    /// cursor did not move; the focus returns to the editor when the menu goes away.
    fn show_sticky_scroll_context_menu(
        &mut self,
        id: DocId,
        from: EntityId,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(group) = self
            .doc(id)
            .and_then(|d| d.group_of_view(from))
            .and_then(|g| self.groups.index_of_group(g))
        {
            self.groups.focus_group(group);
        }
        let mut keys = nv_keymap::ContextKeys::new();
        for (key, value) in nv_settings::display_toggles::config_keys(self.settings.settings()) {
            if let serde_json::Value::Bool(b) = value {
                keys.set_bool(key, b);
            }
        }
        self.show_context_menu(
            MenuRequest {
                menu: STICKY_SCROLL_CONTEXT,
                keys,
                args: nv_command::Args::none(),
                anchor: pointer_anchor(position),
                restore: Restore::ActiveEditor,
                label_arg: None,
                target: MenuTarget::Doc(id),
            },
            window,
            cx,
        );
    }

    /// `editor.action.toggleStickyScroll`: write the opposite of `editor.stickyScroll.enabled`
    /// to the user settings, then keep the focus in the editor (the widget may have had it).
    pub(crate) fn toggle_sticky_scroll(
        &mut self,
        from: Option<EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let on = self
            .settings
            .value("editor.stickyScroll.enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        if self
            .write_setting_where_defined(
                "editor.stickyScroll.enabled",
                serde_json::Value::Bool(!on),
                window,
                cx,
            )
            .is_err()
        {
            return;
        }
        let view = from
            .and_then(|id| {
                self.documents
                    .iter()
                    .flat_map(|d| d.views())
                    .map(|(_, v)| v.clone())
                    .find(|v| v.entity_id() == id)
            })
            .or_else(|| self.focused_view(window, cx));
        if let Some(view) = view {
            let handle = view.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
    }
}
