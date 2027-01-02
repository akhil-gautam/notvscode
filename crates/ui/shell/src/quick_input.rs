//! The workbench's quick input: one [`QuickPick`] at a time under the title bar, driven by
//! what it is picking ([`QuickKind`]). Focus returns to the active editor when it closes,
//! like VS Code; `inQuickOpen` is set while it is open.
use crate::{
    folder,
    globals::ThemeExt,
    theme_ext::{color, hsla_of},
    workbench::Workbench,
};
use gpui::{App, Context, Entity, Focusable, Subscription, Window, prelude::*};
use nv_icon_theme::{IconTheme, SETI_FONT_FAMILY};
use nv_palette::{
    Glyph, KeybindingLabelStyle, QuickPick, QuickPickEvent, QuickPickItem, QuickPickStyle,
};
use nv_widgets::TextInputStyle;
use nv_workspace::quick_pick::{compare_anything, matches_fuzzy};
use std::{ops::Range, path::PathBuf};

/// VS Code's Open Recent placeholder on macOS.
pub const OPEN_RECENT_PLACEHOLDER: &str =
    "Select to open (hold Cmd-key to force new window or Option-key for same window)";

/// What the open quick input picks.
pub enum QuickKind {
    /// Recently opened folders, then files (the current folder is left out). `rows` maps
    /// each shown item to its entry.
    OpenRecent {
        entries: Vec<RecentEntry>,
        rows: Vec<usize>,
    },
    /// Quick access: files, `>` commands, `:` line, `@` symbols.
    Access(crate::quick_open::Access),
    /// Preferences: Color Theme.
    Theme(crate::theme_picker::ThemePick),
    /// Preferences: File Icon Theme.
    IconTheme(crate::icon_theme_picker::IconThemePick),
    /// A free text box (VS Code's `showInputBox`); Enter submits the text for `InputPurpose`.
    Input(InputPurpose),
    /// `git.checkout`'s branches and tags.
    Branch(crate::branch_picker::BranchPick),
    /// The editor switcher and Show All Editors.
    Editors(crate::editor_picker::EditorPick),
    /// Configure Language Specific Settings: the languages.
    Language(crate::settings_commands::LanguagePick),
    /// Toggle Do Not Disturb Mode By Source: the notification sources.
    Sources(crate::notifications::SourcePick),
    /// The status bar's pickers: language mode, end of line, indentation, tab size.
    Items(crate::pickers::ItemsPick),
    /// `editor.action.insertSnippet` picker.
    Snippet(crate::snippets::SnippetPick),
    /// An extension's picker or input box.
    Extension(crate::exthost_quick::ExtensionPick),
}

/// What an input box's text is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputPurpose {
    /// A commit message (the Changes input was empty); `all` and `empty` as in
    /// [`Workbench::run_commit`].
    CommitMessage {
        all: bool,
        empty: bool,
    },
    /// A new branch's name, from `from` (else HEAD); `existing` are the local branches.
    BranchName {
        from: Option<String>,
        existing: Vec<String>,
    },
    /// The new path of the trusted-folder entry `old` (the Manage Workspace Trust editor).
    TrustedPath {
        old: PathBuf,
    },
    /// `git.addRemote`'s URL box.
    RemoteUrl {
        then: crate::git_remote::AddRemoteThen,
    },
    /// `git.clone`'s URL box.
    CloneUrl {
        recursive: bool,
    },
    /// `git.stash` and variants: the optional message.
    StashMessage {
        untracked: bool,
        staged: bool,
        /// The checkout picker's Stash & Checkout / Migrate Changes: what runs after.
        then: Option<crate::git_history::StashThen>,
    },
    /// `git.createTag`'s name box, then its message box.
    TagName,
    TagMessage {
        name: String,
    },
    /// `git.cherryPick`'s commit hash.
    CherryPickHash,
    /// `git.renameBranch`: the new name; `existing` are the local branches.
    RenameBranch {
        existing: Vec<String>,
    },
    /// `workbench.action.terminal.rename` / `renameActiveTab`: the new name of terminal `id`;
    /// an empty name resets it when `reset_on_empty` (the tab's inline editor), else nothing
    /// happens (the `Rename...` input box).
    TerminalName {
        id: u32,
        reset_on_empty: bool,
    },
    /// `git.addRemote`'s name box, for the remote at `url`; `existing` are the names in use.
    RemoteName {
        url: String,
        existing: Vec<String>,
        then: crate::git_remote::AddRemoteThen,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentEntry {
    pub path: PathBuf,
    pub is_folder: bool,
}

pub struct QuickInput {
    pub picker: Entity<QuickPick>,
    pub kind: QuickKind,
    /// What had the focus when the quick input opened (kept across a replacing one).
    restore_focus: Option<gpui::FocusHandle>,
    _subscription: Subscription,
}

pub fn quick_pick_style(cx: &App) -> QuickPickStyle {
    quick_pick_style_of(cx.theme())
}

/// [`quick_pick_style`] for a given theme (every `QuickPick` shares this style).
pub fn quick_pick_style_of(t: &nv_theme::Theme) -> QuickPickStyle {
    // High contrast leaves the focused row's fill and text unset, and outlines the row.
    let foreground = color(t, "quickInput.foreground");
    let or = |key, unset| t.color(key).map_or(unset, hsla_of);
    let focus_foreground = or("quickInputList.focusForeground", foreground);
    QuickPickStyle {
        background: color(t, "quickInput.background"),
        border: color(t, "widget.border"),
        foreground,
        description: foreground,
        focus_background: or("quickInputList.focusBackground", gpui::transparent_black()),
        focus_foreground,
        focus_icon_foreground: or("quickInputList.focusIconForeground", focus_foreground),
        focus_outline: t.color("contrastActiveBorder").map(hsla_of),
        hover_background: color(t, "list.hoverBackground"),
        hover_foreground: or("list.hoverForeground", foreground),
        highlight: color(t, "list.highlightForeground"),
        focus_highlight: color(t, "quickInputList.focusHighlightForeground"),
        separator_border: color(t, "pickerGroup.border"),
        separator_foreground: color(t, "pickerGroup.foreground"),
        keybinding: KeybindingLabelStyle {
            background: color(t, "keybindingLabel.background"),
            foreground: color(t, "keybindingLabel.foreground"),
            border: color(t, "keybindingLabel.border"),
            bottom_border: color(t, "keybindingLabel.bottomBorder"),
            row_border_hc: matches!(
                t.kind,
                nv_theme::ThemeKind::HighContrastDark | nv_theme::ThemeKind::HighContrastLight
            )
            .then(|| color(t, "widget.shadow")),
        },
        input_border: color(t, "input.border"),
        input: TextInputStyle {
            background: color(t, "input.background"),
            foreground: color(t, "input.foreground"),
            placeholder: color(t, "input.placeholderForeground"),
            selection: color(t, "editor.selectionBackground"),
            cursor: color(t, "editorCursor.foreground"),
        },
    }
}

/// Char ranges (the fuzzy scorer's) as byte ranges of `text` (the renderer's).
pub fn byte_ranges(text: &str, chars: &[Range<usize>]) -> Vec<Range<usize>> {
    let offsets: Vec<usize> = text
        .char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(text.len()))
        .collect();
    chars
        .iter()
        .filter_map(|r| Some(*offsets.get(r.start)?..*offsets.get(r.end)?))
        .collect()
}

/// The Seti glyph for `path` at `label_size`, for a quick pick row.
pub fn file_glyph(path: &std::path::Path, label_size: f32, cx: &App) -> Option<Glyph> {
    if crate::file_icons::active_icon_theme(cx) == crate::file_icons::IconThemeChoice::None {
        return None;
    }
    if crate::file_icons::active_icon_theme(cx) == crate::file_icons::IconThemeChoice::Minimal {
        return Some(Glyph {
            font_family: nv_icons::FONT_FAMILY.into(),
            character: nv_icons::Icon::File.glyph(),
            size: label_size,
            color: None,
            keeps_color: true,
        });
    }
    let light = cx.theme().kind.is_light();
    let icon = IconTheme::seti().icon_for_path(path, light)?;
    Some(Glyph {
        font_family: SETI_FONT_FAMILY.into(),
        character: icon.character,
        size: label_size * IconTheme::seti().font_size_percent / 100.,
        color: icon.color.map(crate::theme_ext::hsla_of),
        keeps_color: true,
    })
}

impl Workbench {
    /// Open a quick input for `kind`, replacing any open one: that one is cancelled, so
    /// its preview is undone (VS Code hides it without an accept).
    pub fn show_quick(
        &mut self,
        placeholder: &str,
        kind: QuickKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.restore_access_preview(cx);
        self.restore_theme(cx);
        self.restore_icon_theme(cx);
        let restore_focus = match self.quick.as_ref() {
            Some(q) => q.restore_focus.clone(),
            None => window.focused(cx),
        };
        let style = quick_pick_style(cx);
        let placeholder = placeholder.to_string();
        let picker = cx.new(|cx| QuickPick::new(placeholder, style, window, cx));
        let subscription = cx.subscribe_in(
            &picker,
            window,
            |wb, emitter, ev: &QuickPickEvent, window, cx| {
                // A late event from a picker that was already replaced or closed is stale.
                if wb.quick.as_ref().map(|q| &q.picker) != Some(emitter) {
                    return;
                }
                wb.on_quick_event(ev.clone(), window, cx);
            },
        );
        self.quick = Some(QuickInput {
            picker,
            kind,
            restore_focus,
            _subscription: subscription,
        });
        self.context.set_bool("inQuickOpen", true);
        self.sync_editors_picker_key();
        self.refresh_quick(String::new(), cx);
        cx.notify();
    }

    /// Escape or focus loss: undo any preview, then close.
    pub fn dismiss_quick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.restore_access_preview(cx);
        self.restore_theme(cx);
        self.restore_icon_theme(cx);
        self.close_quick(window, cx);
    }

    /// Close the quick input; focus goes back to what had it before (the active editor if
    /// that is gone).
    pub fn close_quick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        drop(self.take_quick(window, cx));
    }

    /// [`Self::close_quick`], with what the quick input was for.
    pub(crate) fn take_quick(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<QuickKind> {
        let quick = self.quick.take()?;
        self.workspace_symbols_closed();
        self.context.set_bool("inQuickOpen", false);
        self.context.set_bool("inEditorsPicker", false);
        let previous = quick.restore_focus.filter(|h| !h.is_focused(window));
        match (previous, self.active_view()) {
            (Some(handle), _) if self.restorable_focus(&handle, cx) => window.focus(&handle, cx),
            (_, Some(view)) => window.focus(&view.focus_handle(cx), cx),
            _ => window.focus(&self.focus_handle, cx),
        }
        cx.notify();
        Some(quick.kind)
    }

    /// Whether `handle` is one of the long-lived places focus can come back to: the
    /// side bar's views and the panel while they are showing. Anything else (an editor,
    /// possibly of a tab closed meanwhile) falls back to the active editor.
    fn restorable_focus(&self, handle: &gpui::FocusHandle, cx: &App) -> bool {
        self.part_of_focus(handle, cx).is_some()
    }

    /// The part (secondary side bar, panel, side bar) whose long-lived focus target `handle`
    /// is, while that part shows.
    pub(crate) fn part_of_focus(
        &self,
        handle: &gpui::FocusHandle,
        cx: &App,
    ) -> Option<crate::part_sizes::Part> {
        use crate::part_sizes::Part;
        // The chat input (and the chat view around it) while the secondary side bar shows.
        if self.aux_visible {
            let chat = self.agent_panel.read(cx);
            if *handle == chat.input().focus_handle(cx) || *handle == chat.focus_handle(cx) {
                return Some(Part::AuxBar);
            }
        }
        if self.panel_visible
            && (*handle == self.panel_focus
                || *handle == self.tabs_focus
                || self
                    .terminals
                    .all()
                    .any(|t| *handle == t.view.focus_handle(cx)))
        {
            return Some(Part::Panel);
        }
        if !self.sidebar_visible {
            return None;
        }
        let in_side_bar =
            match self.sidebar_view {
                crate::search_view::SidebarView::Explorer => *handle == self.explorer_focus,
                crate::search_view::SidebarView::Search => self.search.as_ref().is_some_and(|s| {
                    [&s.query, &s.replace, &s.include, &s.exclude]
                        .iter()
                        .any(|input| *handle == input.focus_handle(cx))
                }),
                crate::search_view::SidebarView::References
                | crate::search_view::SidebarView::RunAndDebug
                | crate::search_view::SidebarView::Extension(_) => false,
                crate::search_view::SidebarView::Extensions => self
                    .extensions
                    .as_ref()
                    .is_some_and(|v| *handle == v.focus || *handle == v.query.focus_handle(cx)),
                crate::search_view::SidebarView::Scm => self.scm.view.as_ref().is_some_and(|v| {
                    *handle == v.list_focus || *handle == v.input.focus_handle(cx)
                }),
            };
        in_side_bar.then_some(Part::SideBar)
    }

    /// The picker lost the focus to a click elsewhere: close it and leave the focus where
    /// the click put it. Only when nothing has it does the usual restore apply.
    fn close_quick_after_blur(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus_moved = window.focused(cx).is_some_and(|h| {
            self.quick
                .as_ref()
                .is_none_or(|q| h != q.picker.focus_handle(cx))
        });
        if focus_moved {
            if self.quick.take().is_some() {
                self.context.set_bool("inQuickOpen", false);
                self.context.set_bool("inEditorsPicker", false);
                cx.notify();
            }
        } else {
            self.close_quick(window, cx);
        }
    }

    pub fn accept_quick(&mut self, cx: &mut Context<Self>) {
        if let Some(q) = &self.quick {
            q.picker.update(cx, |p, cx| p.accept(cx));
        }
    }

    pub(crate) fn quick_is_extensions(&self) -> bool {
        matches!(
            self.quick.as_ref().map(|q| &q.kind),
            Some(QuickKind::Extension(_))
        )
    }

    fn on_quick_event(&mut self, ev: QuickPickEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            QuickPickEvent::QueryChanged(q) if self.quick_is_extensions() => {
                self.exthost_quick_typed(&q, cx)
            }
            QuickPickEvent::QueryChanged(q) => self.refresh_quick(q, cx),
            QuickPickEvent::Toggled(row) => self.exthost_quick_toggled(row, cx),
            QuickPickEvent::AcceptedMany => self.exthost_quick_accepted(None, window, cx),
            QuickPickEvent::Submitted(_) if self.quick_is_extensions() => {
                self.exthost_quick_accepted(None, window, cx)
            }
            QuickPickEvent::ItemButton(row) if self.quick_is_extensions() => {
                self.exthost_quick_button(Some(row), 0)
            }
            QuickPickEvent::TitleButton(n) if self.quick_is_extensions() => {
                self.exthost_quick_button(None, n)
            }
            QuickPickEvent::Accepted(row) => self.accept_quick_row(row, window, cx),
            QuickPickEvent::Submitted(text) => self.submit_input(text, window, cx),
            QuickPickEvent::ItemButton(row) => {
                // The command history's rows remove the command; an editor row (in `edt `
                // and the editor pickers) closes the editor.
                if self.picked_editor(row).is_some() {
                    self.close_picked_editor(row, window, cx);
                } else {
                    self.remove_recent_command(row, cx);
                }
            }
            QuickPickEvent::TitleButton(_) => self.configure_auto_detect(window, cx),
            QuickPickEvent::ActiveChanged(Some(row)) => {
                self.preview_access_row(row, cx);
                self.preview_theme_row(row, cx);
                self.preview_icon_theme_row(row, cx);
                self.exthost_quick_active(row);
            }
            QuickPickEvent::ActiveChanged(None) => {}
            // The input's own menu has the focus for a moment.
            QuickPickEvent::Dismissed if self.input_menu_open() => {}
            // The commit message and branch name boxes pass `ignoreFocusOut: true`.
            QuickPickEvent::Dismissed
                if match self.quick.as_ref().map(|q| &q.kind) {
                    Some(QuickKind::Input(_)) => true,
                    Some(QuickKind::Extension(pick)) => pick.stays(),
                    _ => false,
                } => {}
            QuickPickEvent::Dismissed => {
                self.restore_access_preview(cx);
                self.restore_theme(cx);
                self.restore_icon_theme(cx);
                self.close_quick_after_blur(window, cx);
            }
        }
    }

    /// Re-filter the open quick input for `query`.
    pub(crate) fn refresh_quick(&mut self, query: String, cx: &mut Context<Self>) {
        self.sync_editors_picker_key();
        if self.quick_is_extensions() {
            return self.exthost_quick_rows(None, cx);
        }
        let Some(q) = &self.quick else { return };
        let picker = q.picker.clone();
        if let QuickKind::Editors(_) = &q.kind {
            self.refresh_editor_pick(&query, cx);
            return;
        }
        if let QuickKind::OpenRecent { entries, .. } = &q.kind {
            let (items, new_rows) = recent_items(entries, &query, cx);
            if let Some(QuickKind::OpenRecent { rows, .. }) =
                self.quick.as_mut().map(|q| &mut q.kind)
            {
                *rows = new_rows;
            }
            picker.update(cx, |p, cx| p.set_items(items, Some(0), cx));
            return;
        }
        if let QuickKind::Input(purpose) = &q.kind {
            let message = match purpose {
                InputPurpose::BranchName { existing, .. }
                | InputPurpose::RenameBranch { existing } => {
                    Some(crate::branch_picker::branch_name_message(&query, existing))
                }
                InputPurpose::RemoteName { existing, .. } => {
                    Some(crate::git_remote::remote_name_message(&query, existing))
                }
                InputPurpose::TerminalName {
                    reset_on_empty: true,
                    ..
                } => Some(crate::terminal_actions::name_message(&query)),
                InputPurpose::TerminalName { .. } => None,
                InputPurpose::CommitMessage { .. } | InputPurpose::TrustedPath { .. } => None,
                InputPurpose::StashMessage { .. }
                | InputPurpose::TagName
                | InputPurpose::TagMessage { .. }
                | InputPurpose::CherryPickHash => None,
                InputPurpose::RemoteUrl { .. } | InputPurpose::CloneUrl { .. } => None,
            };
            // The URL step is git-base's `pickRemoteSource`: once something is typed, one row,
            // "Add remote from URL" with the text as its description.
            let url_label = match purpose {
                InputPurpose::RemoteUrl { .. } => Some(crate::git_remote::strings::URL_ITEM),
                InputPurpose::CloneUrl { .. } => Some(crate::git_clone::strings::URL_ITEM),
                _ => None,
            };
            let url_row = url_label.filter(|_| !query.is_empty());
            picker.update(cx, |p, cx| {
                if let Some(label) = url_row {
                    p.set_items(
                        vec![nv_palette::QuickPickItem {
                            label: label.into(),
                            description: Some(query.clone()),
                            ..Default::default()
                        }],
                        Some(0),
                        cx,
                    );
                } else {
                    p.set_items(Vec::new(), None, cx);
                }
                if let Some(message) = message {
                    p.set_message(Some(message), cx);
                }
            });
            return;
        }
        if let QuickKind::Branch(_) = &q.kind {
            self.refresh_branch_pick(&query, cx);
            return;
        }
        if let QuickKind::Language(_) = &q.kind {
            let (items, ids) = self.language_rows(&query);
            if let Some(QuickKind::Language(pick)) = self.quick.as_mut().map(|q| &mut q.kind) {
                pick.rows = ids;
            }
            picker.update(cx, |p, cx| p.set_items(items, Some(0), cx));
            return;
        }
        if let QuickKind::Items(_) = &q.kind {
            self.refresh_items_pick(&query, cx);
            return;
        }
        if let QuickKind::Snippet(_) = &q.kind {
            self.refresh_snippet_pick(&query, cx);
            return;
        }
        if let QuickKind::Sources(_) = &q.kind {
            let (items, ids) = self.source_rows(&query);
            if let Some(QuickKind::Sources(pick)) = self.quick.as_mut().map(|q| &mut q.kind) {
                pick.rows = ids;
            }
            picker.update(cx, |p, cx| p.set_items(items, Some(0), cx));
            return;
        }
        if let QuickKind::IconTheme(_) = &q.kind {
            let (items, new_rows, active) = crate::icon_theme_picker::icon_theme_items(
                &query,
                crate::file_icons::active_icon_theme(cx),
            );
            if let Some(QuickKind::IconTheme(t)) = self.quick.as_mut().map(|q| &mut q.kind) {
                t.rows = new_rows;
            }
            picker.update(cx, |p, cx| p.set_items(items, active, cx));
            if let Some(row) = active {
                self.preview_icon_theme_row(row, cx);
            }
            return;
        }
        if let QuickKind::Theme(pick) = &q.kind {
            let (items, new_rows, active) =
                crate::theme_picker::theme_items(&query, pick.user(), cx);
            if let Some(QuickKind::Theme(t)) = self.quick.as_mut().map(|q| &mut q.kind) {
                t.rows = new_rows;
            }
            picker.update(cx, |p, cx| p.set_items(items, active, cx));
            // The focused theme may change at the same row (VS Code previews by item).
            if let Some(row) = active {
                self.preview_theme_row(row, cx);
            }
            return;
        }
        let (items, new_rows, active) = self.access_items(&query, cx);
        if let Some(QuickKind::Access(a)) = self.quick.as_mut().map(|q| &mut q.kind) {
            a.rows = new_rows;
        }
        picker.update(cx, |p, cx| p.set_items(items, active, cx));
        if let Some(row) = active {
            self.preview_access_row(row, cx);
        }
    }

    fn accept_quick_row(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(q) = &self.quick else { return };
        match &q.kind {
            QuickKind::Access(a) => {
                if let Some(row) = a.rows.get(row).cloned() {
                    self.accept_access_row(row, window, cx);
                }
            }
            QuickKind::Theme(_) => self.accept_theme_row(row, window, cx),
            QuickKind::IconTheme(_) => self.accept_icon_theme_row(row, window, cx),
            QuickKind::Input(_) => {}
            QuickKind::Extension(_) => self.exthost_quick_accepted(Some(row), window, cx),
            QuickKind::Branch(_) => self.accept_branch_row(row, window, cx),
            QuickKind::Language(_) => self.accept_language_row(row, window, cx),
            QuickKind::Sources(_) => self.accept_source_row(row, window, cx),
            QuickKind::Items(_) => self.accept_items_row(row, window, cx),
            QuickKind::Snippet(_) => self.accept_snippet_row(row, window, cx),
            QuickKind::Editors(pick) => {
                if let Some(picked) = pick.rows.get(row).copied() {
                    self.close_quick(window, cx);
                    self.activate_editor_row(picked, window, cx);
                }
            }
            QuickKind::OpenRecent { entries, rows } => {
                let Some(&ix) = rows.get(row) else { return };
                let entry = entries[ix].clone();
                self.close_quick(window, cx);
                if !entry.path.exists() {
                    // VS Code drops a recent entry that no longer exists when it is picked.
                    folder::update_storage(cx, |s| s.remove_recent(&entry.path));
                    // The pick goes through `openWindow`, whose message box says so.
                    self.show_dialog(
                        crate::open_paths::path_missing_dialog(&entry.path),
                        window,
                        cx,
                    )
                    .detach();
                    cx.notify();
                    return;
                }
                self.open_file_or_folder(entry.path, window, cx);
            }
        }
    }

    /// An input box (`showInputBox`): `placeholder` in the box, `prompt` under it.
    pub fn show_input_box(
        &mut self,
        placeholder: &str,
        prompt: &str,
        purpose: InputPurpose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_quick(placeholder, QuickKind::Input(purpose), window, cx);
        let message = format!("{prompt} (Press 'Enter' to confirm or 'Escape' to cancel)");
        if let Some(q) = &self.quick {
            q.picker.update(cx, |p, cx| {
                p.set_input_box(true, cx);
                p.set_message(Some(message), cx);
            });
        }
    }

    /// Put `text` in the open quick input's box, selected (an input box's `value`).
    pub(crate) fn set_quick_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(q) = &self.quick {
            let text = text.to_string();
            q.picker.update(cx, |p, cx| {
                p.set_query(text, cx);
                p.select_query(cx);
            });
        }
    }

    /// git-base's `pickRemoteSource` with no remote source providers: the box shows only its
    /// placeholder, and typing offers one row for the text.
    pub fn show_url_box(
        &mut self,
        purpose: InputPurpose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_quick(
            crate::git_remote::strings::URL_PLACEHOLDER,
            QuickKind::Input(purpose),
            window,
            cx,
        );
        if let Some(q) = &self.quick {
            q.picker.update(cx, |p, cx| p.set_input_box(true, cx));
        }
    }

    /// Enter in an input box: close it and use the text.
    fn submit_input(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let purpose = match self.quick.as_ref().map(|q| &q.kind) {
            Some(QuickKind::Input(purpose)) => purpose.clone(),
            _ => return,
        };
        self.close_quick(window, cx);
        match purpose {
            InputPurpose::CommitMessage { all, empty } => {
                self.run_commit(text, all, empty, window, cx)
            }
            InputPurpose::BranchName { from, .. } => self.create_branch(text, from, window, cx),
            InputPurpose::StashMessage {
                untracked,
                staged,
                then,
            } => self.stash_message_entered(text, untracked, staged, then, window, cx),
            InputPurpose::TagName => self.tag_name_entered(text, window, cx),
            InputPurpose::TagMessage { name } => self.tag_message_entered(name, text, window, cx),
            InputPurpose::CherryPickHash => self.cherry_pick_entered(text, window, cx),
            InputPurpose::RenameBranch { .. } => self.rename_branch_entered(text, window, cx),
            InputPurpose::RemoteUrl { then } => self.remote_url_entered(text, then, window, cx),
            InputPurpose::CloneUrl { recursive } => {
                self.clone_url_entered(&text, recursive, window, cx)
            }
            InputPurpose::RemoteName {
                url,
                existing,
                then,
            } => self.remote_name_entered(&text, url, &existing, then, window, cx),
            InputPurpose::TerminalName { id, reset_on_empty } => {
                self.terminal_name_entered(id, text, reset_on_empty, cx)
            }
            InputPurpose::TrustedPath { old } => {
                let text = text.trim();
                if !text.is_empty() {
                    self.edit_trusted_path(&old, PathBuf::from(text), window, cx);
                }
            }
        }
    }

    /// `workbench.action.openRecent` (Ctrl+R).
    pub fn open_recent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let storage = folder::storage(cx).cloned().unwrap_or_default();
        let current = self.folder.clone();
        let entries = storage
            .recent_folders
            .iter()
            .filter(|p| Some(*p) != current.as_ref())
            .map(|p| RecentEntry {
                path: p.clone(),
                is_folder: true,
            })
            .chain(storage.recent_files.iter().map(|p| RecentEntry {
                path: p.clone(),
                is_folder: false,
            }))
            .collect();
        self.show_quick(
            OPEN_RECENT_PLACEHOLDER,
            QuickKind::OpenRecent {
                entries,
                rows: Vec::new(),
            },
            window,
            cx,
        );
    }
}

/// Open Recent rows: name and `~`-relative parent folder, with the "folders & workspaces"
/// and "files" separators on each group's first row. A query filters them like VS Code's
/// plain quick pick (`matchOnDescription`, `sortByLabel`): label or description
/// [`matches_fuzzy`], label matches first by `compareAnything`, and no separators.
fn recent_items(
    entries: &[RecentEntry],
    query: &str,
    cx: &App,
) -> (Vec<QuickPickItem>, Vec<usize>) {
    let query = query.trim();
    let mut shown: Vec<(usize, QuickPickItem)> = Vec::new();
    for (ix, e) in entries.iter().enumerate() {
        let label = folder::folder_name(&e.path);
        let description = e.path.parent().map(folder::tildify).unwrap_or_default();
        let label_match = matches_fuzzy(query, &label);
        let description_match = matches_fuzzy(query, &description);
        if label_match.is_none() && description_match.is_none() {
            continue;
        }
        shown.push((
            ix,
            QuickPickItem {
                label_highlights: label_match.unwrap_or_default(),
                description_highlights: description_match.unwrap_or_default(),
                icon: if e.is_folder {
                    None
                } else {
                    file_glyph(&e.path, 13., cx)
                },
                label,
                description: Some(description),
                ..QuickPickItem::default()
            },
        ));
    }
    if query.is_empty() {
        let mut last_group = None;
        for (ix, item) in &mut shown {
            let is_folder = entries[*ix].is_folder;
            if last_group != Some(is_folder) {
                item.separator = Some(if is_folder {
                    "folders & workspaces".to_string()
                } else {
                    "files".to_string()
                });
            }
            last_group = Some(is_folder);
        }
    } else {
        // VS Code `compareEntries`: rows with a label match first, those by label.
        let lower = query.to_lowercase();
        shown.sort_by(|(_, a), (_, b)| {
            match (a.label_highlights.is_empty(), b.label_highlights.is_empty()) {
                (false, true) => std::cmp::Ordering::Less,
                (true, false) => std::cmp::Ordering::Greater,
                (true, true) => std::cmp::Ordering::Equal,
                (false, false) => compare_anything(&a.label, &b.label, &lower),
            }
        });
    }
    shown.into_iter().map(|(ix, item)| (item, ix)).unzip()
}
