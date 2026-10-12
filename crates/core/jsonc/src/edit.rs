//! Editing a JSONC document in place, keeping comments and the rest of the text: a port of
//! jsonc-parser's `setProperty` (the bundle's `Zv` at WB ~4923900), which VS Code's
//! `ConfigurationEditing` and `KeybindingsEditingService` call, with its formatting
//! (`withFormatting`). The options are what the bundle takes from the file's text model.
use crate::format::{Edit, Options, apply, with_formatting};
use crate::scanner::{Scanner, Token};

/// A node of the parse tree (`parseTree`, the bundle's `M_`), with what the editor reads.
#[derive(Debug)]
struct Node {
    kind: Kind,
    offset: usize,
    length: usize,
    children: Vec<Node>,
}

#[derive(Debug, PartialEq, Eq)]
enum Kind {
    Object,
    Array,
    /// `children[0]` is the key, `children[1]` the value.
    Property(String),
    Value,
}

impl Node {
    fn end(&self) -> usize {
        self.offset + self.length
    }
}

/// The tree of `text`: `Ok(None)` when it has no value (blank, or comments only); `Err` when it
/// is not a JSONC value (trailing commas are allowed, as the settings and keybindings readers
/// allow them).
fn parse_tree(text: &str) -> Result<Option<Node>, ()> {
    if crate::has_unterminated_block_comment(text) {
        return Err(());
    }
    let mut scanner = Scanner::new(text);
    let token = scanner.scan_skipping_trivia();
    if token == Token::Eof {
        return if scanner.token_error() == 0 {
            Ok(None)
        } else {
            Err(())
        };
    }
    let root = parse_value(&mut scanner, token, text)?;
    if scanner.scan_skipping_trivia() != Token::Eof || scanner.token_error() != 0 {
        return Err(());
    }
    Ok(Some(root))
}

/// The value that starts with `token` (just scanned); the scanner is left on its last token.
fn parse_value(scanner: &mut Scanner, token: Token, text: &str) -> Result<Node, ()> {
    if scanner.token_error() != 0 {
        return Err(());
    }
    let offset = scanner.token_offset();
    match token {
        Token::OpenBrace => {
            let mut children = Vec::new();
            loop {
                match scanner.scan_skipping_trivia() {
                    Token::CloseBrace => break,
                    Token::String if scanner.token_error() == 0 => {
                        let key_offset = scanner.token_offset();
                        let key_length = scanner.token_length();
                        let name = unescape(&text[key_offset + 1..key_offset + key_length - 1])?;
                        if scanner.scan_skipping_trivia() != Token::Colon {
                            return Err(());
                        }
                        let first = scanner.scan_skipping_trivia();
                        let value = parse_value(scanner, first, text)?;
                        let key = Node {
                            kind: Kind::Value,
                            offset: key_offset,
                            length: key_length,
                            children: Vec::new(),
                        };
                        children.push(Node {
                            kind: Kind::Property(name),
                            offset: key_offset,
                            length: value.end() - key_offset,
                            children: vec![key, value],
                        });
                        match scanner.scan_skipping_trivia() {
                            Token::Comma => {}
                            Token::CloseBrace => break,
                            _ => return Err(()),
                        }
                    }
                    _ => return Err(()),
                }
            }
            Ok(Node {
                kind: Kind::Object,
                offset,
                length: scanner.position() - offset,
                children,
            })
        }
        Token::OpenBracket => {
            let mut children = Vec::new();
            let mut token = scanner.scan_skipping_trivia();
            while token != Token::CloseBracket {
                children.push(parse_value(scanner, token, text)?);
                match scanner.scan_skipping_trivia() {
                    Token::Comma => token = scanner.scan_skipping_trivia(),
                    Token::CloseBracket => break,
                    _ => return Err(()),
                }
            }
            Ok(Node {
                kind: Kind::Array,
                offset,
                length: scanner.position() - offset,
                children,
            })
        }
        Token::String | Token::Number | Token::True | Token::False | Token::Null => Ok(Node {
            kind: Kind::Value,
            offset,
            length: scanner.token_length(),
            children: Vec::new(),
        }),
        _ => Err(()),
    }
}

/// One step of a JSON path.
#[derive(Clone, Copy, Debug)]
enum Segment<'a> {
    Key(&'a str),
    /// An array index; `-1` appends.
    Index(isize),
}

fn property_named(object: &Node, key: &str) -> Option<usize> {
    object
        .children
        .iter()
        .position(|p| matches!(&p.kind, Kind::Property(name) if name == key))
}

/// `findNodeAtLocation` (`Eb`): the value at `path` under `node`.
fn find<'n>(node: Option<&'n Node>, path: &[Segment]) -> Option<&'n Node> {
    let mut node = node?;
    for segment in path {
        node = match *segment {
            Segment::Key(key) => {
                if node.kind != Kind::Object {
                    return None;
                }
                let ix = property_named(node, key)?;
                node.children[ix].children.get(1)?
            }
            Segment::Index(i) => {
                if node.kind != Kind::Array || i < 0 {
                    return None;
                }
                node.children.get(i as usize)?
            }
        };
    }
    Some(node)
}

/// `JSON.stringify` of a string.
fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The value of a scanned string's contents (between the quotes, escapes valid).
fn unescape(s: &str) -> Result<String, ()> {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    let hex = |chars: &mut std::str::Chars| -> Result<u32, ()> {
        let h: String = chars.by_ref().take(4).collect();
        u32::from_str_radix(&h, 16).map_err(|_| ())
    };
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next().ok_or(())? {
            'b' => out.push('\u{8}'),
            'f' => out.push('\u{c}'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            'u' => {
                let mut code = hex(&mut chars)?;
                if (0xd800..0xdc00).contains(&code) {
                    let mut ahead = chars.clone();
                    if ahead.next() == Some('\\') && ahead.next() == Some('u') {
                        let low = hex(&mut ahead)?;
                        if (0xdc00..0xe000).contains(&low) {
                            code = 0x10000 + ((code - 0xd800) << 10) + (low - 0xdc00);
                            chars = ahead;
                        }
                    }
                }
                out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
            }
            c => out.push(c),
        }
    }
    Ok(out)
}

/// `setProperty(text, path, value, options)`: the edit that sets the value at `path` to `value`
/// (JSON text, as `JSON.stringify` writes it), or removes it when `None`. `Ok(None)` when there
/// is nothing to do; `Err` when the document cannot take it (not JSONC, or the path runs into a
/// value of another type).
fn set_property(
    text: &str,
    path: &[Segment],
    value: Option<&str>,
    options: &Options,
) -> Result<Option<Edit>, ()> {
    let root = parse_tree(text)?;
    let mut rest: Vec<Segment> = path.to_vec();
    let mut value: Option<String> = value.map(str::to_string);
    let mut last: Option<Segment> = None;
    let mut parent: Option<&Node> = None;
    while let Some(segment) = rest.pop() {
        last = Some(segment);
        parent = find(root.as_ref(), &rest);
        if parent.is_some() || value.is_none() {
            break;
        }
        // The parent is missing: the value goes in one level up, wrapped.
        let inner = value.take().expect("checked");
        value = Some(match segment {
            Segment::Key(key) => format!("{{{}:{inner}}}", json_string(key)),
            Segment::Index(_) => format!("[{inner}]"),
        });
    }
    let Some(parent) = parent else {
        // No document to add to: the value replaces the root, or goes in at the start.
        let Some(value) = value else {
            return Ok(None);
        };
        let (offset, length) = root.as_ref().map_or((0, 0), |r| (r.offset, r.length));
        let edit = Edit {
            offset,
            length,
            content: value,
        };
        return Ok(Some(with_formatting(text, &edit, options)));
    };
    let edit = match (
        &parent.kind,
        last.expect("a parent was found for a segment"),
    ) {
        (Kind::Object, Segment::Key(key)) => match (property_named(parent, key), value) {
            (Some(ix), None) => {
                let property = &parent.children[ix];
                let mut end = property.end();
                let start = if ix > 0 {
                    parent.children[ix - 1].end()
                } else {
                    if parent.children.len() > 1 {
                        end = parent.children[1].offset;
                    } else {
                        let mut scanner = Scanner::new(text);
                        scanner.set_position(end);
                        if scanner.scan_skipping_trivia() == Token::Comma {
                            end = scanner.position();
                        }
                    }
                    parent.offset + 1
                };
                Edit {
                    offset: start,
                    length: end - start,
                    content: String::new(),
                }
            }
            (Some(ix), Some(value)) => {
                let old = &parent.children[ix].children[1];
                Edit {
                    offset: old.offset,
                    length: old.length,
                    content: value,
                }
            }
            (None, None) => return Ok(None),
            (None, Some(value)) => {
                let property = format!("{}: {value}", json_string(key));
                match parent.children.last() {
                    Some(last) => Edit {
                        offset: last.end(),
                        length: 0,
                        content: format!(",{property}"),
                    },
                    None => Edit {
                        offset: parent.offset + 1,
                        length: 0,
                        content: property,
                    },
                }
            }
        },
        (Kind::Array, Segment::Index(index)) => {
            let children = &parent.children;
            match value {
                Some(value) if children.is_empty() || index == 0 => Edit {
                    offset: parent.offset + 1,
                    length: 0,
                    content: if children.is_empty() {
                        value
                    } else {
                        format!("{value},")
                    },
                },
                Some(value) => {
                    let at = if index < 0 || index as usize > children.len() {
                        children.len()
                    } else {
                        index as usize
                    };
                    Edit {
                        offset: children[at - 1].end(),
                        length: 0,
                        content: format!(",{value}"),
                    }
                }
                None => {
                    let index = usize::try_from(index).map_err(|_| ())?;
                    if index >= children.len() {
                        return Err(());
                    }
                    if children.len() == 1 {
                        Edit {
                            offset: parent.offset + 1,
                            length: parent.length - 2,
                            content: String::new(),
                        }
                    } else if index == children.len() - 1 {
                        // The bundle deletes up to the byte before the one before `]`, which
                        // assumes a line break there; on one line (`[1, 2, 3]`) that would keep
                        // part of the element, so the deletion takes at least the element.
                        let from = children[index - 1].end();
                        let to = (parent.end() - 2).max(children[index].end());
                        Edit {
                            offset: from,
                            length: to - from,
                            content: String::new(),
                        }
                    } else {
                        Edit {
                            offset: children[index].offset,
                            length: children[index + 1].offset - children[index].offset,
                            content: String::new(),
                        }
                    }
                }
            }
        }
        // "Can not add index/property to parent of type ...".
        _ => return Err(()),
    };
    Ok(Some(with_formatting(text, &edit, options)))
}

/// The text model's EOL for `text` (`getEOL`): CRLF when more than half the line breaks have
/// a CR, LF otherwise and for a text without any (`files.eol` is `auto`: the macOS default).
pub fn model_eol(text: &str) -> &'static str {
    let b = text.as_bytes();
    let (mut cr, mut all) = (0usize, 0usize);
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\r' => {
                cr += 1;
                all += 1;
                if b.get(i + 1) == Some(&b'\n') {
                    i += 1;
                }
            }
            b'\n' => all += 1,
            _ => {}
        }
        i += 1;
    }
    if all > 0 && cr * 2 > all {
        "\r\n"
    } else {
        "\n"
    }
}

/// The options the bundle takes from the file's model: its EOL, and the indentation the
/// editor detects (`editor.detectIndentation`, from `editor.tabSize` 4 and
/// `editor.insertSpaces`).
fn options_for(text: &str) -> Options {
    let (insert_spaces, tab_size) = guess_indentation(text, 4, true);
    Options {
        tab_size,
        insert_spaces,
        eol: model_eol(text),
    }
}

/// `guessIndentation` (the bundle's `m1i`, WB 1495100): whether the lines are indented with
/// spaces, and by how many, from the differences between consecutive indented lines.
fn guess_indentation(
    text: &str,
    default_tab_size: usize,
    default_insert_spaces: bool,
) -> (bool, usize) {
    let mut with_tabs = 0usize;
    let mut with_spaces = 0usize;
    let mut previous: Vec<char> = Vec::new();
    let mut previous_indent = 0usize;
    let mut diff_count = [0usize; 9];
    for line in text
        .split("\r\n")
        .flat_map(|l| l.split(['\r', '\n']))
        .take(10_000)
    {
        let chars: Vec<char> = line.chars().collect();
        let (mut tabs, mut spaces) = (0usize, 0usize);
        let Some(indent) = chars.iter().position(|&c| {
            match c {
                '\t' => tabs += 1,
                ' ' => spaces += 1,
                _ => return true,
            }
            false
        }) else {
            continue;
        };
        if tabs > 0 {
            with_tabs += 1;
        } else if spaces > 1 {
            with_spaces += 1;
        }
        let (diff, alignment) = spaces_diff(&previous, previous_indent, &chars, indent);
        if alignment && !(default_insert_spaces && default_tab_size == diff) {
            continue;
        }
        if diff <= 8 {
            diff_count[diff] += 1;
        }
        previous = chars;
        previous_indent = indent;
    }
    let insert_spaces = if with_tabs != with_spaces {
        with_tabs < with_spaces
    } else {
        default_insert_spaces
    };
    let mut tab_size = default_tab_size;
    if insert_spaces {
        let mut best = 0;
        for size in [2, 4, 6, 8, 3, 5, 7] {
            if diff_count[size] > best {
                best = diff_count[size];
                tab_size = size;
            }
        }
        if tab_size == 4
            && diff_count[4] > 0
            && diff_count[2] > 0
            && diff_count[2] as f64 >= diff_count[4] as f64 * 2.0 / 3.0
        {
            tab_size = 2;
        }
    }
    (insert_spaces, tab_size)
}

/// `spacesDiff` (`TYn`): the indentation step from line `a` to line `b`, and whether `b` only
/// looks aligned to something in `a`.
fn spaces_diff(a: &[char], a_indent: usize, b: &[char], b_indent: usize) -> (usize, bool) {
    let common = (0..a_indent.min(b_indent))
        .take_while(|&i| a[i] == b[i])
        .count();
    let count = |line: &[char], from: usize, to: usize| {
        let spaces = line[from..to].iter().filter(|&&c| c == ' ').count();
        (spaces, to - from - spaces)
    };
    let (a_spaces, a_tabs) = count(a, common, a_indent);
    let (b_spaces, b_tabs) = count(b, common, b_indent);
    if (a_spaces > 0 && a_tabs > 0) || (b_spaces > 0 && b_tabs > 0) {
        return (0, false);
    }
    let tabs_diff = a_tabs.abs_diff(b_tabs);
    let spaces_diff = a_spaces.abs_diff(b_spaces);
    if tabs_diff == 0 {
        let c = b_spaces;
        let alignment = spaces_diff > 0
            && c >= 1
            && c - 1 < a.len()
            && c < b.len()
            && b[c] != ' '
            && a[c - 1] == ' '
            && a.last() == Some(&',');
        return (spaces_diff, alignment);
    }
    if spaces_diff % tabs_diff == 0 {
        return (spaces_diff / tabs_diff, false);
    }
    (0, false)
}

/// A leading byte order mark (kept, and not part of the document).
fn split_bom(text: &str) -> (&str, &str) {
    text.split_at(if text.starts_with('\u{feff}') { 3 } else { 0 })
}

/// `setProperty` on `text` (a BOM kept), the edit applied.
fn edited(text: &str, path: &[Segment], value: Option<&str>) -> Option<String> {
    let (bom, body) = split_bom(text);
    match set_property(body, path, value, &options_for(body)).ok()? {
        Some(edit) => Some(format!("{bom}{}", apply(body, &edit))),
        None => Some(text.to_string()),
    }
}

/// The root of `text` is `kind`, or there is none. `None` when `text` is not JSONC.
fn root_is(text: &str, kind: Kind) -> Option<bool> {
    let (_, body) = split_bom(text);
    Some(match parse_tree(body).ok()? {
        Some(root) => root.kind == kind,
        None => true,
    })
}

/// `text` with top-level `key` set to `value` (JSON, e.g. `"\"Dark+\""`), laid out as VS Code's
/// settings writer does. `None` when `text` is not a JSONC object.
pub fn set_top_level_property(text: &str, key: &str, value: &str) -> Option<String> {
    if !root_is(text, Kind::Object)? {
        return None;
    }
    edited(text, &[Segment::Key(key)], Some(value))
}

/// `text` without top-level `key` (and the comma that separated it). Unchanged when the key or
/// the object is absent; `None` when `text` is not a JSONC object.
pub fn remove_top_level_property(text: &str, key: &str) -> Option<String> {
    if !root_is(text, Kind::Object)? {
        return None;
    }
    edited(text, &[Segment::Key(key)], None)
}

/// `text` with `json` (one JSON value) appended to the top-level array (`setProperty` with the
/// path `[-1]`). Text without a value gains the array, as `setProperty` makes it. `None` when
/// `text` is not a JSONC array.
pub fn append_array_element(text: &str, json: &str) -> Option<String> {
    if !root_is(text, Kind::Array)? {
        return None;
    }
    edited(text, &[Segment::Index(-1)], Some(json))
}

/// `text` without element `index` of the top-level array. `None` when `text` is not an array
/// or has no such element.
pub fn remove_array_element(text: &str, index: usize) -> Option<String> {
    let (_, body) = split_bom(text);
    let root = parse_tree(body).ok()??;
    if root.kind != Kind::Array || index >= root.children.len() {
        return None;
    }
    edited(text, &[Segment::Index(index as isize)], None)
}

/// Element `index` of the top-level array with its property `key` set to `value` (JSON), or
/// removed when `None`. `None` when `text` is not an array, has no such element, or the element
/// is not an object.
pub fn set_array_element_property(
    text: &str,
    index: usize,
    key: &str,
    value: Option<&str>,
) -> Option<String> {
    let (_, body) = split_bom(text);
    let root = parse_tree(body).ok()??;
    if root.kind != Kind::Array || root.children.get(index)?.kind != Kind::Object {
        return None;
    }
    edited(
        text,
        &[Segment::Index(index as isize), Segment::Key(key)],
        value,
    )
}
#[cfg(test)]
mod tests {
    use super::{remove_top_level_property as remove, set_top_level_property as set};

    const V: &str = "\"Dark+\"";

    #[test]
    fn replaces_an_existing_value_and_keeps_comments() {
        let text = "{\n    // theme\n    \"workbench.colorTheme\": \"Dark 2026\", // mine\n    \"a\": { \"b\": [1, 2] }\n}";
        assert_eq!(
            set(text, "workbench.colorTheme", V).unwrap(),
            "{\n    // theme\n    \"workbench.colorTheme\": \"Dark+\", // mine\n    \"a\": { \"b\": [1, 2] }\n}"
        );
    }

    #[test]
    fn appends_after_the_last_property() {
        let text = "{\n\t\"editor.fontSize\": 14\n}\n";
        assert_eq!(
            set(text, "workbench.colorTheme", V).unwrap(),
            "{\n\t\"editor.fontSize\": 14,\n\t\"workbench.colorTheme\": \"Dark+\"\n}\n"
        );
        let nested = "{\n  \"a\": {\n    \"b\": 1\n  }\n}";
        assert_eq!(
            set(nested, "k", "1").unwrap(),
            "{\n  \"a\": {\n    \"b\": 1\n  },\n  \"k\": 1\n}"
        );
    }

    #[test]
    fn fills_an_empty_or_blank_document() {
        assert_eq!(set("{\n}", "k", V).unwrap(), "{\n    \"k\": \"Dark+\"\n}");
        assert_eq!(set("{}", "k", V).unwrap(), "{\n    \"k\": \"Dark+\"\n}");
        // The blank first line's spaces go; its line break and what follows stay (C3 M-1 b).
        assert_eq!(set("  \n", "k", V).unwrap(), "{\n    \"k\": \"Dark+\"\n}\n");
        assert_eq!(
            set("  \n// c\n", "k", V).unwrap(),
            "{\n    \"k\": \"Dark+\"\n}\n// c\n"
        );
    }

    /// P7C-FWC-C3M1: the no-root edge cases, as `withFormatting` lays them out (WB 4925764).
    #[test]
    fn a_document_without_a_root_is_laid_out_as_the_bundle_does() {
        let obj = "{\n    \"k\": \"Dark+\"\n}";
        // a. One space before a comment on the first line, whatever was there. The indentation
        // is the one the editor detects in the text: two spaces, or a tab.
        assert_eq!(
            set("  // c\n", "k", V).unwrap(),
            "{\n  \"k\": \"Dark+\"\n} // c\n"
        );
        assert_eq!(
            set("\t/* c */", "k", V).unwrap(),
            "{\n\t\"k\": \"Dark+\"\n} /* c */"
        );
        // c. A block comment that does not close on the first line: no space.
        assert_eq!(
            set("/* a\n b */\n", "k", V).unwrap(),
            format!("{obj}/* a\n b */\n")
        );
        // d. The file's line breaks.
        assert_eq!(
            set("// c\r\n", "k", V).unwrap(),
            "{\r\n    \"k\": \"Dark+\"\r\n} // c\r\n"
        );
    }

    /// P7C-FWC-C3M2: a line comment ends at CR, U+2028 and U+2029 too (the bundle's `QQt`).
    #[test]
    fn a_line_comment_ends_at_any_line_break() {
        use crate::has_unterminated_block_comment as open;
        assert!(open("// x\r/* open"));
        assert!(open("// x\u{2028}/* open"));
        assert!(open("// x\u{2029}/* open"));
        assert_eq!(crate::strip_comments("// a\r{\"x\":1}"), "\r{\"x\":1}");
        // CR-only: the object after the comment is the root, not a second one.
        assert_eq!(
            set("// a\r{\"x\": 1}", "k", "2").unwrap(),
            "// a\r{\r    \"x\": 1,\r    \"k\": 2\r}"
        );
    }

    /// No root: the object goes in at offset 0 and the comments stay after it (WB 4925694).
    #[test]
    fn a_document_of_only_comments_keeps_them_after_the_new_object() {
        let obj = "{\n    \"k\": \"Dark+\"\n}";
        assert_eq!(
            set("// only a comment\n", "k", V).unwrap(),
            format!("{obj} // only a comment\n")
        );
        assert_eq!(
            set("/* block */\n", "k", V).unwrap(),
            format!("{obj} /* block */\n")
        );
        assert_eq!(
            set("\n// below\n", "k", V).unwrap(),
            format!("{obj}\n// below\n")
        );
        assert_eq!(
            set("\u{feff}// c\n", "k", V).unwrap(),
            format!("\u{feff}{obj} // c\n")
        );
        assert_eq!(remove("// c\n", "k").unwrap(), "// c\n");
    }

    #[test]
    fn an_unterminated_block_comment_is_found_outside_strings_only() {
        use crate::has_unterminated_block_comment as open;
        assert!(open("/* open"));
        assert!(open("{\"a\":1} /* open"));
        assert!(open("// x\n/* open"));
        assert!(open("/* a */ /* open"));
        assert!(!open("/* closed */"));
        assert!(!open("{\"a\": \"/* in a string\"}"));
        assert!(!open("// /* in a line comment\n{}"));
    }

    #[test]
    fn only_top_level_keys_match_and_bad_documents_are_refused() {
        // The inserted property's line is formatted as a whole (`withFormatting`).
        let text = "{\"a\": {\"k\": 1}}";
        assert_eq!(
            set(text, "k", "2").unwrap(),
            "{\n    \"a\": {\n        \"k\": 1\n    },\n    \"k\": 2\n}"
        );
        assert_eq!(set("[1]", "k", "2"), None);
        assert_eq!(set("{\"a\": ", "k", "2"), None);
        assert_eq!(set("{\"a\" 1}", "k", "2"), None);
        assert_eq!(
            set("{\"a\": 1, }", "k", "2").unwrap(),
            "{\n    \"a\": 1,\n    \"k\": 2,\n}"
        );
    }

    #[test]
    fn a_leading_byte_order_mark_is_kept() {
        let text = "\u{feff}{\n    \"a\": 1\n}";
        assert_eq!(
            set(text, "k", "2").unwrap(),
            "\u{feff}{\n    \"a\": 1,\n    \"k\": 2\n}"
        );
        assert_eq!(remove(text, "a").unwrap(), "\u{feff}{\n}");
        assert_eq!(
            set("\u{feff}", "k", "2").unwrap(),
            "\u{feff}{\n    \"k\": 2\n}"
        );
    }

    #[test]
    fn removes_a_property_with_its_comma() {
        let text = "{\n    \"a\": 1,\n    \"k\": 2,\n    \"b\": 3\n}";
        assert_eq!(
            remove(text, "k").unwrap(),
            "{\n    \"a\": 1,\n    \"b\": 3\n}"
        );
        assert_eq!(
            remove(text, "b").unwrap(),
            "{\n    \"a\": 1,\n    \"k\": 2\n}"
        );
        assert_eq!(remove("{\n    \"k\": 2\n}", "k").unwrap(), "{\n}");
        // The next setting's comments stay with it.
        let commented = "{\"a\": 1, \"workbench.colorTheme\": \"Light+\",\n    // font size\n    \"editor.fontSize\": 14}";
        assert_eq!(
            remove(commented, "workbench.colorTheme").unwrap(),
            // The line the property left is formatted (`withFormatting` of a deletion).
            "{\n    \"a\": 1,\n    // font size\n    \"editor.fontSize\": 14}"
        );
        let trailing = "{\n    \"a\": 1,\n    \"k\": 2, // mine\n    \"b\": 3\n}";
        assert_eq!(
            remove(trailing, "k").unwrap(),
            "{\n    \"a\": 1, // mine\n    \"b\": 3\n}"
        );
        assert_eq!(remove(text, "zz").unwrap(), text);
        assert_eq!(remove("", "k").unwrap(), "");
        assert_eq!(remove("nope", "k"), None);
    }
}
