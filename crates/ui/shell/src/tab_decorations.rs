//! What a tab shows besides its name: a colour, a strike-through, a badge and a tooltip (VS
//! Code's file decorations, as the editor tabs read them).

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Badge {
    Text(String),
    /// A codicon name, e.g. `lock-small`.
    Icon(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct TabDecoration {
    /// A theme colour key.
    pub color: Option<&'static str>,
    pub strikethrough: bool,
    pub badge: Option<Badge>,
    pub tooltip: Option<String>,
}

/// The files text editor model's decoration provider: a deleted file (state `ORPHAN`) is
/// struck through in the error colour, a read-only one gets the small lock.
pub fn decoration_for(deleted: bool, read_only: bool) -> TabDecoration {
    merge(
        file_decoration(deleted, read_only).into_iter().collect(),
        false,
    )
    .unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecorationData {
    pub weight: u32,
    pub color: Option<&'static str>,
    pub letter: Option<Letter>,
    pub tooltip: Option<String>,
    pub strikethrough: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Letter {
    Text(String),
    Icon(&'static str),
}

/// `DecorationsService.asDecoration(data, bubble)`: the entries sorted by weight (heaviest
/// first, ties in input order). The colour is the first entry's that has one (the CSS chain
/// `reduceRight((r, a) => a.color ? var(a.color, r) : r, "inherit")` makes the heaviest win and
/// the rest fall back); the badge is the first icon letter if any entry has one, else the
/// non-empty text letters in weight order joined with `", "`; the tooltips are the distinct
/// non-blank ones joined with `" \u{2022} "`; any entry strikes the label. With `bubble` (a
/// folder showing what lies below it) the badge is the emphasis glyph U+EA71 and the tooltip
/// "Contains emphasized items". `None` for an empty list.
pub fn merge(mut data: Vec<DecorationData>, bubble: bool) -> Option<TabDecoration> {
    if data.is_empty() {
        return None;
    }
    // `sort_by` is stable: equal weights keep the order they came in.
    data.sort_by_key(|a| std::cmp::Reverse(a.weight));
    let color = data.iter().find_map(|d| d.color);
    let strikethrough = data.iter().any(|d| d.strikethrough);
    if bubble {
        return Some(TabDecoration {
            color,
            strikethrough,
            // U+EA71 is the codicon `circle-filled`; callers draw it at 0.4 opacity.
            badge: Some(Badge::Icon("circle-filled")),
            tooltip: Some("Contains emphasized items".into()),
        });
    }
    let icon = data.iter().find_map(|d| match d.letter {
        Some(Letter::Icon(name)) => Some(name),
        _ => None,
    });
    let badge = match icon {
        Some(name) => Some(Badge::Icon(name)),
        None => {
            let letters: Vec<&str> = data
                .iter()
                .filter_map(|d| match &d.letter {
                    Some(Letter::Text(t)) if !t.is_empty() => Some(t.as_str()),
                    _ => None,
                })
                .collect();
            (!letters.is_empty()).then(|| Badge::Text(letters.join(", ")))
        }
    };
    let mut tips: Vec<&str> = Vec::new();
    for tip in data.iter().filter_map(|d| d.tooltip.as_deref()) {
        if !tip.trim().is_empty() && !tips.contains(&tip) {
            tips.push(tip);
        }
    }
    Some(TabDecoration {
        color,
        strikethrough,
        badge,
        tooltip: (!tips.is_empty()).then(|| tips.join(" \u{2022} ")),
    })
}

/// The markers provider (`MarkersDecorationsProvider`, severities warning and error only): the
/// heaviest problem decorates, with the count of both kinds as its letter (`9+` from ten).
pub fn marker_decoration(errors: usize, warnings: usize) -> Option<DecorationData> {
    let count = errors + warnings;
    if count == 0 {
        return None;
    }
    let (weight, color) = if errors > 0 {
        (800, "list.errorForeground")
    } else {
        (400, "list.warningForeground")
    };
    Some(DecorationData {
        weight,
        color: Some(color),
        letter: Some(Letter::Text(if count < 10 {
            count.to_string()
        } else {
            "9+".to_string()
        })),
        tooltip: Some(if count == 1 {
            "1 problem in this file".to_string()
        } else {
            format!("{count} problems in this file")
        }),
        strikethrough: false,
    })
}

/// The Git extension's decoration of a file: weight 10, the status letter, text, colour and
/// strike-through of `Resource.getStatus*`.
pub fn git_decoration(status: nv_scm::status::Status) -> DecorationData {
    DecorationData {
        weight: 10,
        color: Some(status.color_key()),
        letter: Some(Letter::Text(status.letter().to_string())),
        tooltip: Some(status.text().to_string()),
        strikethrough: status.strike_through(),
    }
}

/// The status the Git extension decorates `path` with: a later group replaces an earlier one
/// (index, untracked, working tree, merge), and untracked files sit in the working tree list.
pub fn git_status_for(
    state: &nv_scm::RepoState,
    path: &std::path::Path,
) -> Option<nv_scm::status::Status> {
    let find =
        |list: &[nv_scm::status::Resource]| list.iter().find(|r| r.path == path).map(|r| r.status);
    find(&state.merge)
        .or_else(|| find(&state.working_tree))
        .or_else(|| find(&state.index))
}

/// The files text editor model's provider (`ORPHAN` and `READONLY`) as one entry, weighing
/// more than Git's and less than a problem's, so a deleted file with an error reads `1` in red
/// with a strike-through. VS Code gives these no number; the weight is this plan's.
pub fn file_decoration(deleted: bool, read_only: bool) -> Option<DecorationData> {
    if !deleted && !read_only {
        return None;
    }
    let tooltip = match (deleted, read_only) {
        (true, true) => "Deleted, Read-only",
        (true, false) => "Deleted",
        _ => "Read-only",
    };
    Some(DecorationData {
        weight: 30,
        color: deleted.then_some("list.errorForeground"),
        letter: read_only.then_some(Letter::Icon("lock-small")),
        tooltip: Some(tooltip.to_string()),
        strikethrough: deleted,
    })
}

/// The tab's title with the decoration's words (`ySt.render`: `${title} \u{2022} ${tooltip}`).
pub fn title_with_decoration(title: &str, d: &TabDecoration) -> String {
    tab_tooltip(title, Some(d))
}

/// A tab's tooltip: its title, then the decoration's words (`ySt.render`:
/// `${title} • ${tooltip}`).
pub fn tab_tooltip(title: &str, decoration: Option<&TabDecoration>) -> String {
    match decoration.and_then(|d| d.tooltip.as_deref()) {
        Some(tip) => format!("{title} \u{2022} {tip}"),
        None => title.to_string(),
    }
}

/// Which decorations are on: `workbench.editor.decorations.colors` / `.badges` (what the
/// labels draw), `problems.decorations.enabled` with `problems.visibility` (the markers
/// provider) and `git.decorations.enabled` (the Git provider). All default on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecorationSettings {
    pub colors: bool,
    pub badges: bool,
    pub problems: bool,
    pub git: bool,
}

/// What a label draws of a decoration (`ySt.render`): the colour only when
/// `workbench.editor.decorations.colors` is on, the badge only when `.badges` is, the
/// strike-through always, and the tooltip to append to the title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderedDecoration {
    pub color: Option<&'static str>,
    pub strikethrough: bool,
    pub badge: Option<Badge>,
    pub tooltip: Option<String>,
}

/// The decoration a document had when it was last computed, and what it depended on besides
/// the stamp.
struct Cached {
    deleted: bool,
    read_only: bool,
    path: Option<std::path::PathBuf>,
    value: Option<std::rc::Rc<DecorationEntry>>,
}

/// A document's decoration with what a tab draws of it, worked out once with the decoration:
/// the frame only borrows it.
#[derive(Debug, PartialEq, Eq)]
pub struct DecorationEntry {
    pub decoration: TabDecoration,
    /// The settings applied ([`Workbench::rendered_decoration`]).
    pub rendered: RenderedDecoration,
    /// The tab's tooltip (its path or name and the decoration's words); `None` without a
    /// decoration tooltip.
    pub title: Option<String>,
}

/// Decorations are computed when a document first needs one and whenever the diagnostics, the
/// repository status or the settings change (the stamp), never once per frame.
#[derive(Default)]
pub(crate) struct DecorationCache {
    stamp: (u64, u64, u64),
    entries: std::collections::HashMap<crate::documents::DocId, Cached>,
}

impl crate::workbench::Workbench {
    /// Whether each decoration source is on.
    pub fn decoration_settings(&self) -> DecorationSettings {
        let on = |key: &str| {
            self.settings
                .value(key)
                .and_then(|v| v.as_bool())
                .unwrap_or(true)
        };
        DecorationSettings {
            colors: on("workbench.editor.decorations.colors"),
            badges: on("workbench.editor.decorations.badges"),
            problems: on("problems.decorations.enabled") && on("problems.visibility"),
            git: on("git.decorations.enabled"),
        }
    }

    /// What changes the answer of [`Workbench::tab_decoration`]: the diagnostics, the
    /// repository's status and the settings.
    pub(crate) fn decoration_stamp(&self) -> (u64, u64, u64) {
        (
            self.diagnostics().map_or(0, |d| d.version()),
            self.scm.stamp(),
            self.settings.revision(),
        )
    }

    /// What `doc`'s tab shows besides its name: the file provider (deleted, read-only), the
    /// markers provider and the Git provider merged ([`merge`]); `None` when there is nothing.
    /// Kept per document until the diagnostics, the repository status or the settings change.
    pub fn tab_decoration(
        &self,
        doc: crate::documents::DocId,
        _cx: &gpui::App,
    ) -> Option<TabDecoration> {
        self.decoration_entry(doc).map(|e| e.decoration.clone())
    }

    /// The cached [`DecorationEntry`] of `doc`: a lookup and a reference count per call, which
    /// is what the tab strip and the Open Editors rows pay each frame.
    pub(crate) fn decoration_entry(
        &self,
        doc: crate::documents::DocId,
    ) -> Option<std::rc::Rc<DecorationEntry>> {
        let document = self.doc(doc)?;
        let stamp = self.decoration_stamp();
        let mut cache = self.decorations.borrow_mut();
        if cache.stamp != stamp {
            cache.entries.clear();
            cache.stamp = stamp;
        }
        if let Some(c) = cache.entries.get(&doc)
            && c.deleted == document.deleted
            && c.read_only == document.meta.read_only
            && c.path.as_deref() == document.path.as_deref()
        {
            return c.value.clone();
        }
        let value = self.compute_entry(document);
        if cache.entries.len() > self.documents.len() + 8 {
            cache
                .entries
                .retain(|id, _| self.documents.iter().any(|d| d.id == *id));
        }
        cache.entries.insert(
            doc,
            Cached {
                deleted: document.deleted,
                read_only: document.meta.read_only,
                path: document.path.clone(),
                value: value.clone(),
            },
        );
        value
    }

    fn compute_entry(
        &self,
        document: &crate::documents::Document,
    ) -> Option<std::rc::Rc<DecorationEntry>> {
        let decoration = self.compute_decoration(document)?;
        let on = self.decoration_settings();
        let rendered = RenderedDecoration {
            color: decoration.color.filter(|_| on.colors),
            strikethrough: decoration.strikethrough,
            badge: decoration.badge.clone().filter(|_| on.badges),
            tooltip: decoration.tooltip.clone(),
        };
        let title = decoration.tooltip.as_ref().map(|_| {
            let title = document
                .path
                .as_ref()
                .map_or_else(|| document.file_name(), |p| p.display().to_string());
            title_with_decoration(&title, &decoration)
        });
        Some(std::rc::Rc::new(DecorationEntry {
            decoration,
            rendered,
            title,
        }))
    }

    fn compute_decoration(&self, doc: &crate::documents::Document) -> Option<TabDecoration> {
        let on = self.decoration_settings();
        let mut data: Vec<DecorationData> = Vec::new();
        data.extend(file_decoration(doc.deleted, doc.meta.read_only));
        // A file is known to the servers and to Git by the path it was opened with or the one
        // that resolves to the same file.
        let paths = || {
            [doc.path.as_deref(), doc.key.as_deref()]
                .into_iter()
                .flatten()
        };
        if on.problems
            && let Some(store) = self.diagnostics()
        {
            for path in paths() {
                let (mut errors, mut warnings) = (0, 0);
                for marker in store.markers(path) {
                    match marker.severity {
                        nv_lsp::Severity::Error => errors += 1,
                        nv_lsp::Severity::Warning => warnings += 1,
                        _ => {}
                    }
                }
                if let Some(d) = marker_decoration(errors, warnings) {
                    data.push(d);
                    break;
                }
            }
        }
        if on.git
            && let Some(state) = self.scm.state()
            && let Some(status) = paths().find_map(|p| git_status_for(state, p))
        {
            data.push(git_decoration(status));
        }
        merge(data, false).filter(|d| *d != TabDecoration::default())
    }

    /// [`Workbench::tab_decoration`] as a label draws it: the settings applied.
    pub fn rendered_decoration(
        &self,
        doc: crate::documents::DocId,
        _cx: &gpui::App,
    ) -> Option<RenderedDecoration> {
        self.decoration_entry(doc).map(|e| e.rendered.clone())
    }

    /// The tooltip of `doc`'s tab: its path (or name) and the decoration's words, joined with
    /// a bullet; `None` when the tab has no decoration tooltip (the label then shows none of
    /// its own).
    pub fn tab_decoration_title(
        &self,
        doc: crate::documents::DocId,
        _cx: &gpui::App,
    ) -> Option<String> {
        self.decoration_entry(doc)?.title.clone()
    }
}
