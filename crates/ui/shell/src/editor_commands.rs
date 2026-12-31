//! Editor commands in the app registry. Each handler forwards to the focused editor of the
//! active workbench's active tab (a diff's focused pane); the keymap interceptor only claims
//! their keys while an editor has text focus, so the palette's text field keeps its own
//! cmd+a/c/v/x.
use crate::{globals::AppHandler, workbench::Workbench};
use nv_command::{Args, CommandId, CommandMeta, Registry};
use std::rc::Rc;

pub const CLIPBOARD_COMMANDS: [(&str, &str); 3] = [
    ("editor.action.clipboardCopyAction", "Copy"),
    ("editor.action.clipboardCutAction", "Cut"),
    ("editor.action.clipboardPasteAction", "Paste"),
];

/// Find commands also claim their keys from the find widget's inputs (`editorFocus`).
pub fn is_find_command(id: &str) -> bool {
    nv_editor::find::FIND_COMMANDS.contains(&id)
}

/// Commands that act on the focused editor (the interceptor's `editorTextFocus` gate).
pub fn is_editor_command(id: &str) -> bool {
    nv_editor::find_command(id).is_some()
        || nv_editor_view::STICKY_COMMANDS
            .iter()
            .any(|(c, _)| *c == id)
        || CLIPBOARD_COMMANDS.iter().any(|(c, _)| *c == id)
}

/// The titles of the View menu's setting toggles, by id (the bundle's English).
const SETTING_TOGGLE_TITLES: [(&str, &str); 16] = [
    (
        "editor.action.renderWhitespace.none",
        "Set Render Whitespace to None",
    ),
    (
        "editor.action.renderWhitespace.boundary",
        "Set Render Whitespace to Boundary",
    ),
    (
        "editor.action.renderWhitespace.selection",
        "Set Render Whitespace to Selection",
    ),
    (
        "editor.action.renderWhitespace.trailing",
        "Set Render Whitespace to Trailing",
    ),
    (
        "editor.action.renderWhitespace.all",
        "Set Render Whitespace to All",
    ),
    (
        "editor.action.toggleRenderWhitespace",
        "Toggle Render Whitespace",
    ),
    (
        "editor.action.toggleRenderControlCharacter",
        "Toggle Control Characters",
    ),
    ("editor.action.toggleMinimap", "Toggle Minimap"),
    // The scrollbar menu's own commands (not VS Code's: they are not in the palette).
    ("nv.minimap.toggleRenderCharacters", "Render Characters"),
    ("nv.minimap.size.proportional", "Proportional"),
    ("nv.minimap.size.fill", "Fill"),
    ("nv.minimap.size.fit", "Fit"),
    ("nv.minimap.slider.mouseover", "Mouse Over"),
    ("nv.minimap.slider.always", "Always"),
    ("nv.minimap.side.right", "Right"),
    ("nv.minimap.side.left", "Left"),
];

/// The commands that write one user setting from the one in effect (`display_toggles`): they
/// act on the app, not on a focused editor, so they work from any focus.
fn register_setting_toggles(reg: &mut Registry<AppHandler>) {
    for id in nv_settings::display_toggles::IDS
        .into_iter()
        .chain(nv_settings::display_toggles::MINIMAP_IDS)
    {
        let title = SETTING_TOGGLE_TITLES
            .iter()
            .find(|(i, _)| *i == id)
            .map_or(id, |(_, t)| *t);
        reg.register(
            CommandMeta {
                id: CommandId(id),
                title,
                category: (!id.starts_with("nv.")).then_some("View"),
            },
            Rc::new(move |_, _window, cx| {
                Workbench::update_active(cx, move |wb, window, cx| {
                    let Some((key, value)) =
                        nv_settings::display_toggles::change(id, wb.settings.settings())
                    else {
                        return;
                    };
                    wb.write_setting_where_defined(key, value, window, cx).ok();
                })
            }),
        )
        .expect("setting toggle ids are unique");
    }
}

/// `editor.action.fontZoomIn/Out/Reset`: palette-only (no keybinding), step the window's
/// editor zoom, so they act on the app and work from any focus.
fn register_zoom_commands(reg: &mut Registry<AppHandler>) {
    use nv_editor_view::zoom::EditorZoom;
    type Step = fn(f64) -> f64;
    let commands: [(&'static str, &'static str, Step); 3] = [
        (
            "editor.action.fontZoomIn",
            "Increase Editor Font Size",
            |l| l + 1.0,
        ),
        (
            "editor.action.fontZoomOut",
            "Decrease Editor Font Size",
            |l| l - 1.0,
        ),
        (
            "editor.action.fontZoomReset",
            "Reset Editor Font Size",
            |_| 0.0,
        ),
    ];
    for (id, title, step) in commands {
        reg.register(
            CommandMeta {
                id: CommandId(id),
                title,
                category: None,
            },
            Rc::new(move |_, _window, cx| {
                // No editor may have been opened yet, so the global may not exist.
                let mut zoom = *cx.default_global::<EditorZoom>();
                if zoom.set(step(zoom.level())) {
                    cx.set_global(zoom);
                }
            }),
        )
        .expect("zoom command ids are unique");
    }
}

/// `workbench.action.zoomIn/Out/Reset` (bundle `NWt.setZoomLevel`): by default
/// (`window.zoomPerWindow` not false) the rounded step applies to this window only and is never
/// written to the settings, and reset goes back to the configured `window.zoomLevel`. With
/// `window.zoomPerWindow` false the level is written to `window.zoomLevel` (reset writes 0) and
/// applies to every window. A level outside -8..8 is ignored. The editor text follows the zoom;
/// the chrome's pixel sizes do not (gpui has no window-wide scale).
fn register_window_zoom_commands(reg: &mut Registry<AppHandler>) {
    use gpui::BorrowAppContext as _;
    use nv_editor_view::zoom::WindowZoom;
    /// `Some(n)`: step by `n` from the window's level; `None`: reset.
    type Step = Option<f64>;
    let commands: [(&'static str, &'static str, Step); 3] = [
        ("workbench.action.zoomIn", "Zoom In", Some(1.0)),
        ("workbench.action.zoomOut", "Zoom Out", Some(-1.0)),
        ("workbench.action.zoomReset", "Reset Zoom", None),
    ];
    for (id, title, step) in commands {
        reg.register(
            CommandMeta {
                id: CommandId(id),
                title,
                category: Some("View"),
            },
            Rc::new(move |_, window, cx| {
                let window_id = window.window_handle().window_id();
                let (per_window, configured) = {
                    let z = cx.default_global::<WindowZoom>();
                    (z.per_window(), z.configured())
                };
                let level = cx.default_global::<WindowZoom>().level(window_id);
                let to = match step {
                    Some(by) => (level + by).round(),
                    None if per_window => configured,
                    None => 0.0,
                };
                if !(-8.0..=8.0).contains(&to) {
                    return;
                }
                if per_window {
                    cx.update_global::<WindowZoom, _>(|z, _| z.set(window_id, to));
                } else {
                    // Written to the settings, which every window re-applies; without a
                    // settings file the windows are set here. After this event: the command
                    // may run inside the workbench's own update.
                    if let Ok(value) = serde_json::from_str::<serde_json::Value>(&to.to_string()) {
                        window.defer(cx, move |window, cx| {
                            if let Some(Some(wb)) = window.root::<Workbench>() {
                                wb.update(cx, |wb, cx| {
                                    wb.write_user_setting("window.zoomLevel", value, window, cx)
                                        .ok();
                                });
                            }
                        });
                    }
                    cx.update_global::<WindowZoom, _>(|z, _| {
                        z.set(window_id, to);
                        z.set_all(to)
                    });
                }
            }),
        )
        .expect("window zoom command ids are unique");
    }
}

pub fn register_editor_commands(reg: &mut Registry<AppHandler>) {
    register_setting_toggles(reg);
    register_window_zoom_commands(reg);
    register_zoom_commands(reg);
    crate::large_file::register_large_file_commands(reg);
    for cmd in nv_editor::COMMANDS
        .iter()
        .chain(nv_editor::DISPLAY_COMMANDS)
    {
        let id = cmd.meta.id.0;
        reg.register(
            cmd.meta,
            Rc::new(move |args: &Args, _window, cx| {
                let args = args.clone();
                Workbench::update_active(cx, move |wb, window, cx| {
                    // Find looks in the source, so a Markdown preview gives way to it.
                    if matches!(
                        id,
                        "actions.find"
                            | "actions.findWithSelection"
                            | "editor.action.startFindReplaceAction"
                    ) && wb.active_markdown_preview().is_some()
                    {
                        wb.show_markdown_preview(Some(false), window, cx);
                    }
                    if let Some(view) = wb.focused_view(window, cx) {
                        view.update(cx, |v, cx| {
                            v.run_command(id, &args, cx);
                            v.sync_find_widget(window, cx);
                        });
                        if id == "editor.action.toggleWordWrap" {
                            wb.share_word_wrap(&view, cx);
                        }
                    }
                })
            }),
        )
        .expect("editor command ids are unique");
    }
    for (id, title) in nv_editor_view::STICKY_COMMANDS {
        reg.register(
            CommandMeta {
                id: CommandId(id),
                title,
                category: None,
            },
            Rc::new(move |args: &Args, _window, cx| {
                let args = args.clone();
                Workbench::update_active(cx, move |wb, window, cx| {
                    if let Some(view) = wb.focused_view(window, cx) {
                        view.update(cx, |v, cx| {
                            v.run_command(id, &args, cx);
                        });
                    }
                })
            }),
        )
        .expect("sticky scroll command ids are unique");
    }
    reg.register(
        CommandMeta {
            id: CommandId("editor.action.toggleStickyScroll"),
            title: "Toggle Editor Sticky Scroll",
            category: Some("View"),
        },
        Rc::new(|_, _window, cx| {
            Workbench::update_active(cx, |wb, window, cx| {
                wb.toggle_sticky_scroll(None, window, cx);
            })
        }),
    )
    .expect("the sticky scroll toggle is unique");
    for (id, title) in CLIPBOARD_COMMANDS {
        reg.register(
            CommandMeta {
                id: CommandId(id),
                title,
                category: None,
            },
            Rc::new(move |_, _window, cx| {
                Workbench::update_active(cx, move |wb, window, cx| {
                    if let Some(view) = wb.focused_view(window, cx) {
                        view.update(cx, |v, cx| match id {
                            "editor.action.clipboardCopyAction" => v.copy(cx),
                            "editor.action.clipboardCutAction" => v.cut(cx),
                            _ => v.paste(cx),
                        });
                    }
                })
            }),
        )
        .expect("clipboard command ids are unique");
    }
}
