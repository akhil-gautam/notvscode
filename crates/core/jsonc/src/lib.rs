//! Minimal JSONC → JSON: strips `//` and `/* */` comments outside strings and
//! trailing commas before `]` / `}`. Byte-oriented; string escapes respected.
mod edit;
mod format;
mod scanner;

pub use edit::{
    append_array_element, model_eol, remove_array_element, remove_top_level_property,
    set_array_element_property, set_top_level_property,
};

/// The end of the line comment that starts at `i`: the next line break (`\n`, `\r`, U+2028 or
/// U+2029, as the bundle's scanner has it, WB 3770585), or the end of the text.
fn line_comment_end(src: &str, i: usize) -> usize {
    src[i..]
        .find(['\n', '\r', '\u{2028}', '\u{2029}'])
        .map_or(src.len(), |n| i + n)
}

/// Whether `src` has a `/*` outside strings and line comments that is never closed. VS Code's
/// scanner gives that token error 1 (UnexpectedEndOfComment), which `hasParseErrors` reports,
/// whereas [`strip_comments`] and the editing scan run it to the end of the text.
pub fn has_unterminated_block_comment(src: &str) -> bool {
    let b = src.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'"' => {
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
            }
            b'/' if b.get(i + 1) == Some(&b'/') => i = line_comment_end(src, i),
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                    i += 1;
                }
                if i + 1 >= b.len() {
                    return true;
                }
                i += 2;
            }
            _ => i += 1,
        }
    }
    false
}

pub fn strip_comments(src: &str) -> String {
    let b = src.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    let mut in_str = false;
    while i < b.len() {
        let c = b[i];
        if in_str {
            out.push(c);
            if c == b'\\' && i + 1 < b.len() {
                out.push(b[i + 1]);
                i += 2;
                continue;
            }
            if c == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match c {
            b'"' => {
                in_str = true;
                out.push(c);
                i += 1;
            }
            b'/' if b.get(i + 1) == Some(&b'/') => i = line_comment_end(src, i),
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                    i += 1;
                }
                i += 2;
            }
            b',' => {
                let mut j = i + 1;
                loop {
                    while j < b.len() && b[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if b.get(j) == Some(&b'/') && b.get(j + 1) == Some(&b'/') {
                        j = line_comment_end(src, j);
                        continue;
                    }
                    if b.get(j) == Some(&b'/') && b.get(j + 1) == Some(&b'*') {
                        j += 2;
                        while j + 1 < b.len() && !(b[j] == b'*' && b[j + 1] == b'/') {
                            j += 1;
                        }
                        j += 2;
                        continue;
                    }
                    break;
                }
                if !matches!(b.get(j), Some(b']') | Some(b'}')) {
                    out.push(b',');
                }
                i += 1;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).expect("input was valid UTF-8 and we only removed ASCII bytes")
}

#[cfg(test)]
mod tests {
    use super::strip_comments;

    #[test]
    fn strips_line_and_block_comments() {
        let s = "// head\n{ \"a\": 1, /* mid */ \"b\": \"x//y\" }";
        assert_eq!(strip_comments(s), "\n{ \"a\": 1,  \"b\": \"x//y\" }");
    }

    #[test]
    fn strips_trailing_commas() {
        assert_eq!(strip_comments("[1, 2, ]"), "[1, 2 ]");
        assert_eq!(strip_comments("{\"a\": 1,\n // c\n}"), "{\"a\": 1\n \n}");
    }

    #[test]
    fn preserves_unicode_and_escapes() {
        let s = "{\"k\": \"héllo \\\" 世界\"}";
        assert_eq!(strip_comments(s), s);
    }

    #[test]
    fn strips_trailing_comma_before_block_comment() {
        let out = strip_comments("[1, /* c */ ]");
        assert_eq!(out, "[1  ]");
        let out = strip_comments("{\"a\":1, // x\n/* y */ }");
        assert_eq!(out, "{\"a\":1 \n }");
        let out = strip_comments("[1, /* a */ // b\n /* c */ ]");
        assert!(!out.contains(','));
    }
}
