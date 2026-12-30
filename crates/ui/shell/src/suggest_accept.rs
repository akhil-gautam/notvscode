//! Accepting a suggestion (VS Code `SuggestController._insertSuggestion`): Enter or Tab
//! (`acceptSelectedSuggestion`), Shift+Enter or Shift+Tab (the other of insert and replace,
//! `acceptAlternativeSelectedSuggestion`), a click, or typing one of the item's commit
//! characters. The item's text goes in as a snippet over the word typed so far (and, to
//! replace, the rest of the word), at every cursor whose text around it matches; its
//! additional edits (imports) apply first, or once `completionItem/resolve` returns them;
//! then its command runs.
use crate::{
    documents::{DocId, update_workbench},
    globals::Commands,
    suggest::{Trigger, WidgetState},
    workbench::Workbench,
};
use gpui::{Context, EntityId, Window};
use nv_command::Args;
use nv_editor::snippet::escape;
use nv_lsp::Suggestion;
use nv_lsp::lsp::{self, CompletionOptions, request::ResolveCompletionItem};
use std::ops::Range;
use std::path::{Path, PathBuf};

/// The variables a snippet may use beyond the editor's own (`TM_SELECTED_TEXT` and the
/// like): the file's, the workspace's and the clipboard (VS Code's
/// `ModelBasedVariableResolver`, `WorkspaceBasedVariableResolver` and
/// `ClipboardBasedVariableResolver`).
pub fn snippet_variables(
    path: Option<PathBuf>,
    folder: Option<PathBuf>,
    clipboard: Option<String>,
) -> impl Fn(&str) -> Option<String> {
    // Capture one instant per insertion, matching VS Code `TimeBasedVariableResolver` (`this._date`).
    let now = chrono::Local::now();
    let tz_name: std::cell::OnceCell<Option<String>> = std::cell::OnceCell::new();
    move |name| {
        let file = path.as_deref();
        let name_of = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
        match name {
            "TM_FILENAME" => file.and_then(name_of),
            "TM_FILENAME_BASE" => {
                file.and_then(|p| p.file_stem().map(|n| n.to_string_lossy().into_owned()))
            }
            "TM_DIRECTORY" => file
                .and_then(Path::parent)
                .map(|d| d.to_string_lossy().into_owned()),
            "TM_DIRECTORY_BASE" => file.and_then(Path::parent).map(|d| {
                d.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            }),
            "TM_FILEPATH" => file.map(|p| p.to_string_lossy().into_owned()),
            "RELATIVE_FILEPATH" => file.map(|p| {
                folder
                    .as_deref()
                    .and_then(|f| p.strip_prefix(f).ok())
                    .unwrap_or(p)
                    .to_string_lossy()
                    .into_owned()
            }),
            "CLIPBOARD" => clipboard.clone(),
            "WORKSPACE_NAME" => folder.as_deref().and_then(name_of),
            "WORKSPACE_FOLDER" => folder.as_ref().map(|f| f.to_string_lossy().into_owned()),
            // Time variables (SV-04, VS Code `TimeBasedVariableResolver` / `Qmt`, zero-padded).
            "CURRENT_YEAR" => Some(now.format("%Y").to_string()),
            "CURRENT_YEAR_SHORT" => Some(now.format("%y").to_string()),
            "CURRENT_MONTH" => Some(now.format("%m").to_string()),
            "CURRENT_DATE" => Some(now.format("%d").to_string()),
            "CURRENT_HOUR" => Some(now.format("%H").to_string()),
            "CURRENT_MINUTE" => Some(now.format("%M").to_string()),
            "CURRENT_SECOND" => Some(now.format("%S").to_string()),
            "CURRENT_MILLISECOND" => Some(now.format("%3f").to_string()),
            "CURRENT_DAY_NAME" => Some(now.format("%A").to_string()),
            "CURRENT_DAY_NAME_SHORT" => Some(now.format("%a").to_string()),
            "CURRENT_MONTH_NAME" => Some(now.format("%B").to_string()),
            "CURRENT_MONTH_NAME_SHORT" => Some(now.format("%b").to_string()),
            "CURRENT_SECONDS_UNIX" => Some(now.timestamp().to_string()),
            "CURRENT_MILLISECONDS_UNIX" => Some(now.timestamp_millis().to_string()),
            "CURRENT_TIMEZONE_OFFSET" => Some(now.format("%:z").to_string()),
            // 1.143.0 WB 3122740: `Intl.DateTimeFormat().resolvedOptions().timeZone` (IANA zone name).
            "CURRENT_TIMEZONE_NAME" => tz_name
                .get_or_init(|| iana_time_zone::get_timezone().ok())
                .clone(),
            // Random variables (SV-04, VS Code `RandomBasedVariableResolver` / `Xmt`).
            "RANDOM" => Some(format!("{:06}", uuid::Uuid::new_v4().as_u128() % 1_000_000)),
            "RANDOM_HEX" => Some(format!(
                "{:06x}",
                uuid::Uuid::new_v4().as_u128() & 0xff_ffff
            )),
            "UUID" => Some(uuid::Uuid::new_v4().to_string()),
            _ => None,
        }
    }
}

/// `SnippetSession.adjustSelection` for every cursor: the primary's range reaches
/// `before` bytes back and `after` on; another cursor's does so only where its text there
/// is the same as the primary's.
fn overwrite_ranges(
    rope: &nv_text::Rope,
    cursors: &[Range<usize>],
    primary: usize,
    before: usize,
    after: usize,
) -> Vec<Range<usize>> {
    let Some(p) = cursors.get(primary) else {
        return Vec::new();
    };
    let within_line = |at: usize, back: usize, fwd: usize| -> Option<Range<usize>> {
        let line = rope.line_range(rope.byte_to_line(at));
        let r = at.checked_sub(back)?..at + fwd;
        (r.start >= line.start
            && r.end <= line.end
            && rope.is_boundary(r.start)
            && rope.is_boundary(r.end))
        .then_some(r)
    };
    let before_text = within_line(p.start, before, 0).map(|r| rope.slice(r).into_owned());
    let after_text = within_line(p.end, 0, after).map(|r| rope.slice(r).into_owned());
    cursors
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let start = within_line(c.start, before, 0)
                .filter(|r| i == primary || before_text.as_deref() == Some(&*rope.slice(r.clone())))
                .map_or(c.start, |r| r.start);
            let end = within_line(c.end, 0, after)
                .filter(|r| i == primary || after_text.as_deref() == Some(&*rope.slice(r.clone())))
                .map_or(c.end, |r| r.end);
            start..end
        })
        .collect()
}

/// The resolved fields VS Code takes from `completionItem/resolve`.
fn merge_resolved(item: &mut lsp::CompletionItem, resolved: lsp::CompletionItem) {
    if resolved.detail.is_some() {
        item.detail = resolved.detail;
    }
    if resolved.documentation.is_some() {
        item.documentation = resolved.documentation;
    }
    if resolved.additional_text_edits.is_some() {
        item.additional_text_edits = resolved.additional_text_edits;
    }
    if resolved.command.is_some() {
        item.command = resolved.command;
    }
}

fn resolves(provider: Option<&CompletionOptions>) -> bool {
    provider.and_then(|p| p.resolve_provider) == Some(true)
}

/// Where an accept's additional edits go once the item resolves: the document, the end of
/// the inserted text, and the text version right after the insertion.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LateEdits {
    doc: DocId,
    view: EntityId,
    end: usize,
    version: u64,
}

impl Workbench {
    /// `acceptSelectedSuggestion` / `acceptAlternativeSelectedSuggestion`.
    pub fn suggest_accept(
        &mut self,
        alternative: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(ed) = self.keybindings_when_editing_view(cx)
            && ed.update(cx, |e, cx| e.when_accept_suggestion(cx))
        {
            return;
        }
        let Some(ix) = self
            .suggest
            .as_ref()
            .and_then(|s| s.widget.read(cx).selected())
        else {
            return;
        };
        self.suggest_accept_at(ix, alternative, None, window, cx);
    }

    /// Accept match `ix`; `commit` is a commit character just typed after the word, taken
    /// out first and typed again after.
    pub(crate) fn suggest_accept_at(
        &mut self,
        ix: usize,
        alternative: bool,
        commit: Option<char>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.suggest.take() else {
            return;
        };
        session.view.update(cx, crate::suggest::hide_widgets);
        let (suggestion, resolve_index) = {
            let w = session.widget.read(cx);
            let Some(m) = w.matches().get(ix) else { return };
            let Some(s) = w
                .model
                .as_ref()
                .and_then(|model| model.items().get(m.index))
            else {
                return;
            };
            (s.clone(), m.index)
        };
        let Some(doc) = self.doc(session.doc) else {
            return;
        };
        let (view, path) = (session.view.clone(), doc.path.clone());
        let language = view.read(cx).editor().language().id;
        let replace = self.settings.for_language(language).editor.suggest.replace != alternative;
        let provider = self
            .server_for(session.doc)
            .and_then(|s| s.capabilities.completion_provider.clone());
        let clipboard = cx.read_from_clipboard().and_then(|c| c.text());
        let variables = snippet_variables(path, self.folder.clone(), clipboard);
        let template = if suggestion.is_snippet {
            suggestion.text.clone()
        } else {
            escape(&suggestion.text)
        };
        let item = &suggestion.item;
        // The item's edits may still come (the select-time resolve is out, or one is sent
        // below): they join this step, and the step ends after them.
        let resolving = item.additional_text_edits.is_none()
            && resolves(provider.as_ref())
            && (self
                .suggest_resolving
                .contains_key(&(session.epoch, resolve_index))
                || !suggestion.resolved);
        let inserted = view.update(cx, |v, cx| {
            v.update_editor(cx, |e| {
                if let Some(c) = commit {
                    take_back_typed(e, c);
                }
                // A snippet choice replaces what the placeholder holds (its selection, or
                // what was typed over it) as an edit of that placeholder: the snippet goes on.
                if session.choice {
                    let selection = e.selections().primary();
                    let range = if selection.is_empty() {
                        suggestion.insert.start.min(selection.head)..selection.head
                    } else {
                        selection.range()
                    };
                    let edit = nv_text::TextEdit {
                        range: range.clone(),
                        new_text: suggestion.text.clone(),
                    };
                    e.push_undo_stop();
                    if e.apply_edits(&[edit]).is_err() {
                        return None;
                    }
                    let at = range.start + suggestion.text.len();
                    e.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(at)));
                    e.push_undo_stop();
                    // Every choice item carries `jumpToNextSnippetPlaceholder`.
                    if let Err(err) = e.snippet_next() {
                        tracing::warn!(%err, "cannot move to the next placeholder");
                    }
                    return Some((at, e.version()));
                }
                // `getOverwriteInfo`: from the item's start to the cursor, and from the
                // cursor to its insert (or replace) end plus what typing added after it.
                let head = e.selections().primary().head;
                let rope = e.rope();
                let end = if replace {
                    suggestion.replace.end
                } else {
                    suggestion.insert.end
                };
                let line_end = rope.line_range(rope.byte_to_line(head)).end;
                let suffix_start = line_end.saturating_sub(session.suffix);
                let before = head.saturating_sub(suggestion.insert.start);
                let after = end.saturating_sub(session.cursor) + suffix_start.saturating_sub(head);
                e.push_undo_stop();
                if let Some(edits) = &item.additional_text_edits {
                    let edits = nv_lsp::text_edits(&e.rope(), edits);
                    if let Err(err) = e.apply_edits(&edits) {
                        tracing::warn!(%err, "additional completion edits not applied");
                    }
                }
                let cursors: Vec<Range<usize>> =
                    e.selections().ranges().iter().map(|r| r.range()).collect();
                let primary = e.selections().primary_index();
                let ranges = overwrite_ranges(&e.rope(), &cursors, primary, before, after);
                let len_before = e.rope().len_bytes();
                if let Err(err) = e.insert_snippet_joined(&template, &ranges, &variables) {
                    tracing::warn!(%err, "completion not inserted");
                    // The character that was typed stays typed.
                    if let Some(c) = commit {
                        let _ = e.input_text(None, &c.to_string());
                    }
                    return None;
                }
                // The insertion is a step of its own (`pushUndoStop` after it), so what is
                // typed next, a commit character included, is another.
                if !resolving {
                    e.push_undo_stop();
                }
                let first = ranges.first().cloned().unwrap_or_default();
                // The first insertion's end, for edits resolved later.
                let grown = e.rope().len_bytes() as isize - len_before as isize;
                let end = (first.end as isize + grown / ranges.len().max(1) as isize).max(0);
                if let Some(c) = commit {
                    let _ = e.input_text(None, &c.to_string());
                }
                Some((end as usize, e.version()))
            })
        });
        let Some((end, version)) = inserted else {
            return;
        };
        // Resolved already (when selected) or not, the edits may still be on their way.
        if resolving {
            let late = LateEdits {
                doc: session.doc,
                view: session.view.entity_id(),
                end,
                version,
            };
            // The resolve that selecting the item sent is still out: its reply is the one.
            if let Some(waiting) = self
                .suggest_resolving
                .get_mut(&(session.epoch, resolve_index))
            {
                *waiting = Some(late);
            } else {
                self.suggest_resolve_edits(suggestion.item.clone(), late, window, cx);
            }
        }
        if let Some(command) = &item.command {
            self.suggest_run_command(session.doc, command, window, cx);
        }
    }

    /// `suggestController.additionalTextEdits.async`: resolve the item and apply its
    /// additional edits.
    fn suggest_resolve_edits(
        &mut self,
        item: lsp::CompletionItem,
        late: LateEdits,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(server) = self.server_for(late.doc) else {
            return;
        };
        let request = server.server.request::<ResolveCompletionItem>(item);
        cx.spawn_in(window, async move |this, cx| {
            let edits = request.await.ok().and_then(|r| r.additional_text_edits);
            update_workbench(&this, cx, move |wb, _, cx| {
                wb.apply_late_edits(late, edits, cx)
            })
            .await;
        })
        .detach();
    }

    /// The resolved item's additional edits, after the insertion: dropped when the text
    /// changed since (they were made for the text as it was), or when one starts past the
    /// inserted text (the text after it may have moved). An undo stop before and after
    /// make them a step of their own.
    pub(crate) fn apply_late_edits(
        &mut self,
        late: LateEdits,
        edits: Option<Vec<lsp::TextEdit>>,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.doc(late.doc) else {
            return;
        };
        // The split it was accepted in may be closed by now; the text is the document's.
        let view = doc
            .view_by_id(late.view)
            .unwrap_or_else(|| doc.cursor_view())
            .clone();
        let edits = edits.unwrap_or_default();
        view.update(cx, |v, cx| {
            v.update_editor(cx, |e| {
                if e.version() != late.version {
                    return;
                }
                if edits.is_empty() {
                    e.push_undo_stop();
                    return;
                }
                let edits = nv_lsp::text_edits(&e.rope(), &edits);
                if edits.iter().any(|x| x.range.start > late.end) {
                    e.push_undo_stop();
                    return;
                }
                // Part of the accept's step (nothing was typed since), which ends here.
                if let Err(err) = e.apply_edits_joined(&edits) {
                    tracing::warn!(%err, "resolved completion edits not applied");
                }
                e.push_undo_stop();
            })
        });
    }

    /// The item's command: `editor.action.triggerSuggest` asks again; a command of ours
    /// runs; one the server executes goes to `workspace/executeCommand`.
    pub(crate) fn suggest_run_command(
        &mut self,
        id: DocId,
        command: &lsp::Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if command.command == "editor.action.triggerSuggest" {
            self.suggest_request(id, true, Trigger::Invoked, window, cx);
            return;
        }
        if cx.global::<Commands>().0.get(&command.command).is_some() {
            let id = command.command.clone();
            let args = command
                .arguments
                .as_ref()
                .and_then(|a| a.first().cloned())
                .map_or_else(Args::none, Args);
            window.defer(cx, move |window, cx| {
                crate::globals::dispatch_command(&id, &args, window, cx);
            });
            return;
        }
        let executes = self.server_executes(id, &command.command);
        let Some(server) = self.server_for(id) else {
            return;
        };
        if executes {
            let request =
                server
                    .server
                    .request::<lsp::request::ExecuteCommand>(lsp::ExecuteCommandParams {
                        command: command.command.clone(),
                        arguments: command.arguments.clone().unwrap_or_default(),
                        work_done_progress_params: Default::default(),
                    });
            cx.background_executor()
                .spawn(async move {
                    if let Err(err) = request.await {
                        tracing::warn!(%err, "completion command failed");
                    }
                })
                .detach();
        }
    }

    /// `CommitCharacterController`: typing one of the selected item's commit characters
    /// (or the server's `allCommitCharacters`) accepts it. True when it did.
    pub(crate) fn suggest_commit_character(
        &mut self,
        id: DocId,
        c: char,
        provider: Option<&CompletionOptions>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(s) = self.suggest.as_ref().filter(|s| s.doc == id) else {
            return false;
        };
        let w = s.widget.read(cx);
        if w.state != WidgetState::Open {
            return false;
        }
        let (Some(ix), Some(item)) = (w.selected(), w.selected_suggestion()) else {
            return false;
        };
        let chars = item
            .item
            .commit_characters
            .as_ref()
            .or(provider.and_then(|p| p.all_commit_characters.as_ref()));
        if !chars.is_some_and(|cs| cs.iter().any(|x| x.starts_with(c))) {
            return false;
        }
        self.suggest_accept_at(ix, false, Some(c), window, cx);
        true
    }

    /// Resolve the selected item (its detail and documentation show in the widget).
    pub(crate) fn suggest_resolve_selected(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &self.suggest else { return };
        let provider = self
            .server_for(s.doc)
            .and_then(|x| x.capabilities.completion_provider.clone());
        if !resolves(provider.as_ref()) {
            return;
        }
        let widget = s.widget.clone();
        let (epoch, doc) = (s.epoch, s.doc);
        let Some((index, item)) = widget.update(cx, |w, _| {
            let ix = w.selected()?;
            let index = w.matches().get(ix)?.index;
            let model = w.model.as_mut()?;
            let s: &mut Suggestion = model.item_mut(index)?;
            if s.resolved {
                return None;
            }
            // Asked once: a failed resolve is not retried.
            s.resolved = true;
            Some((index, s.item.clone()))
        }) else {
            return;
        };
        let Some(server) = self.server_for(doc) else {
            return;
        };
        let request = server.server.request::<ResolveCompletionItem>(item);
        self.suggest_resolving.insert((epoch, index), None);
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let reply = request.await;
            crate::documents::update_workbench_app(&this, window, cx, move |wb, cx| {
                let late = wb.suggest_resolving.remove(&(epoch, index)).flatten();
                // An accept came while it was out: its edits go in now.
                if let Some(late) = late {
                    let edits = reply
                        .as_ref()
                        .ok()
                        .and_then(|r| r.additional_text_edits.clone());
                    wb.apply_late_edits(late, edits, cx);
                }
                let Ok(resolved) = reply else { return };
                let Some(s) = wb.suggest.as_ref().filter(|s| s.epoch == epoch) else {
                    return;
                };
                s.widget.update(cx, |w, cx| {
                    if let Some(s) = w.model.as_mut().and_then(|m| m.item_mut(index)) {
                        merge_resolved(&mut s.item, resolved);
                    }
                    cx.notify();
                });
                // Its documentation is what the details panel shows.
                wb.suggest_update_details(cx);
            })
            .await;
        })
        .detach();
    }
}

/// The commit character was typed before the item was accepted; the text should read as
/// if it had not been (VS Code intercepts it before it is inserted). Its typing, auto-closed
/// partner included, is undone when that was a step of its own, so the history holds no
/// state with it; otherwise just the character is removed.
fn take_back_typed(e: &mut nv_editor::Editor, c: char) {
    let len = c.len_utf8();
    let line_prefix = |e: &nv_editor::Editor| {
        let rope = e.rope();
        let head = e.selections().primary().head;
        let start = rope.line_to_byte(rope.byte_to_line(head));
        (head, rope.slice(start..head).into_owned())
    };
    let (head, before) = line_prefix(e);
    let single = e.selections().len() == 1;
    if single && head >= len && before.ends_with(c) {
        let wanted = before[..before.len() - len].to_string();
        let _ = e.run("undo", &nv_command::Args::none());
        let (now, after) = line_prefix(e);
        if now == head - len && after == wanted {
            return;
        }
        let _ = e.run("redo", &nv_command::Args::none());
    }
    let removals: Vec<nv_text::TextEdit> = e
        .selections()
        .ranges()
        .iter()
        .filter(|r| r.head >= len)
        .map(|r| nv_text::TextEdit {
            range: r.head - len..r.head,
            new_text: String::new(),
        })
        .collect();
    let _ = e.apply_edits(&removals);
}
