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

    /// `nearestReference`: the one whose URI shares the longest prefix with `path`'s, then
    /// the closest to `position` (lines weigh 100 columns).
    pub fn nearest_reference(&self, path: &Path, position: Position) -> Option<usize> {
        let uri = path_to_uri(path).as_str().to_string();
        let prefix = |r: &Reference| {
            let other = path_to_uri(&r.path).as_str().to_string();
            uri.bytes()
                .zip(other.bytes())
                .take_while(|(a, b)| a == b)
                .count()
        };
        let distance = |r: &Reference| {
            (r.range.start.line.abs_diff(position.line) as u64) * 100
                + r.range.start.character.abs_diff(position.character) as u64
        };
        // The first of equals wins (a stable sort).
        (0..self.references.len()).min_by(|&a, &b| {
            let (ra, rb) = (&self.references[a], &self.references[b]);
            prefix(rb)
                .cmp(&prefix(ra))
                .then_with(|| distance(ra).cmp(&distance(rb)))
        })
    }

    /// The references view's `nearest`: in `path`, the location containing `position`, else
    /// the first ending after it, else the file's last; in another file, the first location
    /// of the file with the longest URI prefix in common. (VS Code compares each file with
    /// the first file's prefix length, not the best so far, so the last file beating the
    /// first wins; this keeps that.)
    pub fn view_nearest(&self, path: &Path, position: Position) -> Option<usize> {
        let groups = self.group_ranges();
        if let Some(g) = groups
            .iter()
            .find(|g| self.references[g.start].path == path)
        {
            let at = key(position);
            let refs = || g.clone().map(|i| (i, &self.references[i]));
            return refs()
                .find(|(_, r)| key(r.range.start) <= at && at <= key(r.range.end))
                .or_else(|| refs().find(|(_, r)| key(r.range.end) > at))
                .map(|(i, _)| i)
                .or(Some(g.end - 1));
        }
        let uri = path_to_uri(path).as_str().to_string();
        let prefix = |g: &std::ops::Range<usize>| {
            let other = path_to_uri(&self.references[g.start].path)
                .as_str()
                .to_string();
            uri.bytes()
                .zip(other.bytes())
                .take_while(|(a, b)| a == b)
                .count()
        };
        let first = prefix(groups.first()?);
        let best = groups.iter().rposition(|g| prefix(g) > first).unwrap_or(0);
        Some(groups[best].start)
    }

    /// `nextOrPreviousReference`: within the file, then on to the next file's first (or the
    /// previous file's last), round the list.
    pub fn next_or_previous(&self, index: usize, next: bool) -> Option<usize> {
        let groups = self.group_ranges();
        let g = groups.iter().position(|r| r.contains(&index))?;
        let group = &groups[g];
        let (count, at) = (group.len(), index - group.start);
        if groups.len() == 1 || (next && at + 1 < count) || (!next && at > 0) {
            let at = if next {
                (at + 1) % count
            } else {
                (at + count - 1) % count
            };
            return Some(group.start + at);
        }
        let n = groups.len();
        Some(if next {
            groups[(g + 1) % n].start
        } else {
            groups[(g + n - 1) % n].end - 1
        })
    }

    /// Each file's references, as index ranges.
    pub fn group_ranges(&self) -> Vec<std::ops::Range<usize>> {
        let mut out: Vec<std::ops::Range<usize>> = Vec::new();
        for (i, r) in self.references.iter().enumerate() {
            match out.last_mut() {
                Some(g) if self.references[g.start].path == r.path => g.end = i + 1,
                _ => out.push(i..i + 1),
            }
        }
        out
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
