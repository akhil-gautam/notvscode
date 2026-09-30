//! Breadcrumbs under the tabs (`breadcrumbs.enabled`, `breadcrumbs.filePath: on`,
//! `breadcrumbs.symbolPath: on`): the file's folders relative to the open folder (or its
//! whole path outside it), the file with its icon, then the symbols around the cursor
//! with their icons, separated by `chevron-right`.
use crate::{
    documents::{DocId, Document},
    file_icons::file_icon,
    globals::ThemeExt,
    layout as l,
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{AnyElement, Context, div, prelude::*, px};
use nv_icons::{Icon, icon};
use nv_syntax::SymbolKind;
use std::path::{Component, Path};

/// The path part of the breadcrumbs: folders then the file name.
pub fn path_segments(path: &Path, folder: Option<&Path>) -> Vec<String> {
    let shown = folder
        .and_then(|root| path.strip_prefix(root).ok())
        .unwrap_or(path);
    shown
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect()
}

impl Workbench {
    /// The symbols around each visible editor's cursor, outermost first.
    pub(crate) fn refresh_breadcrumbs(&mut self, cx: &mut Context<Self>) {
        let visible: Vec<DocId> = self
            .groups
            .groups()
            .iter()
            .filter_map(|g| g.active_doc())
            .collect();
        self.breadcrumb_symbols.retain(|id, _| visible.contains(id));
        for id in visible {
            let Some(view) = self.doc(id).map(|d| d.view.clone()) else {
                continue;
            };
            let path = view.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    let head = e.selections().primary().head;
                    nv_syntax::symbol_path_at(e.document_symbols(), head)
                        .into_iter()
                        .map(|s| (s.name.clone(), s.kind))
                        .collect::<Vec<_>>()
                })
            });
            self.breadcrumb_symbols.insert(id, path);
        }
    }

    pub(crate) fn render_breadcrumbs(
        &self,
        gi: usize,
        doc: &Document,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = cx.theme();
        let fg = color(t, "breadcrumb.foreground");
        let hover = color(t, "breadcrumb.focusForeground");
        // An untitled editor's breadcrumb is its name.
        let segments = match &doc.path {
            Some(path) => path_segments(path, self.folder.as_deref()),
            None => vec![doc.file_name()],
        };
        let symbols = self
            .breadcrumb_symbols
            .get(&doc.id)
            .cloned()
            .unwrap_or_default();
        let last_path = segments.len().saturating_sub(1);
        let total = segments.len() + symbols.len();
        let item = |i: usize, lead: Option<AnyElement>, label: String| {
            div()
                .id(("breadcrumb", i))
                .debug_selector(move || format!("breadcrumb-{gi}-{i}"))
                .flex_none()
                .h_full()
                .flex()
                .items_center()
                .whitespace_nowrap()
                .cursor_pointer()
                .text_color(fg)
                .hover(|d| d.text_color(hover))
                .when(i + 1 == total, |d| d.pr(px(l::BREADCRUMB_LAST_PADDING)))
                .children(lead)
                .child(label)
                .when(i + 1 < total, |d| {
                    d.child(icon(Icon::ChevronRight, px(16.), fg))
                })
                .into_any_element()
        };
        let mut items = Vec::with_capacity(total);
        for (i, name) in segments.into_iter().enumerate() {
            let lead = (i == last_path)
                .then(|| file_icon(doc.icon_path(), 13., fg, cx).into_any_element());
            items.push(item(i, lead, name));
        }
        for (k, (name, kind)) in symbols.into_iter().enumerate() {
            items.push(item(last_path + 1 + k, Some(symbol_icon(kind, cx)), name));
        }
        div()
            .debug_selector(move || {
                if gi == 0 {
                    "breadcrumbs".into()
                } else {
                    format!("breadcrumbs-{gi}")
                }
            })
            .flex_none()
            .h(px(l::BREADCRUMBS_HEIGHT))
            .px(px(l::BREADCRUMBS_PADDING))
            .flex()
            .items_center()
            .overflow_hidden()
            .text_size(px(13.))
            .bg(color(t, "breadcrumb.background"))
            .text_color(fg)
            .children(items)
            .into_any_element()
    }
}

/// `.shows-symbol-icon .codicon[class*=codicon-symbol-] { padding-right: 6px }`.
fn symbol_icon(kind: SymbolKind, cx: &Context<Workbench>) -> AnyElement {
    let t = cx.theme();
    let i = Icon::by_name(kind.codicon()).unwrap_or(Icon::SymbolMisc);
    div()
        .flex_none()
        .pr(px(l::BREADCRUMB_SYMBOL_ICON_GAP))
        .child(icon(i, px(16.), color(t, kind.color_key())))
        .into_any_element()
}
