//! The minimap's context menu (VS Code `ContextMenuController._showScrollbarContextMenu`): a
//! right click on the minimap or a scrollbar shows Minimap, Render Characters and the Vertical
//! size, Slider and Side submenus, each checked from the settings, each choice writing one.
//! The rows are in [`crate::context_menus::MENU_ITEMS`] under these ids.
use crate::{
    context_menus::{MenuId, MenuRequest, MenuTarget, Restore, pointer_anchor},
    documents::DocId,
    workbench::Workbench,
};
use gpui::{Context, Point, Window};
use nv_command::Args;
use nv_keymap::ContextKeys;
use serde_json::Value;

/// The menu itself (its rows are the scrollbar menu's top level).
pub const MINIMAP_CONTEXT: MenuId = MenuId("MinimapContext");
/// `Vertical size`: Proportional, Fill, Fit.
pub const MINIMAP_SIZE: MenuId = MenuId("MinimapSize");
/// `Slider`: Mouse Over, Always.
pub const MINIMAP_SLIDER: MenuId = MenuId("MinimapSlider");
/// `Side`: Right, Left.
pub const MINIMAP_SIDE: MenuId = MenuId("MinimapSide");

impl Workbench {
    /// The scrollbar's menu for a right click at `position` on the minimap or a scrollbar of
    /// the editor of document `id`. The cursor did not move; the focus returns to the editor
    /// when the menu goes away.
    pub(crate) fn show_scrollbar_context_menu(
        &mut self,
        id: DocId,
        from: gpui::EntityId,
        position: Point<gpui::Pixels>,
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
        let mut keys = ContextKeys::new();
        for (key, value) in nv_settings::display_toggles::config_keys(self.settings.settings()) {
            match value {
                Value::Bool(b) => keys.set_bool(key, b),
                Value::String(s) => keys.set(key, s),
                _ => {}
            }
        }
        self.show_context_menu(
            MenuRequest {
                menu: MINIMAP_CONTEXT,
                keys,
                args: Args::none(),
                anchor: pointer_anchor(position),
                restore: Restore::ActiveEditor,
                label_arg: None,
                target: MenuTarget::Doc(id),
            },
            window,
            cx,
        );
    }
}
