//! `editor.largeFileOptimizations`: a text over 20 MiB (UTF-16 code units) or 300 000 lines
//! is "too large for tokenization" (VS Code's `TextModel` constructor, decided once), and the
//! display features that cost memory in proportion to the lines turn off: syntax, wrapping,
//! folding, sticky scroll and the selection highlight. Bracket matching stays on.
use crate::Editor;
use nv_syntax::SyntaxState;

/// `LARGE_FILE_SIZE_THRESHOLD`, in UTF-16 code units.
pub const LARGE_FILE_SIZE_THRESHOLD: usize = 20 * 1024 * 1024;
/// `LARGE_FILE_LINE_COUNT_THRESHOLD`.
pub const LARGE_FILE_LINE_COUNT_THRESHOLD: usize = 300 * 1000;
/// `LARGE_FILE_HEAP_OPERATION_THRESHOLD`.
pub const LARGE_FILE_HEAP_OPERATION_THRESHOLD: usize = 256 * 1024 * 1024;

/// `g > 20 MiB || m > 300 000`; always false with `optimizations` off.
pub fn too_large_for_tokenization(
    optimizations: bool,
    utf16_len: usize,
    line_count: usize,
) -> bool {
    optimizations
        && (utf16_len > LARGE_FILE_SIZE_THRESHOLD || line_count > LARGE_FILE_LINE_COUNT_THRESHOLD)
}

/// `g > 256 MiB`; always false with `optimizations` off.
pub fn too_large_for_heap_operation(optimizations: bool, utf16_len: usize) -> bool {
    optimizations && utf16_len > LARGE_FILE_HEAP_OPERATION_THRESHOLD
}

impl Editor {
    /// Fixed when the editor is created (VS Code decides once, in the model constructor).
    pub fn is_large_file(&self) -> bool {
        self.large_file
    }

    /// Fixed like [`Editor::is_large_file`]: an edit across the threshold does not flip it.
    pub fn is_too_large_for_heap_operation(&self) -> bool {
        self.heap_large
    }

    /// For a streamed open: hold the features off while the file is still arriving.
    pub fn set_large_file(&mut self, on: bool) {
        if on == self.large_file {
            return;
        }
        self.large_file = on;
        if on {
            self.syntax.set(None, self.version());
            self.syntax_seen = 0;
            self.symbols_reset();
            // Wrapping and folds go; the wrapping the view asked for is kept for later.
            let spec = self.display_map.wrap();
            self.wrap_request = self.wrap_request.or(spec);
            let rope = self.rope();
            self.display_map.set_wrap(&rope, None);
            self.folding = Default::default();
            self.fold_exposed.clear();
            self.sticky_models.clear();
            self.push_hidden();
            self.highlight_cache = Default::default();
            self.set_scroll_row(self.scroll_row());
        } else {
            self.syntax_seen = 0;
            // A sibling that left large-file mode first already built the document's state.
            if !self.syntax.is_some() {
                let state = self
                    .grammar
                    .clone()
                    .map(|l| SyntaxState::new(l, &self.rope()));
                self.syntax.set(state, self.version());
            }
            self.symbols_reset();
            self.brackets.reset();
            if let Some(spec) = self.wrap_request.take() {
                self.set_wrap(Some(spec));
            }
            if self.fold_options.enabled {
                self.refresh_folding();
            }
        }
    }

    /// Decide again from the current text and `large_file_optimizations`; the streamed open
    /// calls it once the last batch is in.
    pub fn reevaluate_large_file(&mut self) {
        let rope = self.rope();
        let large = too_large_for_tokenization(
            self.options.large_file_optimizations,
            rope.len_utf16(),
            rope.len_lines(),
        );
        self.heap_large = self.options.large_file_optimizations
            && rope.len_utf16() > self.options.heap_operation_threshold;
        drop(rope);
        self.set_large_file(large);
    }
}
