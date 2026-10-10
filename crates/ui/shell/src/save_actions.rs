//! The save participants (bundle `IOt.registerSaveParticipants`, 1.141.0) and Save without
//! Formatting. A save runs five participants in registration order, each reading its setting
//! for the document's language: Trim Trailing Whitespace, Code Actions on Save, Format on
//! Save, Insert Final Newline, Trim Final Newlines. They share one undo group (the save pushes
//! an undo stop before and after) and one `files.participants.timeout`; when it runs out, or
//! the Skip button of the progress notification is pressed, the participants that have not
//! run are skipped and the save goes on.
//!
//! The text edits are `nv_editor::save_actions`'s; the asynchronous participants (code actions,
//! the formatter) go through the document's language server.
use crate::{documents::DocId, documents::update_workbench, workbench::Workbench};
use futures::{
    FutureExt,
    channel::oneshot,
    future::{BoxFuture, FusedFuture},
};
use gpui::{Context, Task, Window};
use nv_editor::save_actions::{
    SaveContext, SaveReason, insert_final_newline, trim_final_newlines, trim_trailing_whitespace,
};
use nv_lsp::{
    code_action::Filter,
    lsp::{self, CodeAction, request::CodeActionResolveRequest},
};
use nv_settings::FormatOnSaveMode;
use nv_text::Point;
use nv_workspace::notifications::{
    Action, ActionRun, Actions, DocumentAction, NotificationSpec, Progress, Severity,
};
use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};

/// How a save is made (the bundle's `ITextFileSaveOptions`): why, whether the participants are
/// skipped (Save without Formatting), and whether a clean document is written too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SaveOptions {
    pub reason: SaveReason,
    pub skip_participants: bool,
    pub force: bool,
}

impl SaveOptions {
    /// `save({reason: EXPLICIT})`: Cmd+S.
    pub fn explicit() -> Self {
        Self {
            reason: SaveReason::Explicit,
            skip_participants: false,
            force: true,
        }
    }

    /// `save({skipSaveParticipants: true})`: Save without Formatting. None of the five
    /// participants runs.
    pub fn without_formatting() -> Self {
        Self {
            skip_participants: true,
            ..Self::explicit()
        }
    }

    /// An auto save (`files.autoSave`).
    pub fn auto(reason: SaveReason) -> Self {
        Self {
            reason,
            skip_participants: false,
            force: false,
        }
    }
}

/// nls: "Running Code Actions and Formatters..." and its "Skip" button.
pub const RUNNING_PARTICIPANTS: &str = "Running Code Actions and Formatters...";
pub const SKIP: &str = "Skip";
/// The progress notification shows for participants still running after this long.
pub const PROGRESS_DELAY: Duration = Duration::from_millis(800);

/// The five save participants, in the order they run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Participant {
    TrimTrailingWhitespace,
    CodeActionsOnSave,
    FormatOnSave,
    InsertFinalNewline,
    TrimFinalNewlines,
}

impl Participant {
    pub const ALL: [Participant; 5] = [
        Participant::TrimTrailingWhitespace,
        Participant::CodeActionsOnSave,
        Participant::FormatOnSave,
        Participant::InsertFinalNewline,
        Participant::TrimFinalNewlines,
    ];

    /// The setting that turns it on.
    pub fn name(self) -> &'static str {
        match self {
            Participant::TrimTrailingWhitespace => "files.trimTrailingWhitespace",
            Participant::CodeActionsOnSave => "editor.codeActionsOnSave",
            Participant::FormatOnSave => "editor.formatOnSave",
            Participant::InsertFinalNewline => "files.insertFinalNewline",
            Participant::TrimFinalNewlines => "files.trimFinalNewlines",
        }
    }
}

/// The participants running now and the tests' spy.
#[derive(Default)]
pub(crate) struct SaveParticipants {
    /// The Skip signal of each document whose participants are running.
    skips: HashMap<DocId, oneshot::Sender<()>>,
    /// Records each participant that runs, for tests.
    spy: Option<Rc<RefCell<Vec<&'static str>>>>,
}

fn progress_key(id: DocId) -> String {
    format!("save-participants:{id}")
}

/// The deadline and the Skip signal every waiting participant is raced against.
struct Gate {
    deadline: futures::future::Fuse<Task<()>>,
    skipped: futures::future::Fuse<oneshot::Receiver<()>>,
}

impl Gate {
    /// `work`'s result, or `None` once the time is up or Skip was pressed. A dropped Skip
    /// sender (the button went away without a press) never skips.
    async fn wait<T>(&mut self, work: impl std::future::Future<Output = T>) -> Option<T> {
        if self.deadline.is_terminated() {
            return None;
        }
        let work = work.fuse();
        futures::pin_mut!(work);
        loop {
            futures::select_biased! {
                out = work => return Some(out),
                _ = &mut self.deadline => return None,
                pressed = &mut self.skipped => if pressed.is_ok() { return None },
            }
        }
    }
}

impl Workbench {
    /// Records the participants that run, in order, into `log`. For tests.
    #[doc(hidden)]
    pub fn spy_on_save_participants(&mut self, log: Rc<RefCell<Vec<&'static str>>>) {
        self.save_participants.spy = Some(log);
    }

    fn language_of(&self, id: DocId, cx: &gpui::App) -> Option<String> {
        let doc = self.doc(id)?;
        Some(
            doc.primary_view()
                .read(cx)
                .editor()
                .language()
                .id
                .to_string(),
        )
    }

    /// Runs the participants of a save of document `id`. Resolves when the last has run or the
    /// rest were skipped; the save then writes whatever the text is.
    pub(crate) fn run_save_participants(
        &mut self,
        id: DocId,
        reason: SaveReason,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Task<()>> {
        let language = self.language_of(id, cx)?;
        // Nothing enabled: no timers, no extra turns of the executor.
        let settings = self.settings.for_language(&language);
        let any = settings.files.trim_trailing_whitespace
            || settings.files.insert_final_newline
            || settings.files.trim_final_newlines
            || (settings.editor.format_on_save && !reason.is_delayed_auto_save())
            || !self.code_actions_on_save(id, reason, cx).is_empty();
        if !any {
            return None;
        }
        let limit = Duration::from_millis(
            self.settings
                .for_language(&language)
                .files
                .participants_timeout_ms,
        );
        let (skip, skipped) = oneshot::channel::<()>();
        self.save_participants.skips.insert(id, skip);
        // The progress notification appears for participants that take a while.
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(PROGRESS_DELAY).await;
            update_workbench(&this, cx, move |wb, _, cx| {
                if wb.save_participants.skips.contains_key(&id) {
                    wb.notify(
                        NotificationSpec {
                            id: Some(progress_key(id)),
                            severity: Some(Severity::Info),
                            message: RUNNING_PARTICIPANTS.to_string(),
                            actions: Actions {
                                primary: vec![Action {
                                    id: "skip".into(),
                                    label: SKIP.into(),
                                    command: None,
                                    run: Some(ActionRun::Document {
                                        doc: id,
                                        action: DocumentAction::SkipSaveParticipants,
                                    }),
                                }],
                                secondary: Vec::new(),
                            },
                            progress: Some(Progress::Infinite),
                            ..NotificationSpec::default()
                        },
                        cx,
                    );
                }
            })
            .await;
        })
        .detach();
        Some(cx.spawn_in(window, async move |this, cx| {
            let mut gate = Gate {
                deadline: cx.background_executor().timer(limit).fuse(),
                skipped: skipped.fuse(),
            };
            'stages: for which in Participant::ALL {
                match which {
                    Participant::FormatOnSave => {
                        let asked = update_workbench(&this, cx, move |wb, _, cx| {
                            wb.begin_format_stage(id, reason, cx)
                        })
                        .await
                        .flatten();
                        let Some((origin, request)) = asked else {
                            continue;
                        };
                        let Some(reply) = gate.wait(request).await else {
                            break 'stages;
                        };
                        update_workbench(&this, cx, move |wb, _, cx| {
                            wb.apply_format(origin, reply, true, cx)
                        })
                        .await;
                    }
                    Participant::CodeActionsOnSave => {
                        let kinds = update_workbench(&this, cx, move |wb, _, cx| {
                            wb.code_actions_on_save(id, reason, cx)
                        })
                        .await
                        .unwrap_or_default();
                        if kinds.is_empty() {
                            continue;
                        }
                        update_workbench(&this, cx, move |wb, _, _| wb.spied(which)).await;
                        for kind in kinds {
                            if !run_code_actions(&this, cx, &mut gate, id, kind).await {
                                break 'stages;
                            }
                        }
                    }
                    _ => {
                        update_workbench(&this, cx, move |wb, _, cx| {
                            wb.run_text_participant(id, which, reason, cx)
                        })
                        .await;
                    }
                }
            }
            update_workbench(&this, cx, move |wb, _, cx| wb.end_participants(id, cx)).await;
        }))
    }

    fn spied(&self, which: Participant) {
        if let Some(spy) = &self.save_participants.spy {
            spy.borrow_mut().push(which.name());
        }
    }

    /// Done: no more Skip, no progress notification.
    fn end_participants(&mut self, id: DocId, cx: &mut Context<Self>) {
        self.save_participants.skips.remove(&id);
        if self.notif.model.close_key(&progress_key(id)) {
            self.notif.dirty = true;
        }
        // The closing undo stop: typing after the save is a step of its own.
        if let Some(doc) = self.doc(id) {
            doc.primary_view()
                .update(cx, |v, cx| v.update_editor(cx, |e| e.push_undo_stop()));
        }
        cx.notify();
    }

    /// The Skip button of the progress notification.
    pub(crate) fn skip_save_participants(&mut self, id: DocId) {
        if let Some(skip) = self.save_participants.skips.remove(&id) {
            let _ = skip.send(());
        }
    }

    /// A participant of the text kind (whitespace and newlines), applied at once.
    fn run_text_participant(
        &mut self,
        id: DocId,
        which: Participant,
        reason: SaveReason,
        cx: &mut Context<Self>,
    ) {
        let Some(language) = self.language_of(id, cx) else {
            return;
        };
        let files = self.settings.for_language(&language).files;
        let on = match which {
            Participant::TrimTrailingWhitespace => files.trim_trailing_whitespace,
            Participant::InsertFinalNewline => files.insert_final_newline,
            Participant::TrimFinalNewlines => files.trim_final_newlines,
            _ => false,
        };
        let Some(doc) = self.doc(id) else { return };
        let view = doc.cursor_view().clone();
        if !on || view.read(cx).editor().options.read_only {
            return;
        }
        self.spied(which);
        let edits = view.update(cx, |v, cx| {
            v.update_editor(cx, |e| {
                let rope = e.rope();
                let cursors: Vec<Point> = e
                    .selections()
                    .ranges()
                    .iter()
                    .map(|s| rope.offset_to_point(s.head))
                    .collect();
                let strings = e.string_or_regex_ranges();
                let in_strings = |row: usize, col: usize| {
                    let at = rope.line_range(row).start + col;
                    strings.iter().any(|r| r.start <= at && at < r.end)
                };
                let ctx = SaveContext {
                    reason,
                    cursors: &cursors,
                    snippet_end_line: e.snippet_end_row(),
                    eol: e.line_ending().as_str(),
                    in_string_or_regex: &in_strings,
                };
                match which {
                    Participant::TrimTrailingWhitespace => trim_trailing_whitespace(
                        &rope,
                        &ctx,
                        files.trim_trailing_whitespace_in_regex_and_strings,
                    ),
                    Participant::InsertFinalNewline => insert_final_newline(&rope, &ctx),
                    _ => trim_final_newlines(&rope, &ctx),
                }
            })
        });
        if edits.is_empty() {
            return;
        }
        view.update(cx, |v, cx| {
            v.update_editor(cx, |e| {
                if let Err(err) = e.apply_edits_joined(&edits) {
                    tracing::warn!(%err, "save participant edits not applied");
                }
            })
        });
    }

    /// `FormatOnSaveParticipant`: the formatting request for this save, if the setting is on
    /// for the language, the save is not a delayed auto save, and a server formats it.
    /// `editor.formatOnSaveMode` `modifications` formats the rows that differ from the index
    /// (range formatting); `modificationsIfAvailable` the whole file when there is no diff.
    #[allow(clippy::type_complexity)]
    fn begin_format_stage(
        &mut self,
        id: DocId,
        reason: SaveReason,
        cx: &mut Context<Self>,
    ) -> Option<(
        crate::format::FormatOrigin,
        BoxFuture<'static, crate::format::Edits>,
    )> {
        let language = self.language_of(id, cx)?;
        let settings = self.settings.for_language(&language);
        if !settings.editor.format_on_save || reason.is_delayed_auto_save() {
            return None;
        }
        let rope = self.doc(id)?.primary_view().read(cx).editor().rope();
        let editor_text = rope.to_string();
        let ranges = match settings.format_on_save_mode {
            FormatOnSaveMode::File => None,
            mode => match self.quick_diffs.modified_rows(id, &editor_text) {
                Some(rows) => {
                    if rows.is_empty() {
                        // Nothing was modified: nothing to format.
                        return None;
                    }
                    Some(
                        rows.into_iter()
                            .map(|r| {
                                // From the first changed row to the end of the last one.
                                let last = (r.end as usize - 1).min(rope.len_lines() - 1);
                                lsp::Range::new(
                                    lsp::Position::new(r.start, 0),
                                    nv_lsp::to_position(&rope, rope.line_range(last).end),
                                )
                            })
                            .collect::<Vec<_>>(),
                    )
                }
                None if mode == FormatOnSaveMode::ModificationsIfAvailable => None,
                None => return None,
            },
        };
        let (version, request) = self.format_request(id, ranges, cx)?;
        self.spied(Participant::FormatOnSave);
        let origin = crate::format::FormatOrigin {
            doc: id,
            version,
            head: None,
        };
        Some((origin, request))
    }

    /// `editor.codeActionsOnSave` for the document: the kinds to run for this save (bundle
    /// `CodeActionOnSaveParticipant`). A delayed auto save runs none; a focus or window change
    /// runs only `always`; an explicit save also runs `true` and `explicit`; the array form
    /// runs only on an explicit save. `source.fixAll` goes first.
    pub(crate) fn code_actions_on_save(
        &self,
        id: DocId,
        reason: SaveReason,
        cx: &gpui::App,
    ) -> Vec<String> {
        let Some(language) = self.language_of(id, cx) else {
            return Vec::new();
        };
        const KEY: &str = "editor.codeActionsOnSave";
        let value = self
            .settings
            .value(&format!("[{language}]"))
            .and_then(|block| block.get(KEY).cloned())
            .or_else(|| self.settings.value(KEY));
        let explicit = reason == SaveReason::Explicit;
        if reason.is_delayed_auto_save() {
            return Vec::new();
        }
        let mut kinds: Vec<String> = match value {
            Some(serde_json::Value::Array(list)) if explicit => list
                .iter()
                .filter_map(|k| k.as_str().map(str::to_string))
                .collect(),
            Some(serde_json::Value::Object(map)) => map
                .iter()
                .filter(|(_, v)| match v {
                    serde_json::Value::String(s) => s == "always" || (explicit && s == "explicit"),
                    serde_json::Value::Bool(b) => *b && explicit,
                    _ => false,
                })
                .map(|(k, _)| k.clone())
                .collect(),
            _ => Vec::new(),
        };
        kinds.sort_by_key(|k| !(k == "source.fixAll" || k.starts_with("source.fixAll.")));
        kinds
    }

    /// The reply to resolving `action`'s edit, if the server resolves.
    fn code_action_resolve_request(
        &self,
        id: DocId,
        action: &CodeAction,
    ) -> Option<BoxFuture<'static, Option<lsp::WorkspaceEdit>>> {
        let server = self.server_for(id)?;
        let reply = server
            .server
            .request::<CodeActionResolveRequest>(action.clone());
        Some(Box::pin(
            async move { reply.await.ok().and_then(|a| a.edit) },
        ))
    }
}

/// Runs the code actions of `kind` over the whole document, applying their edits one after
/// the other. Whether the participants may go on (not timed out or skipped).
async fn run_code_actions(
    this: &gpui::WeakEntity<Workbench>,
    cx: &mut gpui::AsyncWindowContext,
    gate: &mut Gate,
    id: DocId,
    kind: String,
) -> bool {
    let asked = update_workbench(this, cx, {
        let kind = kind.clone();
        move |wb, _, cx| {
            let filter = Filter {
                include: Some(kind),
                include_source_actions: true,
                ..Filter::default()
            };
            wb.code_action_request(id, &filter, false, true, cx)
                .map(|f| Box::pin(f) as BoxFuture<'static, Vec<CodeAction>>)
        }
    })
    .await
    .flatten();
    let Some(request) = asked else { return true };
    let Some(actions) = gate.wait(request).await else {
        return false;
    };
    for action in actions {
        let mut edit = action.edit.clone();
        if edit.is_none() && action.data.is_some() {
            let resolve = update_workbench(this, cx, {
                let action = action.clone();
                move |wb, _, _| wb.code_action_resolve_request(id, &action)
            })
            .await
            .flatten();
            if let Some(resolve) = resolve {
                let Some(resolved) = gate.wait(resolve).await else {
                    return false;
                };
                edit = resolved;
            }
        }
        // An action that is only a command is not run: there are no extension commands here.
        let Some(edit) = edit else { continue };
        let (tx, rx) = oneshot::channel::<()>();
        update_workbench(this, cx, move |wb, window, cx| {
            wb.apply_refactoring_edit(
                &edit,
                Box::new(move |_, _, _, _| {
                    let _ = tx.send(());
                }),
                window,
                cx,
            )
        })
        .await;
        if gate.wait(rx).await.is_none() {
            return false;
        }
    }
    true
}
