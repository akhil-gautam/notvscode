use crate::{globals::AppHandler, workbench::Workbench};
use gpui::App;
use nv_command::{Args, CommandId, CommandMeta, Registry};
use std::rc::Rc;

/// A workbench method a command runs.
pub(crate) type WorkbenchFn = fn(&mut Workbench, &mut gpui::Window, &mut gpui::Context<Workbench>);

/// Whether a command with this id is registered (what an entry's click needs).
pub fn is_registered(cx: &App, id: &str) -> bool {
    cx.global::<crate::globals::Commands>().0.contains(id)
}

pub(crate) fn meta(id: &'static str, title: &'static str, category: &'static str) -> CommandMeta {
    CommandMeta {
        id: CommandId(id),
        title,
        category: Some(category),
    }
}

/// Every command's id.
pub(crate) fn ids(cx: &gpui::App) -> Vec<&'static str> {
    let all = cx.try_global::<crate::globals::Commands>();
    all.map_or_else(Vec::new, |c| c.0.iter().map(|e| e.meta.id.0).collect())
}

pub(crate) fn exists(id: &str, cx: &gpui::App) -> bool {
    let all = cx.try_global::<crate::globals::Commands>();
    all.is_some_and(|c| c.0.contains(id))
}

/// Register `id` as a command that runs `f` on the active workbench.
pub(crate) fn register_on_workbench(
    reg: &mut Registry<AppHandler>,
    id: &'static str,
    title: &'static str,
    category: Option<&'static str>,
    f: impl Fn(&mut Workbench, &mut gpui::Window, &mut gpui::Context<Workbench>) + Copy + 'static,
) {
    reg.register(
        CommandMeta {
            id: CommandId(id),
            title,
            category,
        },
        Rc::new(move |_, _window, cx| Workbench::update_active(cx, f)),
    )
    .expect("unique");
}

pub fn register_workbench_commands(reg: &mut Registry<AppHandler>) {
    register_file_commands(reg);
    crate::groups::register_group_commands(reg);
    crate::lists::register_list_commands(reg);
    crate::open_editors::register_open_editors_commands(reg);
    crate::explorer::register_explorer_commands(reg);
    crate::explorer_ops::register_file_op_commands(reg);
    crate::explorer_clipboard::register_clipboard_commands(reg);
    crate::path_commands::register_path_commands(reg);
    crate::search_view::register_search_commands(reg);
    crate::panel::register_panel_commands(reg);
    crate::aux_maximize::register(reg);
    crate::output_view::register_output_commands(reg);
    crate::problems_filter::register_problems_commands(reg);
    crate::terminal_find::register_terminal_find_commands(reg);
    crate::terminal_actions::register_terminal_action_commands(reg);
    crate::terminal_panel::register_terminal_commands(reg);
    crate::scm::register_scm_commands(reg);
    crate::diff_editor::register_diff_commands(reg);
    crate::compare::register_compare_commands(reg);
    crate::welcome::register_welcome_commands(reg);
    crate::lsp::register_lsp_commands(reg);
    crate::settings_commands::register_settings_commands(reg);
    crate::pickers::register_picker_commands(reg);
    crate::keybindings_commands::register_keybindings_commands(reg);
    crate::theme_picker::register_theme_commands(reg);
    crate::theme_gallery::register_gallery_commands(reg);
    crate::markdown_preview::register_markdown_commands(reg);
    crate::marker_widget::register_marker_commands(reg);
    crate::definition::register_definition_commands(reg);
    crate::peek::register_peek_commands(reg);
    crate::references_view::register_references_commands(reg);
    crate::format::register_format_commands(reg);
    crate::suggest::register_suggest_commands(reg);
    crate::snippets::register_snippet_commands(reg);
    crate::hover::register_hover_commands(reg);
    crate::code_lens::register_code_lens_commands(reg);
    crate::smart_select::register_smart_select_commands(reg);
    crate::parameter_hints::register_parameter_hints_commands(reg);
    crate::rename::register_rename_commands(reg);
    crate::code_actions::register_code_action_commands(reg);
    crate::word_highlights::register_word_highlight_commands(reg);
    crate::trust::register_trust_commands(reg);
    crate::sashes::register_sash_commands(reg);
    crate::activity_bar::register_activity_commands(reg);
    crate::extensions_view::register_extension_commands(reg);
    crate::navigation::register_navigation_commands(reg);
    crate::reopen::register_reopen_commands(reg);
    crate::editor_picker::register_editor_picker_commands(reg);
    crate::statusbar::register_status_commands(reg);
    crate::notifications::register_notification_commands(reg);
    crate::centered_layout::register(reg);
    crate::focus_parts::register(reg);
    crate::zen::register(reg);
    crate::tab_modes::register(reg);
    crate::part_position::register(reg);
    crate::overflow_menus::register(reg);
    crate::outline_view::register_outline_commands(reg);
    register_on_workbench(
        reg,
        "breadcrumbs.toggle",
        "Toggle Breadcrumbs",
        Some("View"),
        |wb, window, cx| wb.toggle_breadcrumbs(window, cx),
    );
    register_on_workbench(
        reg,
        "breadcrumbs.toggleToOn",
        "breadcrumbs.toggleToOn",
        None,
        |wb, window, cx| wb.toggle_breadcrumbs_to_on(window, cx),
    );
    crate::focus_views::register_focus_view_commands(reg);
    crate::timeline_view::register_timeline_commands(reg);
    crate::git_tab::register_git_tab_commands(reg);
    crate::git_annotate::register_annotate_commands(reg);
    crate::git_steps::register_step_commands(reg);
    crate::git_ai::register_ai_commands(reg);
    crate::git_photos::register_photo_commands(reg);
    reg.register(
        meta(
            "workbench.action.toggleSidebarVisibility",
            "Toggle Primary Side Bar Visibility",
            "View",
        ),
        Rc::new(|_, _window, cx| {
            Workbench::update_active(cx, |wb, window, cx| {
                if wb.sidebar_visible {
                    wb.hide_sidebar(window, cx);
                } else {
                    wb.sidebar_visible = true;
                    wb.note_session_dirty(cx);
                    cx.notify();
                }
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
            Workbench::update_active(cx, |wb, window, cx| wb.toggle_panel(window, cx))
        }),
    )
    .expect("unique");
    reg.register(
        meta(
            "workbench.action.toggleAuxiliaryBar",
            "Toggle Secondary Side Bar Visibility",
            "View",
        ),
        Rc::new(|_, _window, cx| {
            Workbench::update_active(cx, |wb, window, cx| {
                wb.set_aux_visible(!wb.aux_visible, window, cx)
            })
        }),
    )
    .expect("unique");
    for (id, title, delta) in [
        ("workbench.action.nextEditor", "Open Next Editor", 1),
        (
            "workbench.action.previousEditor",
            "Open Previous Editor",
            -1,
        ),
    ] {
        reg.register(
            meta(id, title, "View"),
            Rc::new(move |_, _window, cx| {
                Workbench::update_active(cx, move |wb, window, cx| {
                    wb.activate_relative(delta, window, cx)
                })
            }),
        )
        .expect("unique");
    }
    // VS Code `CloseWindowAction`: `title:{...O(23752,"Close Window")}`, no category.
    reg.register(
        CommandMeta {
            id: CommandId("workbench.action.closeWindow"),
            title: "Close Window",
            category: None,
        },
        Rc::new(|_, _window, cx| {
            Workbench::update_active(cx, |wb, window, cx| wb.close_window(window, cx))
        }),
    )
    .expect("unique");
    reg.register(
        meta("workbench.action.quit", "Quit", "Application"),
        Rc::new(|_, _window, cx: &mut App| cx.defer(crate::documents::quit)),
    )
    .expect("unique");
    reg.register(
        meta("workbench.action.showAboutDialog", "About", "Help"),
        Rc::new(|_, window, cx| show_about(window, cx)),
    )
    .expect("unique");
    // Quick access providers, by the prefix they open with (VS Code lists the last three
    // without a category).
    for (id, title, category, prefix) in [
        (
            "workbench.action.showCommands",
            "Show All Commands",
            None,
            ">",
        ),
        ("workbench.action.quickOpen", "Go to File...", None, ""),
        (
            "workbench.action.gotoLine",
            "Go to Line/Column...",
            None,
            ":",
        ),
        (
            "workbench.action.gotoSymbol",
            "Go to Symbol in Editor...",
            None,
            "@",
        ),
        (
            "workbench.action.showAllSymbols",
            "Go to Symbol in Workspace...",
            None,
            "#",
        ),
    ] {
        reg.register(
            CommandMeta {
                id: CommandId(id),
                title,
                category,
            },
            Rc::new(move |_, _window, cx| {
                Workbench::update_active(cx, move |wb, window, cx| {
                    wb.quick_access(prefix, window, cx)
                })
            }),
        )
        .expect("unique");
    }
    reg.register(
        meta(
            "workbench.action.closeQuickOpen",
            "Close Quick Open",
            "Quick Open",
        ),
        Rc::new(|_, _window, cx| {
            Workbench::update_active(cx, |wb, window, cx| wb.dismiss_quick(window, cx))
        }),
    )
    .expect("unique");
    reg.register(
        CommandMeta {
            id: CommandId("workbench.action.quickOpenSelectNext"),
            title: "Select Next in Quick Open",
            category: None,
        },
        Rc::new(|_, _window, cx| {
            Workbench::update_active(cx, |wb, _, cx| {
                if let Some(q) = &wb.quick {
                    q.picker.update(cx, |p, cx| p.select_next(cx))
                }
            })
        }),
    )
    .expect("unique");
    reg.register(
        CommandMeta {
            id: CommandId("workbench.action.quickOpenSelectPrevious"),
            title: "Select Previous in Quick Open",
            category: None,
        },
        Rc::new(|_, _window, cx| {
            Workbench::update_active(cx, |wb, _, cx| {
                if let Some(q) = &wb.quick {
                    q.picker.update(cx, |p, cx| p.select_previous(cx))
                }
            })
        }),
    )
    .expect("unique");
    reg.register(
        meta(
            "workbench.action.acceptSelectedQuickOpenItem",
            "Accept Selected Quick Open Item",
            "Quick Open",
        ),
        Rc::new(|_, _window, cx| {
            Workbench::update_active(cx, |wb, window, cx| wb.accept_palette(window, cx))
        }),
    )
    .expect("unique");
}

/// The notice for what is copied from Visual Studio Code itself (each asset folder's
/// `NOTICE.md` says what and from where), with the MIT permission notice of its LICENSE.txt.
pub const VSCODE_NOTICE: &str = "Portions of Visual Studio Code \
(https://github.com/microsoft/vscode): the color themes, the default keybindings, the \
workbench color registry, the file-to-language table and the Seti icon theme, \
Copyright (c) 2015 - present Microsoft Corporation, under the MIT License.

Permission is hereby granted, free of charge, to any person obtaining a copy of this software \
and associated documentation files (the \"Software\"), to deal in the Software without \
restriction, including without limitation the rights to use, copy, modify, merge, publish, \
distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the \
Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or \
substantial portions of the Software.

THE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, \
INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR \
PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR \
ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, \
ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE \
SOFTWARE.";

/// VS Code's About dialog: the product name, then its version details and the third-party
/// notices the bundled assets' licences ask for. Copy puts that whole text on the
/// clipboard, as VS Code's copies its detail.
fn show_about(window: &mut gpui::Window, cx: &mut App) {
    let version = format!("Version: {}", env!("CARGO_PKG_VERSION"));
    let detail = format!(
        "{version}\n\nThird-party notices:\n{}\n\n{VSCODE_NOTICE}\n\n{}",
        nv_icons::NOTICE,
        nv_icon_theme::NOTICE
    );
    let answer = window.prompt(
        gpui::PromptLevel::Info,
        "notvscode",
        Some(&detail),
        &["Copy", "OK"],
        cx,
    );
    let window = window.window_handle();
    cx.spawn(async move |cx| {
        if answer.await == Ok(0) {
            nv_widgets::busy::update_window_when_free(window, cx, |_, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(detail))
            })
            .await;
        }
    })
    .detach();
}

/// Open, save and close. On macOS VS Code binds cmd+o to `openFileFolder` (files and
/// folders in one panel; `openFile`'s binding has `when: false`).
fn register_file_commands(reg: &mut Registry<AppHandler>) {
    reg.register(
        CommandMeta {
            id: CommandId("workbench.action.newWindow"),
            title: "New Window",
            category: None,
        },
        Rc::new(|_, _window, cx| {
            Workbench::update_active(cx, |_, window, cx| {
                crate::window::open_new_window(cx, Some(window.window_bounds()));
            })
        }),
    )
    .expect("unique");
    reg.register(
        meta("workbench.action.files.openFile", "Open File...", "File"),
        Rc::new(|_, _window, cx| {
            Workbench::update_active(cx, |wb, window, cx| wb.open_file_dialog(window, cx))
        }),
    )
    .expect("unique");
    let folder_commands: [(&str, &str, &str, WorkbenchFn); 5] = [
        (
            "workbench.action.files.openFileFolder",
            "Open...",
            "File",
            Workbench::open_file_folder_dialog,
        ),
        (
            "workbench.action.files.openFolder",
            "Open Folder...",
            "File",
            Workbench::open_folder_dialog,
        ),
        (
            "workbench.action.closeFolder",
            "Close Workspace",
            "Workspaces",
            Workbench::close_folder,
        ),
        (
            "workbench.action.openRecent",
            "Open Recent...",
            "File",
            Workbench::open_recent,
        ),
        (
            "workbench.action.clearRecentFiles",
            "Clear Recently Opened...",
            "File",
            Workbench::clear_recent,
        ),
    ];
    for (id, title, category, f) in folder_commands {
        reg.register(
            meta(id, title, category),
            Rc::new(move |_, _window, cx| Workbench::update_active(cx, f)),
        )
        .expect("unique");
    }
    reg.register(
        meta("workbench.action.selectTheme", "Color Theme", "Preferences"),
        Rc::new(|_, _window, cx| Workbench::update_active(cx, Workbench::select_theme)),
    )
    .expect("unique");
    crate::groups::register_targeted(
        reg,
        meta("workbench.action.files.save", "Save", "File"),
        |wb, target, window, cx| {
            if let Some(id) = target.doc {
                wb.save_document(id, false, window, cx).detach();
            }
        },
    );
    crate::groups::register_targeted(
        reg,
        meta("workbench.action.files.saveAs", "Save As...", "File"),
        |wb, target, window, cx| {
            if let Some(id) = target.doc {
                wb.save_document(id, true, window, cx).detach();
            }
        },
    );
    crate::groups::register_targeted(
        reg,
        meta(
            "workbench.action.files.saveWithoutFormatting",
            "Save without Formatting",
            "File",
        ),
        |wb, target, window, cx| {
            if let Some(id) = target.doc {
                wb.save_document_with(
                    id,
                    false,
                    crate::save_actions::SaveOptions::without_formatting(),
                    window,
                    cx,
                )
                .detach();
            }
        },
    );
    // Like Save, it acts on the editor a tab or Open Editors row names, else the active one
    // (`Oco(s)`: the selected editors, else the active group's active editor).
    crate::groups::register_targeted(
        reg,
        meta("workbench.action.files.revert", "Revert File", "File"),
        |wb, target, window, cx| {
            if let Some(id) = target.doc {
                wb.revert_document(id, window, cx);
            }
        },
    );
    reg.register(
        meta(
            "workbench.action.toggleAutoSave",
            "Toggle Auto Save",
            "File",
        ),
        Rc::new(|_, _window, cx| {
            Workbench::update_active(cx, |wb, window, cx| wb.toggle_auto_save(window, cx))
        }),
    )
    .expect("unique");
    reg.register(
        meta(
            "workbench.action.files.newUntitledFile",
            "New Untitled Text File",
            "File",
        ),
        Rc::new(|_, _window, cx| {
            Workbench::update_active(cx, |wb, window, cx| wb.new_untitled(window, cx))
        }),
    )
    .expect("unique");
    reg.register(
        CommandMeta {
            id: CommandId("workbench.action.files.saveAll"),
            title: "Save All",
            category: None,
        },
        Rc::new(|_, _window, cx| {
            Workbench::update_active(cx, |wb, window, cx| wb.save_all(window, cx))
        }),
    )
    .expect("unique");
    reg.register(
        meta("workbench.action.closeActiveEditor", "Close Editor", "View"),
        Rc::new(|args: &Args, _window, cx| {
            let args = args.clone();
            Workbench::update_active(cx, move |wb, window, cx| {
                // The keyboard (no tab named) may be kept from closing a pinned tab.
                let keyboard = args.get::<usize>("group").is_none();
                if let Some(target) = wb.editor_target(&args) {
                    wb.close_editor_command(target, keyboard, window, cx);
                }
            })
        }),
    )
    .expect("unique");
}
