//! The Source Control view (`workbench.view.scm`): VS Code's welcome content while there is
//! no repository to show, else the repository's Changes view.
use crate::{
    file_icons::file_icon,
    globals::{Commands, ThemeExt},
    layout as l,
    scm::ScmStatus,
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{
    AnyElement, ClickEvent, Context, Entity, FocusHandle, Focusable, FontWeight, HighlightStyle,
    InteractiveText, SharedString, StyledText, Subscription, UniformListScrollHandle, Window, div,
    prelude::*, px, uniform_list,
};
use nv_icons::{Icon, icon};
use nv_scm::{GroupKind, Resource};
use nv_widgets::TextInput;
use nv_workspace::OpenMode;
use std::{collections::HashSet, ops::Range, path::PathBuf};

/// `view.workbench.scm.empty`. Its Clone Repository button is not drawn: there is no
/// `git.cloneRecursive` here.
pub const SCM_EMPTY: &str = "In order to use Git features, you can open a folder containing a Git repository or clone from a URL.\n[Open Folder](command:vscode.openFolder)\n[Clone Repository](command:git.cloneRecursive)\nTo learn more about how to use Git and source control in VS Code [read our docs](https://aka.ms/vscode-scm).";
pub const SCM_FOLDER: &str = "The folder currently open doesn't have a Git repository. You can initialize a repository which will enable source control features powered by Git.\n[Initialize Repository](command:git.init?%5Btrue%5D)\nTo learn more about how to use Git and source control in VS Code [read our docs](https://aka.ms/vscode-scm).";
pub const SCM_PARENT: &str = "A Git repository was found in the parent folders of the workspace or the open file(s).\n[Open Repository](command:git.openRepositoriesInParentFolders)\nUse the [git.openRepositoryInParentFolders](command:workbench.action.openSettings?%5B%22git.openRepositoryInParentFolders%22%5D) setting to control whether Git repositories in parent folders of workspaces or open files are opened. To learn more [read our docs](https://aka.ms/vscode-git-repository-in-parent-folders).";
pub const SCM_MISSING: &str = "[Download Git for macOS](https://git-scm.com/download/mac)\nAfter installing, please [reload](command:workbench.action.reloadWindow) (or [troubleshoot](command:git.showOutput)). Additional source control providers can be installed [from the Marketplace](command:workbench.extensions.search?%22%40category%3A%5C%22scm%20providers%5C%22%22).";
/// `view.workbench.scm.untrusted` (nls 21101, with the button of nls 21097).
pub const SCM_RESTRICTED: &str = "None of the registered source control providers work in Restricted Mode.\n[Manage Workspace Trust](command:workbench.trust.manage)";
pub const SCM_SCANNING: &str = "Scanning folder for Git repositories...";

/// A line of welcome content: VS Code draws a line that is only a link as a button, and
/// any other line as a paragraph with its links inline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WelcomeLine {
    Button {
        label: String,
        target: String,
    },
    Text {
        text: String,
        /// Each link's byte range in `text`, and its target.
        links: Vec<(Range<usize>, String)>,
    },
}

/// Split welcome markdown into lines of buttons and paragraphs (`[label](target)` links).
pub fn parse_welcome(message: &str) -> Vec<WelcomeLine> {
    message
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let (text, links) = parse_links(line.trim());
            match links.as_slice() {
                [(range, target)] if *range == (0..text.len()) => WelcomeLine::Button {
                    label: text,
                    target: target.clone(),
                },
                _ => WelcomeLine::Text { text, links },
            }
        })
        .collect()
}

fn parse_links(line: &str) -> (String, Vec<(Range<usize>, String)>) {
    let mut text = String::new();
    let mut links = Vec::new();
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let parsed = after.find("](").and_then(|close| {
            let target_start = close + 2;
            let end = after[target_start..].find(')')?;
            Some((close, target_start, target_start + end))
        });
        let Some((close, target_start, target_end)) = parsed else {
            break;
        };
        text.push_str(&rest[..open]);
        let start = text.len();
        text.push_str(&after[..close]);
        links.push((
            start..text.len(),
            after[target_start..target_end].to_string(),
        ));
        rest = &after[target_end + 1..];
    }
    text.push_str(rest);
    (text, links)
}

/// The workbench command a welcome link runs (`command:id?args`), if it is one here.
pub fn welcome_command(target: &str) -> Option<&str> {
    let id = target.strip_prefix("command:")?;
    let id = id.split('?').next().unwrap_or(id);
    Some(match id {
        "vscode.openFolder" => "workbench.action.files.openFolder",
        other => other,
    })
}

impl Workbench {
    /// The welcome message for the current state, or `None` with a repository open.
    fn scm_welcome(&self) -> Option<&'static str> {
        match &self.scm.status {
            ScmStatus::NoFolder => Some(SCM_EMPTY),
            ScmStatus::Scanning => Some(SCM_SCANNING),
            ScmStatus::NoRepository => Some(SCM_FOLDER),
            ScmStatus::ParentRepository(_) => Some(SCM_PARENT),
            ScmStatus::GitMissing => Some(SCM_MISSING),
            ScmStatus::Restricted => Some(SCM_RESTRICTED),
            ScmStatus::Open { .. } => None,
        }
    }

    /// A link or button target: a web page opens in the browser, a command runs.
    pub(crate) fn open_welcome_target(
        &mut self,
        target: &str,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if target.starts_with("https://") {
            cx.open_url(target);
        } else if let Some(id) = welcome_command(target) {
            let id = id.to_string();
            self.run_command(&id, window, cx);
        }
    }

    pub(crate) fn render_scm(&self, cx: &Context<Self>) -> AnyElement {
        match self.scm_welcome() {
            Some(message) => self.render_scm_welcome(message, cx),
            None => self.render_scm_changes(cx),
        }
    }

    fn render_scm_welcome(&self, message: &'static str, cx: &Context<Self>) -> AnyElement {
        let t = cx.theme();
        let commands = &cx.global::<Commands>().0;
        // A link to a command that does not exist here is plain text.
        let live = |target: &str| {
            target.starts_with("https://")
                || welcome_command(target).is_some_and(|id| commands.contains(id))
        };
        let link = HighlightStyle {
            color: Some(color(t, "textLink.foreground")),
            ..HighlightStyle::default()
        };
        // A button for a command that does not exist here is not drawn.
        let lines = parse_welcome(message)
            .into_iter()
            .filter(|line| match line {
                WelcomeLine::Button { target, .. } => live(target),
                WelcomeLine::Text { .. } => true,
            });
        div()
            .debug_selector(|| "scm-welcome".into())
            .flex_1()
            .px(px(l::WELCOME_PADDING_X))
            .flex()
            .flex_col()
            .text_color(color(t, "sideBar.foreground"))
            .children(lines.enumerate().map(|(i, line)| {
                let item = div().mt(px(l::WELCOME_GAP));
                match line {
                    WelcomeLine::Button { label, target } => item
                        .child(
                            div()
                                .id(("scm-welcome-button", i))
                                .debug_selector(move || format!("scm-welcome-button-{i}"))
                                .w_full()
                                .max_w(px(l::WELCOME_BUTTON_MAX_WIDTH))
                                .h(px(l::WELCOME_BUTTON_HEIGHT))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(l::WELCOME_BUTTON_RADIUS))
                                .bg(color(t, "button.background"))
                                .text_color(color(t, "button.foreground"))
                                .hover(|d| d.bg(color(t, "button.hoverBackground")))
                                .child(label)
                                .on_click(cx.listener(move |wb, _, window, cx| {
                                    wb.open_welcome_target(&target, window, cx)
                                })),
                        )
                        .into_any_element(),
                    WelcomeLine::Text { text, links } => {
                        let links: Vec<_> = links.into_iter().filter(|(_, t)| live(t)).collect();
                        let styled = StyledText::new(text)
                            .with_highlights(links.iter().map(|(r, _)| (r.clone(), link)));
                        let ranges = links.iter().map(|(r, _)| r.clone()).collect();
                        let targets: Vec<String> = links.into_iter().map(|(_, t)| t).collect();
                        let this = cx.entity().downgrade();
                        item.debug_selector(move || format!("scm-welcome-text-{i}"))
                            .child(
                                InteractiveText::new(("scm-welcome-text", i), styled).on_click(
                                    ranges,
                                    move |ix, window, cx| {
                                        let Some(target) = targets.get(ix).cloned() else {
                                            return;
                                        };
                                        if let Some(wb) = this.upgrade() {
                                            wb.update(cx, |wb, cx| {
                                                wb.open_welcome_target(&target, window, cx)
                                            });
                                        }
                                    },
                                ),
                            )
                            .into_any_element()
                    }
                }
            }))
            .into_any_element()
    }
}

/// The Changes view's widgets and list state, made the first time the view shows.
pub struct ScmView {
    /// The commit message input (`scm.inputBox`).
    pub input: Entity<TextInput>,
    pub(crate) list_focus: FocusHandle,
    pub(crate) list_focused: bool,
    pub(crate) input_focused: bool,
    pub collapsed: HashSet<GroupKind>,
    /// The selected row's file.
    pub selected: Option<(GroupKind, PathBuf)>,
    /// The group row that has the list's focus (the keyboard moves onto group rows too).
    pub selected_group: Option<GroupKind>,
    /// The row under the pointer (its actions show, as on the selected row).
    pub(crate) hovered: Option<usize>,
    pub(crate) scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

/// A row of the Changes list: a resource group, or a file in one (by its index there).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScmRow {
    Group(GroupKind),
    Resource(GroupKind, usize),
}

/// The keybinding label of `scm.acceptInput` (Cmd+Enter) on macOS.
const ACCEPT_INPUT_LABEL: &str = "\u{2318}Enter";

impl Workbench {
    pub(crate) fn ensure_scm_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.scm.view.is_some() {
            return;
        }
        let style = crate::search_view::input_style(cx);
        let input = cx.new(|cx| TextInput::new("", style, cx));
        let list_focus = cx.focus_handle();
        let input_focus = input.focus_handle(cx);
        let subscriptions = vec![
            cx.on_focus_in(&input_focus, window, |wb, _, cx| {
                if let Some(v) = &mut wb.scm.view {
                    v.input_focused = true;
                }
                cx.notify();
            }),
            cx.on_focus_out(&input_focus, window, |wb, _, _, cx| {
                if let Some(v) = &mut wb.scm.view {
                    v.input_focused = false;
                }
                cx.notify();
            }),
            cx.on_focus(&list_focus, window, |wb, _, cx| {
                if let Some(v) = &mut wb.scm.view {
                    v.list_focused = true;
                }
                cx.notify();
            }),
            cx.on_blur(&list_focus, window, |wb, _, cx| {
                if let Some(v) = &mut wb.scm.view {
                    v.list_focused = false;
                }
                cx.notify();
            }),
        ];
        self.scm.view = Some(ScmView {
            input,
            list_focus,
            list_focused: false,
            input_focused: false,
            collapsed: HashSet::new(),
            selected: None,
            selected_group: None,
            hovered: None,
            scroll: UniformListScrollHandle::new(),
            _subscriptions: subscriptions,
        });
        self.sync_scm_input(cx);
    }

    /// The commit input's placeholder (`updateInputBoxPlaceholder`).
    pub fn scm_placeholder(&self) -> String {
        let name = self
            .scm
            .state()
            .map(|s| s.head.short_name())
            .unwrap_or_default();
        if name.is_empty() {
            format!("Message ({ACCEPT_INPUT_LABEL} to commit)")
        } else {
            format!("Message ({ACCEPT_INPUT_LABEL} to commit on \"{name}\")")
        }
    }

    /// Show the current branch in the commit input's placeholder.
    pub(crate) fn sync_scm_input(&mut self, cx: &mut Context<Self>) {
        let placeholder = self.scm_placeholder();
        if let Some(v) = &self.scm.view {
            v.input
                .update(cx, |i, cx| i.set_placeholder(placeholder, cx));
        }
    }

    /// The Changes list: each group that shows (Merge and Staged only with files), then its
    /// files unless it is collapsed.
    pub fn scm_rows(&self) -> Vec<ScmRow> {
        let Some(state) = self.scm.state() else {
            return Vec::new();
        };
        let collapsed = self.scm.view.as_ref().map(|v| &v.collapsed);
        let mut rows = Vec::new();
        for kind in GroupKind::ALL {
            let files = state.group(kind);
            if files.is_empty() && kind.hide_when_empty() {
                continue;
            }
            rows.push(ScmRow::Group(kind));
            if collapsed.is_some_and(|c| c.contains(&kind)) {
                continue;
            }
            rows.extend((0..files.len()).map(|i| ScmRow::Resource(kind, i)));
        }
        rows
    }

    fn scm_resource(&self, kind: GroupKind, ix: usize) -> Option<&Resource> {
        self.scm.state()?.group(kind).get(ix)
    }

    /// A click on a row: a group collapses or expands; a file is selected and opens (a
    /// single click previews and keeps focus in the list, a double click pins).
    pub fn click_scm_row(
        &mut self,
        row: ScmRow,
        double: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(v) = &mut self.scm.view else { return };
        window.focus(&v.list_focus, cx);
        v.selected_group = None;
        match row {
            ScmRow::Group(kind) => {
                if !v.collapsed.remove(&kind) {
                    v.collapsed.insert(kind);
                }
                v.selected_group = Some(kind);
                v.selected = None;
            }
            ScmRow::Resource(kind, ix) => {
                let Some(r) = self.scm_resource(kind, ix).cloned() else {
                    return;
                };
                if let Some(v) = &mut self.scm.view {
                    v.selected = Some((kind, r.path.clone()));
                }
                // `scm.openDiffOnClick`: the change, else the file.
                let mode = if double {
                    OpenMode::Pinned
                } else {
                    OpenMode::Preview
                };
                self.preserve_focus = !double;
                self.open_resource(kind, r, mode, window, cx);
            }
        }
        cx.notify();
    }

    fn render_scm_changes(&self, cx: &Context<Self>) -> AnyElement {
        let t = cx.theme();
        let Some(v) = &self.scm.view else {
            return div().flex_1().into_any_element();
        };
        let has_changes = self.scm.state().is_some_and(|s| s.has_changes_to_commit());
        let header_fg = color(t, "sideBarSectionHeader.foreground");
        let header = div()
            .debug_selector(|| "scm-header".into())
            .flex_none()
            .h(px(l::PANE_HEADER_HEIGHT))
            .flex()
            .items_center()
            .text_size(px(l::PANE_HEADER_FONT))
            .font_weight(FontWeight::BOLD)
            .text_color(header_fg)
            .child(div().mx(px(l::PANE_HEADER_TWISTIE_MARGIN)).child(icon(
                Icon::ChevronDown,
                px(16.),
                header_fg,
            )))
            .child("CHANGES");
        let focused = v.input_focused;
        let input = div()
            .flex_none()
            .h(px(l::SCM_INPUT_ROW_HEIGHT))
            .pl(px(l::SCM_INPUT_PADDING_LEFT))
            .pr(px(l::LIST_ROW_INSET + l::SCM_ROW_PADDING_RIGHT))
            .flex()
            .items_center()
            .child(
                div()
                    .debug_selector(|| "scm-input".into())
                    .flex_1()
                    .min_w_0()
                    .h(px(l::SCM_INPUT_HEIGHT))
                    .flex()
                    .items_center()
                    .rounded(px(l::tokens::RADIUS_SMALL))
                    .bg(color(t, "input.background"))
                    .border_1()
                    .border_color(if focused {
                        color(t, "focusBorder")
                    } else {
                        color(t, "input.border")
                    })
                    .overflow_hidden()
                    .child(div().flex_1().min_w_0().child(v.input.clone())),
            );
        let action = self.scm_action_button();
        let commit_shown = self.scm_commit_button_shown();
        let commit_button = div()
            .flex_none()
            .h(px(l::SCM_BUTTON_ROW_HEIGHT))
            .pl(px(l::SCM_INPUT_PADDING_LEFT))
            .pr(px(l::LIST_ROW_INSET + l::SCM_ROW_PADDING_RIGHT))
            .flex()
            .items_center()
            .child(
                div()
                    .id("scm-commit-button")
                    .debug_selector(|| "scm-commit-button".into())
                    .flex_1()
                    .h(px(l::SCM_BUTTON_HEIGHT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(l::tokens::SPACING_4))
                    .rounded(px(l::tokens::RADIUS_SMALL))
                    .bg(color(t, "button.background"))
                    .text_color(color(t, "button.foreground"))
                    // `.monaco-button.disabled`: 0.4 opacity.
                    .when(!has_changes, |d| d.opacity(0.4))
                    .when(has_changes, |d| {
                        d.hover(|d| d.bg(color(t, "button.hoverBackground")))
                            .on_click(cx.listener(|wb, _, window, cx| wb.commit_scm(window, cx)))
                    })
                    .child(icon(
                        Icon::Check,
                        px(l::TOOLBAR_ICON),
                        color(t, "button.foreground"),
                    ))
                    .child("Commit"),
            );
        let button = match action {
            Some(a) => Some(self.render_scm_action_button(a, cx)),
            None if commit_shown => Some(commit_button.into_any_element()),
            None => None,
        };
        let count = self.scm_rows().len();
        let list = uniform_list(
            "scm-list",
            count,
            cx.processor(|wb: &mut Workbench, range: Range<usize>, _window, cx| {
                let rows = wb.scm_rows();
                range
                    .filter_map(|ix| Some(wb.render_scm_row(ix, *rows.get(ix)?, cx)))
                    .collect()
            }),
        )
        .track_scroll(&v.scroll)
        .flex_1();
        div()
            .id("scm-view")
            .debug_selector(|| "scm-view".into())
            .track_focus(&v.list_focus)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .relative()
            .child(header)
            .child(input)
            .children(button)
            .child(list)
            // `withProgress({location: SourceControl})`: a thin bar along the top of the view
            // while an operation runs.
            .when(self.scm_progress_shown(), |d| {
                d.child(
                    div()
                        .debug_selector(|| "scm-progress".into())
                        .absolute()
                        .top_0()
                        .left_0()
                        .w_full()
                        .h(px(2.))
                        .bg(color(t, "progressBar.background")),
                )
            })
            .into_any_element()
    }

    /// The Changes list has the keyboard focus (the Source Control view is showing).
    pub(crate) fn scm_list_focused(&self) -> bool {
        self.sidebar_visible
            && self.sidebar_view == crate::search_view::SidebarView::Scm
            && self.scm.view.as_ref().is_some_and(|v| v.list_focused)
    }

    /// The focused row of the Changes list: the selected file or group.
    fn scm_focused_row(&self, rows: &[ScmRow]) -> Option<usize> {
        let v = self.scm.view.as_ref()?;
        rows.iter().position(|row| match *row {
            ScmRow::Group(kind) => v.selected_group == Some(kind),
            ScmRow::Resource(kind, i) => v.selected.as_ref().is_some_and(|(k, path)| {
                *k == kind && self.scm_resource(kind, i).is_some_and(|r| &r.path == path)
            }),
        })
    }

    /// Put the focus on `row` (a move does not open the file; Enter does).
    fn scm_focus_row(&mut self, row: ScmRow, index: usize) {
        let path = match row {
            ScmRow::Resource(kind, i) => self.scm_resource(kind, i).map(|r| (kind, r.path.clone())),
            ScmRow::Group(_) => None,
        };
        let Some(v) = &mut self.scm.view else { return };
        match row {
            ScmRow::Group(kind) => {
                v.selected_group = Some(kind);
                v.selected = None;
            }
            ScmRow::Resource(..) => {
                v.selected_group = None;
                v.selected = path;
            }
        }
        v.scroll
            .scroll_to_item(index, gpui::ScrollStrategy::Nearest);
    }

    /// A `list.*` command on the Changes tree: moves over the group and file rows, Enter
    /// opens the file or folds the group, left and right fold and unfold a group (left on a
    /// file goes to its group).
    pub(crate) fn scm_list_command(
        &mut self,
        command: crate::lists::ListCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::lists::ListCommand as C;
        let rows = self.scm_rows();
        let current = self.scm_focused_row(&rows);
        match command {
            C::Move(mv) => {
                if let Some(ix) = crate::lists::move_row(current, rows.len(), mv) {
                    self.scm_focus_row(rows[ix], ix);
                }
            }
            C::Select | C::ToggleExpand => {
                if let Some(ix) = current {
                    self.click_scm_row(rows[ix], false, window, cx);
                    return;
                }
            }
            C::Expand | C::Collapse => {
                let Some(ix) = current else { return };
                match rows[ix] {
                    ScmRow::Group(kind) => {
                        if let Some(v) = &mut self.scm.view {
                            if command == C::Collapse {
                                v.collapsed.insert(kind);
                            } else {
                                v.collapsed.remove(&kind);
                            }
                        }
                    }
                    ScmRow::Resource(kind, _) if command == C::Collapse => {
                        if let Some(g) = rows.iter().position(|r| *r == ScmRow::Group(kind)) {
                            self.scm_focus_row(rows[g], g);
                        }
                    }
                    ScmRow::Resource(..) => {}
                }
            }
            C::CollapseAll => {
                if let Some(v) = &mut self.scm.view {
                    v.collapsed.extend(GroupKind::ALL);
                    // The focus follows onto the group of a file that is now hidden.
                    if let Some((kind, _)) = v.selected.take() {
                        v.selected_group = Some(kind);
                    }
                }
            }
            C::Clear => {
                if let Some(v) = &mut self.scm.view {
                    v.selected = None;
                    v.selected_group = None;
                }
            }
        }
        cx.notify();
    }

    /// The publish or sync button (`getPublishBranchActionButton`, `getSyncChangesActionButton`):
    /// the commit button's box with the button's title.
    fn render_scm_action_button(
        &self,
        button: crate::scm_sync::ActionButton,
        cx: &Context<Self>,
    ) -> AnyElement {
        use crate::statusbar::{TextPart, parse_icon_text};
        let t = cx.theme();
        let fg = color(t, "button.foreground");
        let command = button.command;
        let enabled = button.enabled;
        let tooltip = button.tooltip.clone();
        let parts = parse_icon_text(&button.title)
            .into_iter()
            .map(|part| match part {
                TextPart::Text(text) => {
                    SharedString::from(text.trim().to_string()).into_any_element()
                }
                TextPart::Icon(name) => {
                    // `$(sync~spin)`: the icon without its spin.
                    let base = name.split_once('~').map_or(name.as_str(), |(b, _)| b);
                    match Icon::by_name(base) {
                        Some(i) => icon(i, px(l::TOOLBAR_ICON), fg).into_any_element(),
                        None => SharedString::from(format!("$({name})")).into_any_element(),
                    }
                }
            });
        div()
            .flex_none()
            .h(px(l::SCM_BUTTON_ROW_HEIGHT))
            .pl(px(l::SCM_INPUT_PADDING_LEFT))
            .pr(px(l::LIST_ROW_INSET + l::SCM_ROW_PADDING_RIGHT))
            .flex()
            .items_center()
            .child(
                div()
                    .id("scm-action-button")
                    .debug_selector(|| "scm-action-button".into())
                    .flex_1()
                    .h(px(l::SCM_BUTTON_HEIGHT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(l::tokens::SPACING_4))
                    .rounded(px(l::tokens::RADIUS_SMALL))
                    .bg(color(t, "button.background"))
                    .text_color(fg)
                    .tooltip(move |_, cx| {
                        cx.new(|_| crate::code_actions::ReasonTip(tooltip.clone()))
                            .into()
                    })
                    .when(!enabled, |d| d.opacity(0.4))
                    .when(enabled, |d| {
                        d.hover(|d| d.bg(color(t, "button.hoverBackground")))
                            .on_click(cx.listener(move |wb, _, window, cx| {
                                wb.run_command(command, window, cx)
                            }))
                    })
                    .children(parts),
            )
            .into_any_element()
    }

    fn render_scm_row(
        &self,
        ix: usize,
        row: ScmRow,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let t = cx.theme();
        let fg = color(t, "sideBar.foreground");
        let view = self.scm.view.as_ref();
        let focused = view.is_some_and(|v| v.list_focused);
        let selected = match row {
            ScmRow::Resource(kind, i) => {
                let path = self.scm_resource(kind, i).map(|r| r.path.clone());
                path.is_some() && view.and_then(|v| v.selected.clone()) == path.map(|p| (kind, p))
            }
            ScmRow::Group(kind) => view.is_some_and(|v| v.selected_group == Some(kind)),
        };
        let base = div()
            .id(("scm-row", ix))
            .debug_selector(move || format!("scm-row-{ix}"))
            .h(px(l::LIST_ROW_HEIGHT))
            .mx(px(l::LIST_ROW_INSET))
            .pr(px(l::SCM_ROW_PADDING_RIGHT))
            .flex()
            .items_center()
            .rounded(px(l::LIST_ROW_RADIUS))
            .text_color(fg)
            .when(selected && focused, |d| {
                d.bg(color(t, "list.activeSelectionBackground"))
                    .text_color(color(t, "list.activeSelectionForeground"))
                    .border_1()
                    .border_color(color(t, "list.focusOutline"))
            })
            .when(selected && !focused, |d| {
                d.bg(color(t, "list.inactiveSelectionBackground"))
            })
            .when(!selected, |d| {
                d.hover(|d| d.bg(color(t, "list.hoverBackground")))
            })
            .on_click(cx.listener(move |wb, ev: &ClickEvent, window, cx| {
                wb.click_scm_row(row, ev.click_count() >= 2, window, cx)
            }))
            .on_hover(cx.listener(move |wb, hovered: &bool, _, cx| {
                if let Some(v) = &mut wb.scm.view {
                    if *hovered {
                        v.hovered = Some(ix);
                    } else if v.hovered == Some(ix) {
                        v.hovered = None;
                    }
                }
                cx.notify();
            }));
        let show_actions = selected || view.is_some_and(|v| v.hovered == Some(ix));
        match row {
            ScmRow::Group(kind) => {
                let count = self.scm.state().map_or(0, |s| s.group(kind).len());
                let collapsed = view.is_some_and(|v| v.collapsed.contains(&kind));
                base.child(
                    div()
                        .flex_none()
                        .w(px(l::TREE_TWISTIE_WIDTH))
                        .mr(px(l::TREE_TWISTIE_PADDING))
                        .flex()
                        .justify_center()
                        .child(icon(
                            if collapsed {
                                Icon::ChevronRight
                            } else {
                                Icon::ChevronDown
                            },
                            px(16.),
                            fg,
                        )),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(kind.label()),
                )
                .when(show_actions, |d| {
                    d.children(self.render_group_actions(ix, kind, cx))
                })
                .child(
                    div()
                        .debug_selector(move || format!("scm-count-{}", kind.id()))
                        .flex_none()
                        .ml(px(l::SCM_COUNT_MARGIN))
                        .min_w(px(l::BADGE_MIN_WIDTH))
                        .h(px(l::BADGE_HEIGHT))
                        .px(px(5.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(l::BADGE_HEIGHT / 2.))
                        .bg(color(t, "badge.background"))
                        .text_color(color(t, "badge.foreground"))
                        .text_size(px(11.))
                        .child(count.to_string()),
                )
            }
            ScmRow::Resource(kind, i) => {
                let Some(r) = self.scm_resource(kind, i) else {
                    return base;
                };
                let deco = color(t, r.status.color_key());
                let name = crate::folder::folder_name(&r.path);
                let root = self.scm.repository().map(|x| x.root().to_path_buf());
                let dir = r
                    .path
                    .parent()
                    .and_then(|p| p.strip_prefix(root.as_deref()?).ok())
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                let strike = r.status.strike_through();
                base.child(div().flex_none().w(px(l::TREE_INDENT)))
                    .child(
                        div()
                            .flex_none()
                            .w(px(l::TREE_TWISTIE_WIDTH))
                            .mr(px(l::TREE_TWISTIE_PADDING)),
                    )
                    .child(file_icon(&r.path, 13., fg, cx))
                    .child(
                        div()
                            .flex_none()
                            .text_color(deco)
                            .when(strike, |d| d.line_through())
                            .child(name),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .ml(px(l::SCM_DESCRIPTION_GAP))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(l::tokens::FONT_SIZE_BODY1 * 0.9))
                            .text_color(color(t, "descriptionForeground"))
                            .when(strike, |d| d.line_through())
                            .child(dir),
                    )
                    .when(show_actions, |d| {
                        d.children(self.render_resource_actions(ix, kind, r.clone(), cx))
                    })
                    .child(
                        div()
                            .debug_selector(move || format!("scm-letter-{ix}"))
                            .flex_none()
                            .w(px(l::SCM_LETTER_WIDTH))
                            .h(px(l::SCM_LETTER_WIDTH))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(l::SCM_LETTER_FONT))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(deco)
                            .child(r.status.letter()),
                    )
            }
        }
    }
}

impl Workbench {
    /// A row's inline action button (`.actions .action-label`: a 16px icon, 2px padding).
    fn scm_action(
        &self,
        id: String,
        i: Icon,
        cx: &Context<Self>,
        f: impl Fn(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        let t = cx.theme();
        let selector = id.clone();
        div()
            .id(SharedString::from(id))
            .debug_selector(move || selector.clone())
            .flex_none()
            .size(px(l::SCM_ACTION_SIZE))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(l::LIST_ROW_RADIUS))
            .hover(|d| d.bg(color(t, "toolbar.hoverBackground")))
            .child(icon(i, px(l::TOOLBAR_ICON), color(t, "icon.foreground")))
            .on_click(cx.listener(move |wb, _, window, cx| {
                cx.stop_propagation();
                f(wb, window, cx)
            }))
    }

    /// A group's inline actions (`scm/resourceGroup/context` `inline`).
    fn render_group_actions(
        &self,
        ix: usize,
        kind: GroupKind,
        cx: &Context<Self>,
    ) -> Vec<gpui::Stateful<gpui::Div>> {
        let id = |name: &str| format!("scm-row-{ix}-{name}");
        match kind {
            GroupKind::Merge => {
                vec![
                    self.scm_action(id("stage-all"), Icon::Add, cx, |wb, w, cx| {
                        wb.stage_group(GroupKind::Merge, w, cx)
                    }),
                ]
            }
            GroupKind::Index => {
                vec![
                    self.scm_action(id("unstage-all"), Icon::Remove, cx, |wb, w, cx| {
                        wb.unstage_all(w, cx)
                    }),
                ]
            }
            GroupKind::WorkingTree => vec![
                self.scm_action(id("discard-all"), Icon::Discard, cx, |wb, w, cx| {
                    wb.discard_all(w, cx)
                }),
                self.scm_action(id("stage-all"), Icon::Add, cx, |wb, w, cx| {
                    wb.stage_group(GroupKind::WorkingTree, w, cx)
                }),
            ],
        }
    }

    /// A file's inline actions (`scm/resourceState/context` `inline`): Open File, then
    /// Discard and Stage, Unstage, or Stage.
    fn render_resource_actions(
        &self,
        ix: usize,
        kind: GroupKind,
        r: Resource,
        cx: &Context<Self>,
    ) -> Vec<gpui::Stateful<gpui::Div>> {
        let id = |name: &str| format!("scm-row-{ix}-{name}");
        let one = move || vec![r.clone()];
        let mut actions = vec![{
            let one = one.clone();
            self.scm_action(id("open"), Icon::GoToFile, cx, move |wb, w, cx| {
                wb.open_scm_files(one(), w, cx)
            })
        }];
        match kind {
            GroupKind::WorkingTree => {
                let discard = one.clone();
                actions.push(self.scm_action(
                    id("discard"),
                    Icon::Discard,
                    cx,
                    move |wb, w, cx| wb.discard_resources(discard(), w, cx),
                ));
                actions.push(
                    self.scm_action(id("stage"), Icon::Add, cx, move |wb, w, cx| {
                        wb.stage_resources(one(), w, cx)
                    }),
                );
            }
            GroupKind::Merge => {
                actions.push(
                    self.scm_action(id("stage"), Icon::Add, cx, move |wb, w, cx| {
                        wb.stage_resources(one(), w, cx)
                    }),
                );
            }
            GroupKind::Index => {
                actions.push(
                    self.scm_action(id("unstage"), Icon::Remove, cx, move |wb, w, cx| {
                        wb.unstage_resources(one(), w, cx)
                    }),
                );
            }
        }
        actions
    }

    /// The side bar title's actions with a repository open (`scm/title` `navigation`):
    /// Commit and Refresh.
    pub(crate) fn render_scm_actions(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        if self.scm.repository().is_none() {
            return Vec::new();
        }
        let t = cx.theme();
        [
            ("scm-title-commit", Icon::Check, "git.commit"),
            ("scm-title-refresh", Icon::Refresh, "git.refresh"),
        ]
        .into_iter()
        .map(|(id, i, command)| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .size(px(l::TOOLBAR_BUTTON))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(l::LIST_ROW_RADIUS))
                .hover(|d| d.bg(color(t, "toolbar.hoverBackground")))
                .child(icon(i, px(l::TOOLBAR_ICON), color(t, "icon.foreground")))
                .on_click(cx.listener(move |wb, _, window, cx| wb.run_command(command, window, cx)))
                .into_any_element()
        })
        .chain(std::iter::once(
            div()
                .id("scm-title-more")
                .debug_selector(|| "scm-title-more".into())
                .relative()
                .size(px(l::TOOLBAR_BUTTON))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(l::LIST_ROW_RADIUS))
                .hover(|d| d.bg(color(t, "toolbar.hoverBackground")))
                .child(icon(
                    Icon::Ellipsis,
                    px(l::TOOLBAR_ICON),
                    color(t, "icon.foreground"),
                ))
                .child(self.track_bounds("scm-title-more", 0))
                .on_click(cx.listener(|wb, ev: &gpui::ClickEvent, window, cx| {
                    let anchor = wb.button_anchor("scm-title-more", 0, ev.position());
                    wb.show_scm_menu(anchor, window, cx)
                }))
                .into_any_element(),
        ))
        .collect()
    }

    /// The "..." menu of the view's title (`MenuId.SCMTitle`).
    pub(crate) fn show_scm_menu(
        &mut self,
        anchor: nv_widgets::context_menu::Rect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut keys = self.overflow_keys();
        self.write_scm_context(&mut keys);
        self.show_context_menu(
            crate::context_menus::MenuRequest {
                menu: crate::context_menus::SCM_TITLE,
                keys,
                args: nv_command::Args::none(),
                anchor,
                restore: crate::context_menus::Restore::Previous,
                label_arg: None,
                target: crate::context_menus::MenuTarget::Global,
            },
            window,
            cx,
        );
    }
}
