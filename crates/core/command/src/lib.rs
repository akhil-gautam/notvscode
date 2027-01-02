//! Command ids (VS Code ids verbatim), metadata, and a generic handler registry.
//! The handler type `H` is chosen by the consumer: the UI stores app-level closures,
//! the editor core stores `fn(&mut Editor, &Args)` tables.

use serde::de::DeserializeOwned;
use std::{collections::HashMap, fmt};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CommandId(pub &'static str);

impl fmt::Display for CommandId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandMeta {
    pub id: CommandId,
    pub title: &'static str,
    pub category: Option<&'static str>,
}

impl CommandMeta {
    /// "Category: Title" as the palette shows it, or just "Title".
    pub fn display_title(&self) -> String {
        match self.category {
            Some(c) => format!("{c}: {}", self.title),
            None => self.title.to_string(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Args(pub serde_json::Value);

impl Args {
    pub fn none() -> Self {
        Args(serde_json::Value::Null)
    }

    pub fn get<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        self.0
            .get(key)
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
    }
}

#[derive(Debug)]
pub struct Entry<H> {
    pub meta: CommandMeta,
    pub handler: H,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("command already registered: {0}")]
pub struct DuplicateCommand(pub String);

#[derive(Debug)]
pub struct Registry<H> {
    entries: HashMap<&'static str, Entry<H>>,
}

impl<H> Default for Registry<H> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }
}

impl<H> Registry<H> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, meta: CommandMeta, handler: H) -> Result<(), DuplicateCommand> {
        if self.entries.contains_key(meta.id.0) {
            return Err(DuplicateCommand(meta.id.0.to_string()));
        }
        self.entries.insert(meta.id.0, Entry { meta, handler });
        Ok(())
    }

    /// Forgets command `id`, one that is gone with what brought it.
    pub fn unregister(&mut self, id: &str) {
        self.entries.remove(id);
    }

    pub fn get(&self, id: &str) -> Option<&Entry<H>> {
        self.entries.get(id)
    }

    pub fn contains(&self, id: &str) -> bool {
        self.entries.contains_key(id)
    }

    /// Entries sorted by title, stable for equal titles by id.
    pub fn iter(&self) -> impl Iterator<Item = &Entry<H>> {
        let mut v: Vec<&Entry<H>> = self.entries.values().collect();
        v.sort_by(|a, b| {
            a.meta
                .title
                .cmp(b.meta.title)
                .then(a.meta.id.cmp(&b.meta.id))
        });
        v.into_iter()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}
