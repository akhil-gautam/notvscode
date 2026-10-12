//! What a server registered at run time with `client/registerCapability`, kept per server
//! and dropped when the server stops. `ServerRef::capabilities` stays the static answer
//! to `initialize`; the shell reads both.
use crate::{lsp, uri_to_path};
use globset::GlobMatcher;
use lsp::{DocumentFilter, FileSystemWatcher, Uri};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

/// Registrations one server may hold; a server asking for more is ignored past this.
pub const MAX_REGISTRATIONS: usize = 1024;
/// File watchers one server may hold across all its registrations.
pub const MAX_WATCHERS: usize = 4096;

/// One `client/registerCapability` entry that parsed.
#[derive(Clone, Debug)]
pub struct Registration {
    pub method: String,
    pub options: Value,
    /// `documentSelector` of the options, its globs compiled once; `None` selects every
    /// document.
    selector: Option<Vec<Filter>>,
    watchers: Vec<FileSystemWatcher>,
}

/// A `DocumentFilter` with its pattern compiled (`None` inside: not a valid glob, so the
/// filter selects nothing).
#[derive(Clone, Debug)]
struct Filter {
    language: Option<String>,
    scheme: Option<String>,
    pattern: Option<Option<GlobMatcher>>,
}

/// The registrations of one server, by registration id (kept in id order).
#[derive(Default, Clone, Debug)]
pub struct Registrations {
    by_id: BTreeMap<String, Registration>,
    /// How many selector globs were compiled. For tests.
    compiled: usize,
    /// Bumped by every change; a compiled view of the watchers is stale when it differs.
    generation: u64,
}

impl Registrations {
    /// Remember each registration; a malformed one (no id or method, options that do not
    /// parse) is skipped with a warning and the rest are kept. The same id replaces.
    pub fn register(&mut self, regs: Vec<lsp::Registration>) {
        for reg in regs {
            if reg.id.is_empty() || reg.method.is_empty() {
                tracing::warn!("ignoring a registration without an id or a method");
                continue;
            }
            let options = reg.register_options.unwrap_or(Value::Null);
            let Some((parsed, compiled)) = parse(&reg.method, options) else {
                tracing::warn!(method = %reg.method, "ignoring a malformed registration");
                continue;
            };
            if !self.by_id.contains_key(&reg.id) && self.by_id.len() >= MAX_REGISTRATIONS {
                tracing::warn!("ignoring a registration past the limit");
                continue;
            }
            let others: usize = self
                .by_id
                .iter()
                .filter(|(id, _)| **id != reg.id)
                .map(|(_, r)| r.watchers.len())
                .sum();
            if others + parsed.watchers.len() > MAX_WATCHERS {
                tracing::warn!("ignoring a registration past the watcher limit");
                continue;
            }
            self.compiled += compiled;
            self.by_id.insert(reg.id, parsed);
            self.generation += 1;
        }
    }

    pub fn unregister(&mut self, ids: &[String]) {
        for id in ids {
            if self.by_id.remove(id).is_some() {
                self.generation += 1;
            }
        }
    }

    /// Drop everything (the server stopped).
    pub fn clear(&mut self) {
        if !self.by_id.is_empty() {
            self.generation += 1;
        }
        self.by_id.clear();
    }

    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// How many selector globs were compiled (once each, when registered).
    pub fn compiled_patterns(&self) -> usize {
        self.compiled
    }

    /// Whether a registration of `method` selects this document.
    pub fn has(&self, method: &str, uri: &Uri, language_id: &str) -> bool {
        self.options(method, uri, language_id).is_some()
    }

    /// The options of the first registration of `method` that selects this document.
    pub fn options(&self, method: &str, uri: &Uri, language_id: &str) -> Option<&Value> {
        self.by_id
            .values()
            .find(|r| r.method == method && selects(r.selector.as_deref(), uri, language_id))
            .map(|r| &r.options)
    }

    /// How many watchers all `workspace/didChangeWatchedFiles` registrations hold.
    pub fn watcher_count(&self) -> usize {
        self.by_id.values().map(|r| r.watchers.len()).sum()
    }

    /// The watchers of every `workspace/didChangeWatchedFiles` registration.
    pub fn watchers(&self) -> Vec<&FileSystemWatcher> {
        self.by_id.values().flat_map(|r| &r.watchers).collect()
    }
}

/// The registration and how many selector globs it compiled.
fn parse(method: &str, options: Value) -> Option<(Registration, usize)> {
    let mut watchers = Vec::new();
    if method == "workspace/didChangeWatchedFiles" {
        let parsed: lsp::DidChangeWatchedFilesRegistrationOptions =
            serde_json::from_value(options.clone()).ok()?;
        watchers = parsed.watchers;
    }
    let mut compiled = 0;
    let selector = match options.get("documentSelector") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let filters = serde_json::from_value::<Vec<DocumentFilter>>(v.clone()).ok()?;
            Some(
                filters
                    .into_iter()
                    .map(|f| Filter {
                        language: f.language,
                        scheme: f.scheme,
                        pattern: f.pattern.map(|p| {
                            compiled += 1;
                            crate::watch::compile_glob(&p)
                        }),
                    })
                    .collect(),
            )
        }
    };
    Some((
        Registration {
            method: method.to_string(),
            options,
            selector,
            watchers,
        },
        compiled,
    ))
}

/// A document selector matches when any filter does; a filter needs every field it has, and
/// `*` for a language or a scheme matches any (the bundle's `score`).
fn selects(selector: Option<&[Filter]>, uri: &Uri, language_id: &str) -> bool {
    let Some(filters) = selector else {
        return true;
    };
    filters.iter().any(|f| {
        if f.language.is_none() && f.scheme.is_none() && f.pattern.is_none() {
            return false;
        }
        if f.language
            .as_deref()
            .is_some_and(|l| l != "*" && l != language_id)
        {
            return false;
        }
        let scheme = uri.as_str().split_once(':').map_or("", |(s, _)| s);
        if f.scheme
            .as_deref()
            .is_some_and(|s| s != "*" && !s.eq_ignore_ascii_case(scheme))
        {
            return false;
        }
        match &f.pattern {
            None => true,
            Some(glob) => glob.as_ref().is_some_and(|g| pattern_matches(g, uri)),
        }
    })
}

fn pattern_matches(glob: &GlobMatcher, uri: &Uri) -> bool {
    match uri_to_path(uri) {
        Some(path) => glob_matches_path(glob, &path),
        None => glob.is_match(uri.as_str().split_once(':').map_or("", |(_, r)| r)),
    }
}

fn glob_matches_path(glob: &GlobMatcher, path: &Path) -> bool {
    glob.is_match(path) || glob.is_match(path.strip_prefix("/").unwrap_or(path))
}
