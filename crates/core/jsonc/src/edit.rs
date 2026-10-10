//! Writing one top-level property of a JSONC document in place, keeping comments and the
//! rest of the text, like VS Code's `setProperty` for `settings.json` edits.

/// A top-level property: its name, where its key starts and its value's span.
struct Property {
    name: String,
    key_start: usize,
    value_start: usize,
    value_end: usize,
}

/// The top-level object: `{` and `}` offsets and its properties. `None` when `text` is not
/// a JSONC object; `Some(None)` when it is blank.
fn scan(text: &str) -> Option<Option<(usize, usize, Vec<Property>)>> {
    let b = text.as_bytes();
    let mut i = skip_trivia(b, bom_len(text));
    if i == b.len() {
        return Some(None);
    }
    if b[i] != b'{' {
        return None;
    }
    let open = i;
    i += 1;
    let mut props = Vec::new();
    loop {
        i = skip_trivia(b, i);
        match b.get(i)? {
            b'}' => break,
            b',' => {
                i += 1;
                continue;
            }
            b'"' => {}
            _ => return None,
        }
        let key_start = i;
        let key_end = skip_string(b, i)?;
        let name = unescape(&text[i + 1..key_end - 1]);
        i = skip_trivia(b, key_end);
        if b.get(i) != Some(&b':') {
            return None;
        }
        let value_start = skip_trivia(b, i + 1);
        let value_end = skip_value(b, value_start)?;
        props.push(Property {
            name,
            key_start,
            value_start,
            value_end,
        });
        i = value_end;
    }
    Some(Some((open, i, props)))
}

/// `text` with top-level `key` set to `value` (already JSON, e.g. `"\"Dark+\""`). An
/// existing property has its value replaced; a new one is appended as the last property,
/// indented like the file's first indented line (four spaces by default). Blank text
/// becomes a new object. `None` when `text` is not a JSONC object.
pub fn set_top_level_property(text: &str, key: &str, value: &str) -> Option<String> {
    let Some((open, close, props)) = scan(text)? else {
        // VS Code's `setProperty` on a document with no root inserts the new object at offset 0
        // (WB 4925694 `wde(s,{offset:a?a.offset:0,length:a?a.length:0,content:..})`) and the
        // formatter keeps what follows: the comments, after a space when they are on its line.
        let bom = bom_len(text);
        let rest = &text[bom..];
        let rest = if rest.trim().is_empty() { "" } else { rest };
        let gap = if rest.is_empty() || rest.starts_with(|c: char| c.is_whitespace()) {
            ""
        } else {
            " "
        };
        return Some(format!(
            "{}{{\n    {}: {value}\n}}{gap}{rest}",
            &text[..bom],
            quote(key)
        ));
    };
    if let Some(p) = props.iter().find(|p| p.name == key) {
        return Some(format!(
            "{}{value}{}",
            &text[..p.value_start],
            &text[p.value_end..]
        ));
    }
    let indent = indent_unit(text);
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let property = format!("{indent}{}: {value}", quote(key));
    Some(match props.last() {
        Some(last) => {
            let end = last.value_end;
            format!("{},{eol}{property}{}", &text[..end], &text[end..])
        }
        None => {
            // `{}` or `{\n}`: the property goes on its own line before the brace.
            let inner = &text[open + 1..close];
            let inner = if inner.trim().is_empty() { "" } else { inner };
            format!(
                "{}{eol}{property}{inner}{eol}{}",
                &text[..open + 1],
                &text[close..]
            )
        }
    })
}

/// `text` without top-level `key` (and the comma that separated it). Unchanged when the
/// key is absent; `None` when `text` is not a JSONC object.
pub fn remove_top_level_property(text: &str, key: &str) -> Option<String> {
    let Some((open, _, props)) = scan(text)? else {
        return Some(text.to_string());
    };
    let Some(ix) = props.iter().position(|p| p.name == key) else {
        return Some(text.to_string());
    };
    // jsonc-parser's `setProperty` removal: from the end of the previous value (taking
    // the comma before it) to the end of this one, so the comma after it and the comments
    // above the next property stay; the first property goes up to the next key.
    let (from, to) = match (ix.checked_sub(1), props.get(ix + 1)) {
        (Some(prev), _) => (props[prev].value_end, props[ix].value_end),
        (None, Some(next)) => (props[ix].key_start, next.key_start),
        (None, None) => (open + 1, props[ix].value_end),
    };
    Some(format!("{}{}", &text[..from], &text[to..]))
}

/// The top-level array: its `[` and `]` offsets and its elements' spans. `None` when `text`
/// is not a JSONC array; `Some(None)` when it has no array yet (blank or comments only).
#[allow(clippy::type_complexity)]
fn scan_array(text: &str) -> Option<Option<(usize, usize, Vec<(usize, usize)>)>> {
    let b = text.as_bytes();
    let mut i = skip_trivia(b, bom_len(text));
    if i == b.len() {
        return Some(None);
    }
    if b[i] != b'[' {
        return None;
    }
    let open = i;
    i += 1;
    let mut elements = Vec::new();
    loop {
        i = skip_trivia(b, i);
        match b.get(i)? {
            b']' => break,
            b',' => {
                i += 1;
                continue;
            }
            _ => {}
        }
        let end = skip_value(b, i)?;
        elements.push((i, end));
        i = end;
    }
    Some(Some((open, i, elements)))
}

/// `text` with `json` (one JSON value; its later lines are indented like the element) appended
/// as the last element of the top-level array, comments and the rest of the text kept. Blank
/// text, or text of comments only, gains a new array. `None` when `text` is not a JSONC array.
pub fn append_array_element(text: &str, json: &str) -> Option<String> {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let Some((open, close, elements)) = scan_array(text)? else {
        let bom = bom_len(text);
        let rest = &text[bom..];
        let rest = if rest.trim().is_empty() { "" } else { rest };
        let gap = if rest.is_empty() || rest.starts_with(|c: char| c.is_whitespace()) {
            ""
        } else {
            " "
        };
        return Some(format!(
            "{}[{eol}{}{eol}]{gap}{rest}",
            &text[..bom],
            indent_lines(json, "    ", eol)
        ));
    };
    let indent = match elements.first() {
        Some(&(start, _)) => line_indent(text, start).to_string(),
        None => indent_unit(text).to_string(),
    };
    let element = indent_lines(json, &indent, eol);
    Some(match elements.last() {
        Some(&(_, end)) => format!("{},{eol}{element}{}", &text[..end], &text[end..]),
        None => {
            let inner = &text[open + 1..close];
            let inner = if inner.trim().is_empty() { "" } else { inner };
            format!(
                "{}{eol}{element}{inner}{eol}{}",
                &text[..open + 1],
                &text[close..]
            )
        }
    })
}

/// `text` without element `index` of the top-level array (and the comma that separated it).
/// `None` when `text` is not an array or has no such element.
pub fn remove_array_element(text: &str, index: usize) -> Option<String> {
    let (open, _, elements) = scan_array(text)??;
    let &(start, end) = elements.get(index)?;
    let (from, to) = match (index.checked_sub(1), elements.get(index + 1)) {
        (Some(prev), _) => (elements[prev].1, end),
        (None, Some(next)) => (start, next.0),
        (None, None) => (open + 1, end),
    };
    Some(format!("{}{}", &text[..from], &text[to..]))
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
    let (_, _, elements) = scan_array(text)??;
    let &(start, end) = elements.get(index)?;
    let element = &text[start..end];
    let changed = match value {
        Some(v) => set_top_level_property(element, key, v)?,
        None => remove_top_level_property(element, key)?,
    };
    Some(format!("{}{changed}{}", &text[..start], &text[end..]))
}

/// The leading whitespace of the line holding offset `at`.
fn line_indent(text: &str, at: usize) -> &str {
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let line = &text[start..at];
    &line[..line.len() - line.trim_start().len()]
}

/// `json` with `indent` in front of every line.
fn indent_lines(json: &str, indent: &str, eol: &str) -> String {
    json.lines()
        .map(|l| format!("{indent}{l}"))
        .collect::<Vec<_>>()
        .join(eol)
}

/// A leading byte order mark (kept, and not part of the document).
fn bom_len(text: &str) -> usize {
    if text.starts_with('\u{feff}') { 3 } else { 0 }
}

fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(c) => out.push(c),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// The leading whitespace of the first indented line, else four spaces.
fn indent_unit(text: &str) -> &str {
    text.lines()
        .skip(1)
        .map(|l| &l[..l.len() - l.trim_start().len()])
        .find(|w| !w.is_empty())
        .unwrap_or("    ")
}

fn skip_trivia(b: &[u8], mut i: usize) -> usize {
    loop {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if b.get(i) == Some(&b'/') && b.get(i + 1) == Some(&b'/') {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if b.get(i) == Some(&b'/') && b.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(b.len());
        } else {
            return i;
        }
    }
}

/// The end of the string starting at `i` (just past the closing quote).
fn skip_string(b: &[u8], mut i: usize) -> Option<usize> {
    i += 1;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'"' => return Some(i + 1),
            _ => i += 1,
        }
    }
    None
}

/// The end of the value starting at `i`: a string, a balanced object or array (comments and
/// strings inside skipped), or a literal up to the next delimiter.
fn skip_value(b: &[u8], i: usize) -> Option<usize> {
    match b.get(i)? {
        b'"' => skip_string(b, i),
        b'{' | b'[' => {
            let mut depth = 0usize;
            let mut j = i;
            while j < b.len() {
                j = skip_trivia(b, j);
                match b.get(j)? {
                    b'"' => {
                        j = skip_string(b, j)?;
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(j + 1);
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            None
        }
        b',' | b'}' | b']' | b':' => None,
        _ => {
            let mut j = i;
            while j < b.len()
                && !matches!(b[j], b',' | b'}' | b']')
                && !b[j].is_ascii_whitespace()
                && !(b[j] == b'/' && matches!(b.get(j + 1), Some(b'/') | Some(b'*')))
            {
                j += 1;
            }
            Some(j)
        }
    }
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
        assert_eq!(set("  \n", "k", V).unwrap(), "{\n    \"k\": \"Dark+\"\n}");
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
        let text = "{\"a\": {\"k\": 1}}";
        assert_eq!(
            set(text, "k", "2").unwrap(),
            "{\"a\": {\"k\": 1},\n    \"k\": 2}"
        );
        assert_eq!(set("[1]", "k", "2"), None);
        assert_eq!(set("{\"a\": ", "k", "2"), None);
        assert_eq!(set("{\"a\" 1}", "k", "2"), None);
        assert_eq!(
            set("{\"a\": 1, }", "k", "2").unwrap(),
            "{\"a\": 1,\n    \"k\": 2, }"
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
            "{\"a\": 1,\n    // font size\n    \"editor.fontSize\": 14}"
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
