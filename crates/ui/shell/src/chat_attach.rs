//! Attaching context to the chat from the workbench: VS Code's `workbench.action.chat.attach*`
//! commands, Explorer and Finder drops on the chat, and what the panel's `#` / `@` picker asks
//! of the workbench (files, the selection, problems).
use crate::{folder, workbench::Workbench};
use gpui::{App, Context, Div, ExternalPaths, prelude::*};
use nv_agent_panel::{AgentPanel, Attachment, TextPos};
use nv_command::{CommandId, CommandMeta, Registry};
use nv_lsp::Severity;
use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

use crate::globals::AppHandler;

/// The active editor's selection as an attachment (an untitled editor has none). With
/// `cursor_line`, an empty selection is the cursor's line, as VS Code's `attachSelection`
/// does (`Nvo.run`, pre-audit T15-03); without, there is none.
pub(crate) fn selection_of(wb: &Workbench, cursor_line: bool, cx: &App) -> Option<Attachment> {
    let path = wb.active_document()?.path.clone()?;
    let view = wb.active_view()?;
    let editor = view.read(cx).editor();
    let rope = editor.rope();
    let r = editor.selections().primary().range();
    let (start, end) = if r.is_empty() {
        if !cursor_line {
            return None;
        }
        let range = rope.line_range(rope.byte_to_line(r.start));
        (range.start, range.end)
    } else {
        (r.start, r.end)
    };
    let first = rope.byte_to_line(start);
    let mut last = rope.byte_to_line(end);
    // A selection that ends at the start of a line does not take that line.
    if end > start && last > first && rope.line_to_byte(last) == end {
        last -= 1;
    }
    let pos = |byte: usize| {
        let p = rope.offset_to_point(byte);
        TextPos::new(p.row as u32, p.col as u32)
    };
    Some(Attachment::Selection {
        path,
        start_line: first as u32 + 1,
        end_line: last as u32 + 1,
        start: pos(start),
        end: pos(end),
    })
}

fn severity_word(s: Severity) -> &'static str {
    match s {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Info => "info",
        Severity::Hint => "hint",
    }
}

/// The problems of `path` (`12:5 error: message`), or of every file (prefixed with the file).
pub(crate) fn problems_of(wb: &Workbench, path: Option<&Path>) -> Vec<String> {
    let Some(store) = wb.diagnostics() else {
        return Vec::new();
    };
    let line = |m: &nv_lsp::Marker| {
        format!(
            "{}:{} {}: {}",
            m.range.start.line + 1,
            m.range.start.character + 1,
            severity_word(m.severity),
            m.message
        )
    };
    let raw: Vec<String> = match path {
        Some(p) => store
            .markers(p)
            .into_iter()
            .filter(|m| m.severity != Severity::Hint)
            .take(nv_agent_panel::MAX_PROBLEMS)
            .map(line)
            .collect(),
        None => store
            .problem_files()
            .into_iter()
            .flat_map(|(p, markers)| {
                let name = wb
                    .folder
                    .as_deref()
                    .and_then(|f| p.strip_prefix(f).ok())
                    .unwrap_or(p)
                    .display()
                    .to_string();
                markers
                    .into_iter()
                    .map(move |m| format!("{name} {}", line(m)))
                    .collect::<Vec<_>>()
            })
            .take(nv_agent_panel::MAX_PROBLEMS)
            .collect(),
    };
    nv_agent_panel::cap_problems(raw)
}

/// The workspace's files for `query`, best first: Quick Open's index and scorer, recently
/// opened first (pre-audit T15-07). Nothing walks the disk per keystroke.
pub(crate) fn workspace_files(wb: &Workbench, query: &str, limit: usize, cx: &App) -> Vec<PathBuf> {
    let Some(index) = wb.file_index.as_ref().and_then(|s| s.index.as_ref()) else {
        return Vec::new();
    };
    let history: Vec<PathBuf> = wb
        .folder
        .as_ref()
        .and_then(|f| folder::storage(cx).map(|s| s.editor_history(f).to_vec()))
        .unwrap_or_default();
    let results = index.search(query, &history, limit);
    results
        .recent
        .into_iter()
        .chain(results.files)
        .map(|m| m.path)
        .take(limit)
        .collect()
}

/// A file or a folder at `path` as an attachment.
fn path_attachment(path: PathBuf) -> Attachment {
    if path.is_dir() {
        Attachment::Folder { path }
    } else {
        Attachment::File { path }
    }
}

/// Show the chat and attach `make`'s attachments (worked out from the workbench) there.
fn attach_with(cx: &mut App, make: impl FnOnce(&Workbench, &App) -> Vec<Attachment> + 'static) {
    Workbench::update_active(cx, move |wb, window, cx| {
        let attachments = make(wb, cx);
        wb.set_aux_visible(true, window, cx);
        let panel = wb.agent_panel.clone();
        window.defer(cx, move |window, cx| {
            panel.update(cx, |p: &mut AgentPanel, cx| {
                for a in attachments {
                    p.attach(a, cx);
                }
                p.focus_input(window, cx);
            });
        });
    });
}

/// Attach `paths` to the chat: a file as a file, a folder as a folder.
pub fn attach_paths(cx: &mut App, paths: Vec<PathBuf>) {
    attach_with(cx, move |_, _| {
        paths.into_iter().map(path_attachment).collect()
    });
}

/// The chat's drop target: an Explorer entry or Finder files dropped on it are attached. It
/// takes the drop inside its bounds, ahead of the window's own file drop.
pub(crate) fn chat_drop_target(target: Div) -> Div {
    target
        .on_drop(|d: &crate::explorer_ops::DraggedEntry, _, cx| {
            attach_paths(cx, vec![d.path.clone()])
        })
        .on_drop(|paths: &ExternalPaths, _, cx| attach_paths(cx, paths.paths().to_vec()))
}

/// The `{"path": "..."}` argument of an attach command.
fn path_arg(args: &nv_command::Args) -> Option<PathBuf> {
    args.0
        .get("path")
        .and_then(|p| p.as_str())
        .map(PathBuf::from)
}

fn meta(id: &'static str, title: &'static str) -> CommandMeta {
    CommandMeta {
        id: CommandId(id),
        title,
        category: Some("Chat"),
    }
}

/// The attach commands, with VS Code 1.143.0's titles (nls 11205, 11206, 11208, 11204).
pub fn register_attach_commands(reg: &mut Registry<AppHandler>) {
    reg.register(
        meta("workbench.action.chat.attachFile", "Add File to Chat"),
        Rc::new(|args, _, cx| {
            let path = path_arg(args);
            attach_with(cx, move |wb, _| {
                path.or_else(|| wb.active_document().and_then(|d| d.path.clone()))
                    .map(|path| Attachment::File { path })
                    .into_iter()
                    .collect()
            });
        }),
    )
    .expect("unique");
    // `f1: false` in VS Code (the Explorer's context menu only; pre-audit T15-02).
    reg.register(
        meta("workbench.action.chat.attachFolder", "Add Folder to Chat"),
        Rc::new(|args, _, cx| {
            let path = path_arg(args);
            attach_with(cx, move |wb, _| {
                path.or_else(|| {
                    wb.active_document()
                        .and_then(|d| d.path.as_deref()?.parent().map(Path::to_path_buf))
                })
                .or_else(|| wb.folder.clone())
                .map(|path| Attachment::Folder { path })
                .into_iter()
                .collect()
            });
        }),
    )
    .expect("unique");
    reg.register(
        meta(
            "workbench.action.chat.attachSelection",
            "Add Selection to Chat",
        ),
        Rc::new(|_, _, cx| {
            attach_with(cx, |wb, cx| {
                selection_of(wb, true, cx).into_iter().collect()
            });
        }),
    )
    .expect("unique");
    // VS Code opens a quick pick of context kinds; ours types `#`, which opens the picker
    // (pre-audit T15-02).
    reg.register(
        meta("workbench.action.chat.attachContext", "Add Context..."),
        Rc::new(|_, _, cx| {
            Workbench::update_active(cx, |wb, window, cx| {
                wb.set_aux_visible(true, window, cx);
                let panel = wb.agent_panel.clone();
                window.defer(cx, move |window, cx| {
                    panel.update(cx, |p: &mut AgentPanel, cx| {
                        p.focus_input(window, cx);
                        p.input().update(cx, |i, cx| {
                            let before = i.text()[..i.cursor()].chars().next_back();
                            let hash = if before.is_some_and(|c| !c.is_whitespace()) {
                                " #"
                            } else {
                                "#"
                            };
                            i.insert(hash, cx);
                        });
                    });
                });
            });
        }),
    )
    .expect("unique");
}

use futures::StreamExt;
use nv_fs::watch::{WatchBatch, Watcher};
use std::collections::{HashMap, HashSet};

/// Non-recursive watchers on each distinct attached path itself (VS Code 1.143.0
/// `ChatAttachmentModel._watchAttachment`, `workbench.desktop.main.js` offset 10356272:
/// `fileService.createWatcher(t, { recursive: !1, excludes: [] })`). Covers files outside the
/// open workspace folder and folderless windows without watching a whole parent tree.
#[derive(Default)]
pub(crate) struct AttachmentWatchers {
    watchers: HashMap<PathBuf, Watcher>,
    tx: Option<futures::channel::mpsc::UnboundedSender<WatchBatch>>,
}

impl Workbench {
    /// Sync the non-recursive watchers to match the chat panel's current file/folder/selection
    /// attachments. Drops watchers once pills are removed or sent.
    pub(crate) fn sync_attachment_watchers(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let desired: HashSet<PathBuf> = self
            .agent_panel
            .read(cx)
            .attachments()
            .iter()
            .filter_map(|a| a.file_path().map(Path::to_path_buf))
            .collect();
        self.attachment_watchers
            .watchers
            .retain(|dir, _| desired.contains(dir));
        if desired.is_empty() {
            self.attachment_watchers.tx = None;
            return;
        }
        let tx = match &self.attachment_watchers.tx {
            Some(tx) => tx.clone(),
            None => {
                let (tx, mut rx) = futures::channel::mpsc::unbounded::<WatchBatch>();
                cx.spawn_in(window, async move |this, cx| {
                    while let Some(batch) = rx.next().await {
                        let applied = crate::documents::update_workbench(&this, cx, |wb, _, cx| {
                            wb.chat_files_changed(&batch.paths, batch.rescan, cx)
                        });
                        if applied.await.is_none() {
                            break;
                        }
                    }
                })
                .detach();
                self.attachment_watchers.tx = Some(tx.clone());
                tx
            }
        };
        for path in desired {
            if self.attachment_watchers.watchers.contains_key(&path) {
                continue;
            }
            let tx = tx.clone();
            match Watcher::path(&path, crate::lsp_files::WATCH_DEBOUNCE, move |batch| {
                let _ = tx.unbounded_send(batch);
            }) {
                Ok(w) => {
                    self.attachment_watchers.watchers.insert(path, w);
                }
                Err(err) => {
                    tracing::info!(%err, "chat attachment path is not watched");
                }
            }
        }
    }

    #[doc(hidden)]
    pub fn attachment_watcher_count_for_test(&self) -> usize {
        self.attachment_watchers.watchers.len()
    }

    /// Drop chat attachment pills whose file or folder was deleted on disk (m-8 / m-2; VS Code
    /// `ChatAttachmentModel._watchAttachment`, 1.143.0 `workbench.desktop.main.js` offset
    /// 10356272).
    pub(crate) fn chat_files_changed(
        &mut self,
        paths: &[PathBuf],
        rescan: bool,
        cx: &mut Context<Self>,
    ) {
        let unsaved: Vec<PathBuf> = if rescan {
            self.documents
                .iter()
                .filter(|d| d.new_file || d.has_unsaved_edits(cx))
                .filter_map(|d| d.path.clone())
                .collect()
        } else {
            Vec::new()
        };
        self.agent_panel.update(cx, |p, cx| {
            p.drop_deleted_attachments(paths, rescan, &unsaved, cx)
        });
    }
}
