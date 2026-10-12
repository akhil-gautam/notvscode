//! jsonc-parser's formatter (`format`, the bundle's `EZo` at WB 4921968) and the formatting
//! of an edit (`withFormatting`, `wde` at WB 4925764): what VS Code's `setProperty` writes into
//! `settings.json` and `keybindings.json`, byte for byte.
use crate::scanner::{Scanner, Token};

/// One replacement: `length` bytes at `offset` become `content`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Edit {
    pub offset: usize,
    pub length: usize,
    pub content: String,
}

/// The text model's options the bundle passes: `tabSize`, `insertSpaces` and its EOL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Options {
    pub tab_size: usize,
    pub insert_spaces: bool,
    pub eol: &'static str,
}

pub(crate) fn apply(text: &str, edit: &Edit) -> String {
    format!(
        "{}{}{}",
        &text[..edit.offset],
        edit.content,
        &text[edit.offset + edit.length..]
    )
}

/// `isEOL` (`syt`): `\r` or `\n` at `offset`.
fn is_eol(text: &str, offset: usize) -> bool {
    matches!(text.as_bytes().get(offset), Some(b'\r' | b'\n'))
}

/// The first line break of `text`, else the options' (`W7i`).
fn eol_of(options: &Options, text: &str) -> &'static str {
    let b = text.as_bytes();
    for (i, &c) in b.iter().enumerate() {
        if c == b'\r' {
            return if b.get(i + 1) == Some(&b'\n') {
                "\r\n"
            } else {
                "\r"
            };
        }
        if c == b'\n' {
            return "\n";
        }
    }
    options.eol
}

/// The indentation level of `line`'s leading spaces and tabs (`epr`).
fn indent_level(line: &str, options: &Options) -> usize {
    let tab = options.tab_size.max(1);
    let mut width = 0;
    for c in line.chars() {
        match c {
            ' ' => width += 1,
            '\t' => width += tab,
            _ => break,
        }
    }
    width / tab
}

/// `format(documentText, range, options)`: the edits that lay out the lines of `range` (the
/// whole text when `None`). No edit is made from the first scan error on.
pub(crate) fn format(text: &str, range: Option<(usize, usize)>, options: &Options) -> Vec<Edit> {
    let (initial_level, format_text, base, range_start, range_end);
    match range {
        Some((offset, length)) => {
            let (r, a) = (offset, offset + length);
            let mut n = r;
            while n > 0 && !is_eol(text, n - 1) {
                n -= 1;
            }
            let mut w = a;
            while w < text.len() && !is_eol(text, w) {
                w += 1;
            }
            format_text = &text[n..w];
            initial_level = indent_level(format_text, options);
            base = n;
            range_start = r;
            range_end = a;
        }
        None => {
            format_text = text;
            initial_level = 0;
            base = 0;
            range_start = 0;
            range_end = text.len();
        }
    }
    let eol = eol_of(options, text);
    let unit = if options.insert_spaces {
        " ".repeat(options.tab_size.max(1))
    } else {
        "\t".to_string()
    };
    let mut scanner = Scanner::new(format_text);
    let mut line_break = false;
    let mut indent = 0isize;
    let mut has_error = false;
    let mut edits = Vec::new();

    let newline_and_indent = |indent: isize| {
        let level = (initial_level as isize + indent).max(0) as usize;
        format!("{eol}{}", unit.repeat(level))
    };
    let scan_next = |scanner: &mut Scanner, line_break: &mut bool, has_error: &mut bool| {
        let mut token = scanner.scan();
        *line_break = false;
        while matches!(token, Token::Trivia | Token::LineBreak) {
            *line_break = *line_break || token == Token::LineBreak;
            token = scanner.scan();
        }
        *has_error = token == Token::Unknown || scanner.token_error() != 0;
        token
    };
    let add_edit =
        |edits: &mut Vec<Edit>, has_error: bool, content: String, start: usize, end: usize| {
            if !has_error && start < range_end && end > range_start && text[start..end] != content {
                edits.push(Edit {
                    offset: start,
                    length: end - start,
                    content,
                });
            }
        };

    let mut first = scan_next(&mut scanner, &mut line_break, &mut has_error);
    if first != Token::Eof {
        let start = scanner.token_offset() + base;
        add_edit(
            &mut edits,
            has_error,
            unit.repeat(initial_level),
            base,
            start,
        );
    }
    while first != Token::Eof {
        let mut replace_start = scanner.token_offset() + scanner.token_length() + base;
        let mut second = scan_next(&mut scanner, &mut line_break, &mut has_error);
        let mut replace = String::new();
        while !line_break && matches!(second, Token::LineComment | Token::BlockComment) {
            // A comment on the same line: one space before it.
            let comment_start = scanner.token_offset() + base;
            add_edit(
                &mut edits,
                has_error,
                " ".to_string(),
                replace_start,
                comment_start,
            );
            replace_start = scanner.token_offset() + scanner.token_length() + base;
            replace = if second == Token::LineComment {
                newline_and_indent(indent)
            } else {
                String::new()
            };
            second = scan_next(&mut scanner, &mut line_break, &mut has_error);
        }
        if second == Token::CloseBrace {
            if first != Token::OpenBrace {
                indent -= 1;
                replace = newline_and_indent(indent);
            }
        } else if second == Token::CloseBracket {
            if first != Token::OpenBracket {
                indent -= 1;
                replace = newline_and_indent(indent);
            }
        } else {
            match first {
                Token::OpenBracket | Token::OpenBrace => {
                    indent += 1;
                    replace = newline_and_indent(indent);
                }
                Token::Comma | Token::LineComment => replace = newline_and_indent(indent),
                Token::BlockComment => {
                    replace = if line_break {
                        newline_and_indent(indent)
                    } else {
                        " ".to_string()
                    }
                }
                Token::Colon => replace = " ".to_string(),
                Token::String if second == Token::Colon => replace = String::new(),
                Token::String
                | Token::Null
                | Token::True
                | Token::False
                | Token::Number
                | Token::CloseBrace
                | Token::CloseBracket => {
                    if matches!(second, Token::LineComment | Token::BlockComment) {
                        replace = " ".to_string();
                    } else if second != Token::Comma && second != Token::Eof {
                        has_error = true;
                    }
                }
                Token::Unknown => has_error = true,
                _ => {}
            }
            if line_break && matches!(second, Token::LineComment | Token::BlockComment) {
                replace = newline_and_indent(indent);
            }
        }
        let end = scanner.token_offset() + base;
        add_edit(&mut edits, has_error, replace, replace_start, end);
        first = second;
    }
    edits
}

/// `withFormatting`: `edit` applied to `text`, then the lines it touched formatted. One edit,
/// against `text`, that does both.
pub(crate) fn with_formatting(text: &str, edit: &Edit, options: &Options) -> Edit {
    let mut result = apply(text, edit);
    let mut begin = edit.offset;
    let mut end = edit.offset + edit.content.len();
    if edit.length == 0 || edit.content.is_empty() {
        // An insertion or a deletion: the whole lines around it.
        while begin > 0 && !is_eol(&result, begin - 1) {
            begin -= 1;
        }
        while end < result.len() && !is_eol(&result, end) {
            end += 1;
        }
    }
    let edits = format(&result, Some((begin, end - begin)), options);
    for e in edits.iter().rev() {
        result = apply(&result, e);
        begin = begin.min(e.offset);
        end = end.max(e.offset + e.length);
        end = end + e.content.len() - e.length;
    }
    let length = text.len() - (result.len() - end) - begin;
    Edit {
        offset: begin,
        length,
        content: result[begin..end].to_string(),
    }
}
