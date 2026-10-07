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
    match (deleted, read_only) {
        (false, false) => TabDecoration::default(),
        (true, false) => TabDecoration {
            color: Some("list.errorForeground"),
            strikethrough: true,
            badge: None,
            tooltip: Some("Deleted".into()),
        },
        (false, true) => TabDecoration {
            color: None,
            strikethrough: false,
            badge: Some(Badge::Icon("lock-small")),
            tooltip: Some("Read-only".into()),
        },
        (true, true) => TabDecoration {
            color: Some("list.errorForeground"),
            strikethrough: true,
            badge: Some(Badge::Icon("lock-small")),
            tooltip: Some("Deleted, Read-only".into()),
        },
    }
}

/// A tab's tooltip: its title, then the decoration's words (`ySt.render`:
/// `${title} • ${tooltip}`).
pub fn tab_tooltip(title: &str, decoration: Option<&TabDecoration>) -> String {
    match decoration.and_then(|d| d.tooltip.as_deref()) {
        Some(tip) => format!("{title} \u{2022} {tip}"),
        None => title.to_string(),
    }
}

impl crate::workbench::Workbench {
    /// What `doc`'s tab shows besides its name; `None` when there is nothing. Task 14 adds
    /// the diagnostics and git providers behind this method.
    pub fn tab_decoration(
        &self,
        doc: crate::documents::DocId,
        _cx: &gpui::App,
    ) -> Option<TabDecoration> {
        let doc = self.doc(doc)?;
        let decoration = decoration_for(doc.deleted, doc.meta.read_only);
        (decoration != TabDecoration::default()).then_some(decoration)
    }

    /// `workbench.editor.decorations.colors` and `.badges` (both default on).
    pub(crate) fn decoration_switches(&self) -> (bool, bool) {
        let on = |key: &str| {
            self.settings
                .value(key)
                .and_then(|v| v.as_bool())
                .unwrap_or(true)
        };
        (
            on(concat!("workbench.editor.", "decorations", ".", "colors")),
            on(concat!("workbench.editor.", "decorations", ".", "badges")),
        )
    }
}
