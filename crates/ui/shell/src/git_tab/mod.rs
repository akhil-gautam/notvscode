//! The Git tab: the repository in one place. A toolbar, the branches, stashes, tags, worktrees
//! and people on the left, the commit graph with its search in the middle, and what the
//! selected commit (or a comparison) changed on the right. Everything is read with the local
//! `git`. A server is asked by Fetch, Pull and Push, and GitHub for the authors' photos
//! ([`crate::git_photos`]); an AI agent only when the user asks it something ([`ai`]).
mod actions;
pub mod ai;
pub(crate) mod draw;
mod plan;
mod sidebar;

use crate::{Workbench, diff_editor::Side, documents::PaneKind};
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, ScrollStrategy, Subscription, Task,
    UniformListScrollHandle, WeakEntity, Window,
};
use nv_scm::{
    Repository, ScmError, Stash,
    graph::{
        GraphCommit, GraphLayout, GraphQuery, GraphRow, Label, LabelKind, Scope, Search, loose_rows,
    },
    inspect::{Branch, ChangedFile, Contributor, TagInfo, Worktree},
    rewrite::Point,
    web::WebRepo,
};
use nv_widgets::{TextInput, text_input::TextInputEvent};
use std::{cell::Cell, collections::HashSet, path::PathBuf, rc::Rc, time::Duration};

pub use actions::Act;
pub(crate) use actions::parse_menu_id;
pub use ai::{AiJob, AiState, Told};
pub use plan::Plan;
pub use sidebar::{Section, SideRow};

/// How many commits a page has. The next one loads when the list's end comes near.
pub const PAGE: usize = 400;
/// The pause in typing after which a search runs.
const SEARCH_DELAY: Duration = Duration::from_millis(180);

pub mod strings {
    pub const TITLE: &str = "Git";
    pub const SEARCH: &str = "Search commits, @author, file:name";
    pub const SEARCH_HELP: &str = "Words of the message, and any of:\n\n@name for the author\n\nfile:name for a file it changed\n\nchange:text for text it added or removed\n\nafter:2026-05-01 and before:yesterday\n\na hash";
    pub const FILTER: &str = "Filter branches and tags";
    pub const UNCOMMITTED: &str = "Uncommitted changes";
}

/// What the details show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    /// The changes that are not committed.
    Working,
    Commit(String),
    /// A stash, by its commit.
    Stash(String),
    /// What the second did since it parted from the first.
    Compare(String, String),
}

/// The refs and the rest of the sidebar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Refs {
    pub branches: Vec<Branch>,
    pub tags: Vec<TagInfo>,
    pub stashes: Vec<Stash>,
    pub worktrees: Vec<Worktree>,
    pub head: Option<Point>,
    pub web: Option<WebRepo>,
}

#[derive(Clone, Debug, Default)]
pub struct Detail {
    pub title: String,
    pub body: String,
    pub author: String,
    pub email: String,
    pub date: i64,
    pub hash: String,
    pub parents: Vec<String>,
    /// The two versions the files are compared between.
    pub from: String,
    pub to: String,
    pub files: Vec<ChangedFile>,
    /// For a comparison: the commits only the first has, and only the second.
    pub apart: Option<(u32, u32)>,
}

/// What is done with the words typed into the tab's question.
type Then = Box<dyn FnOnce(&mut GitTab, String, &mut Window, &mut Context<GitTab>)>;

/// A question answered with one line of text, asked at the top of the tab.
pub struct Ask {
    pub title: String,
    pub button: &'static str,
    then: Then,
}

/// An operation that can be taken back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Undo {
    pub label: String,
    pub point: Point,
    /// Where the operation left the branch: an undo after more commits would lose them.
    pub after: Point,
}

struct Loaded {
    refs: Refs,
    commits: Vec<GraphCommit>,
}

pub struct GitTab {
    pub(crate) wb: WeakEntity<Workbench>,
    focus: FocusHandle,
    pub(crate) search: Entity<TextInput>,
    pub(crate) filter: Entity<TextInput>,
    pub(crate) answer: Entity<TextInput>,
    pub(crate) ask: Option<Ask>,
    pub(crate) scope: Scope,
    pub(crate) file: Option<(PathBuf, Option<std::ops::RangeInclusive<u32>>)>,
    /// The log as read; the drawn list may have the uncommitted changes above it.
    log: Vec<GraphCommit>,
    pub(crate) shown: Rc<Vec<GraphCommit>>,
    pub(crate) rows: Rc<Vec<GraphRow>>,
    pub(crate) lanes: u16,
    pub(crate) more: bool,
    pub(crate) refs: Rc<Refs>,
    pub(crate) people: Option<Vec<Contributor>>,
    pub(crate) root: PathBuf,
    /// The files that are not committed.
    pub(crate) changed: usize,
    pub(crate) working: Vec<(nv_scm::GroupKind, nv_scm::Resource)>,
    pub(crate) picked: Option<Pick>,
    pub(crate) detail: Option<Rc<Detail>>,
    pub(crate) file_at: Option<usize>,
    pub(crate) closed: HashSet<Section>,
    pub(crate) side: Rc<Vec<SideRow>>,
    pub(crate) scroll: UniformListScrollHandle,
    pub(crate) side_scroll: UniformListScrollHandle,
    pub(crate) file_scroll: UniformListScrollHandle,
    pub(crate) undo: Option<Undo>,
    pub(crate) plan: Option<Plan>,
    /// What runs now, for the toolbar.
    pub(crate) busy: Option<String>,
    pub(crate) error: Option<String>,
    pub(crate) loaded: bool,
    pub(crate) width: Rc<Cell<f32>>,
    menu: Vec<Act>,
    epoch: u64,
    loading: bool,
    again: bool,
    detail_epoch: u64,
    stamp: Option<u64>,
    /// The commit to select and scroll to once a log that has it is there.
    reveal: Option<String>,
    /// The log being read answers a new question: what was selected may not be in it.
    asked: bool,
    search_task: Option<Task<()>>,
    /// What agents answered, the newest last.
    pub(crate) told: Vec<Told>,
    told_epoch: u64,
    /// An agent is turning the typed words into a search.
    pub(crate) finding: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for GitTab {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Everything the tab shows, read side by side: a slow one holds up none of the others.
fn load(
    repo: &Repository,
    q: &GraphQuery,
    seen: Option<(Refs, Option<GraphQuery>)>,
) -> Result<Option<Loaded>, ScmError> {
    let gone = |_| ScmError::Io(std::io::Error::other("a git read stopped"));
    let refs = std::thread::scope(|s| -> Result<Refs, ScmError> {
        let branches = s.spawn(|| repo.branches());
        let tags = s.spawn(|| repo.tag_infos());
        let stashes = s.spawn(|| repo.stash_list());
        let worktrees = s.spawn(|| repo.worktree_list());
        let web = repo.web();
        let head = repo.head()?;
        Ok(Refs {
            branches: branches.join().map_err(gone)??,
            tags: tags.join().map_err(gone)??,
            stashes: stashes.join().map_err(gone)?.unwrap_or_default(),
            worktrees: worktrees.join().map_err(gone)?.unwrap_or_default(),
            head: head.commit.map(|commit| Point {
                branch: head.name,
                commit,
            }),
            web,
        })
    })?;
    // The same refs have the same commits.
    if seen.is_some_and(|(r, asked)| r == refs && asked.as_ref() == Some(q)) {
        return Ok(None);
    }
    let commits = repo.graph(q)?;
    Ok(Some(Loaded { refs, commits }))
}

impl GitTab {
    pub(crate) fn new(
        workbench: Entity<Workbench>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut input = |text| crate::theme_ext::themed_input(text, draw::input_style, cx);
        let search = input(strings::SEARCH);
        let filter = input(strings::FILTER);
        let answer = input("");
        let subscriptions = vec![
            cx.subscribe_in(&search, window, |tab, _, _: &TextInputEvent, window, cx| {
                tab.search_changed(window, cx)
            }),
            cx.subscribe_in(&filter, window, |tab, _, _: &TextInputEvent, _, cx| {
                tab.sync_side(cx);
                cx.notify();
            }),
            cx.observe_in(&workbench, window, |tab, wb, window, cx| {
                let stamp = wb.read(cx).scm.stamp();
                if tab.stamp != Some(stamp) {
                    tab.stamp = Some(stamp);
                    tab.reload(false, window, cx);
                }
            }),
            cx.observe_global::<crate::git_photos::Photos>(|_, cx| cx.notify()),
        ];
        let tab = Self {
            wb: workbench.downgrade(),
            focus: cx.focus_handle(),
            search,
            filter,
            answer,
            ask: None,
            scope: Scope::All,
            file: None,
            log: Vec::new(),
            shown: Rc::default(),
            rows: Rc::default(),
            lanes: 1,
            more: false,
            refs: Rc::default(),
            people: None,
            root: PathBuf::new(),
            changed: 0,
            working: Vec::new(),
            picked: None,
            detail: None,
            file_at: None,
            closed: [Section::Remotes, Section::Tags, Section::People].into(),
            side: Rc::default(),
            scroll: UniformListScrollHandle::new(),
            side_scroll: UniformListScrollHandle::new(),
            file_scroll: UniformListScrollHandle::new(),
            undo: None,
            plan: None,
            busy: None,
            error: None,
            loaded: false,
            width: Rc::new(Cell::new(1200.)),
            menu: Vec::new(),
            epoch: 0,
            loading: false,
            again: false,
            detail_epoch: 0,
            stamp: None,
            reveal: None,
            asked: false,
            search_task: None,
            told: Vec::new(),
            told_epoch: 0,
            finding: None,
            _subscriptions: subscriptions,
        };
        // The workbench is being updated while it opens the tab.
        cx.defer_in(window, |tab, window, cx| tab.reload(true, window, cx));
        tab
    }

    // ---- the workbench -----------------------------------------------------------------------

    /// Runs `f` on the workbench once this update is over.
    pub(crate) fn on_workbench(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
    ) {
        let wb = self.wb.clone();
        window.defer(cx, move |window, cx| {
            wb.update(cx, |wb, cx| f(wb, window, cx)).ok();
        });
    }

    /// Reads with git off the UI thread; `then` gets the result unless the tab is gone.
    pub(crate) fn read<T: Send + 'static>(
        &self,
        op: impl FnOnce(&Repository) -> Result<T, ScmError> + Send + 'static,
        then: impl FnOnce(&mut GitTab, Result<T, ScmError>, &mut Window, &mut Context<GitTab>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = cx.entity().downgrade();
        self.on_workbench(window, cx, move |wb, window, cx| {
            wb.run_git_read(
                op,
                move |_, result, window, cx| {
                    // The workbench is being updated, and the tab reads it.
                    window.defer(cx, move |window, cx| {
                        tab.update(cx, |tab, cx| then(tab, result, window, cx)).ok();
                    });
                },
                window,
                cx,
            )
        });
    }

    // ---- loading -----------------------------------------------------------------------------

    pub(crate) fn query(&self, cx: &App) -> GraphQuery {
        GraphQuery {
            scope: self.scope.clone(),
            search: Search::parse(self.search.read(cx).text()),
            file: self.file.clone(),
            skip: 0,
            limit: PAGE,
        }
    }

    /// Reads the repository again. Without `force` the log is only read when a ref moved.
    pub fn reload(&mut self, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        // A key can come through the workbench, which is being updated then.
        cx.defer_in(window, move |tab, window, cx| {
            tab.reload_now(force, window, cx)
        });
    }

    fn reload_now(&mut self, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wb) = self.wb.upgrade() else { return };
        let (root, working) = {
            let scm = &wb.read(cx).scm;
            let files = |s: &nv_scm::RepoState| {
                let of = |k: nv_scm::GroupKind| s.group(k).iter().map(move |r| (k, r.clone()));
                nv_scm::GroupKind::ALL.into_iter().flat_map(of).collect()
            };
            (
                scm.repository().map(|r| r.root().to_path_buf()),
                scm.state().map_or_else(Vec::new, files),
            )
        };
        let changed = working.len();
        if self.working != working {
            self.forget_working();
        }
        self.working = working;
        let Some(root) = root else {
            self.root = PathBuf::new();
            self.log.clear();
            self.refs = Rc::default();
            self.loaded = false;
            self.relayout(cx);
            return;
        };
        if self.changed != changed || self.root != root {
            self.changed = changed;
            self.root = root;
            self.relayout(cx);
        }
        if self.loading && !force {
            self.again = true;
            return;
        }
        self.epoch += 1;
        self.loading = true;
        let epoch = self.epoch;
        let mut q = self.query(cx);
        if !force {
            q.limit = q.limit.max(self.log.len());
        }
        let seen = (!force && self.loaded).then(|| (Refs::clone(&self.refs), Some(q.clone())));
        self.read(
            move |repo| load(repo, &q, seen),
            move |tab, result, window, cx| {
                if tab.epoch != epoch {
                    return;
                }
                tab.loading = false;
                match result {
                    Ok(Some(new)) => tab.take(new, window, cx),
                    Ok(None) => {}
                    Err(err) => {
                        tab.loaded = true;
                        tab.error = Some(actions::reason(&err));
                    }
                }
                cx.notify();
                if std::mem::take(&mut tab.again) {
                    tab.reload(false, window, cx);
                }
            },
            window,
            cx,
        );
        cx.notify();
    }

    fn take(&mut self, new: Loaded, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        self.loaded = true;
        self.more = new.commits.len() >= PAGE;
        self.log = new.commits;
        self.refs = Rc::new(new.refs);
        self.people = None;
        self.relayout(cx);
        self.want_photos(window, cx);
        if !self.closed.contains(&Section::People) {
            self.load_people(window, cx);
        }
        if let Some(hash) = self.reveal.take() {
            self.go_to(&hash, window, cx);
        }
        // Something is always selected, so the details are never empty at first; after a search
        // it is something that was found. A refresh leaves a comparison and the like alone.
        let asked = std::mem::take(&mut self.asked);
        let gone = match &self.picked {
            None => true,
            _ if asked && !self.query(cx).is_connected() => self.selected_row().is_none(),
            Some(Pick::Working) => self.changed == 0,
            Some(Pick::Stash(h)) => !self.refs.stashes.iter().any(|s| s.hash == *h),
            Some(_) => false,
        };
        if gone && let Some(first) = self.shown.first() {
            let pick = pick_of(first);
            self.pick(pick, window, cx);
        }
    }

    /// The rows of what is loaded, with the uncommitted changes as a commit of their own that
    /// HEAD is the parent of.
    fn relayout(&mut self, cx: &mut Context<Self>) {
        let q = self.query(cx);
        let mut shown = Vec::with_capacity(self.log.len() + 1);
        if q.is_connected()
            && self.changed > 0
            && let Some(head) = &self.refs.head
            && self.log.iter().any(|c| c.hash == head.commit)
        {
            shown.push(GraphCommit {
                hash: String::new(),
                parents: vec![head.commit.clone()],
                author: String::new(),
                email: String::new(),
                author_date: 0,
                commit_date: 0,
                labels: Vec::new(),
                subject: strings::UNCOMMITTED.into(),
            });
        }
        shown.extend(self.log.iter().cloned());
        let rows = if q.is_connected() {
            let mut layout = GraphLayout::default();
            shown.iter().map(|c| layout.row(c)).collect()
        } else {
            loose_rows(shown.len())
        };
        self.lanes = rows.iter().map(|r: &GraphRow| r.width).max().unwrap_or(1);
        self.rows = Rc::new(rows);
        self.shown = Rc::new(shown);
        self.sync_side(cx);
        cx.notify();
    }

    /// The next page, when the end of the list comes near.
    pub(crate) fn load_more(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading || !self.more {
            return;
        }
        self.loading = true;
        self.epoch += 1;
        let epoch = self.epoch;
        let mut q = self.query(cx);
        q.skip = self.log.len();
        // Each page is longer than the one before: a far scroll needs few of them.
        q.limit = PAGE.max(self.log.len());
        let limit = q.limit;
        self.read(
            move |repo| repo.graph(&q),
            move |tab, result, window, cx| {
                if tab.epoch != epoch {
                    return;
                }
                tab.loading = false;
                if let Ok(commits) = result {
                    tab.more = commits.len() >= limit;
                    let known: HashSet<String> = tab.log.iter().map(|c| c.hash.clone()).collect();
                    tab.log
                        .extend(commits.into_iter().filter(|c| !known.contains(&c.hash)));
                    tab.relayout(cx);
                    tab.want_photos(window, cx);
                } else {
                    tab.more = false;
                }
                if std::mem::take(&mut tab.again) {
                    tab.reload(false, window, cx);
                }
            },
            window,
            cx,
        );
    }

    fn search_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_task = Some(cx.spawn_in(window, async move |tab, cx| {
            cx.background_executor().timer(SEARCH_DELAY).await;
            let window = cx.window_handle();
            nv_widgets::busy::update_window_when_free(window, cx, |window, cx| {
                tab.update(cx, |tab, cx| tab.show_from_top(window, cx)).ok()
            })
            .await;
        }));
        cx.notify();
    }

    /// Reads the log for a new question, from its first commit.
    pub(crate) fn show_from_top(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.asked = true;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.reload(true, window, cx);
    }

    pub fn set_search(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |input, cx| input.set_text(text.to_string(), cx));
        self.search_task = None;
        self.show_from_top(window, cx);
    }

    pub fn set_scope(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        self.scope = scope;
        self.show_from_top(window, cx);
    }

    /// The history of a file, or of some of its lines.
    pub fn show_file(
        &mut self,
        file: Option<(PathBuf, Option<std::ops::RangeInclusive<u32>>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.plan = None;
        self.file = file;
        self.picked = None;
        self.set_search("", window, cx);
    }

    fn load_people(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.read(
            |repo| repo.contributors(),
            |tab, people, window, cx| {
                tab.people = Some(people.unwrap_or_default());
                tab.want_photos(window, cx);
                tab.sync_side(cx);
                cx.notify();
            },
            window,
            cx,
        );
    }

    /// Asks for the photos of everybody the tab shows, once each.
    fn want_photos(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !cx.has_global::<crate::git_photos::Photos>() {
            return;
        }
        let mut seen = HashSet::new();
        let mut all: Vec<nv_scm::photos::Want> = Vec::new();
        for c in self.log.iter().filter(|c| seen.insert(c.email.clone())) {
            all.push(nv_scm::photos::Want {
                email: c.email.clone(),
                commit: Some(c.hash.clone()),
            });
        }
        // The most active first; of thousands of people few are ever looked at.
        for p in self.people.iter().flatten().take(200) {
            if seen.insert(p.email.clone()) {
                all.push(nv_scm::photos::Want {
                    email: p.email.clone(),
                    commit: None,
                });
            }
        }
        self.on_workbench(window, cx, move |wb, window, cx| {
            wb.git_photos_want(all, window, cx)
        });
    }

    // ---- what is selected --------------------------------------------------------------------

    pub(crate) fn selected_row(&self) -> Option<usize> {
        let pick = self.picked.as_ref()?;
        self.shown.iter().position(|c| pick_of(c) == *pick)
    }

    /// Selects `hash` and brings it into view; a commit that is not loaded is looked for from
    /// itself on.
    pub fn go_to(&mut self, hash: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.plan = None;
        match self.shown.iter().position(|c| c.hash == hash) {
            Some(at) => {
                self.scroll.scroll_to_item(at, ScrollStrategy::Center);
                self.pick(Pick::Commit(hash.to_string()), window, cx);
            }
            None if self.scope != Scope::Refs(vec![hash.to_string()]) => {
                self.reveal = Some(hash.to_string());
                self.file = None;
                self.scope = Scope::Refs(vec![hash.to_string()]);
                self.set_search("", window, cx);
            }
            None => {}
        }
    }

    pub fn pick(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        self.picked = Some(pick.clone());
        self.file_at = None;
        self.detail_epoch += 1;
        let epoch = self.detail_epoch;
        cx.notify();
        if pick == Pick::Working {
            self.detail = None;
            return;
        }
        self.read(
            move |repo| detail(repo, &pick),
            move |tab, result, _, cx| {
                if tab.detail_epoch != epoch {
                    return;
                }
                match result {
                    Ok(d) => tab.detail = Some(Rc::new(d)),
                    Err(err) => {
                        tab.detail = None;
                        tab.error = Some(actions::reason(&err));
                    }
                }
                tab.file_scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            },
            window,
            cx,
        );
    }

    pub(crate) fn move_by(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.shown.is_empty() {
            return;
        }
        let last = self.shown.len() - 1;
        let at = match self.selected_row() {
            Some(at) => at.saturating_add_signed(step).min(last),
            None => 0,
        };
        self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        let pick = pick_of(&self.shown[at]);
        self.pick(pick, window, cx);
    }

    /// The change of the `ix`th file of the details, in a preview tab.
    pub fn open_file(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.detail.clone() else { return };
        let Some(file) = d.files.get(ix) else { return };
        self.file_at = Some(ix);
        let name = file
            .path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let old = file.old_path.as_ref().unwrap_or(&file.path);
        let change = crate::diff_editor::Change {
            title: format!("{name} ({} ↔ {})", short(&d.from), short(&d.to)),
            file: self.root.join(&file.path),
            head_path: self.root.join(old),
            original: Some(Side::Commit(d.from.clone())),
            modified: Side::Commit(d.to.clone()),
        };
        self.on_workbench(window, cx, move |wb, window, cx| {
            wb.open_change(change, nv_workspace::OpenMode::Preview, window, cx)
        });
        cx.notify();
    }

    // ---- what tests read ---------------------------------------------------------------------

    pub fn subjects(&self) -> Vec<String> {
        self.shown.iter().map(|c| c.subject.clone()).collect()
    }

    pub fn picked(&self) -> Option<&Pick> {
        self.picked.as_ref()
    }

    pub fn detail(&self) -> Option<&Detail> {
        self.detail.as_deref()
    }

    pub fn side_rows(&self) -> &[SideRow] {
        &self.side
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo.as_ref().map(|u| u.label.as_str())
    }

    pub fn plan(&self) -> Option<&Plan> {
        self.plan.as_ref()
    }

    pub fn is_settled(&self) -> bool {
        self.loaded && !self.loading && self.busy.is_none()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn menu_acts(&self) -> &[Act] {
        &self.menu
    }

    pub fn answer_input(&self) -> Entity<TextInput> {
        self.answer.clone()
    }
}

pub(crate) fn pick_of(c: &GraphCommit) -> Pick {
    if c.hash.is_empty() {
        Pick::Working
    } else {
        Pick::Commit(c.hash.clone())
    }
}

/// Seven characters of a hash; a name as it is.
pub(crate) fn short(rev: &str) -> &str {
    if rev.len() >= 40 && rev.bytes().all(|b| b.is_ascii_hexdigit()) {
        &rev[..7]
    } else {
        rev
    }
}

fn detail(repo: &Repository, pick: &Pick) -> Result<Detail, ScmError> {
    match pick {
        Pick::Working => Ok(Detail::default()),
        Pick::Commit(hash) | Pick::Stash(hash) => {
            let entry = repo.commit_by_hash(hash)?;
            let from = repo.first_parent_or_empty(hash)?;
            let files = repo.files_between(&from, hash, false)?;
            let e = entry
                .ok_or_else(|| ScmError::Io(std::io::Error::other("The commit is not there.")))?;
            let (title, body) = e.message.split_once('\n').unwrap_or((&e.message, ""));
            Ok(Detail {
                title: title.trim().into(),
                body: body.trim().into(),
                author: e.author_name,
                email: e.author_email,
                date: e.author_date,
                hash: hash.clone(),
                parents: e.parents,
                from,
                to: hash.clone(),
                files,
                apart: None,
            })
        }
        Pick::Compare(a, b) => Ok(Detail {
            title: format!("{} … {}", short(a), short(b)),
            files: repo.files_between(a, b, true)?,
            apart: Some(repo.ahead_behind(a, b)?),
            from: repo.merge_base(a, b)?,
            to: b.clone(),
            ..Default::default()
        }),
    }
}

/// The label a commit is best known by.
pub(crate) fn best_label(labels: &[Label]) -> Option<&Label> {
    labels.iter().find(|l| {
        matches!(
            l.kind,
            LabelKind::Current | LabelKind::Local | LabelKind::Remote | LabelKind::Tag
        )
    })
}

impl Workbench {
    /// The Git tab, when it is open.
    pub fn git_tab(&self) -> Option<Entity<GitTab>> {
        self.documents
            .iter()
            .filter_map(|d| d.pane.as_ref())
            .find(|p| p.kind == PaneKind::Git)
            .and_then(|p| p.view.clone().downcast::<GitTab>().ok())
    }

    /// Opens the Git tab, or goes to it, and runs `f` on it.
    pub(crate) fn with_git_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut GitTab, &mut Window, &mut Context<GitTab>) + 'static,
    ) {
        self.open_pane(PaneKind::Git, window, cx);
        if let Some(tab) = self.git_tab() {
            window.defer(cx, move |window, cx| {
                tab.update(cx, |tab, cx| f(tab, window, cx))
            });
        }
    }
}

/// The active file, relative to the repository, and the lines its first selection covers.
pub(crate) fn active_file(
    wb: &Workbench,
    cx: &App,
) -> Option<(PathBuf, std::ops::RangeInclusive<u32>)> {
    let root = wb.scm.repository()?.root();
    let doc = wb
        .active_document()
        .filter(|d| d.pane.is_none() && d.diff.is_none())?;
    let path = doc.path.as_ref()?.strip_prefix(root).ok()?.to_path_buf();
    let editor = doc.cursor_view().read(cx).editor();
    let rope = editor.rope();
    let range = editor.selections().primary().range();
    let first = rope.byte_to_line(range.start) as u32 + 1;
    let mut last = rope.byte_to_line(range.end) as u32 + 1;
    // A selection of whole lines ends at the start of the next one.
    if last > first && rope.line_range(last as usize - 1).start == range.end {
        last -= 1;
    }
    Some((path, first..=last))
}

pub(crate) fn register_git_tab_commands(
    reg: &mut nv_command::Registry<crate::globals::AppHandler>,
) {
    use crate::commands::register_on_workbench as register;
    let git = Some("Git");
    register(
        reg,
        "notvscode.git.open",
        "Open Git Tab",
        git,
        |wb, w, cx| {
            wb.with_git_tab(w, cx, |tab, window, cx| {
                window.focus(&tab.focus.clone(), cx);
            })
        },
    );
    register(
        reg,
        "notvscode.git.searchCommits",
        "Search Commits...",
        git,
        |wb, w, cx| {
            wb.with_git_tab(w, cx, |tab, window, cx| {
                window.focus(&tab.search.focus_handle(cx), cx);
            })
        },
    );
    register(
        reg,
        "notvscode.git.fileHistory",
        "Show File History",
        git,
        |wb, w, cx| {
            if let Some((path, _)) = active_file(wb, cx) {
                wb.with_git_tab(w, cx, move |tab, window, cx| {
                    tab.show_file(Some((path, None)), window, cx)
                })
            }
        },
    );
    register(
        reg,
        "notvscode.git.lineHistory",
        "Show History of Selected Lines",
        git,
        |wb, w, cx| {
            if let Some((path, lines)) = active_file(wb, cx) {
                wb.with_git_tab(w, cx, move |tab, window, cx| {
                    tab.show_file(Some((path, Some(lines))), window, cx)
                })
            }
        },
    );
}
