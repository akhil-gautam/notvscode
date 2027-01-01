//! Shell half of streaming open (plan 7E interface I2, AM14, pre-audit T23-02..T23-05 and R5).
//!
//! A file of at least `nv_fs::stream::STREAM_THRESHOLD` bytes opens through
//! `nv_fs::stream::load_streaming` with the shell's `ReadOptions`. Its first window is
//! installed as the document at once, with `Document::loading` still `true` and the editor
//! read-only and in `large_file` mode decided once from the file's byte length. A single
//! foreground task polls `StreamTail::try_next` through the background executor and gives the
//! shared buffer the text read so far (built by the reader) without a user edit event, so scroll,
//! selection and find state survive and nothing is saved, backed up, formatted or sent to a
//! language server until the whole file has arrived. Any stream failure, a change on disk
//! during the stream, or a whole-file dominant line ending different from the head's reloads
//! the whole file once in the background through `nv_fs::load_with` (never a half file).

use super::{DocId, Loaded, Workbench, dedupe_key, update_workbench};
use crate::pickers::OwnedRead;
use gpui::{Context, Window};
use nv_fs::{
    FsError,
    stream::{StreamPauseHandle, StreamTail, TailEnd, TailPoll},
};
use nv_text::LineEnding;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub(crate) struct StreamSession {
    epoch: u64,
    requested_path: PathBuf,
    read_options: OwnedRead,
    create_missing: bool,
    head_eol: LineEnding,
    large_file: bool,
    batches_applied: u64,
    last_poll_pending: bool,
    pause: StreamPauseHandle,
    tail: StreamTail,
}

enum OpenOutcome {
    Full(Result<Loaded, FsError>),
    Stream(nv_fs::stream::Streamed),
}

impl Workbench {
    pub(crate) fn cancel_stream(&mut self, id: DocId) {
        if let Some(doc) = self.doc_mut(id) {
            doc.stream = None;
        }
    }

    /// [`Workbench::spawn_open_load`] with an explicit choice of whether to stream
    /// (`allow_stream` is false for fallback full loads so they never loop into a stream).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn spawn_load_with(
        &mut self,
        id: DocId,
        path: PathBuf,
        create_missing: bool,
        options: OwnedRead,
        allow_stream: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let epoch = {
            let Some(doc) = self.doc_mut(id) else { return };
            doc.stream = None;
            doc.loading = true;
            doc.load_epoch += 1;
            doc.load_epoch
        };
        // The language's colour rules take longer than a frame to compile the first time: that
        // happens beside the read, not when the text is put in place.
        if let Some(Some(language)) = self.path_language(&path) {
            let compile = async move {
                let _ = language.highlight_query();
            };
            cx.background_executor().spawn(compile).detach();
        }
        let pause_handle = self.stream_pause_arm.take();
        let requested_path = path.clone();
        let task_path = path;
        let task_options = options.clone();
        let task = cx.background_executor().spawn(async move {
            let large = allow_stream
                && std::fs::metadata(&task_path)
                    .map(|m| m.is_file() && m.len() >= nv_fs::stream::STREAM_THRESHOLD)
                    .unwrap_or(false);
            let outcome = if large {
                match task_options.load_streaming(
                    &task_path,
                    nv_fs::stream::FIRST_WINDOW,
                    pause_handle,
                ) {
                    Ok(s) => OpenOutcome::Stream(s),
                    Err(e) => OpenOutcome::Full(Err(e)),
                }
            } else {
                OpenOutcome::Full(task_options.load(&task_path))
            };
            (dedupe_key(&task_path), outcome)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (key, outcome) = task.await;
            update_workbench(&this, cx, |wb, window, cx| {
                if !wb.doc(id).is_some_and(|d| d.load_epoch == epoch) {
                    return;
                }
                match outcome {
                    OpenOutcome::Full(result) => {
                        if wb.finish_open(
                            id,
                            &requested_path,
                            key,
                            result,
                            create_missing,
                            window,
                            cx,
                        ) {
                            wb.apply_pending_reverts(id, window, cx);
                        }
                        if let Some(lsp) = &mut wb.lsp {
                            lsp.edits.loaded();
                        }
                    }
                    OpenOutcome::Stream(s) => match s.tail {
                        None => {
                            if wb.finish_open(
                                id,
                                &requested_path,
                                key,
                                Ok(s.head),
                                create_missing,
                                window,
                                cx,
                            ) {
                                wb.apply_pending_reverts(id, window, cx);
                            }
                            if let Some(lsp) = &mut wb.lsp {
                                lsp.edits.loaded();
                            }
                        }
                        Some(tail) => wb.install_stream_head(
                            id,
                            epoch,
                            &requested_path,
                            key,
                            s.head,
                            tail,
                            options,
                            create_missing,
                            window,
                            cx,
                        ),
                    },
                }
            })
            .await;
        })
        .detach();
    }

    #[allow(clippy::too_many_arguments)]
    fn install_stream_head(
        &mut self,
        id: DocId,
        epoch: u64,
        requested_path: &Path,
        key: PathBuf,
        head: Loaded,
        tail: StreamTail,
        read_options: OwnedRead,
        create_missing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.index_of(id) else { return };
        if self.documents[ix].load_epoch != epoch {
            return;
        }
        if self.documents[ix].path.as_deref() != Some(requested_path) {
            drop(tail);
            if let Some(current) = self.documents[ix].path.clone() {
                self.spawn_open_load(id, current, create_missing, window, cx);
            }
            return;
        }
        if self.merge_duplicate_open(id, &key, window, cx) {
            drop(tail);
            if let Some(lsp) = &mut self.lsp {
                lsp.edits.loaded();
            }
            return;
        }

        let head_eol = head.meta.line_ending;
        let (mut editor, indentation, settings) = self.loaded_editor_for(
            ix,
            requested_path,
            head.rope,
            head.meta.syntax_disabled,
            true,
            Some(head.meta.len_bytes),
            cx,
        );
        editor.options.read_only = true;
        let large_file = editor.is_large_file();
        let saved_version = editor.alternative_version();
        let style = self.editor_style_for(&settings, cx);
        let blinks = crate::settings::cursor_blinks(&settings);
        let doc = &mut self.documents[ix];
        let siblings: Vec<nv_editor::Editor> =
            (0..doc.others.len()).map(|_| editor.sibling()).collect();
        let mut editors = vec![editor];
        editors.extend(siblings);
        let views: Vec<_> = doc.views().map(|(_, v)| v.clone()).collect();
        for (view, editor) in views.into_iter().zip(editors) {
            view.update(cx, |v, cx| {
                v.set_stream_head(editor, cx);
                v.set_style(style.clone(), cx);
                v.set_cursor_blinking(blinks, cx);
            });
        }
        let doc = &mut self.documents[ix];
        doc.meta = head.meta;
        doc.disk = head.stamp;
        doc.saved_version = saved_version;
        doc.indentation = Some(indentation);
        doc.conflict = false;
        doc.changed_on_disk = false;
        // Known from here on, so the same file under another name joins this tab.
        doc.key = Some(key);
        // `doc.loading` stays true until the last batch has landed.

        let pause = tail.pause_handle();
        self.documents[ix].stream = Some(StreamSession {
            epoch,
            requested_path: requested_path.to_path_buf(),
            read_options,
            create_missing,
            head_eol,
            large_file,
            batches_applied: 0,
            last_poll_pending: false,
            pause,
            tail,
        });
        self.refresh_name(id, cx);
        self.sync_editor_state(window, cx);

        cx.spawn_in(window, async move |this, cx| {
            loop {
                let keep = update_workbench(&this, cx, |wb, window, cx| {
                    wb.pump_stream_once(id, epoch, window, cx)
                })
                .await
                .unwrap_or(false);
                if !keep {
                    break;
                }
                // Timer future parks the scheduler cleanly (no busy background tasks).
                cx.background_executor()
                    .timer(Duration::from_millis(2))
                    .await;
            }
        })
        .detach();
    }

    fn pump_stream_once(
        &mut self,
        id: DocId,
        epoch: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(ix) = self.index_of(id) else {
            return false;
        };
        let poll = match self.documents[ix].stream.as_mut() {
            Some(s) if s.epoch == epoch => s.tail.try_next(),
            _ => return false,
        };
        self.on_tail_poll(id, epoch, poll, window, cx)
    }

    fn on_tail_poll(
        &mut self,
        id: DocId,
        epoch: u64,
        poll: TailPoll,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(ix) = self.index_of(id) else {
            return false;
        };
        let Some(session) = self.documents[ix]
            .stream
            .as_ref()
            .filter(|s| s.epoch == epoch)
        else {
            return false;
        };
        if self.documents[ix].load_epoch != epoch {
            return false;
        }
        if self.documents[ix].path.as_deref() != Some(session.requested_path.as_path()) {
            let create_missing = session.create_missing;
            self.documents[ix].stream = None;
            if let Some(current) = self.documents[ix].path.clone() {
                self.spawn_open_load(id, current, create_missing, window, cx);
            }
            return false;
        }

        match poll {
            TailPoll::Batch(grown) => {
                let primary = self.documents[ix].primary_view().clone();
                primary.update(cx, |v, cx| v.grow_stream(grown, cx));
                let others: Vec<_> = self.documents[ix]
                    .views()
                    .map(|(_, v)| v)
                    .filter(|v| v.entity_id() != primary.entity_id())
                    .cloned()
                    .collect();
                for view in others {
                    view.update(cx, |v, cx| v.catch_up(cx));
                }
                if let Some(s) = self.documents[ix].stream.as_mut() {
                    s.batches_applied += 1;
                    s.last_poll_pending = false;
                }
                true
            }
            TailPoll::Pending => {
                if let Some(s) = self.documents[ix].stream.as_mut() {
                    s.last_poll_pending = true;
                }
                true
            }
            TailPoll::Done(end) => {
                let session = self.documents[ix].stream.take().expect("checked above");
                if !end.stamp_changed && end.line_ending == session.head_eol {
                    self.finish_stream_in_place(id, &session, end, window, cx);
                } else {
                    self.spawn_load_with(
                        id,
                        session.requested_path.clone(),
                        session.create_missing,
                        session.read_options.clone(),
                        false,
                        window,
                        cx,
                    );
                }
                false
            }
            TailPoll::Failed(err) => {
                tracing::warn!(%err, "stream failed; loading the whole file");
                let session = self.documents[ix].stream.take().expect("checked above");
                self.spawn_load_with(
                    id,
                    session.requested_path.clone(),
                    session.create_missing,
                    session.read_options.clone(),
                    false,
                    window,
                    cx,
                );
                false
            }
        }
    }

    fn finish_stream_in_place(
        &mut self,
        id: DocId,
        session: &StreamSession,
        end: TailEnd,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.index_of(id) else { return };
        let saved_version = self.documents[ix]
            .primary_view()
            .read(cx)
            .editor()
            .alternative_version();
        let read_only = end.meta.read_only;
        {
            let doc = &mut self.documents[ix];
            doc.meta = end.meta;
            doc.disk = end.stamp;
            doc.saved_version = saved_version;
            doc.loading = false;
            doc.conflict = false;
            doc.changed_on_disk = false;
            doc.new_file = false;
        }
        self.documents[ix].for_each_editor(cx, |ed| ed.options.read_only = read_only);
        self.schedule_quick_diff(id, window, cx);
        self.finish_open_followups(id, window, cx);
        if session.large_file {
            self.warn_large_file(id, cx);
        }
        if let Some(lsp) = &mut self.lsp {
            lsp.edits.loaded();
        }
    }

    #[doc(hidden)]
    pub fn arm_stream_pause_for_test(&mut self, before_batch: usize) {
        let handle = nv_fs::stream::StreamPauseHandle::default();
        handle.pause_before_batch(before_batch);
        self.stream_pause_arm = Some(handle);
    }

    #[doc(hidden)]
    pub fn stream_pause_handle_for_test(&self, id: DocId) -> Option<StreamPauseHandle> {
        self.doc(id)?.stream.as_ref().map(|s| s.pause.clone())
    }

    #[doc(hidden)]
    pub fn stream_batches_for_test(&self, id: DocId) -> Option<u64> {
        self.doc(id)?.stream.as_ref().map(|s| s.batches_applied)
    }

    #[doc(hidden)]
    pub fn stream_idle_for_test(&self, id: DocId) -> bool {
        self.doc(id)
            .and_then(|d| d.stream.as_ref())
            .is_some_and(|s| s.last_poll_pending)
    }

    #[doc(hidden)]
    pub fn is_streaming_for_test(&self, id: DocId) -> bool {
        self.doc(id).is_some_and(|d| d.stream.is_some())
    }
}
