//! The open folder, headless: VS Code's exclude globs and .gitignore rules, the explorer's
//! file tree, file operations, Quick Open's file index and fuzzy scoring, workspace text
//! search, and the editor groups with their tabs. No UI dependencies.
pub mod backup;
mod exclude;
mod file_index;
pub mod filters;
pub mod fuzzy;
mod gitignore;
pub mod grid;
mod groups;
pub mod instance;
pub mod markers_filter;
mod names;
pub mod nav_history;
pub mod notifications;
mod ops;
pub mod quick_pick;
pub mod recently_closed;
pub mod search;
pub mod session;
mod storage;
pub mod trash_fuse;
mod tree;
pub mod trust;
pub mod view_memento;

pub(crate) use exclude::is_exception_key;
pub use exclude::{
    ExcludeDecision, ExcludeSet, exception_rg_globs, fs_ignore_case, glob, merge_excludes,
};
pub use file_index::{
    ChangePlan, FileIndex, FileMatch, IndexRules, MAX_FILE_RESULTS, MAX_INDEXED_FILES,
    QuickOpenQuery, QuickOpenResults, parse_quick_open_query, sync_stat_count,
};
pub use gitignore::GitIgnore;
pub use grid::{
    Axis, Direction, Grid, Layout, LayoutGroup, MIN_GROUP_HEIGHT, MIN_GROUP_WIDTH, Rect, SashSpec,
    Sizing, leaf_count,
};
pub use groups::{Arrange, EditorGroups, Group, GroupId, MIN_GROUP_FRACTION, OpenMode, Tab};
pub use names::{
    Lexicographic, SortKey, SortOptions, SortOrder, compare_entries, compare_file_names,
    compare_file_names_default, compare_paths, tildify,
};
pub use nav_history::{NavStack, NavStacks, Pane, Reason, Sel};
pub use ops::{
    NameProblem, OpError, Severity, copy_into, create_file, create_folder, delete_permanently,
    increment_file_name, is_cross_device, move_across_devices, move_across_devices_with, move_into,
    move_into_via, move_to_trash, rename, validate_name,
};
pub use storage::{MAX_EDITOR_HISTORY, MAX_RECENT, Storage, WorkspaceFlags};
pub use tree::{
    DirEntryInfo, EntryKind, FileTree, Row, listing_lookup_count, read_dir_entries,
    read_dir_entries_with_times,
};
pub use trust::{TrustStore, WorkspaceId};
