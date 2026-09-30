//! The open folder, headless: VS Code's exclude globs and .gitignore rules, the explorer's
//! file tree, file operations, Quick Open's file index and fuzzy scoring, and workspace
//! text search. No UI dependencies.
mod exclude;
mod gitignore;
mod names;
mod tree;

pub use exclude::ExcludeSet;
pub use gitignore::GitIgnore;
pub use names::compare_file_names;
pub use tree::{DirEntryInfo, EntryKind, FileTree, Row, read_dir_entries};
