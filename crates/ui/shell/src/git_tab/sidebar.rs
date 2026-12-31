//! The rows of the Git tab's sidebar: one flat list, so thousands of branches cost no more to
//! draw than the ones on screen.
use super::{Act, GitTab, Pick};
use gpui::{App, Context, Window};
use nv_scm::graph::Scope;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    Branches,
    Remotes,
    Stashes,
    Tags,
    Worktrees,
    People,
}

impl Section {
    pub const ALL: [Section; 6] = [
        Section::Branches,
        Section::Remotes,
        Section::Stashes,
        Section::Tags,
        Section::Worktrees,
        Section::People,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Section::Branches => "Branches",
            Section::Remotes => "Remotes",
            Section::Stashes => "Stashes",
            Section::Tags => "Tags",
            Section::Worktrees => "Worktrees",
            Section::People => "Contributors",
        }
    }
}

/// A row, by its place in the list it is from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SideRow {
    Header(Section, usize),
    Branch(usize),
    Stash(usize),
    Tag(usize),
    Worktree(usize),
    Person(usize),
}

impl GitTab {
    pub(super) fn sync_side(&mut self, cx: &App) {
        let filter = self.filter.read(cx).text().trim().to_lowercase();
        let fits = |name: &str| filter.is_empty() || name.to_lowercase().contains(&filter);
        let refs = &self.refs;
        let mut out = Vec::new();
        for section in Section::ALL {
            let rows: Vec<SideRow> = match section {
                Section::Branches | Section::Remotes => (0..refs.branches.len())
                    .filter(|&i| refs.branches[i].remote == (section == Section::Remotes))
                    .filter(|&i| fits(&refs.branches[i].name))
                    .map(SideRow::Branch)
                    .collect(),
                Section::Stashes => (0..refs.stashes.len())
                    .filter(|&i| fits(&refs.stashes[i].description))
                    .map(SideRow::Stash)
                    .collect(),
                Section::Tags => (0..refs.tags.len())
                    .filter(|&i| fits(&refs.tags[i].name))
                    .map(SideRow::Tag)
                    .collect(),
                Section::Worktrees => (0..refs.worktrees.len())
                    .filter(|&i| fits(&refs.worktrees[i].path.to_string_lossy()))
                    .map(SideRow::Worktree)
                    .collect(),
                Section::People => self.people.as_ref().map_or_else(Vec::new, |people| {
                    (0..people.len())
                        .filter(|&i| fits(&people[i].name))
                        .map(SideRow::Person)
                        .collect()
                }),
            };
            // One worktree is the folder itself, and an empty section says nothing.
            let quiet = match section {
                Section::Branches | Section::People => false,
                Section::Worktrees => refs.worktrees.len() < 2,
                _ => rows.is_empty(),
            };
            if quiet {
                continue;
            }
            out.push(SideRow::Header(section, rows.len()));
            // What is typed is looked for in the closed sections as well.
            if !self.closed.contains(&section) || (!filter.is_empty() && section != Section::People)
            {
                out.extend(rows);
            }
        }
        self.side = Rc::new(out);
    }

    pub fn click_side(
        &mut self,
        ix: usize,
        double: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.side.get(ix).copied() else {
            return;
        };
        let refs = self.refs.clone();
        match row {
            SideRow::Header(section, _) => {
                if !self.closed.remove(&section) {
                    self.closed.insert(section);
                } else if section == Section::People && self.people.is_none() {
                    self.load_people(window, cx);
                }
                self.sync_side(cx);
                cx.notify();
            }
            SideRow::Branch(i) => {
                let b = &refs.branches[i];
                if double && !b.current {
                    let act = if b.remote {
                        Act::CheckoutRemote(b.name.clone())
                    } else {
                        Act::Checkout(b.name.clone())
                    };
                    self.act(act, window, cx);
                } else if !double {
                    self.go_to(&b.commit, window, cx);
                }
            }
            SideRow::Tag(i) => self.go_to(&refs.tags[i].commit, window, cx),
            SideRow::Stash(i) => self.pick(Pick::Stash(refs.stashes[i].hash.clone()), window, cx),
            SideRow::Worktree(i) => {
                if double && refs.worktrees[i].path != self.root {
                    let path = refs.worktrees[i].path.clone();
                    self.act(Act::OpenWorktree(path), window, cx);
                } else if let Some(commit) = &refs.worktrees[i].commit {
                    self.go_to(commit, window, cx);
                }
            }
            SideRow::Person(i) => {
                let Some(p) = self.people.as_ref().and_then(|p| p.get(i)) else {
                    return;
                };
                let text = format!("author:\"{}\"", p.email);
                self.scope = Scope::All;
                self.set_search(&text, window, cx);
            }
        }
    }
}
