//! Questions about the repository for an AI agent. They go over the Agent Client Protocol to
//! the agent the chat uses (Claude Code and Codex through the app's bridges), in a session of
//! its own: text only, in an empty folder, kept nowhere. Without such an agent nothing works,
//! and the user is told so.
use crate::{chat::AgentHostGlobal, documents::update_workbench, workbench::Workbench};
use futures::{FutureExt, pin_mut, select_biased};
use gpui::{App, Context, Global, Task, Window};
use nv_agent_host::{AgentSession, HostEvent, NoDocuments};
use nv_agent_panel::{Launcher, ProcessLauncher};
use nv_scm::ask;
use nv_threads::{Entry, Stop, Thread};
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::{Rc, Weak},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// An agent that says nothing for this long is stopped.
const SILENCE: Duration = Duration::from_secs(180);

pub mod strings {
    pub const NO_AGENT: &str = "AI won't work here yet: no coding agent that supports the Agent Client Protocol (ACP) was found on this Mac. Install one, such as Claude Code, Codex, Gemini CLI or OpenCode, sign in to it, and try again.";
    pub const LOOKING: &str =
        "Still looking for coding agents on this Mac. Try again in a few seconds.";
    pub const UNTRUSTED: &str = "AI works only in folders you trust.";
    pub const NOTHING: &str = "There are no changes to describe.";
}

/// What an agent says to a question.
pub(crate) enum Said {
    /// All of its answer so far.
    More(String),
    Done(Result<String, String>),
}

#[derive(Default)]
pub(crate) struct GitAi {
    /// The commit message being written, with the number of its request.
    message: Option<Option<Task<()>>>,
    epoch: u64,
}

/// The sessions that run, so that quitting ends their agents.
#[derive(Default)]
struct Running(Vec<Weak<RefCell<AgentSession>>>);
impl Global for Running {}

fn end_on_quit(session: &Rc<RefCell<AgentSession>>, cx: &mut App) {
    if !cx.has_global::<Running>() {
        cx.set_global(Running::default());
        cx.on_app_quit(|cx| {
            for s in &cx.global::<Running>().0 {
                if let Some(s) = s.upgrade()
                    && let Ok(mut s) = s.try_borrow_mut()
                {
                    s.shutdown_now(Duration::from_millis(300));
                }
            }
            async {}
        })
        .detach();
    }
    let all = &mut cx.global_mut::<Running>().0;
    all.retain(|s| s.strong_count() > 0);
    all.push(Rc::downgrade(session));
}

/// Where the agents answer: an empty folder, so that nothing of the user's is at hand.
fn empty_folder() -> std::io::Result<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let dir = home
        .unwrap_or_else(std::env::temp_dir)
        .join("Library/Caches/notvscode/ai");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// The end of a turn, as an answer or as what went wrong.
fn ended(session: &AgentSession, stop: Option<&Stop>) -> Result<String, String> {
    let name = session.agent().name.clone();
    let text = session.answer_text();
    match stop {
        Some(Stop::EndTurn) if text.trim().is_empty() => Err(format!("{name} gave no answer.")),
        Some(Stop::EndTurn) => Ok(text),
        Some(Stop::MaxTokens | Stop::MaxTurnRequests) => {
            Err(format!("{name} stopped before its answer was complete."))
        }
        Some(Stop::Refusal) => Err(format!("{name} declined to answer.")),
        Some(Stop::Cancelled) => Err(format!("{name} was stopped.")),
        Some(Stop::Error { message }) => Err(message.clone()),
        // It is gone without a turn to end: its last words say why.
        None => Err(session
            .thread()
            .entries
            .iter()
            .rev()
            .find_map(|e| match e {
                Entry::Notice { text, .. } => Some(text.clone()),
                _ => None,
            })
            .unwrap_or_else(|| format!("{name} stopped."))),
    }
}

impl Workbench {
    /// The agent a question goes to: the one the chat is set to, else the first there is.
    /// An error says in words for the user why there is none.
    fn ai_agent(&self, cx: &App) -> Result<(nv_agents::Detected, String), &'static str> {
        let panel = self.agent_panel.read(cx);
        let agents = panel.agents().ok_or(strings::LOOKING)?;
        let agent = panel
            .agent()
            .filter(|a| a.installed())
            .or_else(|| agents.installed().next())
            .ok_or(strings::NO_AGENT)?;
        Ok((agent.clone(), agents.path_var.clone()))
    }

    /// The name of the agent a question would go to, or why none can be asked.
    pub(crate) fn ai_ready(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        if !self.is_workspace_trusted() {
            self.ask_for_ai_trust(window, cx);
            return Err(strings::UNTRUSTED.into());
        }
        let (agent, _) = self.ai_agent(cx)?;
        Ok(agent.spec.name)
    }

    /// Asks `prompt`. `on` hears the answer as it grows, then its end, once. Dropping the
    /// task stops the agent, and `on` hears nothing more.
    pub(crate) fn ai_ask(
        &mut self,
        prompt: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        mut on: impl FnMut(&mut Workbench, Said, &mut Window, &mut Context<Workbench>) + 'static,
    ) -> Result<Task<()>, String> {
        self.ai_ready(window, cx)?;
        let (agent, path_var) = self.ai_agent(cx)?;
        let name = agent.spec.name.clone();
        let inner = match cx.try_global::<AgentHostGlobal>() {
            Some(g) => g.launcher.clone(),
            None => Rc::new(ProcessLauncher) as Rc<dyn Launcher>,
        };
        let launcher = crate::trust::TrustGatedLauncher::new(inner, self.trust_flag.clone());
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let (mut session, inputs) = empty_folder()
            .and_then(|cwd| {
                let thread = Thread::new(cwd.clone(), now);
                launcher.start(&agent, &path_var, cwd, thread, None)
            })
            .map_err(|e| format!("Could not start {name}: {e}"))?;
        session.set_text_only();
        // No folder of the window's, and no snapshot of the repository the cache may lie in.
        session.set_workspace(Some(Vec::new()));
        session
            .prompt(prompt)
            .map_err(|e| format!("The question was not sent to {name}: {e}."))?;
        let session = Rc::new(RefCell::new(session));
        end_on_quit(&session, cx);
        Ok(cx.spawn_in(window, async move |this, cx| {
            let mut seen = 0;
            let result = loop {
                let first = {
                    let next = inputs.recv().fuse();
                    let quiet = cx.background_executor().timer(SILENCE).fuse();
                    pin_mut!(next, quiet);
                    select_biased! {
                        input = next => input.ok(),
                        _ = quiet => break Err(format!("{name} did not answer in time.")),
                    }
                };
                let Some(first) = first else {
                    break ended(&session.borrow(), None);
                };
                // What came together is drawn together.
                let mut end = None;
                let mut input = Some(first);
                while let Some(i) = input {
                    let events = session.borrow_mut().handle(i, &mut NoDocuments);
                    for event in events {
                        match event {
                            HostEvent::TurnEnded(stop) => {
                                end = Some(ended(&session.borrow(), Some(&stop)))
                            }
                            HostEvent::Closed if end.is_none() => {
                                end = Some(ended(&session.borrow(), None))
                            }
                            _ => {}
                        }
                    }
                    input = inputs.try_recv().ok();
                }
                if let Some(end) = end {
                    break end;
                }
                let text = session.borrow().answer_text();
                if text.len() != seen {
                    seen = text.len();
                    let on = &mut on;
                    update_workbench(&this, cx, move |wb, window, cx| {
                        on(wb, Said::More(text), window, cx)
                    })
                    .await;
                }
            };
            session.borrow_mut().shutdown();
            update_workbench(&this, cx, move |wb, window, cx| {
                on(wb, Said::Done(result), window, cx)
            })
            .await;
        }))
    }

    // ---- the commit message ------------------------------------------------------------------

    /// An agent is writing the commit message.
    pub fn git_message_running(&self) -> bool {
        self.git_ai.message.is_some()
    }

    /// Has an agent write the message of what a commit would take now, into the commit box;
    /// while it writes, stops it.
    pub(crate) fn git_write_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.git_ai.epoch += 1;
        let epoch = self.git_ai.epoch;
        cx.notify();
        if self.git_ai.message.take().is_some() {
            return;
        }
        if self.scm.repository().is_none() || !self.git_allowed() {
            return;
        }
        if let Err(why) = self.ai_ready(window, cx) {
            self.notify_error(why, cx);
            return;
        }
        self.git_ai.message = Some(None);
        self.run_git_read(
            |repo| Ok((repo.working_text(false)?, repo.recent_subjects(10))),
            move |wb, read, window, cx| {
                if wb.git_ai.epoch != epoch {
                    return;
                }
                let asked = match read {
                    Ok((change, _)) if change.trim().is_empty() => {
                        wb.git_ai.message = None;
                        wb.notify_info(strings::NOTHING, cx);
                        cx.notify();
                        return;
                    }
                    Ok((change, recent)) => wb.ai_ask(
                        &ask::prompts::message(&change, &recent),
                        window,
                        cx,
                        |wb, said, _, cx| {
                            if let Said::Done(result) = said {
                                wb.git_message_written(result, cx)
                            }
                        },
                    ),
                    Err(e) => Err(e.to_string()),
                };
                match asked {
                    Ok(task) => wb.git_ai.message = Some(Some(task)),
                    Err(why) => wb.git_message_written(Err(why), cx),
                }
            },
            window,
            cx,
        );
    }

    fn git_message_written(&mut self, result: Result<String, String>, cx: &mut Context<Self>) {
        // The task that calls this is the one that is kept: it ends by itself.
        if let Some(Some(task)) = self.git_ai.message.take() {
            task.detach();
        }
        match result {
            // What was typed before is one step back in the box's history.
            Ok(text) => self.scm_input_set_value(
                &ask::clean(&text),
                false,
                crate::scm_input::SetReason::Other,
                cx,
            ),
            Err(why) => {
                self.notify_error(format!("The commit message was not written. {why}"), cx);
            }
        }
        cx.notify();
    }
}

pub(crate) fn register_ai_commands(reg: &mut nv_command::Registry<crate::globals::AppHandler>) {
    use crate::{commands::register_on_workbench as register, git_tab::AiJob};
    let git = Some("Git");
    register(
        reg,
        "notvscode.git.writeMessage",
        "Write Commit Message with AI",
        git,
        |wb, window, cx| wb.git_write_message(window, cx),
    );
    register(
        reg,
        "notvscode.git.explain",
        "Explain Selected Commit with AI",
        git,
        |wb, window, cx| {
            wb.with_git_tab(window, cx, |tab, window, cx| {
                tab.ask_ai(AiJob::Explain, window, cx)
            })
        },
    );
    register(
        reg,
        "notvscode.git.review",
        "Review Selected Commit with AI",
        git,
        |wb, window, cx| {
            wb.with_git_tab(window, cx, |tab, window, cx| {
                tab.ask_ai(AiJob::Review, window, cx)
            })
        },
    );
}
