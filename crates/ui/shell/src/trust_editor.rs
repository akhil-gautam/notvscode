//! The Manage Workspace Trust editor (VS Code's `WorkspaceTrustEditor`, class `M9`, input
//! `workbench.input.workspaceTrust`): a pinned tab with the shield, one instance per window.
//! It shows whether the window is trusted, what that means (two boxes, the current one
//! outlined) and the list of trusted folders, which can be added to, edited and deleted.
//!
//! [`model`] is the data (every string is the bundle's, see [`crate::trust::strings`]); the
//! [`TrustEditor`] view draws it and the [`Workbench`] methods below change the trust store.
use crate::{
    documents::{DocId, PaneDoc, PaneKind},
    folder::{self, update_storage},
    globals::ThemeExt,
    quick_input::InputPurpose,
    theme_ext::color,
    trust::strings,
    workbench::Workbench,
};
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Focusable, FontWeight,
    HighlightStyle, InteractiveText, KeyDownEvent, PathPromptOptions, StyledText, WeakEntity,
    Window, div, prelude::*, px, relative,
};
use nv_icons::{Icon, icon};
use nv_workspace::{OpenMode, TrustStore};
use std::{cmp::Ordering, path::PathBuf};

/// `.workspace-trust-editor` (workspaceTrustEditor.css).
pub mod metrics {
    pub const MAX_WIDTH: f32 = 1600.0;
    pub const PAD_TOP: f32 = 12.0;
    /// `.workspace-trust-header`: vertical, horizontal.
    pub const HEADER_PADDING: (f32, f32) = (16.0, 24.0);
    pub const TITLE_FONT: f32 = 24.0;
    pub const TITLE_LINE_HEIGHT: f32 = 32.0;
    pub const TITLE_ICON: f32 = 32.0;
    pub const DESCRIPTION_MAX_WIDTH: f32 = 600.0;
    pub const DESCRIPTION_LINE_HEIGHT: f32 = 20.0;
    pub const FEATURES_PADDING: f32 = 24.0;
    pub const FEATURES_GAP: f32 = 16.0;
    /// `.workspace-trust-limitations`: vertical, horizontal.
    pub const BOX_PADDING: (f32, f32) = (8.0, 36.0);
    pub const BOX_WIDTH_PERCENT: f32 = 50.0;
    pub const BOX_MAX_WIDTH: f32 = 400.0;
    pub const BOX_MIN_WIDTH: f32 = 250.0;
    pub const ITEM_FONT: f32 = 14.0;
    pub const ITEM_LINE_HEIGHT: f32 = 24.0;
    pub const ITEM_ICON: f32 = 16.0;
    pub const BOX_TITLE_FONT: f32 = 16.0;
    pub const BOX_TITLE_LINE_HEIGHT: f32 = 24.0;
    pub const BOX_TITLE_PADDING: f32 = 16.0;
    /// The trusted folders section: vertical, horizontal.
    pub const FOLDERS_PADDING: (f32, f32) = (24.0, 36.0);
    pub const FOLDERS_MARGIN_TOP: f32 = 8.0;
    pub const ROW_HEIGHT: f32 = 24.0;
    pub const HEADER_ROW_HEIGHT: f32 = 30.0;
    /// top, horizontal, bottom.
    pub const BUTTON_ROW_PADDING: (f32, f32, f32) = (5.0, 0.0, 10.0);
    pub const SELECTED_OUTLINE: f32 = 2.0;
    pub const SELECTED_OUTLINE_OFFSET: f32 = -2.0;
    /// The width the Host column takes.
    pub const HOST_COLUMN_WIDTH: f32 = 120.0;
    pub const ACTION_SIZE: f32 = 22.0;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeatureBox {
    pub title: String,
    pub subtitle: String,
    pub rows: Vec<String>,
    pub button: &'static str,
    /// The box of the current state (outlined).
    pub selected: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustedRow {
    pub host: &'static str,
    pub path: PathBuf,
    /// The entry that grants trust to the open folder (bold italic).
    pub emphasized: bool,
    pub aria_label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustEditorModel {
    pub trusted: bool,
    /// The buttons work: trust is neither forced nor granted by a parent folder's entry.
    pub can_set: bool,
    pub forced: bool,
    pub via_parent: bool,
    pub title: String,
    pub description: Vec<String>,
    pub reason: Option<String>,
    pub trust_box: FeatureBox,
    pub distrust_box: FeatureBox,
    pub folders_title: String,
    pub folders_description: String,
    pub rows: Vec<TrustedRow>,
}

/// The pane's kind, for `open_pane`.
pub fn kind() -> PaneKind {
    PaneKind::WorkspaceTrust
}

/// ICU-like ordering for paths (`localeCompare`): letters compare without case first, then a
/// lower case letter sorts before its capital.
fn locale_compare(a: &str, b: &str) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| b.cmp(a))
}

/// The editor's data for the window as it is now.
pub fn model(wb: &Workbench, cx: &App) -> TrustEditorModel {
    let empty = TrustStore::default();
    let store = folder::storage(cx)
        .map(|s| &s.workspace_trust)
        .unwrap_or(&empty);
    let folders = wb.trust_folders();
    let window = folders.is_empty();
    let trusted = wb.is_workspace_trusted();
    let forced = wb.trust.forced().is_some() || !wb.is_workspace_trust_enabled();
    let can_set = !forced && store.can_set_workspace_trust(&folders, wb.trust.forced());
    // A folder that is trusted, with an entry that is a parent of it and none of its own.
    let matching: Option<PathBuf> = folders
        .first()
        .and_then(|f| store.matching_entry(f).map(|m| (f, m)))
        .map(|(_, m)| m.to_path_buf());
    let via_parent = trusted
        && !forced
        && match (folders.first(), &matching) {
            (Some(folder), Some(entry)) => entry != folder,
            _ => false,
        };
    let pick = |folder_text: &'static str, window_text: &'static str| {
        if window { window_text } else { folder_text }
    };

    let (title, description) = if trusted {
        let title = if forced {
            strings::TRUSTED_TITLE_FORCED
        } else {
            pick(strings::TRUSTED_TITLE_FOLDER, strings::TRUSTED_TITLE_WINDOW)
        };
        (
            title.to_string(),
            vec![strings::TRUSTED_DESCRIPTION.to_string()],
        )
    } else {
        (
            strings::RESTRICTED_TITLE.to_string(),
            vec![
                strings::RESTRICTED_DESCRIPTION.replace("{0}", strings::APP_NAME),
                strings::RESTRICTED_CONFIGURE.replace("{0}", "command:workbench.trust.configure"),
            ],
        )
    };
    let reason = if forced {
        Some(strings::TRUSTED_BY_NATURE.to_string())
    } else if via_parent {
        Some(strings::TRUSTED_VIA_PARENT_FOLDER.to_string())
    } else {
        None
    };

    let count = nv_settings::restricted_count_for_ui();
    let settings_row = if count > 0 {
        strings::DISTRUST_ROW_SETTINGS
            .replace("{0}", &count.to_string())
            .replace("{1}", "command:workbench.trust.configure")
    } else {
        strings::DISTRUST_ROW_SETTINGS_UNKNOWN.to_string()
    };
    let trust_box = FeatureBox {
        title: pick(
            strings::TRUST_BOX_TITLE_FOLDER,
            strings::TRUST_BOX_TITLE_WINDOW,
        )
        .to_string(),
        subtitle: pick(
            strings::TRUST_BOX_SUBTITLE_FOLDER,
            strings::TRUST_BOX_SUBTITLE_WINDOW,
        )
        .to_string(),
        rows: vec![
            strings::TRUST_ROW_TASKS.to_string(),
            strings::TRUST_ROW_DEBUG.to_string(),
            strings::TRUST_ROW_SETTINGS.to_string(),
        ],
        button: strings::TRUST_BUTTON,
        selected: trusted,
    };
    let distrust_box = FeatureBox {
        title: strings::DISTRUST_BOX_TITLE.to_string(),
        subtitle: pick(
            strings::DISTRUST_BOX_SUBTITLE_FOLDER,
            strings::DISTRUST_BOX_SUBTITLE_WINDOW,
        )
        .to_string(),
        rows: vec![
            strings::DISTRUST_ROW_TASKS.to_string(),
            strings::DISTRUST_ROW_DEBUG.to_string(),
            settings_row,
        ],
        button: strings::DISTRUST_BUTTON,
        selected: !trusted,
    };

    // Workspace files (`.code-workspace`) sort after folders, then by path.
    let mut paths = store.trusted_paths();
    paths.sort_by(|a, b| {
        let workspace = |p: &PathBuf| p.extension().is_some_and(|e| e == "code-workspace");
        workspace(a)
            .cmp(&workspace(b))
            .then_with(|| locale_compare(&a.to_string_lossy(), &b.to_string_lossy()))
    });
    let rows: Vec<TrustedRow> = paths
        .into_iter()
        .map(|path| TrustedRow {
            host: strings::HOST_LOCAL,
            emphasized: matching.as_ref() == Some(&path),
            aria_label: strings::ROW_ARIA.replace("{0}", &path.to_string_lossy()),
            path,
        })
        .collect();
    let folders_description = if rows.is_empty() {
        strings::FOLDERS_EMPTY
    } else {
        strings::FOLDERS_DESCRIPTION
    };
    TrustEditorModel {
        trusted,
        can_set,
        forced,
        via_parent,
        title,
        description,
        reason,
        trust_box,
        distrust_box,
        folders_title: strings::FOLDERS_TITLE.to_string(),
        folders_description: folders_description.to_string(),
        rows,
    }
}

// The changes the editor makes.

impl Workbench {
    /// `workbench.trust.manage`: the editor's tab (the one already open, else a new pinned
    /// one), focused.
    pub fn open_pane(
        &mut self,
        kind: PaneKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DocId {
        self.open_pane_as(kind, OpenMode::Pinned, window, cx)
    }

    /// [`Workbench::open_pane`] in `mode`: the Welcome page opens as a preview tab at startup
    /// (`pinned: false`), which the next file replaces.
    pub fn open_pane_as(
        &mut self,
        kind: PaneKind,
        mode: OpenMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DocId {
        if let Some(id) = self
            .documents
            .iter()
            .find(|d| d.pane.as_ref().is_some_and(|p| p.kind == kind))
            .map(|d| d.id)
        {
            self.show_document(id, mode, window, cx);
            return id;
        }
        let (view, focus) = match kind {
            PaneKind::WorkspaceTrust => {
                let wb = cx.entity().downgrade();
                let model = model(self, cx);
                let editor = cx.new(|cx| TrustEditor::new(wb, model, cx));
                let focus = editor.focus_handle(cx);
                (editor.into(), focus)
            }
            PaneKind::Settings => {
                let wb = cx.entity().downgrade();
                let store = self.settings.clone();
                let trusted = self.is_workspace_trusted();
                let folder = self.folder.clone();
                let editor = cx.new(|cx| {
                    crate::settings_editor::SettingsEditor::new(
                        wb, store, trusted, folder, window, cx,
                    )
                });
                let focus = editor.focus_handle(cx);
                (editor.into(), focus)
            }
            PaneKind::Keybindings => {
                let wb = cx.entity().downgrade();
                let model = std::rc::Rc::new(self.keybindings_model(cx));
                let editor = cx.new(|cx| {
                    crate::keybindings_editor::KeybindingsEditor::new(wb, model, window, cx)
                });
                let focus = editor.focus_handle(cx);
                (editor.into(), focus)
            }
            PaneKind::Welcome => {
                let wb = cx.entity().downgrade();
                let page = cx.new(|cx| crate::welcome::WelcomePage::new(wb, cx));
                let focus = page.focus_handle(cx);
                (page.into(), focus)
            }
            PaneKind::Git => {
                let wb = cx.entity();
                let tab = cx.new(|cx| crate::git_tab::GitTab::new(wb, window, cx));
                let focus = tab.focus_handle(cx);
                (tab.into(), focus)
            }
            // Made with what they show (`insert_pane`).
            PaneKind::Page(_) | PaneKind::Extension(_) => return 0,
        };
        let pane = PaneDoc { kind, view, focus };
        let id = self.insert_pane(pane, None, mode, window, cx);
        self.focus_active_editor(window, cx);
        id
    }

    /// A new tab that shows `pane`, named `name` or as its kind is.
    pub(crate) fn insert_pane(
        &mut self,
        pane: PaneDoc,
        name: Option<&str>,
        mode: OpenMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DocId {
        // The tab needs a document: an empty read-only one stands behind the pane.
        let editor = nv_editor::Editor::new(
            nv_text::Buffer::new(""),
            None,
            nv_editor::EditorOptions {
                read_only: true,
                ..Default::default()
            },
        );
        let id = self.insert_document(
            None,
            None,
            editor,
            nv_fs::FileMeta::new_utf8(nv_text::LineEnding::Lf),
            window,
            cx,
        );
        if let Some(doc) = self.doc_mut(id) {
            doc.pane = Some(pane);
            doc.virtual_name = name.map(str::to_string);
        }
        self.refresh_name(id, cx);
        let replaced = self.groups.open(id, mode, None);
        self.drop_unshown(replaced);
        id
    }

    fn trust_editor_view(&self) -> Option<Entity<TrustEditor>> {
        self.documents
            .iter()
            .filter_map(|d| d.pane.as_ref())
            .find(|p| p.kind == PaneKind::WorkspaceTrust)
            .and_then(|p| p.view.clone().downcast::<TrustEditor>().ok())
    }

    /// The trust changed in some way: the open editor shows the new state.
    pub(crate) fn sync_trust_editor(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.trust_editor_view() else {
            return;
        };
        let model = model(self, cx);
        view.update(cx, |editor, cx| {
            editor.model = model;
            cx.notify();
        });
    }

    /// Whether the user may change the trust of this window (not forced, not granted by a
    /// parent folder's entry).
    fn can_set_trust(&self, cx: &App) -> bool {
        model(self, cx).can_set
    }

    /// The Trust and Don't Trust buttons.
    pub fn trust_editor_set(&mut self, trusted: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_set_trust(cx) {
            return;
        }
        self.set_workspace_trust(trusted, window, cx);
    }

    /// Cmd+Enter in the editor.
    pub fn trust_editor_toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let trusted = self.is_workspace_trusted();
        self.trust_editor_set(!trusted, window, cx);
    }

    /// Add Folder: trust `path` (absolute; a relative one is refused with a message).
    pub fn add_trusted_folder(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.absolute_trust_path(path) else {
            return;
        };
        update_storage(cx, |s| s.workspace_trust.set_paths_trust(&[path], true));
        self.refresh_trust(window, cx);
    }

    /// Edit Path: `old` becomes `new` (absolute).
    pub fn edit_trusted_path(
        &mut self,
        old: &std::path::Path,
        new: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(new) = self.absolute_trust_path(new) else {
            return;
        };
        let old = old.to_path_buf();
        update_storage(cx, |s| {
            s.workspace_trust.set_paths_trust(&[old], false);
            s.workspace_trust.set_paths_trust(&[new], true);
        });
        self.refresh_trust(window, cx);
    }

    /// Delete Path.
    pub fn delete_trusted_path(
        &mut self,
        path: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = path.to_path_buf();
        update_storage(cx, |s| s.workspace_trust.set_paths_trust(&[path], false));
        self.refresh_trust(window, cx);
    }

    /// A path from the editor: absolute, with the store's lexical clean-up, else a message.
    fn absolute_trust_path(&mut self, path: PathBuf) -> Option<PathBuf> {
        if !path.is_absolute() {
            self.show_error(format!("The path must be absolute: {}", path.display()));
            return None;
        }
        // The window's trust is looked up by real path (`evaluate`), so a symlinked or
        // aliased entry would never match: store the real path when there is one.
        Some(path.canonicalize().unwrap_or(path))
    }

    /// The Add Folder button and Open File Picker: the folder panel; the answer is trusted,
    /// or replaces `replacing`.
    pub fn pick_trusted_folder(
        &mut self,
        replacing: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(strings::PICKER_OPEN_LABEL.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            crate::documents::update_workbench(&this, cx, move |wb, window, cx| match replacing {
                Some(old) => wb.edit_trusted_path(&old, path, window, cx),
                None => wb.add_trusted_folder(path, window, cx),
            })
            .await;
        })
        .detach();
    }

    /// Edit Path: an input box with the new path; Enter replaces the entry.
    pub fn prompt_edit_trusted_path(
        &mut self,
        old: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let placeholder = old.to_string_lossy().into_owned();
        self.show_input_box(
            &placeholder,
            strings::EDIT_PATH,
            InputPurpose::TrustedPath { old },
            window,
            cx,
        );
    }
}

// The view.

pub struct TrustEditor {
    wb: WeakEntity<Workbench>,
    pub(crate) model: TrustEditorModel,
    focus: FocusHandle,
}

impl TrustEditor {
    fn new(wb: WeakEntity<Workbench>, model: TrustEditorModel, cx: &mut Context<Self>) -> Self {
        Self {
            wb,
            model,
            focus: cx.focus_handle(),
        }
    }

    /// Run `f` on the workbench once this event is handled: the workbench updates the editor
    /// (its model changed), which may not happen while the editor handles the click.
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

impl Focusable for TrustEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// A line of text with `[label](target)` links; a link opens in the browser, or runs its
/// command.
fn rich_line(
    id: &'static str,
    markdown: &str,
    ix: usize,
    link: HighlightStyle,
    wb: &WeakEntity<Workbench>,
) -> AnyElement {
    use crate::scm_view::{WelcomeLine, parse_welcome};
    let (text, links) = match parse_welcome(markdown).into_iter().next() {
        Some(WelcomeLine::Text { text, links }) => (text, links),
        Some(WelcomeLine::Button { label, target }) => {
            let len = label.len();
            (label, vec![(0..len, target)])
        }
        None => (String::new(), Vec::new()),
    };
    let styled =
        StyledText::new(text).with_highlights(links.iter().map(|(r, _)| (r.clone(), link)));
    let ranges = links.iter().map(|(r, _)| r.clone()).collect();
    let targets: Vec<String> = links.into_iter().map(|(_, t)| t).collect();
    let wb = wb.clone();
    InteractiveText::new((id, ix), styled)
        .on_click(ranges, move |at, window, cx| {
            let Some(target) = targets.get(at).cloned() else {
                return;
            };
            if let Some(wb) = wb.upgrade() {
                wb.update(cx, |wb, cx| wb.open_welcome_target(&target, window, cx));
            }
        })
        .into_any_element()
}

impl gpui::Render for TrustEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use metrics as m;
        let m_ = self.model.clone();
        let t = cx.theme();
        let editor_bg = color(t, "editor.background");
        let fg = color(t, "foreground");
        let muted = color(t, "descriptionForeground");
        let border = color(t, "editorWidget.border");
        let focus_border = color(t, "focusBorder");
        let link = HighlightStyle {
            color: Some(color(t, "textLink.foreground")),
            ..HighlightStyle::default()
        };
        let button_bg = color(t, "button.background");
        let button_fg = color(t, "button.foreground");
        let button_hover = color(t, "button.hoverBackground");
        let hover = color(t, "list.hoverBackground");
        let icon_fg = color(t, "icon.foreground");
        let can_set = m_.can_set;
        let wb = self.wb.clone();

        let button = |id: &'static str, label: &'static str, enabled: bool| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .px(px(14.))
                .py(px(4.))
                .rounded(px(2.))
                .flex()
                .justify_center()
                .bg(button_bg)
                .text_color(button_fg)
                .when(enabled, |d| {
                    d.cursor_pointer().hover(|s| s.bg(button_hover))
                })
                .when(!enabled, |d| d.opacity(0.4))
                .child(label)
        };

        let header = div()
            .id("trust-editor-header")
            .debug_selector(|| "trust-editor-header".into())
            .flex()
            .flex_col()
            .items_center()
            .px(px(m::HEADER_PADDING.1))
            .py(px(m::HEADER_PADDING.0))
            .child(icon(Icon::Shield, px(m::TITLE_ICON), icon_fg))
            .child(
                div()
                    .text_size(px(m::TITLE_FONT))
                    .line_height(px(m::TITLE_LINE_HEIGHT))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(m_.title.clone()),
            )
            .child(
                div()
                    .max_w(px(m::DESCRIPTION_MAX_WIDTH))
                    .text_center()
                    .line_height(px(m::DESCRIPTION_LINE_HEIGHT))
                    .text_color(muted)
                    .children(m_.description.iter().enumerate().map(|(i, line)| {
                        rich_line("trust-editor-description", line, i, link, &wb)
                    })),
            )
            .when_some(m_.reason.clone(), |d, reason| {
                d.child(
                    div()
                        .mt(px(8.))
                        .max_w(px(m::DESCRIPTION_MAX_WIDTH))
                        .text_center()
                        .line_height(px(m::DESCRIPTION_LINE_HEIGHT))
                        .text_color(muted)
                        .child(reason),
                )
            });

        let feature_box = |id: &'static str,
                           button_id: &'static str,
                           b: FeatureBox,
                           good: bool,
                           trust: bool,
                           cx: &mut Context<Self>| {
            let row_icon = if good { Icon::Check } else { Icon::Close };
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .relative()
                .w(relative(m::BOX_WIDTH_PERCENT / 100.))
                .max_w(px(m::BOX_MAX_WIDTH))
                .min_w(px(m::BOX_MIN_WIDTH))
                .flex()
                .flex_col()
                .border_1()
                .border_color(border)
                .rounded(px(crate::layout::tokens::RADIUS_MEDIUM))
                .px(px(m::BOX_PADDING.1))
                .py(px(m::BOX_PADDING.0))
                .child(
                    div()
                        .py(px(m::BOX_TITLE_PADDING))
                        .text_size(px(m::BOX_TITLE_FONT))
                        .line_height(px(m::BOX_TITLE_LINE_HEIGHT))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(b.title),
                )
                .child(div().text_color(muted).child(b.subtitle))
                .children(b.rows.into_iter().enumerate().map(|(i, row)| {
                    div()
                        .flex()
                        .items_start()
                        .gap(px(6.))
                        .text_size(px(m::ITEM_FONT))
                        .line_height(px(m::ITEM_LINE_HEIGHT))
                        .child(
                            div()
                                .h(px(m::ITEM_LINE_HEIGHT))
                                .flex()
                                .items_center()
                                .child(icon(row_icon, px(m::ITEM_ICON), icon_fg)),
                        )
                        .child(rich_line("trust-editor-row-text", &row, i, link, &wb))
                }))
                .child(
                    div()
                        .pt(px(m::BUTTON_ROW_PADDING.0))
                        .px(px(m::BUTTON_ROW_PADDING.1))
                        .pb(px(m::BUTTON_ROW_PADDING.2))
                        .flex()
                        .child(button(button_id, b.button, can_set).when(can_set, |d| {
                            d.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.act(cx, window, move |wb, window, cx| {
                                    wb.trust_editor_set(trust, window, cx)
                                });
                            }))
                        })),
                )
                .when(b.selected, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .right_0()
                            .bottom_0()
                            .rounded(px(crate::layout::tokens::RADIUS_MEDIUM))
                            .border(px(m::SELECTED_OUTLINE))
                            .border_color(focus_border),
                    )
                })
        };
        let features = div()
            .p(px(m::FEATURES_PADDING))
            .flex()
            .gap(px(m::FEATURES_GAP))
            .justify_center()
            .child(feature_box(
                "trust-editor-trust-box",
                "trust-editor-trust-button",
                m_.trust_box.clone(),
                true,
                true,
                cx,
            ))
            .child(feature_box(
                "trust-editor-distrust-box",
                "trust-editor-distrust-button",
                m_.distrust_box.clone(),
                false,
                false,
                cx,
            ));

        let action = |id: String, glyph: Icon| {
            div()
                .id(gpui::SharedString::from(id.clone()))
                .debug_selector(move || id.clone())
                .flex_none()
                .size(px(m::ACTION_SIZE))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .cursor_pointer()
                .hover(|s| s.bg(hover))
                .child(icon(glyph, px(16.), icon_fg))
        };
        let rows = m_.rows.iter().cloned().enumerate().map(|(i, row)| {
            let (edit_path, pick_path, delete_path) =
                (row.path.clone(), row.path.clone(), row.path.clone());
            div()
                .id(("trust-editor-row", i))
                .debug_selector(move || format!("trust-editor-row-{i}"))
                .h(px(m::ROW_HEIGHT))
                .flex()
                .items_center()
                .hover(|s| s.bg(hover))
                .child(
                    div()
                        .w(px(m::HOST_COLUMN_WIDTH))
                        .flex_none()
                        .child(row.host),
                )
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .when(row.emphasized, |d| d.font_weight(FontWeight::BOLD).italic())
                        .child(row.path.to_string_lossy().into_owned()),
                )
                .child(
                    div()
                        .flex()
                        .child(
                            action(format!("trust-editor-edit-{i}"), Icon::Edit).on_click(
                                cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    let path = edit_path.clone();
                                    this.act(cx, window, move |wb, window, cx| {
                                        wb.prompt_edit_trusted_path(path, window, cx)
                                    });
                                }),
                            ),
                        )
                        .child(
                            action(format!("trust-editor-pick-{i}"), Icon::FolderOpened).on_click(
                                cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    let path = pick_path.clone();
                                    this.act(cx, window, move |wb, window, cx| {
                                        wb.pick_trusted_folder(Some(path), window, cx)
                                    });
                                }),
                            ),
                        )
                        .child(
                            action(format!("trust-editor-delete-{i}"), Icon::Trash).on_click(
                                cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    let path = delete_path.clone();
                                    this.act(cx, window, move |wb, window, cx| {
                                        wb.delete_trusted_path(&path, window, cx)
                                    });
                                }),
                            ),
                        ),
                )
        });
        let folders = div()
            .id("trust-editor-folders")
            .debug_selector(|| "trust-editor-folders".into())
            .mt(px(m::FOLDERS_MARGIN_TOP))
            .px(px(m::FOLDERS_PADDING.1))
            .py(px(m::FOLDERS_PADDING.0))
            .border_t_1()
            .border_color(border)
            .flex()
            .flex_col()
            .child(
                div()
                    .text_size(px(m::BOX_TITLE_FONT))
                    .line_height(px(m::BOX_TITLE_LINE_HEIGHT))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(m_.folders_title.clone()),
            )
            .child(
                div()
                    .py(px(4.))
                    .text_color(muted)
                    .child(m_.folders_description.clone()),
            )
            .when(!m_.rows.is_empty(), |d| {
                d.child(
                    div()
                        .h(px(m::HEADER_ROW_HEIGHT))
                        .flex()
                        .items_center()
                        .font_weight(FontWeight::SEMIBOLD)
                        .border_b_1()
                        .border_color(border)
                        .child(
                            div()
                                .w(px(m::HOST_COLUMN_WIDTH))
                                .flex_none()
                                .child(strings::COLUMN_HOST),
                        )
                        .child(div().flex_1().child(strings::COLUMN_PATH)),
                )
                .children(rows)
            })
            .child(
                div()
                    .pt(px(m::BUTTON_ROW_PADDING.0 + 8.))
                    .pb(px(m::BUTTON_ROW_PADDING.2))
                    .flex()
                    .child(
                        button("trust-editor-add-folder", strings::ADD_FOLDER, true).on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.act(cx, window, move |wb, window, cx| {
                                    wb.pick_trusted_folder(None, window, cx)
                                });
                            }),
                        ),
                    ),
            );

        div()
            .id("trust-editor")
            .debug_selector(|| "trust-editor".into())
            .key_context("WorkspaceTrustEditor")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let ks = &ev.keystroke;
                if ks.modifiers.platform && !ks.modifiers.shift && ks.key == "enter" {
                    this.act(cx, window, move |wb, window, cx| {
                        wb.trust_editor_toggle(window, cx)
                    });
                    cx.stop_propagation();
                }
            }))
            .size_full()
            .overflow_y_scroll()
            .bg(editor_bg)
            .text_color(fg)
            .text_size(px(m::ITEM_FONT))
            .child(
                div()
                    .w_full()
                    .max_w(px(m::MAX_WIDTH))
                    .mx_auto()
                    .pt(px(m::PAD_TOP))
                    .child(header)
                    .child(features)
                    .child(folders),
            )
    }
}
