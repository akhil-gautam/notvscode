//! Breadcrumbs under the tabs, as VS Code draws them with its defaults (`filePath: on`,
//! `symbolPath: on`; the settings are not read): the file's folders relative to the open
//! folder (or its whole path outside it), the file with its icon, then the symbols around
//! the cursor with their icons, separated by `chevron-right`. Each item opens the
//! breadcrumb picker ([`crate::breadcrumb_picker`]).
use crate::{
    documents::{DocId, Document},
    file_icons::file_icon,
    globals::ThemeExt,
    layout as l,
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{
    AnyElement, ClickEvent, Context, MouseButton, MouseUpEvent, ScrollHandle, div, prelude::*, px,
    relative,
};
use nv_icons::{Icon, icon};
use nv_syntax::SymbolKind;
use std::{
    path::{Component, Path},
    time::Duration,
};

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

/// What a breadcrumb shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CrumbKind {
    Folder,
    File,
    Symbol(SymbolKind),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Crumb {
    pub label: String,
    pub kind: CrumbKind,
}

/// VS Code's outline debounce for document symbols (`LanguageFeatureDebounceService`,
/// `min: 350`): after an edit the breadcrumbs keep the last outline until the text has
/// been still this long.
pub const SYMBOLS_DEBOUNCE: Duration = Duration::from_millis(350);

/// The editors whose outline is behind their text (and at which version), and the pause
/// after which it is built again.
pub(crate) type SymbolsDebounce = (Vec<(DocId, u64)>, gpui::Task<()>);

/// The symbol crumbs of an editor: the names and kinds, and their child indices in the
/// outline they were read from (the editor's last one).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CrumbSymbols {
    pub path: Vec<(String, SymbolKind)>,
    pub indices: Vec<usize>,
}

/// A group's breadcrumb row scroll: VS Code reveals the last item when the items change
/// (`BreadcrumbsWidget.setItems`), so a narrow group shows the symbol at the cursor and
/// clips the path; otherwise the row stays where the user scrolled it.
#[derive(Default)]
pub(crate) struct CrumbScroll {
    pub handle: ScrollHandle,
    shown: Vec<Crumb>,
}

impl Workbench {
    /// The symbols around each visible editor's cursor, outermost first. After an edit the
    /// last outline is used and a fresh one is built once typing pauses.
    pub(crate) fn refresh_breadcrumbs(&mut self, cx: &mut Context<Self>) {
        self.refresh_breadcrumbs_with(false, cx);
    }

    fn refresh_breadcrumbs_with(&mut self, rebuild: bool, cx: &mut Context<Self>) {
        let visible: Vec<DocId> = self
            .groups
            .groups()
            .iter()
            .filter_map(|g| g.active_doc())
            .collect();
        self.breadcrumb_symbols.retain(|id, _| visible.contains(id));
        // A picker belongs to the editor it was opened on.
        if self.breadcrumb_picker.as_ref().is_some_and(|p| {
            self.groups
                .groups()
                .get(p.group)
                .and_then(|g| g.active_doc())
                != Some(p.doc)
        }) {
            self.take_breadcrumb_picker(false, cx);
        }
        let mut stale = Vec::new();
        for id in visible {
            let Some(view) = self.doc(id).map(|d| d.cursor_view().clone()) else {
                continue;
            };
            let server = self.outline.server.get(&id).cloned();
            let (path, version) = view.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    let head = e.selections().primary().head;
                    let version = e.version();
                    // No outline yet (a file just opened) is built right away.
                    let fresh = e.last_document_symbols().is_none_or(|(_, f)| f);
                    let symbols = if fresh || rebuild {
                        e.document_symbols()
                    } else {
                        e.last_document_symbols().map_or(&[][..], |(s, _)| s)
                    };
                    // The server's symbols stand while they are for this text.
                    let symbols = match &server {
                        Some(s) if s.version == version => &s.symbols[..],
                        _ => symbols,
                    };
                    let indices = nv_syntax::symbol_indices_at(symbols, head);
                    let path = nv_syntax::symbol_path_at(symbols, head)
                        .into_iter()
                        .map(|s| (s.name.clone(), s.kind))
                        .collect();
                    (
                        CrumbSymbols { path, indices },
                        (!fresh && !rebuild).then_some(version),
                    )
                })
            });
            if let Some(version) = version {
                stale.push((id, version));
            }
            self.breadcrumb_symbols.insert(id, path);
            let current = view.read(cx).editor().version();
            self.outline_request_if_needed(id, current, rebuild, cx);
        }
        self.outline_sync(rebuild, cx);
        self.timeline_sync(cx);
        if stale.is_empty() {
            self.breadcrumb_debounce = None;
        } else if self
            .breadcrumb_debounce
            .as_ref()
            .is_none_or(|(s, _)| *s != stale)
        {
            let timer = cx.background_executor().timer(SYMBOLS_DEBOUNCE);
            let window = self.window;
            let task = cx.spawn(async move |this, cx| {
                timer.await;
                nv_widgets::busy::update_when_free(window, &this, cx, |wb, cx| {
                    wb.breadcrumb_debounce = None;
                    wb.refresh_breadcrumbs_with(true, cx);
                    cx.notify();
                })
                .await;
            });
            self.breadcrumb_debounce = Some((stale, task));
        }
    }

    /// The breadcrumbs of `doc`: its path (folders, then the file) and the symbols at its
    /// cursor.
    pub fn crumbs(&self, doc: &Document) -> Vec<Crumb> {
        // An untitled editor's breadcrumb is its name.
        let segments = match doc.file() {
            Some(path) => path_segments(path, self.folder.as_deref()),
            None => vec![doc.file_name()],
        };
        let last = segments.len().saturating_sub(1);
        let mut out: Vec<Crumb> = segments
            .into_iter()
            .enumerate()
            .map(|(i, label)| Crumb {
                label,
                kind: if i == last {
                    CrumbKind::File
                } else {
                    CrumbKind::Folder
                },
            })
            .collect();
        if let Some(symbols) = self.breadcrumb_symbols.get(&doc.id) {
            out.extend(symbols.path.iter().map(|(label, kind)| Crumb {
                label: label.clone(),
                kind: CrumbKind::Symbol(*kind),
            }));
        }
        out
    }

    /// The breadcrumbs of group `group`'s active editor.
    pub fn group_crumbs(&self, group: usize) -> Vec<Crumb> {
        self.groups
            .groups()
            .get(group)
            .and_then(|g| g.active_doc())
            .and_then(|id| self.doc(id))
            .map(|d| self.crumbs(d))
            .unwrap_or_default()
    }

    /// Group `gi`'s breadcrumb row scroll, revealing the last item when the items changed
    /// since the last frame.
    pub(crate) fn crumb_scroll(&self, gi: usize, crumbs: &[Crumb]) -> ScrollHandle {
        let mut scrolls = self.breadcrumb_scroll.borrow_mut();
        let s = scrolls.entry(gi).or_default();
        if s.shown != crumbs {
            s.handle.scroll_to_item(crumbs.len().saturating_sub(1));
            s.shown = crumbs.to_vec();
        }
        s.handle.clone()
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
        let crumbs = self.crumbs(doc);
        let scroll = self.crumb_scroll(gi, &crumbs);
        let total = crumbs.len();
        let picked = self
            .breadcrumb_picker
            .as_ref()
            .filter(|p| p.group == gi)
            .map(|p| p.item);
        let items = crumbs.into_iter().enumerate().map(|(i, crumb)| {
            let lead = match crumb.kind {
                CrumbKind::Folder => None,
                CrumbKind::File => Some(file_icon(doc.icon_path(), 13., fg, cx).into_any_element()),
                CrumbKind::Symbol(kind) => Some(symbol_icon(kind, cx)),
            };
            let label = div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                // `.monaco-breadcrumb-item.selected .monaco-icon-label{text-decoration-line:
                // underline}` while its picker is open.
                .when(picked == Some(i), |d| d.underline())
                .child(crumb.label);
            div()
                .id(("breadcrumb", i))
                .debug_selector(move || format!("breadcrumb-{gi}-{i}"))
                .flex_none()
                // `.breadcrumbs-control .monaco-breadcrumb-item{max-width:80%}`.
                .max_w(relative(0.8))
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
                .on_click(cx.listener(move |wb, ev: &ClickEvent, window, cx| {
                    let x = ev.mouse_position().map(|p| p.x.as_f32());
                    wb.toggle_breadcrumb_picker(gi, i, x, window, cx)
                }))
                // The press that closed this crumb's picker was released elsewhere: it has
                // no click to ignore.
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(move |wb, _: &MouseUpEvent, _, _| {
                        if wb.picker_ignore_once == Some((gi, i)) {
                            wb.picker_ignore_once = None;
                        }
                    }),
                )
                .into_any_element()
        });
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
            .text_size(px(13.))
            .bg(color(t, "breadcrumb.background"))
            .text_color(fg)
            .child(
                div()
                    .id(("breadcrumb-row", gi))
                    .size_full()
                    .flex()
                    .items_center()
                    .overflow_x_scroll()
                    .track_scroll(&scroll)
                    .children(items),
            )
            .into_any_element()
    }
}

/// `.shows-symbol-icon .codicon[class*=codicon-symbol-] { padding-right: 6px }`.
pub(crate) fn symbol_icon(kind: SymbolKind, cx: &Context<Workbench>) -> AnyElement {
    let t = cx.theme();
    let i = Icon::by_name(kind.codicon()).unwrap_or(Icon::SymbolMisc);
    div()
        .flex_none()
        .pr(px(l::BREADCRUMB_SYMBOL_ICON_GAP))
        .child(icon(i, px(16.), color(t, kind.color_key())))
        .into_any_element()
}
