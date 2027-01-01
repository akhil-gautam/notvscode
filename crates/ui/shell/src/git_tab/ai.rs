//! What an AI agent is asked in the Git tab, and its answers, which stay with what they are
//! about until they are closed.
use super::{Act, GitTab, Pick};
use crate::{git_ai::Said, markdown_view::Node};
use gpui::{Context, Hsla, Task, Window};
use nv_scm::{
    Repository, ScmError,
    ask::{self, Group, prompts},
};
use std::{cell::RefCell, rc::Rc};

/// The name of the undo after a split: its changes go back to being uncommitted.
pub(super) const SPLIT: &str = "split";
/// Answers that are kept; the oldest goes first.
const KEPT: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AiJob {
    Explain,
    Review,
    Changelog,
    PullRequest,
    /// Sort the uncommitted changes into commits.
    Split,
}

impl AiJob {
    pub(super) fn button(self) -> &'static str {
        match self {
            AiJob::Explain => "Explain",
            AiJob::Review => "Review",
            AiJob::Changelog => "Changelog",
            AiJob::PullRequest => "Pull Request Text",
            AiJob::Split => "Split into Commits",
        }
    }

    pub(super) fn about(self) -> &'static str {
        match self {
            AiJob::Explain => "Have AI explain what this does and why",
            AiJob::Review => "Have AI look for bugs and risks in this",
            AiJob::Changelog => "Have AI write a changelog of these commits",
            AiJob::PullRequest => "Have AI write a title and a description for a pull request",
            AiJob::Split => "Have AI sort these changes into commits. You see them first",
        }
    }

    pub(super) fn title(self) -> &'static str {
        match self {
            AiJob::Explain => "Explanation",
            AiJob::Review => "Review",
            AiJob::Changelog => "Changelog",
            AiJob::PullRequest => "Pull Request",
            AiJob::Split => "Proposed Commits",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AiState {
    Working,
    Done,
    Failed(String),
}

type Drawn = Option<(Hsla, usize, Rc<Vec<Node>>)>;

/// An answer, or one that is on its way.
pub struct Told {
    pub job: AiJob,
    pub(super) pick: Pick,
    pub agent: String,
    pub text: String,
    pub state: AiState,
    /// The commits of a split, and the files the agent left out.
    pub split: Option<(Vec<Group>, Vec<String>)>,
    id: u64,
    /// The laid out text, for the color and the length it was laid out for.
    pub(super) drawn: RefCell<Drawn>,
    /// Dropped, it stops the agent.
    task: Option<Task<()>>,
}

/// A question, and the files a split is checked against.
fn question(repo: &Repository, job: AiJob, pick: &Pick) -> Result<(String, Vec<String>), ScmError> {
    let (what, change) = match pick {
        Pick::Working => ("these uncommitted changes", repo.working_text(true)?),
        Pick::Commit(hash) | Pick::Stash(hash) => {
            let from = repo.first_parent_or_empty(hash)?;
            let message = repo
                .commit_by_hash(hash)?
                .map_or(String::new(), |e| e.message);
            let text = repo.change_text(&from, hash, false)?;
            (
                "this commit",
                format!("Message:\n{}\n\n{text}", message.trim()),
            )
        }
        Pick::Compare(a, b) => {
            let from = repo.merge_base(a, b)?;
            let text = repo.change_text(&from, b, true)?;
            ("these commits", text)
        }
    };
    Ok(match job {
        AiJob::Explain => (prompts::explain(what, &change), Vec::new()),
        AiJob::Review => (prompts::review(what, &change), Vec::new()),
        AiJob::Changelog => (prompts::changelog(&change), Vec::new()),
        AiJob::PullRequest => (prompts::pull_request(&change), Vec::new()),
        AiJob::Split => {
            let files = repo.changed_paths()?;
            if files.is_empty() {
                let none = std::io::Error::other(crate::git_ai::strings::NOTHING);
                return Err(ScmError::Io(none));
            }
            let text = prompts::split(&change, &files, &repo.recent_subjects(10));
            (text, files)
        }
    })
}

/// A split as the text that is shown and copied.
fn split_text(groups: &[Group], left: &[String]) -> String {
    let mut out = String::new();
    for (n, g) in groups.iter().enumerate() {
        let (title, body) = g.message.split_once('\n').unwrap_or((&g.message, ""));
        out.push_str(&format!("**{}. {}**\n\n", n + 1, title.trim()));
        if !body.trim().is_empty() {
            out.push_str(&format!("{}\n\n", body.trim()));
        }
        for file in &g.files {
            out.push_str(&format!("- `{file}`\n"));
        }
        out.push('\n');
    }
    if !left.is_empty() {
        out.push_str("Not in any commit, so these stay uncommitted:\n\n");
        for file in left {
            out.push_str(&format!("- `{file}`\n"));
        }
    }
    out.trim_end().to_string()
}

impl GitTab {
    /// The answer about what is selected.
    pub fn told(&self) -> Option<&Told> {
        let pick = self.picked.as_ref()?;
        self.told.iter().rfind(|t| t.pick == *pick)
    }

    /// Asks about what is selected. Asking again asks anew.
    pub fn ask_ai(&mut self, job: AiJob, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pick) = self.picked.clone() else {
            return;
        };
        self.error = None;
        self.told_epoch += 1;
        let id = self.told_epoch;
        let tab = cx.entity().downgrade();
        self.on_workbench(window, cx, move |wb, window, cx| {
            let agent = match wb.ai_ready(window, cx) {
                Ok(agent) => agent,
                Err(why) => {
                    tab.update(cx, |tab, cx| {
                        tab.error = Some(why);
                        cx.notify();
                    })
                    .ok();
                    return;
                }
            };
            tab.update(cx, |tab, cx| {
                tab.told.retain(|t| t.pick != pick);
                if tab.told.len() >= KEPT {
                    tab.told.remove(0);
                }
                tab.told.push(Told {
                    job,
                    pick: pick.clone(),
                    agent,
                    text: String::new(),
                    state: AiState::Working,
                    split: None,
                    id,
                    drawn: RefCell::default(),
                    task: None,
                });
                cx.notify();
            })
            .ok();
            wb.run_git_read(
                move |repo| question(repo, job, &pick),
                move |wb, read, window, cx| {
                    // Closed meanwhile: nobody waits for the answer.
                    let waits = |tab: &GitTab| tab.told.iter().any(|t| t.id == id);
                    if !tab.read_with(cx, |tab, _| waits(tab)).unwrap_or(false) {
                        return;
                    }
                    let hears = tab.clone();
                    let asked = match read {
                        Ok((prompt, files)) => {
                            wb.ai_ask(&prompt, window, cx, move |_, said, _, cx| {
                                hears
                                    .update(cx, |tab, cx| tab.heard(id, said, &files, cx))
                                    .ok();
                            })
                        }
                        Err(e) => Err(super::actions::reason(&e)),
                    };
                    tab.update(cx, |tab, cx| match asked {
                        Ok(task) => {
                            if let Some(t) = tab.told.iter_mut().find(|t| t.id == id) {
                                t.task = Some(task);
                            }
                        }
                        Err(why) => tab.heard(id, Said::Done(Err(why)), &[], cx),
                    })
                    .ok();
                },
                window,
                cx,
            )
        });
    }

    fn heard(&mut self, id: u64, said: Said, files: &[String], cx: &mut Context<Self>) {
        let Some(t) = self.told.iter_mut().find(|t| t.id == id) else {
            return;
        };
        match said {
            // JSON is nothing to read.
            Said::More(_) if t.job == AiJob::Split => return,
            Said::More(text) => t.text = text,
            Said::Done(result) => {
                // It is the running one: dropping it here would stop it in its own call.
                if let Some(task) = t.task.take() {
                    task.detach();
                }
                let result = match (t.job, result) {
                    (AiJob::Split, Ok(text)) => ask::read_split(&text, files).map(|split| {
                        let text = split_text(&split.0, &split.1);
                        t.split = Some(split);
                        text
                    }),
                    (_, result) => result.map(|text| ask::clean(&text)),
                };
                match result {
                    Ok(text) => {
                        t.text = text;
                        t.state = AiState::Done;
                    }
                    Err(why) => t.state = AiState::Failed(why),
                }
            }
        }
        cx.notify();
    }

    /// Closes the answer about what is selected, and stops the agent if it is still at it.
    pub fn close_told(&mut self, cx: &mut Context<Self>) {
        let pick = self.picked.clone();
        self.told.retain(|t| Some(&t.pick) != pick.as_ref());
        cx.notify();
    }

    /// The files changed: an answer about them is of another time. One on its way goes on.
    pub(super) fn forget_working(&mut self) {
        self.told
            .retain(|t| t.pick != Pick::Working || t.state == AiState::Working);
    }

    /// Makes the commits that are shown.
    pub fn make_commits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((groups, _)) = self.told().and_then(|t| t.split.clone()) else {
            return;
        };
        if self.busy.is_some() {
            return;
        }
        self.close_told(cx);
        let n = groups.len();
        self.operate(
            format!("Making {n} commits"),
            Some(SPLIT),
            move |repo| repo.commit_groups(&groups).map(|_| None),
            window,
            cx,
        );
    }

    // ---- searching in one's own words --------------------------------------------------------

    /// Turns what is typed in the search box into a search, and runs it.
    pub fn find_with_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.finding.take().is_some() {
            cx.notify();
            return;
        }
        let words = self.search.read(cx).text().trim().to_string();
        if words.is_empty() {
            window.focus(&gpui::Focusable::focus_handle(self.search.read(cx), cx), cx);
            return;
        }
        self.error = None;
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        let tab = cx.entity().downgrade();
        self.on_workbench(window, cx, move |wb, window, cx| {
            let hears = tab.clone();
            let prompt = prompts::search(&words, &today);
            let asked = wb.ai_ask(&prompt, window, cx, move |_, said, window, cx| {
                if let Said::Done(result) = said {
                    hears
                        .update(cx, |tab, cx| tab.found(result, window, cx))
                        .ok();
                }
            });
            tab.update(cx, |tab, cx| {
                match asked {
                    Ok(task) => tab.finding = Some(task),
                    Err(why) => tab.error = Some(why),
                }
                cx.notify();
            })
            .ok();
        });
    }

    fn found(
        &mut self,
        result: Result<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(task) = self.finding.take() {
            task.detach();
        }
        match result {
            Ok(text) => {
                let text = ask::clean(&text);
                let line = text.lines().next().unwrap_or_default().trim().to_string();
                self.set_search(&line, window, cx);
            }
            Err(why) => self.error = Some(why),
        }
        cx.notify();
    }

    /// The AI rows of a commit's menu.
    pub(super) fn ai_items(pick: Pick) -> Vec<(String, Act)> {
        [AiJob::Explain, AiJob::Review]
            .map(|job| {
                (
                    format!("{} with AI", job.button()),
                    Act::Ai(job, pick.clone()),
                )
            })
            .into()
    }

    /// What can be asked about what is selected.
    pub(super) fn ai_jobs(&self) -> &'static [AiJob] {
        match self.picked {
            Some(Pick::Compare(..)) => &[
                AiJob::Explain,
                AiJob::Review,
                AiJob::Changelog,
                AiJob::PullRequest,
            ],
            Some(Pick::Working) => &[AiJob::Explain, AiJob::Review, AiJob::Split],
            _ => &[AiJob::Explain, AiJob::Review],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_split_is_shown_with_its_files_and_what_is_left() {
        let g = Group {
            message: "Add it\n\nFor a reason.".into(),
            files: vec!["a".into()],
        };
        assert_eq!(
            split_text(&[g], &["b".into()]),
            "**1. Add it**\n\nFor a reason.\n\n- `a`\n\nNot in any commit, so these stay uncommitted:\n\n- `b`"
        );
    }
}
