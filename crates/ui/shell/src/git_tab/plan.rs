//! Editing history: the commits of a rebase as a list to reorder, reword, join and drop, with
//! what comes out of it said before anything runs.
use super::GitTab;
use gpui::{Context, Window};
use nv_scm::rewrite::{Action, Step, plan_problem};

/// The commits, oldest first, as git takes them. The list on screen is the other way round,
/// like the graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub base: Option<String>,
    pub steps: Vec<Step>,
    was: Vec<Step>,
    /// A remote has some of them: the branch will need a forced push.
    pub pushed: bool,
    /// Of `steps`.
    pub at: usize,
}

impl Plan {
    pub fn new(base: Option<String>, steps: Vec<Step>, pushed: bool) -> Plan {
        Plan {
            base,
            at: steps.len().saturating_sub(1),
            was: steps.clone(),
            steps,
            pushed,
        }
    }

    pub fn changed(&self) -> bool {
        self.steps != self.was
    }

    pub fn problem(&self) -> Option<&'static str> {
        plan_problem(&self.steps)
    }

    /// `6 commits become 4: 1 reworded, 1 joined, 1 dropped`.
    pub fn summary(&self) -> String {
        let count = |f: fn(Action) -> bool| self.steps.iter().filter(|s| f(s.action)).count();
        let joined = count(|a| matches!(a, Action::Squash | Action::Fixup));
        let dropped = count(|a| a == Action::Drop);
        let reworded = count(|a| a == Action::Reword);
        let total = self.steps.len();
        let left = total - joined - dropped;
        let moved = self
            .steps
            .iter()
            .zip(&self.was)
            .any(|(a, b)| a.hash != b.hash);
        let mut parts = Vec::new();
        for (n, what) in [
            (reworded, "reworded"),
            (joined, "joined"),
            (dropped, "dropped"),
        ] {
            if n > 0 {
                parts.push(format!("{n} {what}"));
            }
        }
        if moved {
            parts.push("reordered".into());
        }
        let s = if total == 1 { "" } else { "s" };
        if parts.is_empty() {
            return format!("{total} commit{s}, nothing changed yet");
        }
        let verb = if total == 1 { "becomes" } else { "become" };
        format!("{total} commit{s} {verb} {left}: {}", parts.join(", "))
    }

    /// Moves the step at `from` to `to`.
    pub fn shift(&mut self, from: usize, to: usize) {
        if from < self.steps.len() && to < self.steps.len() && from != to {
            let step = self.steps.remove(from);
            self.steps.insert(to, step);
            self.at = to;
        }
    }
}

impl GitTab {
    pub fn plan_set(
        &mut self,
        ix: usize,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(plan) = &mut self.plan else { return };
        let Some(step) = plan.steps.get_mut(ix) else {
            return;
        };
        plan.at = ix;
        if action == Action::Reword {
            let text = step.message.clone().unwrap_or_else(|| step.subject.clone());
            return self.ask_message(ix, text, window, cx);
        }
        step.action = action;
        step.message = None;
        cx.notify();
    }

    fn ask_message(
        &mut self,
        ix: usize,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask(
            "New message".into(),
            "Use This Message",
            &text,
            window,
            cx,
            move |tab, text, _, cx| {
                if let Some(step) = tab.plan.as_mut().and_then(|p| p.steps.get_mut(ix)) {
                    step.action = Action::Reword;
                    step.message = Some(text);
                }
                cx.notify();
            },
        );
    }

    pub fn plan_shift(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        if let Some(plan) = &mut self.plan {
            plan.shift(from, to);
            cx.notify();
        }
    }

    pub fn plan_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ready = self
            .plan
            .as_ref()
            .is_some_and(|p| p.changed() && p.problem().is_none());
        if !ready || self.busy.is_some() {
            return;
        }
        let Some(plan) = self.plan.take() else { return };
        self.picked = None;
        self.operate(
            "Editing commits".into(),
            Some("commit edits"),
            move |repo| {
                let mut steps = plan.steps;
                for step in steps.iter_mut().filter(|s| s.action == Action::Reword) {
                    // One line is asked for; the rest of the message stays.
                    if let (Some(subject), Some(old)) =
                        (&step.message, repo.commit_by_hash(&step.hash)?)
                        && let Some((_, body)) = old.message.split_once('\n')
                    {
                        step.message = Some(format!("{subject}\n{body}"));
                    }
                }
                repo.rebase_with(plan.base.as_deref(), &steps)?;
                Ok(None)
            },
            window,
            cx,
        );
    }

    /// The keys of the plan; `false` for one it has no use for.
    pub(super) fn plan_key(
        &mut self,
        key: &str,
        alt: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(plan) = &mut self.plan else {
            return false;
        };
        let at = plan.at;
        let last = plan.steps.len().saturating_sub(1);
        // Up on the screen is later in the plan.
        match key {
            "up" if alt => plan.shift(at, (at + 1).min(last)),
            "down" if alt => plan.shift(at, at.saturating_sub(1)),
            "up" => plan.at = (at + 1).min(last),
            "down" => plan.at = at.saturating_sub(1),
            "p" => self.plan_set(at, Action::Pick, window, cx),
            "r" => self.plan_set(at, Action::Reword, window, cx),
            "s" => self.plan_set(at, Action::Squash, window, cx),
            "f" => self.plan_set(at, Action::Fixup, window, cx),
            "d" => self.plan_set(at, Action::Drop, window, cx),
            "enter" => self.plan_run(window, cx),
            "escape" => self.plan = None,
            _ => return false,
        }
        cx.notify();
        true
    }
}
