use crate::{globals::AppHandler, workbench::Workbench};
use gpui::App;
use nv_command::{CommandId, CommandMeta, Registry};
use std::rc::Rc;

fn meta(id: &'static str, title: &'static str, category: &'static str) -> CommandMeta {
    CommandMeta {
        id: CommandId(id),
        title,
        category: Some(category),
    }
}

pub fn register_workbench_commands(reg: &mut Registry<AppHandler>) {
    reg.register(
        meta(
            "workbench.action.toggleSidebarVisibility",
            "Toggle Primary Side Bar Visibility",
            "View",
        ),
        Rc::new(|_, _window, cx| {
            Workbench::update_active(cx, |wb, _, cx| {
                wb.sidebar_visible = !wb.sidebar_visible;
                cx.notify();
            })
        }),
    )
    .expect("unique");
    reg.register(
        meta(
            "workbench.action.togglePanel",
            "Toggle Panel Visibility",
            "View",
        ),
        Rc::new(|_, _window, cx| {
            Workbench::update_active(cx, |wb, _, cx| {
                wb.panel_visible = !wb.panel_visible;
                cx.notify();
            })
        }),
    )
    .expect("unique");
    reg.register(
        meta("workbench.action.quit", "Quit", "Application"),
        Rc::new(|_, _window, cx: &mut App| cx.quit()),
    )
    .expect("unique");
}
