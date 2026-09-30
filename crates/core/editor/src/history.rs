//! `undo`, `redo` and `cursorUndo`.
use crate::{Editor, EditorError, editor::clip_selections};
use nv_command::Args;

type R = Result<(), EditorError>;

/// Cmd+U: restore the selections before the last cursor change (clipped: a state is never
/// trusted to fit the current text).
pub fn cursor_undo(ed: &mut Editor, _: &Args) -> R {
    if let Some(prev) = ed.cursor_history.pop() {
        ed.selections = clip_selections(ed.rope(), &prev);
        ed.autoclosed.clear();
    }
    Ok(())
}

pub fn undo(ed: &mut Editor, _: &Args) -> R {
    if let Some(sel) = ed.buffer.undo() {
        ed.selections = sel;
        ed.autoclosed.clear();
        ed.sync_changes();
    }
    Ok(())
}

pub fn redo(ed: &mut Editor, _: &Args) -> R {
    if let Some(sel) = ed.buffer.redo() {
        ed.selections = sel;
        ed.autoclosed.clear();
        ed.sync_changes();
    }
    Ok(())
}
