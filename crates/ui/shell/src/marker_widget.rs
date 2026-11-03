//! The problem navigator (VS Code `MarkerNavigationWidget`, F8 and alt+F8): a peek-style
//! zone under the problem's line with its severity, `N of M problems`, the message with its
//! source and code, and the related information; next, previous and close in its title.
use crate::{
    documents::DocId, globals::ThemeExt, layout::tokens, problems::severity_icon, theme_ext::color,
    workbench::Workbench,
};
use gpui::{
    BoxShadow, Context, Entity, EventEmitter, Hsla, IntoElement, Pixels, Render, SharedString,
    Subscription, Window, div, point, prelude::*, px, rgba,
};
use nv_editor::ZoneId;
use nv_editor_view::EditorView;
use nv_icons::{Icon, icon};
use nv_lsp::{Marker, MarkerNav, Severity, lsp};
use std::path::Path;

/// At most this many message lines set the widget's height (VS Code `getHeightInLines`).
const MAX_MESSAGE_LINES: usize = 17;

/// What the widget shows.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkerContent {
    pub severity: Severity,
    /// The file's name (the title).
    pub file_name: String,
    /// `N of M problems`.
    pub meta: String,
    pub message: String,
    pub source: Option<String>,
    pub code: Option<String>,
    /// `name(line, column): ` and the message of each related location.
    pub related: Vec<(String, String)>,
}

impl MarkerContent {
    fn new(marker: &Marker, index: usize, total: usize) -> Self {
        // `{0} of {1} problem` / `{0} of {1} problems`, by the total.
        let meta = if total > 1 {
            format!("{index} of {total} problems")
        } else {
            format!("{index} of {total} problem")
        };
        MarkerContent {
            severity: marker.severity,
            file_name: file_name(&marker.path),
            meta,
            message: marker.message.clone(),
            source: marker.source.clone(),
            code: marker.code.clone(),
            related: marker
                .related
                .iter()
                .map(|r| {
                    (
                        format!(
                            "{}({}, {}): ",
                            file_name(&r.path),
                            r.range.start.line + 1,
                            r.range.start.character + 1
                        ),
                        r.message.clone(),
                    )
                })
                .collect(),
        }
    }

    /// The message's lines (VS Code `splitLines`).
    fn lines(&self) -> Vec<&str> {
        self.message
            .split("\r\n")
            .flat_map(|l| l.split(['\r', '\n']))
            .collect()
    }

    /// Lines of text: the message's, and with related information a spacer and one each.
    fn text_lines(&self) -> usize {
        let related = if self.related.is_empty() {
            0
        } else {
            1 + self.related.len()
        };
        self.lines().len() + related
    }

    /// The zone's height in editor lines: the title, the frame and the text (VS Code
    /// `computeRequiredHeight`).
    pub fn height_in_lines(&self) -> usize {
        3 + self.text_lines().min(MAX_MESSAGE_LINES)
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// The frame, arrow and title colours of a severity (VS Code `_applyTheme`: warnings and
/// infos have their own, everything else the error's).
pub fn severity_colors(severity: Severity) -> (&'static str, &'static str) {
    match severity {
        Severity::Warning => (
            "editorMarkerNavigationWarning.background",
            "editorMarkerNavigationWarning.headerBackground",
        ),
        Severity::Info => (
            "editorMarkerNavigationInfo.background",
            "editorMarkerNavigationInfo.headerBackground",
        ),
        _ => (
            "editorMarkerNavigationError.background",
            "editorMarkerNavigationError.headerBackground",
        ),
    }
}

/// A title button was clicked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkerWidgetEvent {
    Next,
    Previous,
    Close,
}

pub struct MarkerWidget {
    content: MarkerContent,
    /// The problem is gone (VS Code `showStale`): the text fades.
    stale: bool,
    font_family: SharedString,
    font_size: Pixels,
    line_height: Pixels,
}

impl EventEmitter<MarkerWidgetEvent> for MarkerWidget {}

impl MarkerWidget {
    pub fn new(
        content: MarkerContent,
        font_family: SharedString,
        font_size: Pixels,
        line_height: Pixels,
    ) -> Self {
        MarkerWidget {
            content,
            stale: false,
            font_family,
            font_size,
            line_height,
        }
    }

    pub fn content(&self) -> &MarkerContent {
        &self.content
    }

    pub fn is_stale(&self) -> bool {
        self.stale
    }

    /// Show another problem (VS Code `showAtMarker`).
    pub fn show(&mut self, content: MarkerContent, cx: &mut Context<Self>) {
        self.content = content;
        self.stale = false;
        cx.notify();
    }

    /// The problem changed in place (VS Code `updateMarker`): its text, not the title.
    pub fn update_marker(&mut self, content: MarkerContent, cx: &mut Context<Self>) {
        self.content = MarkerContent {
            file_name: std::mem::take(&mut self.content.file_name),
            meta: std::mem::take(&mut self.content.meta),
            ..content
        };
        self.stale = false;
        cx.notify();
    }

    pub fn show_stale(&mut self, cx: &mut Context<Self>) {
        self.stale = true;
        cx.notify();
    }

    fn action(
        &self,
        id: &'static str,
        i: Icon,
        event: MarkerWidgetEvent,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let t = cx.theme();
        // `.action-label`: a 16px codicon with 2px padding.
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .size(px(20.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(tokens::RADIUS_MEDIUM))
            .hover(|d| d.bg(color(t, "toolbar.hoverBackground")))
            .child(icon(i, px(16.), color(t, "icon.foreground")))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(event)))
    }
}

impl Render for MarkerWidget {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let next = self.action("marker-next", Icon::ArrowDown, MarkerWidgetEvent::Next, cx);
        let previous = self.action(
            "marker-previous",
            Icon::ArrowUp,
            MarkerWidgetEvent::Previous,
            cx,
        );
        let close = self.action("marker-close", Icon::Close, MarkerWidgetEvent::Close, cx);
        let t = cx.theme();
        let lh = self.line_height.as_f32();
        let (frame_key, header_key) = severity_colors(self.content.severity);
        let frame = color(t, frame_key);
        let (severity_icon, icon_color) = severity_icon(self.content.severity);
        // ZoneWidget: an arrow `round(lineHeight / 3)` above and the same space below, a
        // 1px frame; the title `ceil(lineHeight * 1.2)` tall, a 1px rule, then the body.
        let arrow = (lh / 3.0).round();
        let head = (lh * 1.2).ceil();
        let fg = color(t, "editor.foreground");
        let link = color(t, "textLink.activeForeground");
        let lines = self.content.lines();
        let last = lines.len().saturating_sub(1);
        let details = (self.content.source.is_some() || self.content.code.is_some()).then(|| {
            div()
                .pl(px(6.))
                .opacity(0.6)
                .children(self.content.source.clone())
                .children(self.content.code.as_ref().map(|c| format!("({c})")))
        });
        let mut details = details;
        let message = div()
            .flex()
            .flex_col()
            .children(lines.iter().enumerate().map(|(i, l)| {
                div()
                    .h(px(lh))
                    .flex()
                    .child(SharedString::from(l.to_string()))
                    .when(i == last, |d| d.children(details.take()))
            }));
        let related = (!self.content.related.is_empty()).then(|| {
            div()
                .pt(px((lh * 0.66).floor()))
                .children(self.content.related.iter().map(|(label, message)| {
                    div()
                        .h(px(lh))
                        .flex()
                        .child(div().text_color(link).child(label.clone()))
                        .child(message.clone())
                }))
        });
        let title = div()
            .debug_selector(|| "marker-widget-title".into())
            .flex()
            .items_center()
            .text_size(px(13.))
            .ml(px(20.))
            .min_w_0()
            .overflow_hidden()
            .child(
                div()
                    .mr(px(4.))
                    .child(icon(severity_icon, px(16.), color(t, icon_color))),
            )
            .child(
                div()
                    .text_color(color(t, "peekViewTitleLabel.foreground"))
                    .child(self.content.file_name.clone()),
            )
            .child(
                div()
                    .ml(px(13. * 0.9 * 0.5))
                    .text_size(px(13. * 0.9))
                    .text_color(color(t, "peekViewTitleDescription.foreground"))
                    .child(self.content.meta.clone()),
            );
        let actions = div()
            .flex_1()
            .flex()
            .justify_end()
            .items_center()
            .pr(px(2.))
            .child(next)
            .child(previous)
            .child(close);
        div()
            .debug_selector(|| "marker-widget".into())
            .size_full()
            .pt(px(arrow))
            .pb(px(arrow))
            .child(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .border_t_1()
                    .border_b_1()
                    .border_color(frame)
                    // `--vscode-shadow-lg`.
                    .shadow(vec![BoxShadow {
                        color: Hsla::from(rgba(0x00000024)),
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(12.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .child(
                        div()
                            .flex_none()
                            .h(px(head))
                            .flex()
                            .items_center()
                            .bg(color(t, header_key))
                            .child(title)
                            .child(actions),
                    )
                    .child(
                        div()
                            .debug_selector(|| "marker-widget-body".into())
                            .flex_1()
                            .min_h_0()
                            .border_t_1()
                            .border_color(frame)
                            .bg(color(t, "editorMarkerNavigation.background"))
                            .overflow_hidden()
                            .child(
                                div()
                                    .pt(px(8.))
                                    .pr(px(12.))
                                    .pl(px(20.))
                                    .font_family(self.font_family.clone())
                                    .text_size(self.font_size)
                                    .line_height(self.line_height)
                                    .text_color(fg)
                                    .whitespace_nowrap()
                                    .when(self.stale, |d| d.opacity(0.6).italic())
                                    .child(message)
                                    .children(related),
                            ),
                    ),
            )
    }
}

/// The problem navigator of a window: VS Code keeps one per editor; here the window has
/// one, in the editor it was last opened in.
pub struct MarkerSession {
    pub(crate) doc: DocId,
    /// F8 walks every file's problems, alt+F8 the editor's.
    multi: bool,
    nav: MarkerNav,
    zone: Option<ZoneId>,
    /// The editor the zone is in: `markersNavigationVisible` holds there.
    view: Option<Entity<EditorView>>,
    pub(crate) widget: Entity<MarkerWidget>,
    /// Where the widget points (VS Code `widget.position`).
    position: lsp::Position,
    _subscription: Subscription,
}

impl Workbench {
    /// `editor.action.marker.next` / `.prev` (`multi` false) and `.nextInFiles` /
    /// `.prevInFiles` (VS Code `MarkerController.nagivate`).
    pub fn navigate_markers(
        &mut self,
        forward: bool,
        multi: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self
            .editor_command_target(window, cx)
            .filter(|d| !d.loading)
        else {
            return;
        };
        let (id, view) = (doc.id, doc.cursor_view().clone());
        let Some(path) = doc.path.clone() else { return };
        if self.diagnostics().is_none() {
            return;
        }
        let rope = view.read(cx).editor().rope().clone();
        let cursor = nv_lsp::to_position(&rope, view.read(cx).editor().selections().primary().head);
        let separators = view.read(cx).editor().options.word_separators.clone();
        let word_at = |p: lsp::Position| {
            let offset = nv_lsp::to_offset(&rope, p);
            let row = rope.byte_to_line(offset);
            let start = rope.line_to_byte(row);
            let w = nv_editor::words::word_at(&rope.line_text(row), offset - start, &separators)?;
            Some((
                nv_lsp::to_position(&rope, start + w.start).character,
                nv_lsp::to_position(&rope, start + w.end).character,
            ))
        };
        // `_getOrCreateModel`: another list (alt+F8 after F8) starts where the old one was,
        // one step on.
        let reuse = match &self.marker_nav {
            Some(s) if s.doc == id && s.multi == multi => false,
            Some(s) => s.doc == id,
            None => false,
        };
        if self
            .marker_nav
            .as_ref()
            .is_none_or(|s| s.doc != id || s.multi != multi)
        {
            self.close_marker_widget(cx);
            let filter = (!multi).then_some(path.as_path());
            let Some(store) = self.diagnostics() else {
                return;
            };
            let order = nv_lsp::SortOrder::from_setting(
                self.settings
                    .value("problems.sortOrder")
                    .as_ref()
                    .and_then(|v| v.as_str())
                    .unwrap_or_default(),
            );
            let mut nav = MarkerNav::with_order(store, filter, order);
            if reuse {
                nav.step(true, &path, cursor, word_at);
            }
            let style = view.read(cx).zoomed_style(cx);
            let widget = cx.new(|_| {
                MarkerWidget::new(
                    MarkerContent {
                        severity: Severity::Error,
                        file_name: String::new(),
                        meta: String::new(),
                        message: String::new(),
                        source: None,
                        code: None,
                        related: Vec::new(),
                    },
                    style.font_family.clone(),
                    style.font_size,
                    style.line_height,
                )
            });
            let subscription = cx.subscribe_in(
                &widget,
                window,
                |wb, _, ev: &MarkerWidgetEvent, window, cx| match ev {
                    MarkerWidgetEvent::Next => {
                        wb.navigate_markers(true, wb.marker_multi(), window, cx)
                    }
                    MarkerWidgetEvent::Previous => {
                        wb.navigate_markers(false, wb.marker_multi(), window, cx)
                    }
                    MarkerWidgetEvent::Close => wb.close_marker_widget(cx),
                },
            );
            self.marker_nav = Some(MarkerSession {
                doc: id,
                multi,
                nav,
                zone: None,
                view: None,
                widget,
                position: cursor,
                _subscription: subscription,
            });
        }
        let Some(session) = &mut self.marker_nav else {
            return;
        };
        session.nav.step(forward, &path, cursor, word_at);
        let Some(selected) = session.nav.selected() else {
            return;
        };
        let marker = selected.marker.clone();
        let content = MarkerContent::new(&marker, selected.index, selected.total);
        if marker.path != path {
            // Open the problem's file at it; its editor navigates again from there.
            self.close_marker_widget(cx);
            self.pending_marker_nav = Some((marker.path.clone(), forward, multi));
            self.pending_lsp_selection = Some((marker.path.clone(), marker.range));
            self.preserve_focus = false;
            self.open_path_with(marker.path, nv_workspace::OpenMode::Preview, window, cx);
            self.apply_pending_lsp_selection(cx);
            self.apply_pending_marker_nav(window, cx);
            return;
        }
        // `showAtMarker`: at the cursor when it is inside the problem, else at its start.
        let range = nv_lsp::to_byte_range(&rope, &marker.range);
        let head = view.read(cx).editor().selections().primary().head;
        let at = if range.contains(&head) || range.end == head {
            head
        } else {
            range.start
        };
        session.position = nv_lsp::to_position(&rope, at);
        // The old zone is in the editor the session had, which may be another split's.
        let old_zone = session.zone.take().zip(session.view.take());
        let widget = session.widget.clone();
        widget.update(cx, |w, cx| w.show(content.clone(), cx));
        let arrow = color(cx.theme(), severity_colors(marker.severity).0);
        if let Some((z, old_view)) = old_zone {
            old_view.update(cx, |v, cx| v.remove_zone_widget(z, cx));
        }
        let zone = view.update(cx, |v, cx| {
            let rows = content.height_in_lines() as f32;
            // `_getMaximumHeightInLines`: at most 80% of the editor, at least 12 lines.
            let max = v
                .last_bounds()
                .map(|b| b.size.height.as_f32() / v.effective_font(cx).1.as_f32() * 0.8)
                .unwrap_or(f32::INFINITY)
                .max(12.0);
            v.update_editor(cx, |e| {
                e.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(at)))
            });
            let zone = v.add_zone_widget(at, rows.min(max), widget.into(), Some(arrow), cx);
            v.update_editor(cx, |e| e.reveal_offset_center_if_outside(at));
            zone
        });
        if let Some(session) = &mut self.marker_nav {
            session.zone = Some(zone);
            session.view = Some(view.clone());
        }
        cx.notify();
    }

    fn marker_multi(&self) -> bool {
        self.marker_nav.as_ref().is_some_and(|s| s.multi)
    }

    /// `closeMarkersNavigation` (escape), the title's close, the document closing.
    pub fn close_marker_widget(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.marker_nav.take() else {
            return;
        };
        let Some(zone) = session.zone else { return };
        // The zone is in the editor the session stored, not in whichever split has the focus.
        if let Some(view) = session.view {
            view.update(cx, |v, cx| v.remove_zone_widget(zone, cx));
        }
        cx.notify();
    }

    /// The problems changed: the widget shows its problem's new text, or fades when the
    /// problem is gone (VS Code `showStale`).
    pub(crate) fn markers_changed(&mut self, cx: &mut Context<Self>) {
        let Some(lsp) = &self.lsp else { return };
        let Some(session) = &mut self.marker_nav else {
            return;
        };
        if !session.nav.refresh(&lsp.diagnostics) || session.zone.is_none() {
            return;
        }
        let Some((path, view)) = self
            .documents
            .iter()
            .find(|d| d.id == session.doc)
            .and_then(|d| {
                let view = session.view.clone().unwrap_or(d.cursor_view().clone());
                Some((d.path.clone()?, view))
            })
        else {
            return;
        };
        // VS Code tracks `widget.position` with a decoration: it is where the zone's arrow
        // points now, after any edits since the widget was shown.
        if let Some(arrow) = session
            .zone
            .and_then(|z| {
                view.read(cx)
                    .editor()
                    .zones()
                    .into_iter()
                    .find(|l| l.id == z)
            })
            .and_then(|l| l.arrow)
        {
            session.position = nv_lsp::to_position(&view.read(cx).editor().rope(), arrow);
        }
        let widget = session.widget.clone();
        match session.nav.find(&path, session.position) {
            Some(found) => {
                let content = MarkerContent::new(found.marker, found.index, found.total);
                widget.update(cx, |w, cx| w.update_marker(content, cx));
            }
            None => widget.update(cx, |w, cx| w.show_stale(cx)),
        }
    }

    /// The cursor moved: outside the shown problem, the next F8 starts from it again.
    pub(crate) fn marker_cursor_moved(&mut self, id: DocId, cx: &mut Context<Self>) {
        let Some(session) = &self.marker_nav else {
            return;
        };
        if session.doc != id {
            return;
        }
        let Some(doc) = self.doc(id) else { return };
        let editor = doc.cursor_view().read(cx).editor();
        let cursor = nv_lsp::to_position(&editor.rope(), editor.selections().primary().head);
        let key = |p: lsp::Position| (p.line, p.character);
        let inside = session.nav.selected().is_some_and(|s| {
            key(s.marker.range.start) <= key(cursor) && key(cursor) <= key(s.marker.range.end)
        });
        if !inside && let Some(session) = &mut self.marker_nav {
            session.nav.reset();
        }
    }

    /// After F8 opened another file at a problem: navigate again once it is the active,
    /// loaded editor.
    pub(crate) fn apply_pending_marker_nav(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self
            .active_document()
            .filter(|d| !d.loading)
            .and_then(|d| d.path.clone())
        else {
            return;
        };
        if self
            .pending_marker_nav
            .as_ref()
            .is_none_or(|(p, _, _)| *p != path)
        {
            return;
        }
        if let Some((_, forward, multi)) = self.pending_marker_nav.take() {
            self.navigate_markers(forward, multi, window, cx);
        }
    }

    /// Whether the problem navigator shows in document `id` (`markersNavigationVisible`).
    pub fn markers_navigation_visible(&self, id: DocId) -> bool {
        self.marker_nav
            .as_ref()
            .is_some_and(|s| s.doc == id && s.zone.is_some())
    }

    /// `markersNavigationVisible` for `view`: VS Code binds it in the editor's scoped context
    /// (`this._widgetVisible=zjo.bindTo(this._contextKeyService)` in the marker controller).
    pub(crate) fn markers_navigation_visible_in(&self, view: &Entity<EditorView>) -> bool {
        self.marker_nav
            .as_ref()
            .is_some_and(|s| s.zone.is_some() && s.view.as_ref() == Some(view))
    }

    /// The navigator's widget, if it is open (tests read its content).
    pub fn marker_widget(&self) -> Option<Entity<MarkerWidget>> {
        self.marker_nav
            .as_ref()
            .filter(|s| s.zone.is_some())
            .map(|s| s.widget.clone())
    }
}

pub(crate) fn register_marker_commands(reg: &mut nv_command::Registry<crate::globals::AppHandler>) {
    let commands = [
        (
            "editor.action.marker.next",
            "Go to Next Problem (Error, Warning, Info)",
            Some((true, false)),
        ),
        (
            "editor.action.marker.prev",
            "Go to Previous Problem (Error, Warning, Info)",
            Some((false, false)),
        ),
        (
            "editor.action.marker.nextInFiles",
            "Go to Next Problem in Files (Error, Warning, Info)",
            Some((true, true)),
        ),
        (
            "editor.action.marker.prevInFiles",
            "Go to Previous Problem in Files (Error, Warning, Info)",
            Some((false, true)),
        ),
        ("closeMarkersNavigation", "Close", None),
    ];
    for (id, title, nav) in commands {
        reg.register(
            nv_command::CommandMeta {
                id: nv_command::CommandId(id),
                title,
                category: None,
            },
            std::rc::Rc::new(move |_, _window, cx| {
                Workbench::update_active(cx, move |wb, window, cx| match nav {
                    Some((forward, multi)) => wb.navigate_markers(forward, multi, window, cx),
                    None => wb.close_marker_widget(cx),
                })
            }),
        )
        .expect("unique");
    }
}
