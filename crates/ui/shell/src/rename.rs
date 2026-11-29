//! Rename Symbol (VS Code `rename.ts` and `renameWidget.ts`), F2. The server's
//! `textDocument/prepareRename` finds what to rename (without it, the word at the cursor);
//! a box over it offers the name, selected, in the editor's font. Enter asks the server
//! for `textDocument/rename` with the new name and applies the edit to every file; Escape,
//! focus leaving the box, or an unchanged or blank name cancels. A server's refusal (its
//! error message, or "The element can't be renamed.") shows as a message at the cursor.
//! The box handles Enter and Escape itself: its input is outside the editor's focus, so
//! the keymap's `editorFocus && renameInputVisible` bindings never apply. While the server
//! works, Escape in the editor cancels (`editor.cancelOperation` on `cancellableOperation`).
use crate::{
    documents::{DocId, update_workbench},
    globals::ThemeExt,
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{
    App, BoxShadow, Context, Entity, Focusable, Hsla, KeyDownEvent, Render, SharedString,
    Subscription, Window, div, font, point, prelude::*, px,
};
use nv_editor_view::{ContentWidget, EditorView, Placement};
use nv_lsp::lsp::{
    OneOf, PrepareRenameResponse, RenameParams, TextDocumentIdentifier, TextDocumentPositionParams,
    request::{PrepareRenameRequest, Rename},
};
use nv_widgets::{TextInput, TextInputStyle};
use std::{ops::Range, rc::Rc};

/// The box's content widget id.
pub(crate) const RENAME_WIDGET: &str = "__renameInputWidget";
/// `.rename-box` `border-radius`, and `min-width` (`beforeRender`).
const RADIUS: f32 = 4.0;
const MIN_WIDTH: f32 = 200.0;
/// `.rename-input-with-button{padding:3px}`.
const INPUT_PADDING: f32 = 3.0;
/// "The element can't be renamed." (vscode-languageclient's `rename.prepare.failed`).
const CANNOT_RENAME: &str = "The element can't be renamed.";
const UNKNOWN_ERROR: &str = "An unknown error occurred while resolving rename location";
const NO_RESULT: &str = "No result.";
const FAILED_TO_COMPUTE: &str = "Rename failed to compute edits";
const FAILED_TO_APPLY: &str = "Rename failed to apply edits";

pub struct RenameWidget {
    input: Entity<TextInput>,
    /// The input's width: `size = max(columns * 1.1, 20)` characters.
    input_width: f32,
    font_family: SharedString,
    font_size: f32,
    line_height: f32,
}

impl RenameWidget {
    pub fn input(&self) -> &Entity<TextInput> {
        &self.input
    }
}

impl Render for RenameWidget {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        // `_updateStyles`: a border and shadow only when the theme has the colours.
        let shadow = t.color("widget.shadow").map(crate::theme_ext::hsla_of);
        let border = t.color("widget.border").map(crate::theme_ext::hsla_of);
        let input_border = t.color("input.border").map(crate::theme_ext::hsla_of);
        let (background, foreground, input_background) = (
            color(t, "editorWidget.background"),
            color(t, "editorWidget.foreground"),
            color(t, "input.background"),
        );
        div()
            .id("rename-box")
            .debug_selector(|| "rename-box".into())
            .min_w(px(MIN_WIDTH))
            .rounded(px(RADIUS))
            .bg(background)
            .text_color(foreground)
            .when_some(border, |d, b| d.border_1().border_color(b))
            .when_some(shadow, |d, s: Hsla| {
                d.shadow(vec![BoxShadow {
                    color: s,
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(8.),
                    spread_radius: px(2.),
                    inset: false,
                }])
            })
            .on_key_down(cx.listener(|_, ev: &KeyDownEvent, window, cx| {
                let command = match ev.keystroke.key.as_str() {
                    "enter" if !ev.keystroke.modifiers.modified() => "acceptRenameInput",
                    "escape" => "cancelRenameInput",
                    _ => return,
                };
                cx.stop_propagation();
                crate::globals::dispatch_command(command, &Default::default(), window, cx);
            }))
            .child(
                div()
                    .p(px(INPUT_PADDING))
                    .rounded(px(RADIUS))
                    .bg(input_background)
                    .when_some(input_border, |d, b| d.border_1().border_color(b))
                    .font_family(self.font_family.clone())
                    .text_size(px(self.font_size))
                    .line_height(px(self.line_height))
                    .child(
                        div()
                            .w(px(self.input_width))
                            .h(px(self.line_height))
                            .child(self.input.clone()),
                    ),
            )
    }
}

pub(crate) struct RenameSession {
    doc: DocId,
    view: Entity<EditorView>,
    /// Where the rename was asked for.
    position: nv_lsp::lsp::Position,
    /// What is renamed: the server's `prepareRename` range (the word at the cursor without
    /// one), in the text of `version`.
    range: Range<usize>,
    version: u64,
    /// The name it started with.
    name: String,
    widget: Entity<RenameWidget>,
    _blurred: Subscription,
}

/// A rename the server has not answered. VS Code arms an `EditorStateCancellationTokenSource`
/// (Value | Position) over the prepare range before the box opens (`run`, 1.143.0 WB 3200560
/// region; `nR`, WB 2317784): an edit of the text, the cursor leaving the range, another
/// document in the editor (`onDidChangeModel`), the editor closing, or Escape
/// (`editor.cancelOperation`, WB 2316041) cancels it, and the box and the reply with it.
pub(crate) struct RenameFlight {
    doc: DocId,
    /// The view the rename was asked in, by id: a split closed meanwhile is not kept alive.
    view: gpui::EntityId,
    range: Range<usize>,
    version: u64,
    /// The reply holds a clone: it is applied only while this flight is the one here.
    token: Rc<()>,
}

impl Workbench {
    pub fn rename_widget(&self) -> Option<Entity<RenameWidget>> {
        self.rename.as_ref().map(|s| s.widget.clone())
    }

    /// `editor.action.rename`. A rename still waiting for its reply is cancelled
    /// (`this._cts.dispose(true)`).
    pub fn rename_symbol(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rename_cancel(false, window, cx);
        self.rename_flight = None;
        let Some(doc) = self
            .editor_command_target(window, cx)
            .filter(|d| !d.loading)
        else {
            return;
        };
        let (id, view) = (doc.id, doc.cursor_view().clone());
        let Some(path) = doc.path.clone() else { return };
        let (rope, head, word, read_only) = {
            let editor = view.read(cx).editor();
            let head = editor.selections().primary().head;
            (
                editor.rope().clone(),
                head,
                crate::definition::word_at(editor, head),
                editor.options.read_only,
            )
        };
        if read_only {
            return;
        }
        let Some(server) = self.server_for(id) else {
            return;
        };
        let prepare = match &server.capabilities.rename_provider {
            None | Some(OneOf::Left(false)) => return,
            Some(OneOf::Left(true)) => false,
            Some(OneOf::Right(o)) => o.prepare_provider == Some(true),
        };
        let position = nv_lsp::to_position(&rope, head);
        // Without `prepareRename`, the word at the cursor (or nothing, at it).
        let fallback = {
            let range = word.clone().unwrap_or(head..head);
            let text = rope.slice(range.clone()).into_owned();
            (range, text)
        };
        if !prepare {
            let (range, text) = fallback;
            self.rename_show(id, position, range, text, window, cx);
            return;
        }
        let request = server
            .server
            .request::<PrepareRenameRequest>(TextDocumentPositionParams {
                text_document: TextDocumentIdentifier {
                    uri: nv_lsp::path_to_uri(&path),
                },
                position,
            });
        let version = view.read(cx).editor().version();
        cx.spawn_in(window, async move |this, cx| {
            let reply = request.await;
            update_workbench(&this, cx, move |wb, window, cx| {
                let Some(doc) = wb.doc(id) else { return };
                let editor = doc.cursor_view().read(cx).editor();
                if editor.version() != version || editor.selections().primary().head != head {
                    return;
                }
                let resolved = match reply {
                    Ok(Some(PrepareRenameResponse::Range(r))) => {
                        let range = nv_lsp::to_byte_range(&rope, &r);
                        let text = rope.slice(range.clone()).into_owned();
                        Ok((range, text))
                    }
                    Ok(Some(PrepareRenameResponse::RangeWithPlaceholder {
                        range,
                        placeholder,
                    })) => Ok((nv_lsp::to_byte_range(&rope, &range), placeholder)),
                    Ok(Some(PrepareRenameResponse::DefaultBehavior { .. })) => match &word {
                        Some(_) => Ok(fallback),
                        None => Err(CANNOT_RENAME.to_string()),
                    },
                    Ok(None) => Err(CANNOT_RENAME.to_string()),
                    Err(err) if err.is_cancelled() => return,
                    Err(err) => Err(err.server_message().unwrap_or(UNKNOWN_ERROR).to_string()),
                };
                match resolved {
                    Ok((range, text)) => wb.rename_show(id, position, range, text, window, cx),
                    Err(reason) => {
                        let view = doc.cursor_view().clone();
                        view.update(cx, |v, cx| v.show_message(reason, head, cx));
                    }
                }
            })
            .await;
        })
        .detach();
    }

    fn rename_show(
        &mut self,
        id: DocId,
        position: nv_lsp::lsp::Position,
        range: Range<usize>,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.doc(id) else { return };
        let view = doc.cursor_view().clone();
        let (style, selection, columns) = {
            let v = view.read(cx);
            let editor = v.editor();
            let rope = editor.rope();
            let sel = editor.selections().primary();
            let (start, end) = (sel.start(), sel.end());
            // `_getSelection`: a selection on one line inside the range stays selected.
            let selection = if start != end
                && rope.byte_to_line(start) == rope.byte_to_line(end)
                && range.start <= start
                && end <= range.end
            {
                (start - range.start).min(name.len())..(end - range.start).min(name.len())
            } else {
                0..name.len()
            };
            let columns = rope.slice(range.clone()).chars().count();
            (v.zoomed_style(cx), selection, columns)
        };
        let char_width = {
            let ts = cx.text_system();
            let id = ts.resolve_font(&font(style.font_family.clone()));
            ts.advance(id, style.font_size, '0')
                .map_or(style.font_size.as_f32() * 0.6, |s| s.width.as_f32())
        };
        let input_width = (columns as f32 * 1.1).max(20.0) * char_width;
        let input_style = {
            let t = cx.theme();
            TextInputStyle {
                background: color(t, "input.background"),
                foreground: color(t, "input.foreground"),
                placeholder: color(t, "input.placeholderForeground"),
                selection: color(t, "editor.selectionBackground"),
                cursor: color(t, "editorCursor.foreground"),
            }
        };
        let input = cx.new(|cx| {
            let mut input = TextInput::new("", input_style, cx);
            input.set_text(name.clone(), cx);
            input.select_range(selection, cx);
            input
        });
        let widget = cx.new(|_| RenameWidget {
            input: input.clone(),
            input_width,
            font_family: style.font_family.clone(),
            font_size: style.font_size.as_f32(),
            line_height: style.line_height.as_f32(),
        });
        let blurred = cx.on_blur(&input.focus_handle(cx), window, |wb, window, cx| {
            wb.rename_cancel(false, window, cx);
        });
        let version = view.read(cx).editor().version();
        let lh = style.line_height.as_f32();
        view.update(cx, |v, cx| {
            v.update_editor(cx, |e| e.reveal_offset_center_if_outside(range.start));
            // `getPosition`: below when six lines fit there.
            let below = v
                .line_box(range.start)
                .is_none_or(|b| b.editor_height - b.bottom > 6.0 * lh);
            v.set_content_widget(
                RENAME_WIDGET,
                Some(ContentWidget {
                    view: widget.clone().into(),
                    offset: range.start,
                    placement: if below {
                        Placement::Below
                    } else {
                        Placement::Above
                    },
                    width: 10_000.0,
                    height: 10_000.0,
                    measure: true,
                }),
                cx,
            )
        });
        window.focus(&input.focus_handle(cx), cx);
        self.rename = Some(RenameSession {
            doc: id,
            view,
            position,
            range,
            version,
            name,
            widget,
            _blurred: blurred,
        });
        cx.notify();
    }

    /// Document `id` closed (its editor, and the box in it, go with it).
    pub(crate) fn rename_document_closed(&mut self, id: DocId) {
        if self.rename.as_ref().is_some_and(|s| s.doc == id) {
            self.rename = None;
        }
        if self.rename_flight.as_ref().is_some_and(|f| f.doc == id) {
            self.rename_flight = None;
        }
    }

    /// The text or the selections of document `id` changed: an edit, or the cursor of the
    /// rename's view leaving its range, cancels the rename (`nR`'s
    /// `onDidChangeModelContent` and `onDidChangeCursorPosition`): the box closes, and a reply
    /// still to come is dropped.
    pub(crate) fn rename_editor_changed(
        &mut self,
        id: DocId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .rename_flight
            .as_ref()
            .is_some_and(|f| f.doc == id && self.rename_flight_left(f, cx))
        {
            self.rename_flight = None;
        }
        if self
            .rename
            .as_ref()
            .is_some_and(|s| s.doc == id && left(&s.view, &s.range, s.version, cx))
        {
            self.rename_cancel(false, window, cx);
        }
    }

    /// The groups changed what they show (a tab switch, a split closed): a rename whose view
    /// no longer shows its document is cancelled (`onDidChangeModel`, or its editor disposed).
    pub(crate) fn rename_views_changed(&mut self, cx: &App) {
        if self
            .rename_flight
            .as_ref()
            .is_some_and(|f| self.rename_flight_left(f, cx))
        {
            self.rename_flight = None;
        }
    }

    /// `editor.cancelOperation` (Escape while `cancellableOperation`, WB 2316041): the
    /// focused editor's pending rename is cancelled.
    pub fn rename_cancel_operation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.rename_flight.as_ref().is_some_and(|f| {
            self.doc(f.doc)
                .and_then(|d| d.view_by_id(f.view))
                .is_some_and(|v| crate::workbench::editor_focused(Some(window), v, cx))
        });
        if focused {
            self.rename_flight = None;
            cx.notify();
        }
    }

    /// `cancellableOperation` in the context of view `view`: a rename asked there waits.
    pub(crate) fn rename_cancellable_in(&self, view: gpui::EntityId) -> bool {
        self.rename_flight.as_ref().is_some_and(|f| f.view == view)
    }

    /// Whether flight `f` no longer holds: its view closed or shows another document, its
    /// text changed, or its cursor left the range.
    fn rename_flight_left(&self, f: &RenameFlight, cx: &App) -> bool {
        let Some(doc) = self.doc(f.doc) else {
            return true;
        };
        let Some((group, view)) = doc.views().find(|(_, v)| v.entity_id() == f.view) else {
            return true;
        };
        let shown = self
            .groups
            .index_of_group(group)
            .is_some_and(|i| self.groups.groups()[i].active_doc() == Some(f.doc));
        !shown || left(view, &f.range, f.version, cx)
    }

    /// `cancelRenameInput` (`focus`: back to the editor).
    pub fn rename_cancel(&mut self, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.rename.take() else { return };
        s.view
            .update(cx, |v, cx| v.set_content_widget(RENAME_WIDGET, None, cx));
        if focus {
            window.focus(&s.view.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// `acceptRenameInput`.
    pub fn rename_accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &self.rename else { return };
        let new_name = s.widget.read(cx).input.read(cx).text().to_string();
        let (id, position, unchanged) = (s.doc, s.position, new_name == s.name);
        let flight = RenameFlight {
            doc: s.doc,
            view: s.view.entity_id(),
            range: s.range.clone(),
            version: s.version,
            token: Rc::new(()),
        };
        self.rename_cancel(true, window, cx);
        if unchanged || new_name.trim().is_empty() {
            return;
        }
        let Some(path) = self.doc(id).and_then(|d| d.path.clone()) else {
            return;
        };
        let Some(server) = self.server_for(id) else {
            return;
        };
        let request = server.server.request::<Rename>(RenameParams {
            text_document_position: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier {
                    uri: nv_lsp::path_to_uri(&path),
                },
                position,
            },
            new_name,
            work_done_progress_params: Default::default(),
        });
        let token = flight.token.clone();
        self.rename_flight = Some(flight);
        cx.spawn_in(window, async move |this, cx| {
            let reply = request.await;
            update_workbench(&this, cx, move |wb, window, cx| {
                // Cancelled meanwhile (an edit, the cursor out of the range, another rename,
                // another document in the view, the view or the document closed, Escape):
                // the reply is for a state that is gone.
                let Some(flight) = wb.rename_flight.take_if(|f| Rc::ptr_eq(&f.token, &token))
                else {
                    return;
                };
                if wb.rename_flight_left(&flight, cx) {
                    return;
                }
                let Some(view) = wb
                    .doc(flight.doc)
                    .and_then(|d| d.view_by_id(flight.view))
                    .cloned()
                else {
                    return;
                };
                let problem = match reply {
                    Ok(Some(edit)) => {
                        // The selection collapses to its end first.
                        view.update(cx, |v, cx| {
                            v.update_editor(cx, |e| {
                                let head = e.selections().primary().head;
                                e.set_selections(nv_text::Selections::single(
                                    nv_text::SelRange::cursor(head),
                                ))
                            })
                        });
                        let shown = view.clone();
                        wb.apply_refactoring_edit(
                            &edit,
                            Box::new(move |_, result, _, cx| {
                                if let Err(err) = result {
                                    tracing::warn!(%err, "rename edit failed");
                                    shown.update(cx, |v, cx| {
                                        let head = v.editor().selections().primary().head;
                                        v.show_message(FAILED_TO_APPLY.to_string(), head, cx)
                                    });
                                }
                            }),
                            window,
                            cx,
                        );
                        None
                    }
                    Ok(None) => Some(NO_RESULT.to_string()),
                    Err(err) if err.is_cancelled() => None,
                    Err(err) => Some(
                        err.server_message()
                            .unwrap_or(FAILED_TO_COMPUTE)
                            .to_string(),
                    ),
                };
                if let Some(problem) = problem {
                    view.update(cx, |v, cx| {
                        let head = v.editor().selections().primary().head;
                        v.show_message(problem, head, cx)
                    });
                }
            })
            .await;
        })
        .detach();
    }
}

/// Whether `view`'s text changed since `version` or its cursor left `range` (the token's
/// Value | Position rule; the range's ends count as in, as `Range.containsPosition`).
fn left(view: &Entity<EditorView>, range: &Range<usize>, version: u64, cx: &App) -> bool {
    let editor = view.read(cx).editor();
    let head = editor.selections().primary().head;
    editor.version() != version || head < range.start || head > range.end
}

pub(crate) fn register_rename_commands(reg: &mut nv_command::Registry<crate::globals::AppHandler>) {
    type Run = fn(&mut Workbench, &mut Window, &mut Context<Workbench>);
    let commands: [(&'static str, &'static str, Run); 4] = [
        ("editor.action.rename", "Rename Symbol", |wb, window, cx| {
            wb.rename_symbol(window, cx)
        }),
        (
            "acceptRenameInput",
            "Accept Rename Input",
            |wb, window, cx| wb.rename_accept(window, cx),
        ),
        (
            "cancelRenameInput",
            "Cancel Rename Input",
            |wb, window, cx| wb.rename_cancel(true, window, cx),
        ),
        // The rename is p7's only `EditorStateCancellationTokenSource` user so far.
        (
            "editor.cancelOperation",
            "Cancel Operation",
            |wb, window, cx| wb.rename_cancel_operation(window, cx),
        ),
    ];
    for (id, title, run) in commands {
        reg.register(
            nv_command::CommandMeta {
                id: nv_command::CommandId(id),
                title,
                category: None,
            },
            std::rc::Rc::new(move |_, _window, cx: &mut App| Workbench::update_active(cx, run)),
        )
        .expect("unique");
    }
}
