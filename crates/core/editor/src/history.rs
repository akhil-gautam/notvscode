//! `undo`, `redo`, `cursorUndo` and `cursorRedo`.
use crate::{
    Editor, EditorError,
    editor::{CursorState, clip_selections},
};
use nv_command::Args;

type R = Result<(), EditorError>;

/// Cmd+U: restore the selections and scroll position before the last cursor change (VS Code
/// `CursorUndoRedoController.cursorUndo`). The current state goes on the redo stack.
pub fn cursor_undo(ed: &mut Editor, _: &Args) -> R {
    if let Some(prev) = ed.cursor_history.pop() {
        let now = ed.cursor_state();
        ed.cursor_redo.push(now);
        apply_cursor_state(ed, prev);
    }
    Ok(())
}

/// `cursorRedo` (unbound in VS Code's default keymap): step forward again.
pub fn cursor_redo(ed: &mut Editor, _: &Args) -> R {
    if let Some(next) = ed.cursor_redo.pop() {
        let now = ed.cursor_state();
        ed.cursor_history.push(now);
        apply_cursor_state(ed, next);
    }
    Ok(())
}

/// Clipped: a stored state is never trusted to fit the current text.
fn apply_cursor_state(ed: &mut Editor, state: CursorState) {
    ed.selections = clip_selections(&ed.rope(), &state.selections);
    ed.set_scroll_row(state.scroll_row);
    ed.autoclosed.clear();
}

pub fn undo(ed: &mut Editor, _: &Args) -> R {
    let restored = ed.buf_mut().undo();
    if let Some(sel) = restored {
        ed.selections = sel;
        ed.autoclosed.clear();
        ed.auto_whitespace_lines.clear();
        ed.sync_changes();
    }
    Ok(())
}

pub fn redo(ed: &mut Editor, _: &Args) -> R {
    let restored = ed.buf_mut().redo();
    if let Some(sel) = restored {
        ed.selections = sel;
        ed.autoclosed.clear();
        ed.auto_whitespace_lines.clear();
        ed.sync_changes();
    }
    Ok(())
}
