//! The window's problems (VS Code's `MarkerService`): each server's diagnostics per file,
//! the counts the status bar shows, and the walk F8 takes through them
//! (`MarkerNavigationService`'s `MarkerList`).
use crate::uri::path_to_uri;
use lsp_types::{DiagnosticSeverity, DiagnosticTag, NumberOrString, Position, Range};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// VS Code's `MarkerSeverity`, lowest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Hint,
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Related {
    pub path: PathBuf,
    pub range: Range,
    pub message: String,
}

/// One diagnostic of one file, in LSP coordinates (UTF-16, as the server sent them).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marker {
    pub path: PathBuf,
    /// Who reported it (a server instance).
    pub owner: String,
    pub severity: Severity,
    pub message: String,
    pub source: Option<String>,
    pub code: Option<String>,
    pub range: Range,
    pub unnecessary: bool,
    pub deprecated: bool,
    pub related: Vec<Related>,
    /// As the server sent it, `data` included: code action requests send it back.
    pub diagnostic: lsp_types::Diagnostic,
}

impl Marker {
    /// vscode-languageclient's `asDiagnostic` then `MarkerService._toMarker`: no severity
    /// means an error, an empty message drops the diagnostic, an end before the start line
    /// moves to the start line.
    pub fn from_lsp(path: &Path, owner: &str, d: &lsp_types::Diagnostic) -> Option<Marker> {
        if d.message.is_empty() {
            return None;
        }
        let severity = match d.severity {
            Some(DiagnosticSeverity::WARNING) => Severity::Warning,
            Some(DiagnosticSeverity::INFORMATION) => Severity::Info,
            Some(DiagnosticSeverity::HINT) => Severity::Hint,
            _ => Severity::Error,
        };
        let mut range = d.range;
        if range.end.line < range.start.line {
            range.end.line = range.start.line;
        }
        let tags = d.tags.as_deref().unwrap_or_default();
        let related = d
            .related_information
            .iter()
            .flatten()
            .filter_map(|r| {
                Some(Related {
                    path: crate::uri::uri_to_path(&r.location.uri)?,
                    range: r.location.range,
                    message: r.message.clone(),
                })
            })
            .collect();
        Some(Marker {
            path: path.to_path_buf(),
            owner: owner.to_string(),
            severity,
            message: d.message.clone(),
            source: d.source.clone(),
            code: d.code.as_ref().map(|c| match c {
                NumberOrString::Number(n) => n.to_string(),
                NumberOrString::String(s) => s.clone(),
            }),
            range,
            unnecessary: tags.contains(&DiagnosticTag::UNNECESSARY),
            deprecated: tags.contains(&DiagnosticTag::DEPRECATED),
            related,
            diagnostic: d.clone(),
        })
    }

    /// The Problems view's `Marker.toString()`: `JSON.stringify` of the `IMarker` with the
    /// resource as its path and the related information, one tab per level.
    pub fn to_json(&self) -> String {
        fn string(s: &str) -> String {
            serde_json::to_string(s).unwrap_or_default()
        }
        fn position(range: &Range) -> [(&'static str, u32); 4] {
            [
                ("startLineNumber", range.start.line + 1),
                ("startColumn", range.start.character + 1),
                ("endLineNumber", range.end.line + 1),
                ("endColumn", range.end.character + 1),
            ]
        }
        let severity = match self.severity {
            Severity::Hint => 1,
            Severity::Info => 2,
            Severity::Warning => 4,
            Severity::Error => 8,
        };
        // `_toMarker`'s key order: resource, owner, code, severity, message, source, the
        // position, relatedInformation, then tags.
        let mut fields: Vec<(&str, String)> = vec![
            ("resource", string(&self.path.to_string_lossy())),
            ("owner", string(&self.owner)),
        ];
        if let Some(code) = &self.code {
            fields.push(("code", string(code)));
        }
        fields.push(("severity", severity.to_string()));
        fields.push(("message", string(&self.message)));
        if let Some(source) = &self.source {
            fields.push(("source", string(source)));
        }
        fields.extend(position(&self.range).map(|(k, v)| (k, v.to_string())));
        if !self.related.is_empty() {
            let items: Vec<String> = self
                .related
                .iter()
                .map(|r| {
                    let mut f: Vec<(&str, String)> = vec![
                        ("resource", string(&r.path.to_string_lossy())),
                        ("message", string(&r.message)),
                    ];
                    f.extend(position(&r.range).map(|(k, v)| (k, v.to_string())));
                    let body: Vec<String> = f
                        .iter()
                        .map(|(k, v)| format!("\t\t\t\"{k}\": {v}"))
                        .collect();
                    format!("\t\t{{\n{}\n\t\t}}", body.join(",\n"))
                })
                .collect();
            fields.push((
                "relatedInformation",
                format!("[\n{}\n\t]", items.join(",\n")),
            ));
        }
        let tags: Vec<&str> = [(self.unnecessary, "1"), (self.deprecated, "2")]
            .into_iter()
            .filter_map(|(on, tag)| on.then_some(tag))
            .collect();
        if !tags.is_empty() {
            fields.push(("tags", format!("[\n\t\t{}\n\t]", tags.join(",\n\t\t"))));
        }
        let body: Vec<String> = fields
            .iter()
            .map(|(k, v)| format!("\t\"{k}\": {v}"))
            .collect();
        format!("{{\n{}\n}}", body.join(",\n"))
    }
}

/// VS Code's `MarkerStatistics` (hints are not counted).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub errors: usize,
    pub warnings: usize,
    pub infos: usize,
}

impl Counts {
    pub fn total(&self) -> usize {
        self.errors + self.warnings + self.infos
    }
}

/// The status bar's number: `10K+` above 9999, `1K`..`9K` above 999 (VS Code's
/// `packNumber`).
pub fn pack_number(n: usize) -> String {
    if n > 9999 {
        "10K+".to_string()
    } else if n > 999 {
        format!("{}K", n.to_string().chars().next().unwrap_or('1'))
    } else {
        n.to_string()
    }
}

/// How many diagnostics of one file an owner keeps (`ExtHostDiagnostics._maxDiagnosticsPerFile`).
pub const MAX_MARKERS_PER_FILE: usize = 1000;

/// `diagnostics` as markers, at most [`MAX_MARKERS_PER_FILE`]: errors first, then warnings,
/// infos and hints, each in the order sent; the rest is summed up in an info at the last
/// kept marker ("Not showing {0} further errors and warnings.").
fn capped_markers(path: &Path, owner: &str, diagnostics: &[lsp_types::Diagnostic]) -> Vec<Marker> {
    let mut markers: Vec<Marker> = diagnostics
        .iter()
        .filter_map(|d| Marker::from_lsp(path, owner, d))
        .collect();
    if markers.len() <= MAX_MARKERS_PER_FILE {
        return markers;
    }
    let dropped = markers.len() - MAX_MARKERS_PER_FILE;
    // Stable: the order sent is kept within a severity.
    markers.sort_by_key(|m| std::cmp::Reverse(m.severity));
    markers.truncate(MAX_MARKERS_PER_FILE);
    let last = &markers[MAX_MARKERS_PER_FILE - 1];
    let note = lsp_types::Diagnostic {
        range: last.range,
        severity: Some(DiagnosticSeverity::INFORMATION),
        message: format!("Not showing {dropped} further errors and warnings."),
        ..Default::default()
    };
    markers.extend(Marker::from_lsp(path, owner, &note));
    markers
}

#[derive(Clone, Debug, Default)]
pub struct DiagnosticStore {
    data: BTreeMap<PathBuf, BTreeMap<String, Vec<Marker>>>,
    version: u64,
}

impl DiagnosticStore {
    /// Bumped by every change.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// `owner`'s diagnostics for `path` are now `diagnostics` (none removes them). More than
    /// [`MAX_MARKERS_PER_FILE`] keep the most severe and add a note, as VS Code's extension
    /// host does. Nothing changes (and the version stays) when the markers are the same.
    pub fn set(&mut self, path: &Path, owner: &str, diagnostics: &[lsp_types::Diagnostic]) {
        let markers = capped_markers(path, owner, diagnostics);
        let same = match self.data.get(path).and_then(|f| f.get(owner)) {
            Some(old) => *old == markers,
            None => markers.is_empty(),
        };
        if same {
            return;
        }
        let file = self.data.entry(path.to_path_buf()).or_default();
        if markers.is_empty() {
            file.remove(owner);
        } else {
            file.insert(owner.to_string(), markers);
        }
        if file.is_empty() {
            self.data.remove(path);
        }
        self.version += 1;
    }

    /// Everything `owner` reported goes; the files that changed are returned.
    pub fn remove_owner(&mut self, owner: &str) -> Vec<PathBuf> {
        let mut changed = Vec::new();
        self.data.retain(|path, owners| {
            if owners.remove(owner).is_some() {
                changed.push(path.clone());
            }
            !owners.is_empty()
        });
        if !changed.is_empty() {
            self.version += 1;
        }
        changed
    }

    /// `path`'s markers, most severe first, then in text order (the Problems view's order).
    pub fn markers(&self, path: &Path) -> Vec<&Marker> {
        let mut out: Vec<&Marker> = self
            .data
            .get(path)
            .into_iter()
            .flat_map(|o| o.values().flatten())
            .collect();
        out.sort_by(|a, b| {
            b.severity
                .cmp(&a.severity)
                .then_with(|| position_key(a.range.start).cmp(&position_key(b.range.start)))
                .then_with(|| position_key(a.range.end).cmp(&position_key(b.range.end)))
        });
        out
    }

    /// The files that have markers, in path order.
    pub fn files(&self) -> impl Iterator<Item = &Path> {
        self.data.keys().map(PathBuf::as_path)
    }

    pub fn counts(&self) -> Counts {
        let mut c = Counts::default();
        for m in self.data.values().flat_map(|o| o.values().flatten()) {
            match m.severity {
                Severity::Error => c.errors += 1,
                Severity::Warning => c.warnings += 1,
                Severity::Info => c.infos += 1,
                Severity::Hint => {}
            }
        }
        c
    }

    /// What the Problems view lists: each file with errors, warnings or infos (hints are
    /// not listed), most severe first, then by path (`compareResourceMarkers`), with its
    /// markers in [`DiagnosticStore::markers`] order.
    pub fn problem_files(&self) -> Vec<(&Path, Vec<&Marker>)> {
        let mut files: Vec<(&Path, Vec<&Marker>)> = self
            .files()
            .map(|p| {
                let markers: Vec<&Marker> = self
                    .markers(p)
                    .into_iter()
                    .filter(|m| m.severity != Severity::Hint)
                    .collect();
                (p, markers)
            })
            .filter(|(_, m)| !m.is_empty())
            .collect();
        files.sort_by(|(pa, ma), (pb, mb)| {
            mb[0]
                .severity
                .cmp(&ma[0].severity)
                .then_with(|| locale_key(pa).cmp(&locale_key(pb)))
        });
        files
    }

    fn all(&self) -> impl Iterator<Item = &Marker> {
        self.data.values().flat_map(|o| o.values().flatten())
    }
}

/// `String.localeCompare` for paths, near enough: letter case second.
fn locale_key(p: &Path) -> (String, String) {
    let s = p.to_string_lossy();
    (s.to_lowercase(), s.into_owned())
}

fn position_key(p: Position) -> (u32, u32) {
    (p.line, p.character)
}

/// The marker F8 moved to: 1-based `index` of `total`.
#[derive(Clone, Copy, Debug)]
pub struct Selected<'a> {
    pub marker: &'a Marker,
    pub index: usize,
    pub total: usize,
}

/// VS Code's `MarkerList`: errors, warnings and infos (not hints) of one file or all, ordered
/// by file URI, then severity (most severe first), then position.
#[derive(Clone, Debug)]
pub struct MarkerNav {
    filter: Option<PathBuf>,
    order: SortOrder,
    markers: Vec<(String, Marker)>,
    next: isize,
}

/// `problems.sortOrder`: how the walk orders the problems of one file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortOrder {
    /// Most severe first, then by position.
    #[default]
    Severity,
    /// By position, then most severe first.
    Position,
}

impl SortOrder {
    /// The setting's value; anything but `position` is the default (`severity`).
    pub fn from_setting(value: &str) -> Self {
        if value == "position" {
            SortOrder::Position
        } else {
            SortOrder::Severity
        }
    }
}

impl MarkerNav {
    pub fn new(store: &DiagnosticStore, filter: Option<&Path>) -> Self {
        Self::with_order(store, filter, SortOrder::Severity)
    }

    pub fn with_order(store: &DiagnosticStore, filter: Option<&Path>, order: SortOrder) -> Self {
        let mut nav = MarkerNav {
            filter: filter.map(Path::to_path_buf),
            order,
            markers: Vec::new(),
            next: -1,
        };
        nav.markers = nav.read(store);
        nav
    }

    fn read(&self, store: &DiagnosticStore) -> Vec<(String, Marker)> {
        let mut markers: Vec<(String, Marker)> = store
            .all()
            .filter(|m| m.severity != Severity::Hint)
            .filter(|m| self.filter.as_ref().is_none_or(|f| *f == m.path))
            .map(|m| (path_to_uri(&m.path).as_str().to_string(), m.clone()))
            .collect();
        let order = self.order;
        markers.sort_by(|(ua, a), (ub, b)| {
            let position = || {
                position_key(a.range.start)
                    .cmp(&position_key(b.range.start))
                    .then_with(|| position_key(a.range.end).cmp(&position_key(b.range.end)))
            };
            ua.cmp(ub).then_with(|| match order {
                SortOrder::Severity => b.severity.cmp(&a.severity).then_with(position),
                SortOrder::Position => position().then_with(|| b.severity.cmp(&a.severity)),
            })
        });
        markers
    }

    /// Re-read the store; when the markers changed, the walk starts over from the cursor.
    pub fn refresh(&mut self, store: &DiagnosticStore) -> bool {
        let markers = self.read(store);
        let same = markers.len() == self.markers.len()
            && markers.iter().zip(&self.markers).all(|((ua, a), (ub, b))| {
                ua == ub && a.range == b.range && a.severity == b.severity && a.message == b.message
            });
        if same {
            return false;
        }
        self.markers = markers;
        self.next = -1;
        true
    }

    pub fn is_empty(&self) -> bool {
        self.markers.is_empty()
    }

    pub fn selected(&self) -> Option<Selected<'_>> {
        let ix = usize::try_from(self.next).ok()?;
        self.markers.get(ix).map(|(_, m)| Selected {
            marker: m,
            index: ix + 1,
            total: self.markers.len(),
        })
    }

    /// `MarkerList.find`: from `path`'s first marker on, the first whose range contains
    /// `position` (VS Code compares positions only, so the walk can run into the next file).
    pub fn find(&self, path: &Path, position: Position) -> Option<Selected<'_>> {
        let first = self.markers.iter().position(|(_, m)| m.path == path)?;
        let at = position_key(position);
        self.markers
            .iter()
            .enumerate()
            .skip(first)
            .find(|(_, (_, m))| {
                position_key(m.range.start) <= at && at <= position_key(m.range.end)
            })
            .map(|(ix, (_, m))| Selected {
                marker: m,
                index: ix + 1,
                total: self.markers.len(),
            })
    }

    /// Start over from the cursor the next time.
    pub fn reset(&mut self) {
        self.next = -1;
    }

    /// Move to the next (or previous) marker from the cursor at `position` in `path`;
    /// `word_at` gives the word around a position in that file (as start and end
    /// characters), which an empty marker covers. `false` when there is nowhere to go.
    pub fn step(
        &mut self,
        forward: bool,
        path: &Path,
        position: Position,
        word_at: impl Fn(Position) -> Option<(u32, u32)>,
    ) -> bool {
        if self.markers.is_empty() {
            return false;
        }
        let old = self.next;
        let len = self.markers.len() as isize;
        if self.next == -1 {
            self.init(forward, path, position, word_at);
        } else if forward {
            self.next = (self.next + 1) % len;
        } else {
            self.next = (self.next - 1 + len) % len;
        }
        old != self.next
    }

    /// `MarkerList._initIdx`.
    fn init(
        &mut self,
        forward: bool,
        path: &Path,
        position: Position,
        word_at: impl Fn(Position) -> Option<(u32, u32)>,
    ) {
        let len = self.markers.len() as isize;
        let at = |p: Position| position_key(p);
        match self.markers.iter().position(|(_, m)| m.path == path) {
            None => {
                let uri = path_to_uri(path).as_str().to_string();
                let i = match self.markers.binary_search_by(|(u, _)| u.as_str().cmp(&uri)) {
                    Ok(i) | Err(i) => i as isize,
                };
                self.next = if forward { i } else { (len + i - 1) % len };
            }
            Some(first) => {
                let mut found = false;
                let mut after = false;
                for (a, (_, m)) in self.markers.iter().enumerate().skip(first) {
                    let mut range = m.range;
                    if range.start == range.end
                        && let Some((s, e)) = word_at(range.start)
                    {
                        range = Range::new(
                            Position::new(range.start.line, s),
                            Position::new(range.start.line, e),
                        );
                    }
                    let contains = at(range.start) <= at(position) && at(position) <= at(range.end);
                    if contains || at(position) <= at(range.start) {
                        self.next = a as isize;
                        found = true;
                        after = !contains;
                        break;
                    }
                    if m.path != path {
                        break;
                    }
                }
                if found {
                    if after && !forward {
                        self.next -= 1;
                    }
                } else {
                    self.next = if forward { 0 } else { len - 1 };
                }
            }
        }
        if self.next < 0 {
            self.next = len - 1;
        }
    }
}
