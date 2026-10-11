//! Events and commands of the display features (sticky scroll, and later the overview ruler
//! and the render toggles) that need the app's settings, not just the view.
use crate::{documents::DocId, workbench::Workbench};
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
            EditorEvent::ScrollbarContextMenu(position) => {
                self.show_scrollbar_context_menu(id, from, *position, window, cx);
                true
            }
            _ => false,
        }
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
        if let Err(err) = self.write_setting_where_defined(
            "editor.stickyScroll.enabled",
            serde_json::Value::Bool(!on),
            window,
            cx,
        ) {
            self.show_error(err);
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
            .or_else(|| self.focused_view(cx));
        if let Some(view) = view {
            let handle = view.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
    }
}
