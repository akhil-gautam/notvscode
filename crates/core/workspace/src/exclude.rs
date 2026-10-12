//! `files.exclude` / `search.exclude` with VS Code's glob semantics (`vs/base/common/glob`):
//! patterns match '/'-separated paths relative to the workspace root, `*` and `?` stay
//! inside one segment, `**` spans any number, `{a,b}` and `[...]` work, and a pattern can
//! carry a sibling clause (`{"when": "$(basename).ts"}`).
use globset::{Glob, GlobBuilder, GlobSet, GlobSetBuilder};
use nv_settings::ExcludeValue;

#[derive(Clone, Debug, Default)]
pub struct ExcludeSet {
    set: GlobSet,
    /// Per glob in `set`: its sibling clause.
    when: Vec<Option<String>>,
    skipped: usize,
}

/// The one glob builder: VS Code's syntax, `*` and `?` inside a segment. The language
/// servers' watchers and document selectors compile with it too.
pub fn glob(pattern: &str) -> Result<Glob, globset::Error> {
    GlobBuilder::new(pattern)
        .literal_separator(true)
        .backslash_escape(true)
        .build()
}

impl ExcludeSet {
    /// Active patterns become globs; disabled ones are dropped and invalid ones skipped
    /// (logged and counted).
    pub fn new(patterns: &[(String, ExcludeValue)]) -> Self {
        let mut builder = GlobSetBuilder::new();
        let mut when = Vec::new();
        let mut skipped = 0;
        for (pattern, value) in patterns {
            if !value.is_active() {
                continue;
            }
            match glob(pattern) {
                Ok(g) => {
                    builder.add(g);
                    when.push(value.when().map(str::to_string));
                }
                Err(err) => {
                    tracing::warn!(pattern, %err, "invalid exclude glob; skipped");
                    skipped += 1;
                }
            }
        }
        let set = builder.build().unwrap_or_else(|err| {
            tracing::warn!(%err, "exclude globs failed to compile; excluding nothing");
            GlobSet::empty()
        });
        Self { set, when, skipped }
    }

    /// Several settings' patterns at once (`files.exclude` plus `search.exclude`).
    pub fn union(lists: &[&[(String, ExcludeValue)]]) -> Self {
        let all: Vec<(String, ExcludeValue)> =
            lists.iter().flat_map(|l| l.iter().cloned()).collect();
        Self::new(&all)
    }

    pub fn len(&self) -> usize {
        self.when.len()
    }

    pub fn is_empty(&self) -> bool {
        self.when.is_empty()
    }

    /// Patterns that did not compile.
    pub fn skipped(&self) -> usize {
        self.skipped
    }

    /// Whether `rel` (relative to the root, '/'-separated) is excluded. `has_sibling(name)`
    /// says whether a file called `name` sits in the same directory as `rel`.
    pub fn is_excluded(&self, rel: &str, has_sibling: &dyn Fn(&str) -> bool) -> bool {
        if self.is_empty() || rel.is_empty() {
            return false;
        }
        self.set
            .matches(rel)
            .into_iter()
            .any(|ix| match &self.when[ix] {
                None => true,
                Some(clause) => {
                    let name = rel.rsplit('/').next().unwrap_or(rel);
                    let base = match name.rfind('.') {
                        Some(dot) if dot > 0 => &name[..dot],
                        _ => name,
                    };
                    has_sibling(&clause.replace("$(basename)", base))
                }
            })
    }
}
