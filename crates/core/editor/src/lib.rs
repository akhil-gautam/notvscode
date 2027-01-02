//! Editor state and every editor command as a pure function over it, registered under its
//! VS Code command id. No UI dependencies: the view feeds it offsets and paints its state.
mod auto_indent;
mod bracket_match;
pub mod brackets;
mod clipboard;
pub mod column_select;
mod commands;
mod comments;
pub mod diagnostics;
mod display_commands;
mod drop_text;
mod editing;
mod editor;
pub mod find;
pub mod folding;
mod goto;
pub mod guides;
mod highlights;
mod history;
mod indent_config;
pub mod indent_rules;
pub mod indentation;
mod indentation_actions;
mod injections;
mod input;
pub mod language_config;
pub mod large_file;
mod line_keys;
pub mod line_ops;
mod lines;
mod marks_slot;
mod mouse;
mod movement;
mod multi;
mod multi_edit;
mod multi_extras;
mod painted;
pub mod save_actions;
mod search;
pub mod semantic;
pub mod smart_select;
pub mod snippet;
pub mod snippet_files;
mod snippet_session;
pub mod sticky;
mod syntax_slot;
pub mod testing;
pub mod transform_case;
mod view_state;
pub mod word_definition;
pub mod word_parts;
pub mod words;
mod wrapping;
pub mod zones;

pub use bracket_match::BracketPair;
pub use brackets::{BracketClass, BracketMark, PAIR_CALL_BUDGET};
pub use clipboard::ClipboardPayload;
pub use commands::{COMMANDS, CommandFn, CommandKind, EditorCommand, find_command, registry};
pub use diagnostics::{Diagnostic, DiagnosticDecoration, InlineStyle, Severity, Squiggle};
pub use display_commands::DISPLAY_COMMANDS;
pub use editor::{
    DEFAULT_WORD_SEPARATORS, Editor, EditorError, EditorOptions, LanguageInfo, PLAIN_TEXT,
};
pub use find::{FindFocus, FindState, MATCHES_LIMIT, MatchInfo, ReplacePattern};
pub use goto::GotoLine;
pub use highlights::{
    BRACKET_DELAY_MS, BracketHighlight, MAX_BRACKET_CURSORS, SELECTION_HIGHLIGHT_DELAY_MS,
    SELECTION_HIGHLIGHT_LIMIT, SelectionHighlightOptions,
};
pub use indent_rules::{AutoIndent, IndentAction, indent_metadata};
pub use indentation::{GuessedIndentation, guess_indentation};
pub use indentation_actions::{convert_indentation, reindent_lines};
pub use injections::InjectOwner;
pub use mouse::ClickKind;
pub use nv_text::TextEdit;
pub use painted::Painted;
pub use semantic::SemanticToken;
pub use snippet_session::SnippetPlaceholder;
pub use view_state::{DisplayCarry, LineMap, ViewTop};
pub use zones::{ZoneId, ZoneLayout};
