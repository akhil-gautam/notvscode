//! Open files: one editor group of tabs. Open (dialog, CLI, or path), save, close with the
//! VS Code dirty prompt, the window title and the status bar items.
use crate::{globals::ThemeExt, workbench::Workbench};
use gpui::{
    AppContext, Context, Entity, Focusable, PathPromptOptions, PromptLevel, Subscription, Window,
};
use nv_editor::{Editor, EditorOptions};
use nv_editor_view::{EditorEvent, EditorStyle, EditorView};
use nv_fs::{FileMeta, FsError, Loaded};
use nv_text::{Buffer, LineEnding};
use std::path::PathBuf;

pub struct Document {
    pub path: PathBuf,
    pub view: Entity<EditorView>,
    pub meta: FileMeta,
    /// [`Editor::alternative_version`] of the text last written to (or read from) disk, so
    /// undoing back to it reads clean like VS Code.
    pub saved_version: u64,
    _subscription: Subscription,
}

impl Document {
    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.display().to_string())
    }

    pub fn is_dirty(&self, cx: &gpui::App) -> bool {
        self.view.read(cx).editor().alternative_version() != self.saved_version
    }
}

/// VS Code's default `window.title` with no folder open: `${dirty}${activeEditorShort} — notvscode`.
pub fn window_title(active: Option<(&str, bool)>) -> String {
    match active {
        Some((name, dirty)) => format!("{}{name} — notvscode", if dirty { "● " } else { "" }),
        None => "notvscode".to_string(),
    }
}

impl Workbench {
    pub fn active_document(&self) -> Option<&Document> {
        self.active.and_then(|ix| self.documents.get(ix))
    }

    pub fn active_view(&self) -> Option<Entity<EditorView>> {
        self.active_document().map(|d| d.view.clone())
    }

    /// `workbench.action.files.openFile`: the macOS open panel, files only, several at once.
    pub fn open_file_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            this.update_in(cx, |wb, window, cx| {
                for path in paths {
                    wb.open_path(path, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Open `path` (or switch to its tab). The file is read on a background thread.
    pub fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let path = std::path::absolute(&path).unwrap_or(path);
        if let Some(ix) = self.documents.iter().position(|d| d.path == path) {
            self.activate(ix, window, cx);
            return;
        }
        let load_path = path.clone();
        let task = cx
            .background_executor()
            .spawn(async move { nv_fs::load(&load_path) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |wb, window, cx| {
                wb.finish_open(path, result, window, cx)
            })
            .ok();
        })
        .detach();
    }

    fn finish_open(
        &mut self,
        path: PathBuf,
        result: Result<Loaded, FsError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let loaded = match result {
            Ok(l) => l,
            Err(err) => {
                tracing::warn!(%err, "open failed");
                self.message = Some(err.to_string());
                cx.notify();
                return;
            }
        };
        if let Some(ix) = self.documents.iter().position(|d| d.path == path) {
            self.activate(ix, window, cx);
            return;
        }
        let language = if loaded.meta.syntax_disabled {
            None
        } else {
            self.languages.for_path(&path)
        };
        let options = EditorOptions {
            read_only: loaded.meta.read_only,
            ..EditorOptions::default()
        };
        let editor = Editor::new(Buffer::from_rope(loaded.rope), language, options);
        let saved_version = editor.alternative_version();
        let style = EditorStyle::from_theme(cx.theme());
        let view = cx.new(|cx| EditorView::new(editor, style, window, cx));
        let subscription = cx.subscribe_in(&view, window, |wb, _, _: &EditorEvent, window, cx| {
            wb.sync_editor_state(window, cx);
        });
        self.documents.push(Document {
            path,
            view,
            meta: loaded.meta,
            saved_version,
            _subscription: subscription,
        });
        self.message = None;
        self.activate(self.documents.len() - 1, window, cx);
    }

    pub fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.documents.len() {
            return;
        }
        self.active = Some(ix);
        let handle = self.documents[ix].view.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        self.sync_editor_state(window, cx);
    }

    /// `workbench.action.nextEditor` (`delta` 1) / `previousEditor` (-1): the neighbouring
    /// tab, wrapping around like VS Code.
    pub fn activate_relative(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(ix), n) = (self.active, self.documents.len()) else {
            return;
        };
        let next = (ix as isize + delta).rem_euclid(n as isize) as usize;
        self.activate(next, window, cx);
    }

    /// `workbench.action.files.save`.
    pub fn save_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.active else { return };
        self.save_document(ix, window, cx, |_, _, _| {});
    }

    /// Write document `ix` on a background thread, then run `after(saved)`.
    fn save_document(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
        after: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let doc = &self.documents[ix];
        let path = doc.path.clone();
        let meta = doc.meta.clone();
        // VS Code pushes an undo stop on save, so later typing is a new step and undoing it
        // returns to exactly the saved text.
        let (rope, version) = doc.view.update(cx, |view, cx| {
            view.update_editor(cx, |ed| {
                ed.push_undo_stop();
                (ed.rope().clone(), ed.alternative_version())
            })
        });
        let task = cx
            .background_executor()
            .spawn(async move { nv_fs::save(&path, &rope, &meta).map(|_| path) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |wb, window, cx| match result {
                Ok(path) => {
                    if let Some(d) = wb.documents.iter_mut().find(|d| d.path == path) {
                        d.saved_version = version;
                    }
                    wb.message = None;
                    wb.sync_editor_state(window, cx);
                    after(wb, window, cx);
                }
                Err(err) => {
                    tracing::warn!(%err, "save failed");
                    wb.message = Some(err.to_string());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// `workbench.action.closeActiveEditor`.
    pub fn close_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.active {
            self.close(ix, window, cx);
        }
    }

    /// Close tab `ix` (the active one, or one whose close button was clicked). A dirty file
    /// asks first, like VS Code: Save closes after a successful save, Don't Save closes,
    /// Cancel keeps the tab.
    pub fn close(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.documents.get(ix) else {
            return;
        };
        if !doc.is_dirty(cx) {
            self.remove_document(ix, window, cx);
            return;
        }
        let path = doc.path.clone();
        let message = format!(
            "Do you want to save the changes you made to {}?",
            doc.file_name()
        );
        let answer = window.prompt(
            PromptLevel::Warning,
            &message,
            Some("Your changes will be lost if you don't save them."),
            &["Save", "Don't Save", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let Ok(choice) = answer.await else { return };
            this.update_in(cx, |wb, window, cx| {
                let Some(ix) = wb.documents.iter().position(|d| d.path == path) else {
                    return;
                };
                match choice {
                    0 => wb.save_document(ix, window, cx, move |wb, window, cx| {
                        if let Some(ix) = wb.documents.iter().position(|d| d.path == path) {
                            wb.remove_document(ix, window, cx);
                        }
                    }),
                    1 => wb.remove_document(ix, window, cx),
                    _ => {}
                }
            })
            .ok();
        })
        .detach();
    }

    fn remove_document(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.documents.remove(ix);
        match self.active {
            // Closing a tab other than the active one keeps the active tab.
            Some(active) if active != ix => {
                let active = if active > ix { active - 1 } else { active };
                self.active = Some(active);
                self.sync_editor_state(window, cx);
                return;
            }
            _ => {}
        }
        if self.documents.is_empty() {
            self.active = None;
            window.focus(&self.focus_handle, cx);
            self.sync_editor_state(window, cx);
        } else {
            // VS Code activates the tab to the left of the closed one (or the new first).
            let next = ix.saturating_sub(1).min(self.documents.len() - 1);
            self.activate(next, window, cx);
        }
    }

    /// Window title and status bar after any editor change. (Context keys are read from the
    /// focused editor on each keystroke, see [`Workbench::context`].)
    pub fn sync_editor_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = window_title(
            self.active_document()
                .map(|d| (d.file_name(), d.is_dirty(cx)))
                .as_ref()
                .map(|(n, dirty)| (n.as_str(), *dirty)),
        );
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
        cx.notify();
    }

    /// VS Code's editor status bar items, left to right.
    pub fn status_items(&self, cx: &gpui::App) -> Vec<String> {
        let Some(doc) = self.active_document() else {
            return Vec::new();
        };
        let ed = doc.view.read(cx).editor();
        let (line, col) = ed.cursor_position();
        let selected: usize = ed
            .selections()
            .ranges()
            .iter()
            .map(|r| ed.rope().slice(r.range()).chars().count())
            .sum();
        let position = if selected > 0 {
            format!("Ln {line}, Col {col} ({selected} selected)")
        } else {
            format!("Ln {line}, Col {col}")
        };
        let indent = if ed.options.insert_spaces {
            format!("Spaces: {}", ed.options.tab_size)
        } else {
            format!("Tab Size: {}", ed.options.tab_size)
        };
        let eol = match ed.buffer().line_ending() {
            LineEnding::CrLf => "CRLF",
            LineEnding::Cr => "CR",
            LineEnding::Lf => "LF",
        };
        vec![
            position,
            indent,
            doc.meta.encoding.label().to_string(),
            eol.to_string(),
            ed.language().name.to_string(),
        ]
    }
}
