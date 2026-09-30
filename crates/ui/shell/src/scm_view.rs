//! The Source Control view (`workbench.view.scm`): VS Code's welcome content while there is
//! no repository to show, else the repository's Changes view.
use crate::{
    globals::{Commands, ThemeExt},
    layout as l,
    scm::ScmStatus,
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{AnyElement, Context, HighlightStyle, InteractiveText, StyledText, div, prelude::*, px};
use std::ops::Range;

/// `view.workbench.scm.empty` without its Clone Repository line (there is no `git.clone`).
pub const SCM_EMPTY: &str = "In order to use Git features, you can open a folder containing a Git repository or clone from a URL.\n[Open Folder](command:vscode.openFolder)\nTo learn more about how to use Git and source control in VS Code [read our docs](https://aka.ms/vscode-scm).";
pub const SCM_FOLDER: &str = "The folder currently open doesn't have a Git repository. You can initialize a repository which will enable source control features powered by Git.\n[Initialize Repository](command:git.init?%5Btrue%5D)\nTo learn more about how to use Git and source control in VS Code [read our docs](https://aka.ms/vscode-scm).";
pub const SCM_PARENT: &str = "A Git repository was found in the parent folders of the workspace or the open file(s).\n[Open Repository](command:git.openRepositoriesInParentFolders)\nUse the [git.openRepositoryInParentFolders](command:workbench.action.openSettings?%5B%22git.openRepositoryInParentFolders%22%5D) setting to control whether Git repositories in parent folders of workspaces or open files are opened. To learn more [read our docs](https://aka.ms/vscode-git-repository-in-parent-folders).";
pub const SCM_MISSING: &str = "[Download Git for macOS](https://git-scm.com/download/mac)\nAfter installing, please [reload](command:workbench.action.reloadWindow) (or [troubleshoot](command:git.showOutput)). Additional source control providers can be installed [from the Marketplace](command:workbench.extensions.search?%22%40category%3A%5C%22scm%20providers%5C%22%22).";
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
            ScmStatus::Open { .. } => None,
        }
    }

    /// A link or button target: a web page opens in the browser, a command runs.
    fn open_welcome_target(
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
        let Some(message) = self.scm_welcome() else {
            return div()
                .debug_selector(|| "scm-view".into())
                .flex_1()
                .into_any_element();
        };
        self.render_scm_welcome(message, cx)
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
        let lines = parse_welcome(message);
        div()
            .debug_selector(|| "scm-welcome".into())
            .flex_1()
            .px(px(l::WELCOME_PADDING_X))
            .flex()
            .flex_col()
            .text_color(color(t, "sideBar.foreground"))
            .children(lines.into_iter().enumerate().map(|(i, line)| {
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
