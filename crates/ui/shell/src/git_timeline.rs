//! The Git timeline provider (`GitTimelineProvider` of the git extension, `extensions/git/dist/
//! main.js` offsets 600700..604900 and `resolveTimelineOpenDiffCommand` at 682300): a file's log
//! as Timeline items. This is the pure part: paging, the items, their diff titles; the pane that
//! shows them is [`crate::timeline_view`].
use nv_scm::{
    from_now, short_from_now,
    timeline::{LogEntry, ShortStat},
};

/// `Git History`, the source the provider registers as (`id="git-history"`).
pub const SOURCE_LABEL: &str = "Git History";
pub const SOURCE_ID: &str = "git-history";

/// What an item stands for; the context value the item menu's `when` clauses read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    /// A commit: `git:file:commit`.
    Commit,
    /// The index: `git:file:index`.
    Staged,
    /// The working tree: `git:file:working`.
    Uncommitted,
}

impl ItemKind {
    pub fn context_value(self) -> &'static str {
        match self {
            ItemKind::Commit => "git:file:commit",
            ItemKind::Staged => "git:file:index",
            ItemKind::Uncommitted => "git:file:working",
        }
    }
}

/// The settings the provider reads (`git.timeline.*`, `timeline.*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    /// `timeline.pageSize`: `None` is `null`, computed from the view.
    pub page_size: Option<usize>,
    pub page_on_scroll: bool,
    pub show_author: bool,
    /// `git.timeline.date`: `authored` (else `committed`).
    pub authored: bool,
    pub show_uncommitted: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            page_size: Some(50),
            page_on_scroll: true,
            show_author: true,
            authored: false,
            show_uncommitted: false,
        }
    }
}

/// The height of a timeline row (`sjn`).
pub const ROW_HEIGHT: f32 = 22.;

/// The page size (`get pageSize`): the setting, or for `null` as many rows as the tree shows
/// (one more when paging on scroll, one less otherwise), at least 20.
pub fn limit(settings: &Settings, render_height: f32) -> usize {
    settings.page_size.unwrap_or_else(|| {
        let rows = (render_height / ROW_HEIGHT).floor() as i64
            + if settings.page_on_scroll { 1 } else { -1 };
        rows.max(20) as usize
    })
}

/// The `-n` of a page: one more than the limit, to know whether there is a next page.
pub fn max_entries(limit: usize) -> usize {
    limit + 1
}

/// A Timeline entry (`GitTimelineItem`).
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// The id: the hash, `~` for the index, empty for the working tree.
    pub id: String,
    pub kind: ItemKind,
    /// The commit, `~` (index) or empty (working tree).
    pub reference: String,
    /// What it is compared with: the next commit, the empty tree, `HEAD` or `~`.
    pub previous_ref: String,
    /// The first line of the message.
    pub label: String,
    /// The whole message (what Copy Commit Message copies).
    pub message: String,
    pub description: String,
    /// Milliseconds since the epoch.
    pub timestamp_ms: i64,
    pub tooltip: String,
}

impl Item {
    pub fn short_ref(&self) -> String {
        shorten(&self.reference)
    }

    pub fn short_previous_ref(&self) -> String {
        shorten(&self.previous_ref)
    }

    /// `{0} (Working Tree)`, `{0} (Index)` or `{0} ({1}) ↔ {0} ({2})`: the title of the diff
    /// the item opens (`resolveTimelineOpenDiffCommand`).
    pub fn open_diff_title(&self, name: &str) -> String {
        if (self.previous_ref == "HEAD" || self.previous_ref == "~") && self.reference.is_empty() {
            format!("{name} (Working Tree)")
        } else if self.previous_ref == "HEAD" && self.reference == "~" {
            format!("{name} (Index)")
        } else {
            format!(
                "{name} ({}) \u{2194} {name} ({})",
                self.short_previous_ref(),
                self.short_ref()
            )
        }
    }

    /// The side of a compare: `{0} (Working Tree)`, `{0} (Index)` or `{0} ({1})`.
    pub fn compare_title(&self, name: &str) -> String {
        if (self.previous_ref == "HEAD" || self.previous_ref == "~") && self.reference.is_empty() {
            format!("{name} (Working Tree)")
        } else if self.previous_ref == "HEAD" && self.reference == "~" {
            format!("{name} (Index)")
        } else {
            format!("{name} ({})", self.short_ref())
        }
    }
}

/// `shortenRef`: the first 8 characters of a hash (and of a `^` parent), special refs whole.
fn shorten(r: &str) -> String {
    if r.is_empty() || r == "~" || r == "HEAD" {
        r.to_string()
    } else if let Some(base) = r.strip_suffix('^') {
        format!("{}^", base.chars().take(8).collect::<String>())
    } else {
        r.chars().take(8).collect()
    }
}

/// What one page of the log makes.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub items: Vec<Item>,
    /// The hash the next page starts at, when there is one.
    pub cursor: Option<String>,
}

fn first_line(message: &str) -> &str {
    message.split('\n').next().unwrap_or("")
}

/// `1 file changed, 2 insertions(+), 1 deletion(-)` (`MR`).
pub fn short_stat_text(s: &ShortStat) -> String {
    let mut text = if s.files == 1 {
        format!("{} file changed", s.files)
    } else {
        format!("{} files changed", s.files)
    };
    if s.insertions > 0 {
        text += &if s.insertions == 1 {
            format!(", {} insertion(+)", s.insertions)
        } else {
            format!(", {} insertions(+)", s.insertions)
        };
    }
    if s.deletions > 0 {
        text += &if s.deletions == 1 {
            format!(", {} deletion(-)", s.deletions)
        } else {
            format!(", {} deletions(-)", s.deletions)
        };
    }
    text
}

/// A hover: who and when, the message, the line totals (`Rl`).
fn tooltip(
    name: &str,
    email: Option<&str>,
    when: i64,
    now: i64,
    body: &str,
    stat: Option<&ShortStat>,
) -> String {
    let mut text = String::new();
    if !name.is_empty() {
        text += name;
        if let Some(email) = email.filter(|e| !e.is_empty()) {
            text += &format!(" <{email}>");
        }
        if when > 0 {
            text += &format!(", {}", from_now(when / 1000, now));
        }
        text += "\n\n";
    }
    text += body;
    text += "\n\n---";
    if let Some(stat) = stat {
        text += &format!("\n\n{}\n\n---", short_stat_text(stat));
    }
    text
}

/// One page of commits (`provideTimeline`'s middle): `entries` is the log asked for with
/// `max_entries`; when that many came back the last one is dropped and its hash is the next
/// page's cursor. Each item is compared with the next entry, the last with the empty tree.
pub fn commit_page(
    mut entries: Vec<LogEntry>,
    max_entries: Option<usize>,
    empty_tree: &str,
    settings: &Settings,
    now: i64,
) -> Page {
    let cursor = match (entries.last(), max_entries) {
        (Some(last), Some(n)) if entries.len() >= n => Some(last.hash.clone()),
        _ => None,
    };
    if let (Some(n), true) = (max_entries, cursor.is_some()) {
        entries.truncate(n - 1);
    }
    let items = entries
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let date = if settings.authored {
                e.author_date
            } else {
                e.commit_date
            };
            let previous = entries
                .get(i + 1)
                .map(|n| n.hash.clone())
                .unwrap_or_else(|| empty_tree.to_string());
            Item {
                id: e.hash.clone(),
                kind: ItemKind::Commit,
                reference: e.hash.clone(),
                previous_ref: previous,
                label: first_line(&e.message).to_string(),
                message: e.message.clone(),
                description: if settings.show_author {
                    e.author_name.clone()
                } else {
                    String::new()
                },
                timestamp_ms: date * 1000,
                tooltip: tooltip(
                    &e.author_name,
                    Some(&e.author_email),
                    date * 1000,
                    now,
                    &e.message,
                    e.short_stat.as_ref(),
                ),
            }
        })
        .collect();
    Page { items, cursor }
}

/// The first page's extras: `Staged Changes` above the commits (the file is in the index
/// group) and, with `git.timeline.showUncommitted`, `Uncommitted Changes` above that. `staged`
/// and `working` are the file's status text in those groups.
pub fn first_page_extras(
    staged: Option<&str>,
    working: Option<&str>,
    settings: &Settings,
    operation_date_ms: i64,
    now_ms: i64,
) -> Vec<Item> {
    let mut items = Vec::new();
    if let Some(text) = working.filter(|_| settings.show_uncommitted) {
        items.push(Item {
            id: String::new(),
            kind: ItemKind::Uncommitted,
            reference: String::new(),
            previous_ref: if staged.is_some() { "~" } else { "HEAD" }.to_string(),
            label: "Uncommitted Changes".to_string(),
            message: "Uncommitted Changes".to_string(),
            description: String::new(),
            timestamp_ms: now_ms,
            tooltip: tooltip("You", None, now_ms, now_ms / 1000, text, None),
        });
    }
    if let Some(text) = staged {
        items.push(Item {
            id: "~".to_string(),
            kind: ItemKind::Staged,
            reference: "~".to_string(),
            previous_ref: "HEAD".to_string(),
            label: "Staged Changes".to_string(),
            message: "Staged Changes".to_string(),
            description: String::new(),
            timestamp_ms: operation_date_ms,
            tooltip: tooltip("You", None, operation_date_ms, now_ms / 1000, text, None),
        });
    }
    items
}

/// The time shown at the right of a row: `fromNow` with the short words, hidden when it
/// repeats the row above (`rjn`).
pub fn relative_times(items: &[Item], now: i64) -> Vec<(String, bool)> {
    let mut last: Option<String> = None;
    items
        .iter()
        .map(|i| {
            let text = short_from_now(i.timestamp_ms / 1000, now);
            let hide = last.as_deref() == Some(text.as_str());
            last = Some(text.clone());
            (text, hide)
        })
        .collect()
}
