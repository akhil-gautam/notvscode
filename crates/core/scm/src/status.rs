//! What `git status` means in the Source Control view: VS Code's `Status` for each file, its
//! resource group (Merge Changes, Staged Changes, Changes), its decoration (letter, colour,
//! tooltip, strike-through), and the branch label the status bar shows.
use std::path::{Path, PathBuf};

/// A file's state in a group (VS Code's `Status` enum).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Status {
    IndexModified,
    IndexAdded,
    IndexDeleted,
    IndexRenamed,
    IndexCopied,
    Modified,
    Deleted,
    Untracked,
    Ignored,
    IntentToAdd,
    IntentToRename,
    TypeChanged,
    AddedByUs,
    AddedByThem,
    DeletedByUs,
    DeletedByThem,
    BothAdded,
    BothDeleted,
    BothModified,
}

impl Status {
    /// `Resource.getStatusLetter`.
    pub fn letter(self) -> &'static str {
        use Status::*;
        match self {
            IndexModified | Modified => "M",
            IndexAdded | IntentToAdd => "A",
            IndexDeleted | Deleted => "D",
            IndexRenamed | IntentToRename => "R",
            TypeChanged => "T",
            Untracked => "U",
            Ignored => "I",
            IndexCopied => "C",
            BothDeleted | AddedByUs | DeletedByThem | AddedByThem | DeletedByUs | BothAdded
            | BothModified => "!",
        }
    }

    /// `Resource.getStatusText`: the decoration's tooltip.
    pub fn text(self) -> &'static str {
        use Status::*;
        match self {
            IndexModified => "Index Modified",
            Modified => "Modified",
            IndexAdded => "Index Added",
            IndexDeleted => "Index Deleted",
            Deleted => "Deleted",
            IndexRenamed => "Index Renamed",
            IndexCopied => "Index Copied",
            Untracked => "Untracked",
            Ignored => "Ignored",
            IntentToAdd => "Intent to Add",
            IntentToRename => "Intent to Rename",
            TypeChanged => "Type Changed",
            BothDeleted => "Conflict: Both Deleted",
            AddedByUs => "Conflict: Added By Us",
            DeletedByThem => "Conflict: Deleted By Them",
            AddedByThem => "Conflict: Added By Them",
            DeletedByUs => "Conflict: Deleted By Us",
            BothAdded => "Conflict: Both Added",
            BothModified => "Conflict: Both Modified",
        }
    }

    /// `Resource.getStatusColor`: the theme colour of the letter and the file name.
    pub fn color_key(self) -> &'static str {
        use Status::*;
        match self {
            IndexModified => "gitDecoration.stageModifiedResourceForeground",
            Modified | TypeChanged => "gitDecoration.modifiedResourceForeground",
            IndexDeleted => "gitDecoration.stageDeletedResourceForeground",
            Deleted => "gitDecoration.deletedResourceForeground",
            IndexAdded | IntentToAdd => "gitDecoration.addedResourceForeground",
            IndexCopied | IndexRenamed | IntentToRename => {
                "gitDecoration.renamedResourceForeground"
            }
            Untracked => "gitDecoration.untrackedResourceForeground",
            Ignored => "gitDecoration.ignoredResourceForeground",
            BothDeleted | AddedByUs | DeletedByThem | AddedByThem | DeletedByUs | BothAdded
            | BothModified => "gitDecoration.conflictingResourceForeground",
        }
    }

    /// Deleted files are struck through.
    pub fn strike_through(self) -> bool {
        use Status::*;
        matches!(
            self,
            Deleted | BothDeleted | DeletedByThem | DeletedByUs | IndexDeleted
        )
    }

    /// The file is gone from the working tree (it opens from git, not from disk).
    pub fn is_deleted(self) -> bool {
        matches!(self, Status::Deleted | Status::IndexDeleted)
    }
}

/// A resource group, in the order the view lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GroupKind {
    Merge,
    Index,
    WorkingTree,
}

impl GroupKind {
    pub const ALL: [GroupKind; 3] = [GroupKind::Merge, GroupKind::Index, GroupKind::WorkingTree];

    /// The group's label (`repository.ts`).
    pub fn label(self) -> &'static str {
        match self {
            GroupKind::Merge => "Merge Changes",
            GroupKind::Index => "Staged Changes",
            GroupKind::WorkingTree => "Changes",
        }
    }

    /// The group id, the `scmResourceGroup` context key's value.
    pub fn id(self) -> &'static str {
        match self {
            GroupKind::Merge => "merge",
            GroupKind::Index => "index",
            GroupKind::WorkingTree => "workingTree",
        }
    }

    /// VS Code hides the merge and index groups when they are empty
    /// (`hideWhenEmpty`); Changes always shows.
    pub fn hide_when_empty(self) -> bool {
        self != GroupKind::WorkingTree
    }
}

/// One `git status -z` entry: the two status letters, the path, and for a rename or copy
/// the new path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusEntry {
    pub x: char,
    pub y: char,
    /// The path as git printed it, byte for byte (a name need not be UTF-8).
    pub path: PathBuf,
    pub rename: Option<PathBuf>,
}

/// Parse `git status -z` (porcelain v1) like VS Code's `GitStatusParser`: `XY path\0`, with
/// the new path first for a rename (`R  new\0old\0`). Entries ending in `/` (nested
/// repositories) are skipped; a truncated entry at the end is dropped.
pub fn parse_status(raw: &[u8]) -> Vec<StatusEntry> {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let path = |b: &[u8]| PathBuf::from(OsStr::from_bytes(b));
    let mut fields = raw.split(|&b| b == 0);
    let mut out = Vec::new();
    while let Some(field) = fields.next() {
        let [x, y, b' ', first @ ..] = field else {
            continue;
        };
        let (x, y) = (char::from(*x), char::from(*y));
        let (name, rename) = if x == 'R' || y == 'R' || x == 'C' {
            match fields.next() {
                Some(original) => (original, Some(first)),
                None => break,
            }
        } else {
            (first, None)
        };
        if name.is_empty() || name.ends_with(b"/") {
            continue;
        }
        out.push(StatusEntry {
            x,
            y,
            path: path(name),
            rename: rename.map(path),
        });
    }
    out
}

/// A file in a group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resource {
    /// Where the file is: the new path of a rename.
    pub path: PathBuf,
    /// The path in HEAD or the index before a rename or copy.
    pub original: Option<PathBuf>,
    pub status: Status,
}

impl Resource {
    fn new(root: &Path, e: &StatusEntry, status: Status) -> Resource {
        let original = root.join(&e.path);
        let renamed = e.rename.as_ref().map(|r| root.join(r));
        let uses_rename = matches!(
            status,
            Status::Modified
                | Status::Deleted
                | Status::IndexRenamed
                | Status::IndexCopied
                | Status::IntentToRename
        );
        match renamed {
            Some(new) if uses_rename => Resource {
                path: new,
                original: Some(original),
                status,
            },
            _ => Resource {
                path: original,
                original: None,
                status,
            },
        }
    }
}

/// HEAD: a branch (with no commit before the first one), or a detached commit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Head {
    pub name: Option<String>,
    pub commit: Option<String>,
}

impl Head {
    /// The branch name, else the commit's first 8 characters (`headShortName`).
    pub fn short_name(&self) -> String {
        match (&self.name, &self.commit) {
            (Some(name), _) => name.clone(),
            (None, Some(commit)) => commit.chars().take(8).collect(),
            (None, None) => String::new(),
        }
    }
}

/// A repository's groups and HEAD after a status.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RepoState {
    pub head: Head,
    pub merge: Vec<Resource>,
    pub index: Vec<Resource>,
    pub working_tree: Vec<Resource>,
    pub merge_in_progress: bool,
    /// A rebase stopped (VS Code's `rebaseCommit`).
    pub rebase_in_progress: bool,
    /// The commit the stopped rebase is at, when git can show it (VS Code `rebaseCommit`):
    /// the input shows its message, and warns when the text differs from it.
    pub rebase_commit: Option<crate::input::RebaseCommit>,
    /// A cherry-pick stopped for its conflicts (`CHERRY_PICK_HEAD`).
    pub cherry_pick_in_progress: bool,
}

impl RepoState {
    /// Sort status entries into groups like `repository.ts` (`git.untrackedChanges`:
    /// `mixed`, untracked files in Changes).
    pub fn new(root: &Path, entries: &[StatusEntry], head: Head, merge: bool) -> RepoState {
        use Status::*;
        let mut s = RepoState {
            head,
            merge_in_progress: merge,
            ..RepoState::default()
        };
        for e in entries {
            let conflict = match (e.x, e.y) {
                ('?', '?') => {
                    s.working_tree.push(Resource::new(root, e, Untracked));
                    continue;
                }
                ('!', '!') => {
                    s.working_tree.push(Resource::new(root, e, Ignored));
                    continue;
                }
                ('D', 'D') => Some(BothDeleted),
                ('A', 'U') => Some(AddedByUs),
                ('U', 'D') => Some(DeletedByThem),
                ('U', 'A') => Some(AddedByThem),
                ('D', 'U') => Some(DeletedByUs),
                ('A', 'A') => Some(BothAdded),
                ('U', 'U') => Some(BothModified),
                _ => None,
            };
            if let Some(status) = conflict {
                s.merge.push(Resource::new(root, e, status));
                continue;
            }
            let index = match e.x {
                'M' => Some(IndexModified),
                'A' => Some(IndexAdded),
                'D' => Some(IndexDeleted),
                'R' => Some(IndexRenamed),
                'C' => Some(IndexCopied),
                _ => None,
            };
            if let Some(status) = index {
                s.index.push(Resource::new(root, e, status));
            }
            let working = match e.y {
                'M' => Some(Modified),
                'D' => Some(Deleted),
                'A' => Some(IntentToAdd),
                'R' => Some(IntentToRename),
                'T' => Some(TypeChanged),
                _ => None,
            };
            if let Some(status) = working {
                s.working_tree.push(Resource::new(root, e, status));
            }
        }
        s
    }

    pub fn group(&self, kind: GroupKind) -> &[Resource] {
        match kind {
            GroupKind::Merge => &self.merge,
            GroupKind::Index => &self.index,
            GroupKind::WorkingTree => &self.working_tree,
        }
    }

    /// The status bar's branch label (`headLabel`): the branch or short commit, then `*`
    /// with working tree changes, `+` with staged ones, `!` during a merge or a rebase.
    pub fn head_label(&self) -> String {
        if self.head.name.is_none() && self.head.commit.is_none() {
            return String::new();
        }
        let mut label = self.head.short_name();
        if !self.working_tree.is_empty() {
            label.push('*');
        }
        if !self.index.is_empty() {
            label.push('+');
        }
        if self.merge_in_progress || self.rebase_in_progress {
            label.push('!');
        }
        label
    }

    /// The Source Control badge (`git.countBadge`: `all`): every resource in every group.
    pub fn count(&self) -> usize {
        self.merge.len() + self.index.len() + self.working_tree.len()
    }

    /// There is something to commit (the Commit button is enabled).
    pub fn has_changes_to_commit(&self) -> bool {
        !self.index.is_empty() || !self.working_tree.is_empty() || !self.merge.is_empty()
    }
}
