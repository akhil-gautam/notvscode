//! The Welcome page (VS Code's `gettingStarted` editor), in the part notvscode has: the Start
//! list, the recent folders, and the "show on startup" checkbox. Walkthroughs, the Help
//! column and the learn-more footer need extension contributions and are not here. The
//! recent list is read from the store as the page draws, not kept.
use crate::{
    documents::PaneKind, folder, globals::ThemeExt, open_paths::OpenOrigin, theme_ext::color,
    watermark::keybinding_of, workbench::Workbench,
};
use gpui::{
    App, AppContext as _, Context, FocusHandle, Focusable, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Render, StatefulInteractiveElement, Styled, WeakEntity, Window,
    div, prelude::FluentBuilder, px,
};
use nv_icons::Icon;
use std::path::{Path, PathBuf};

/// The pane's kind, for `open_pane`.
pub fn kind() -> PaneKind {
    PaneKind::Welcome
}

/// `Start` (list limit 10 when there are no walkthroughs; here always).
pub const START_LIMIT: usize = 10;
/// `Recent` (limit 5 beside walkthroughs; the page has none here, so VS Code's 10 would apply,
/// but the bundle's list is built with 5 and widened to 10 only when walkthroughs are hidden).
pub const RECENT_LIMIT: usize = 5;

pub mod strings {
    pub const TITLE: &str = "Welcome";
    pub const START: &str = "Start";
    pub const RECENT: &str = "Recent";
    pub const MORE: &str = "More...";
    pub const NO_RECENT_BEFORE: &str = "You have no recent folders,";
    pub const NO_RECENT_LINK: &str = "open a folder";
    pub const NO_RECENT_AFTER: &str = "to start.";
    pub const REMOVE_RECENT: &str = "Remove from Recently Opened";
    pub const SHOW_ON_STARTUP: &str = "Show welcome page on startup";
    pub const SHOW_ON_STARTUP_TITLE: &str = "When checked, this page will be shown on startup.";

    /// nls "Show All Recent Folders {0}".
    pub fn more_tooltip(keybinding: &str) -> String {
        format!("Show All Recent Folders {keybinding}")
    }

    /// nls "Open folder {0} with path {1}".
    pub fn open_folder_aria(name: &str, path: &str) -> String {
        format!("Open folder {name} with path {path}")
    }
}

/// One entry of the Start list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StartEntry {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    /// The command a click runs.
    pub command: &'static str,
}

/// The Start entries (`xAo`, those whose `when` holds here): New File..., then on macOS
/// Open..., elsewhere Open File... and Open Folder.... The Git clone and remote entries are
/// not shown. New File... runs New Untitled Text File where VS Code opens its New File picker.
pub fn start_entries(is_mac: bool) -> Vec<StartEntry> {
    let new_file = StartEntry {
        id: "welcome.showNewFileEntries",
        title: "New File...",
        description: "Open a new untitled text file, notebook, or custom editor.",
        command: "workbench.action.files.newUntitledFile",
    };
    if is_mac {
        vec![
            new_file,
            StartEntry {
                id: "topLevelOpenMac",
                title: "Open...",
                description: "Open a file or folder to start working",
                command: "workbench.action.files.openFileFolder",
            },
        ]
    } else {
        vec![
            new_file,
            StartEntry {
                id: "topLevelOpenFile",
                title: "Open File...",
                description: "Open a file to start working",
                command: "workbench.action.files.openFile",
            },
            StartEntry {
                id: "topLevelOpenFolder",
                title: "Open Folder...",
                description: "Open a folder to start working",
                command: "workbench.action.files.openFolder",
            },
        ]
    }
}

/// A start entry's tooltip: its description and its keybinding (`description + " " + label`).
pub fn start_tooltip(description: &str, keybinding: Option<&str>) -> String {
    format!("{description} {}", keybinding.unwrap_or_default())
}

/// What `workbench.startupEditor` does when a window starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupAction {
    None,
    Welcome,
    Readme,
    NewUntitled,
}

/// `workbench.startupEditor`, applied when the session restored no editor (`restored_any_editor`
/// false): `welcomePage` opens Welcome for any such launch; `welcomePageInEmptyWorkbench` only
/// for a window without a folder; `readme` the folder's README, else Welcome; `newUntitledFile`
/// only in an empty window. `terminal` and the rest do nothing here.
pub fn should_open_welcome(
    startup_editor: &str,
    has_folder: bool,
    restored_any_editor: bool,
    has_readme: bool,
) -> StartupAction {
    if restored_any_editor {
        return StartupAction::None;
    }
    match startup_editor {
        "welcomePage" => StartupAction::Welcome,
        "welcomePageInEmptyWorkbench" if !has_folder => StartupAction::Welcome,
        "readme" if has_folder && has_readme => StartupAction::Readme,
        "readme" => StartupAction::Welcome,
        "newUntitledFile" if !has_folder => StartupAction::NewUntitled,
        _ => StartupAction::None,
    }
}

/// `README.md`, else a name starting with `readme` (any case), in `folder`.
pub fn find_readme(folder: &Path) -> Option<PathBuf> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    let name = names
        .iter()
        .find(|n| n.to_lowercase() == "readme.md")
        .or_else(|| {
            names
                .iter()
                .find(|n| n.to_lowercase().starts_with("readme"))
        })?;
    Some(folder.join(name))
}

/// A recent folder as the list shows it: its name, and the parent path, muted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentRow {
    pub path: PathBuf,
    pub name: String,
    pub parent: String,
}

/// The recent folders to list: those but the window's own, the first [`RECENT_LIMIT`].
pub fn recent_rows(recent: &[PathBuf], current: Option<&Path>) -> Vec<RecentRow> {
    recent
        .iter()
        .filter(|p| Some(p.as_path()) != current)
        .take(RECENT_LIMIT)
        .map(|p| RecentRow {
            path: p.clone(),
            name: folder::folder_name(p),
            parent: p.parent().map(folder::tildify).unwrap_or_default(),
        })
        .collect()
}

/// What the page shows that costs work to find: the recent rows and the tooltips with their
/// keybindings. Kept until the recent list, the open folder or the keymap changes.
struct WelcomeData {
    source: Vec<PathBuf>,
    current: Option<PathBuf>,
    revision: u64,
    recent: Vec<(RecentRow, gpui::SharedString)>,
    more_tip: gpui::SharedString,
    start: Vec<(StartEntry, gpui::SharedString)>,
}

/// A recent folder's link `title`: its full path (the aria label, [`strings::open_folder_aria`],
/// is separate).
pub fn recent_tooltip(path: &Path) -> String {
    folder::tildify(path)
}

pub struct WelcomePage {
    wb: WeakEntity<Workbench>,
    focus: FocusHandle,
    data: Option<WelcomeData>,
    /// How often the data was looked up (tests).
    lookups: usize,
}

impl WelcomePage {
    pub fn new(wb: WeakEntity<Workbench>, cx: &mut Context<Self>) -> Self {
        Self {
            wb,
            focus: cx.focus_handle(),
            data: None,
            lookups: 0,
        }
    }

    /// How often the recents and keybindings were looked up since the page opened.
    pub fn lookups(&self) -> usize {
        self.lookups
    }

    /// Looks the data up again when what it was computed for changed.
    fn refresh(&mut self, current: Option<PathBuf>, cx: &App) -> &WelcomeData {
        let stored: &[PathBuf] = folder::storage(cx).map_or(&[], |s| s.recent_folders.as_slice());
        let revision = crate::watermark::keymap_revision(cx);
        let fresh = self
            .data
            .as_ref()
            .is_some_and(|d| d.source == stored && d.current == current && d.revision == revision);
        if !fresh {
            self.lookups += 1;
            let recent = recent_rows(stored, current.as_deref())
                .into_iter()
                .map(|r| {
                    let tip = gpui::SharedString::from(recent_tooltip(&r.path));
                    (r, tip)
                })
                .collect();
            let start = start_entries(cfg!(target_os = "macos"))
                .into_iter()
                .take(START_LIMIT)
                .map(|e| {
                    let tip = start_tooltip(e.description, keybinding_of(e.command, cx).as_deref());
                    (e, gpui::SharedString::from(tip))
                })
                .collect();
            self.data = Some(WelcomeData {
                source: stored.to_vec(),
                current,
                revision,
                recent,
                more_tip: strings::more_tooltip(
                    &keybinding_of("workbench.action.openRecent", cx).unwrap_or_default(),
                )
                .into(),
                start,
            });
        }
        self.data.as_ref().expect("just computed")
    }

    /// Run `f` on the workbench once this event is handled (it may update this page).
    fn act(
        &self,
        cx: &mut Context<Self>,
        window: &mut Window,
        f: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
    ) {
        let wb = self.wb.clone();
        window.defer(cx, move |window, cx| {
            if let Some(wb) = wb.upgrade() {
                wb.update(cx, |wb, cx| f(wb, window, cx));
            }
        });
    }
}

impl Focusable for WelcomePage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for WelcomePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let (fg, muted) = (color(t, "foreground"), color(t, "descriptionForeground"));
        let link = color(t, "textLink.foreground");
        let hover = color(t, "list.hoverBackground");
        let icon_fg = color(t, "icon.foreground");
        let border = color(t, "checkbox.border");
        let checkbox_bg = color(t, "checkbox.background");
        let (current, checked) = self
            .wb
            .upgrade()
            .map(|wb| {
                let wb = wb.read(cx);
                (
                    wb.folder.clone(),
                    crate::settings::app_settings(cx).startup_editor
                        == nv_settings::StartupEditor::WelcomePage,
                )
            })
            .unwrap_or_default();
        let data = self.refresh(current, cx);
        let (recent, more_tip, start_entries_) = (&data.recent, data.more_tip.clone(), &data.start);

        let section = |title: &'static str| {
            div()
                .text_size(px(16.))
                .mb(px(8.))
                .text_color(fg)
                .child(title)
        };
        let link_button = |id: String, selector: String| {
            div()
                .id(gpui::SharedString::from(id))
                .debug_selector(move || selector.clone())
                .text_color(link)
                .cursor_pointer()
        };

        let mut start = div().flex().flex_col().gap(px(4.));
        for (i, (entry, tip)) in start_entries_.iter().enumerate() {
            let (command, tip) = (entry.command, tip.clone());
            start = start.child(
                link_button(format!("welcome-start-{i}"), format!("welcome-start-{i}"))
                    .tooltip(move |_, cx| {
                        cx.new(|_| crate::code_actions::ReasonTip(tip.to_string()))
                            .into()
                    })
                    .child(entry.title)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.act(cx, window, move |wb, window, cx| {
                            wb.run_command(command, window, cx)
                        })
                    })),
            );
        }

        let recents = if recent.is_empty() {
            div()
                .debug_selector(|| "welcome-empty-recent".into())
                .flex()
                .flex_wrap()
                .gap(px(4.))
                .text_color(muted)
                .child(strings::NO_RECENT_BEFORE)
                .child(
                    link_button("welcome-open-folder".into(), "welcome-open-folder".into())
                        .child(strings::NO_RECENT_LINK)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.act(cx, window, |wb, window, cx| {
                                wb.run_command(
                                    if cfg!(target_os = "macos") {
                                        "workbench.action.files.openFileFolder"
                                    } else {
                                        "workbench.action.files.openFolder"
                                    },
                                    window,
                                    cx,
                                )
                            })
                        })),
                )
                .child(strings::NO_RECENT_AFTER)
                .into_any_element()
        } else {
            let mut list = div().flex().flex_col().gap(px(4.));
            for (i, (row, path_tip)) in recent.iter().enumerate() {
                let path_tip = path_tip.clone();
                let (open, remove) = (row.path.clone(), row.path.clone());
                list = list.child(
                    div()
                        .id(gpui::SharedString::from(format!("welcome-recent-row-{i}")))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .hover(|s| s.bg(hover))
                        .child(
                            link_button(
                                format!("welcome-recent-{i}"),
                                format!("welcome-recent-{i}"),
                            )
                            .tooltip(move |_, cx| {
                                // The link's `title` is the folder's full path; the aria
                                // label ([`strings::open_folder_aria`]) is separate.
                                cx.new(|_| crate::code_actions::ReasonTip(path_tip.to_string()))
                                    .into()
                            })
                            .child(row.name.clone())
                            .on_click(cx.listener(
                                move |this, ev: &gpui::ClickEvent, window, cx| {
                                    // Cmd (or Ctrl) opens it in a new window.
                                    let new_window =
                                        ev.modifiers().platform || ev.modifiers().control;
                                    let path = open.clone();
                                    this.act(cx, window, move |wb, window, cx| {
                                        if new_window {
                                            let anchor = Some(window.window_bounds());
                                            wb.open_folder_in_new_window(path, anchor, window, cx);
                                        } else {
                                            wb.open_paths_with_origin(
                                                vec![path],
                                                OpenOrigin::FileMenu,
                                                window,
                                                cx,
                                            );
                                        }
                                    })
                                },
                            )),
                        )
                        .child(div().text_color(muted).child(row.parent.clone()))
                        .child(div().flex_1())
                        .child(
                            div()
                                .id(gpui::SharedString::from(format!(
                                    "welcome-recent-remove-{i}"
                                )))
                                .debug_selector(move || format!("welcome-recent-remove-{i}"))
                                .cursor_pointer()
                                .text_color(icon_fg)
                                .font_family(nv_icons::FONT_FAMILY)
                                .child(
                                    char::from_u32(Icon::Close.codepoint())
                                        .unwrap_or(' ')
                                        .to_string(),
                                )
                                .tooltip(|_, cx| {
                                    cx.new(|_| {
                                        crate::code_actions::ReasonTip(
                                            strings::REMOVE_RECENT.to_string(),
                                        )
                                    })
                                    .into()
                                })
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    let path = remove.clone();
                                    folder::update_storage(cx, |s| s.remove_recent(&path));
                                    cx.notify();
                                })),
                        ),
                );
            }
            list.child(
                link_button("welcome-more".into(), "welcome-more".into())
                    .tooltip(move |_, cx| {
                        cx.new(|_| crate::code_actions::ReasonTip(more_tip.to_string()))
                            .into()
                    })
                    .child(strings::MORE)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.act(cx, window, |wb, window, cx| {
                            wb.run_command("workbench.action.openRecent", window, cx)
                        })
                    })),
            )
            .into_any_element()
        };

        let checkbox = div()
            .id("welcome-startup-checkbox")
            .debug_selector(|| "welcome-startup-checkbox".into())
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_pointer()
            .child(
                div()
                    .size(px(18.))
                    .border_1()
                    .border_color(border)
                    .bg(checkbox_bg)
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family(nv_icons::FONT_FAMILY)
                    .text_color(fg)
                    .when(checked, |d| {
                        d.child(
                            char::from_u32(Icon::Check.codepoint())
                                .unwrap_or(' ')
                                .to_string(),
                        )
                    }),
            )
            .child(strings::SHOW_ON_STARTUP)
            .tooltip(|_, cx| {
                cx.new(|_| {
                    crate::code_actions::ReasonTip(strings::SHOW_ON_STARTUP_TITLE.to_string())
                })
                .into()
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.act(cx, window, move |wb, window, cx| {
                    let value = if checked { "none" } else { "welcomePage" };
                    if let Err(err) = wb.write_setting_where_defined(
                        "workbench.startupEditor",
                        value.into(),
                        window,
                        cx,
                    ) {
                        wb.show_error(err);
                    }
                    cx.notify();
                });
                cx.notify();
            }));

        div()
            .id("welcome-page")
            .debug_selector(|| "welcome-page".into())
            .track_focus(&self.focus)
            .size_full()
            .bg(color(t, "editor.background"))
            .text_color(fg)
            .flex()
            .justify_center()
            .on_mouse_down(MouseButton::Left, |_, _, _| {})
            .child(
                div()
                    .w_full()
                    .max_w(px(620.))
                    .p(px(40.))
                    .flex()
                    .flex_col()
                    .gap(px(32.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(section(strings::START))
                            .child(start),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(section(strings::RECENT))
                            .child(recents),
                    )
                    .child(checkbox),
            )
    }
}

impl Workbench {
    /// `workbench.action.openWalkthrough` (Help > Welcome): the Welcome tab (the one already
    /// open, else a new pinned one), focused.
    pub fn show_welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_pane(PaneKind::Welcome, window, cx);
    }

    /// `workbench.startupEditor`, for a window that restored no editor.
    pub fn apply_startup_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let setting = crate::settings::app_settings(cx).startup_editor;
        let name = match setting {
            nv_settings::StartupEditor::None => "none",
            nv_settings::StartupEditor::WelcomePage => "welcomePage",
            nv_settings::StartupEditor::Readme => "readme",
            nv_settings::StartupEditor::NewUntitledFile => "newUntitledFile",
            nv_settings::StartupEditor::WelcomePageInEmptyWorkbench => {
                "welcomePageInEmptyWorkbench"
            }
            _ => "none",
        };
        let readme = self.folder.as_deref().and_then(find_readme);
        match should_open_welcome(
            name,
            self.folder.is_some(),
            !self.documents.is_empty(),
            readme.is_some(),
        ) {
            StartupAction::None => {}
            // `openGettingStarted` in the startup runner opens it with `pinned: false`.
            StartupAction::Welcome => {
                self.open_pane_as(
                    PaneKind::Welcome,
                    nv_workspace::OpenMode::Preview,
                    window,
                    cx,
                );
            }
            StartupAction::Readme => {
                if let Some(path) = readme {
                    self.open_path(path, window, cx);
                }
            }
            StartupAction::NewUntitled => self.new_untitled(window, cx),
        }
    }
}

pub fn register_welcome_commands(reg: &mut nv_command::Registry<crate::globals::AppHandler>) {
    crate::commands::register_on_workbench(
        reg,
        "workbench.action.openWalkthrough",
        strings::TITLE,
        Some("Help"),
        |wb, window, cx| wb.show_welcome(window, cx),
    );
}
