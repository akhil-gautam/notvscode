//! VS Code's `ReferencesModel`: the locations a definition, implementation or references
//! request returned, sorted by file URI and range, duplicates dropped, grouped by file; the
//! provider's first location stays the one Go to Definition opens.
use crate::uri::{path_to_uri, uri_to_path};
use lsp_types::{GotoDefinitionResponse, Location, LocationLink, Position, Range};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    pub path: PathBuf,
    /// Where the cursor goes and what is highlighted: a link's `targetSelectionRange`,
    /// else the location's range.
    pub range: Range,
    /// The location's (or link's target) range.
    pub full_range: Range,
    /// The first location in the server's reply.
    pub provider_first: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReferencesModel {
    pub references: Vec<Reference>,
}

fn key(p: Position) -> (u32, u32) {
    (p.line, p.character)
}

/// `Range.compareRangesUsingStarts`.
fn compare_ranges(a: &Range, b: &Range) -> std::cmp::Ordering {
    key(a.start)
        .cmp(&key(b.start))
        .then_with(|| key(a.end).cmp(&key(b.end)))
}

impl ReferencesModel {
    /// The reply of `textDocument/definition` (also declaration, type definition and
    /// implementation, which share its shape). Locations outside the file system are left out.
    pub fn from_response(response: Option<GotoDefinitionResponse>) -> Self {
        let links: Vec<(PathBuf, Range, Range)> = match response {
            None => Vec::new(),
            Some(GotoDefinitionResponse::Scalar(l)) => location(l).into_iter().collect(),
            Some(GotoDefinitionResponse::Array(ls)) => {
                ls.into_iter().filter_map(location).collect()
            }
            Some(GotoDefinitionResponse::Link(ls)) => ls.into_iter().filter_map(link).collect(),
        };
        Self::new(links)
    }

    /// `textDocument/references`.
    pub fn from_locations(locations: Option<Vec<Location>>) -> Self {
        Self::new(
            locations
                .unwrap_or_default()
                .into_iter()
                .filter_map(location)
                .collect(),
        )
    }

    /// `(path, full range, selection range)` in the server's order.
    fn new(links: Vec<(PathBuf, Range, Range)>) -> Self {
        let first = links.first().cloned();
        let mut links: Vec<(String, PathBuf, Range, Range)> = links
            .into_iter()
            .map(|(p, full, sel)| (path_to_uri(&p).as_str().to_string(), p, full, sel))
            .collect();
        links.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| compare_ranges(&a.2, &b.2)));
        let mut references: Vec<Reference> = Vec::new();
        let mut first_taken = false;
        for (_, path, full, sel) in links {
            if references
                .last()
                .is_some_and(|r| r.path == path && r.full_range == full)
            {
                continue;
            }
            let provider_first = !first_taken
                && first
                    .as_ref()
                    .is_some_and(|(p, f, s)| *p == path && *f == full && *s == sel);
            first_taken |= provider_first;
            references.push(Reference {
                path,
                range: sel,
                full_range: full,
                provider_first,
            });
        }
        ReferencesModel { references }
    }

    pub fn is_empty(&self) -> bool {
        self.references.is_empty()
    }

    /// `firstReference`: the server's first location, else the first in order.
    pub fn first_reference(&self) -> Option<&Reference> {
        self.references
            .iter()
            .find(|r| r.provider_first)
            .or(self.references.first())
    }

    /// `referenceAt`: a location in `path` whose range contains `position`.
    pub fn reference_at(&self, path: &Path, position: Position) -> Option<&Reference> {
        self.references.iter().find(|r| {
            r.path == path
                && key(r.range.start) <= key(position)
                && key(position) <= key(r.range.end)
        })
    }

    /// The references by file, in order.
    pub fn groups(&self) -> Vec<(&Path, Vec<&Reference>)> {
        let mut groups: Vec<(&Path, Vec<&Reference>)> = Vec::new();
        for r in &self.references {
            match groups.last_mut() {
                Some((p, refs)) if *p == r.path => refs.push(r),
                _ => groups.push((&r.path, vec![r])),
            }
        }
        groups
    }
}

fn location(l: Location) -> Option<(PathBuf, Range, Range)> {
    Some((uri_to_path(&l.uri)?, l.range, l.range))
}

fn link(l: LocationLink) -> Option<(PathBuf, Range, Range)> {
    Some((
        uri_to_path(&l.target_uri)?,
        l.target_range,
        l.target_selection_range,
    ))
}
