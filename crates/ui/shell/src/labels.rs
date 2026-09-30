//! Editor labels like VS Code's: an untitled editor's name from its first line, tildified
//! paths, and the descriptions that tell same-name tabs apart.
use std::path::Path;

/// VS Code `UntitledTextEditorModel.FIRST_LINE_NAME_MAX_LENGTH`.
const FIRST_LINE_NAME_MAX_LENGTH: usize = 40;
/// `FIRST_LINE_NAME_CANDIDATE_MAX_LENGTH` (40 × 10), in UTF-16 units.
const FIRST_LINE_NAME_CANDIDATE_MAX_LENGTH: usize = FIRST_LINE_NAME_MAX_LENGTH * 10;
/// The ellipsis `shorten` puts in for left-out path segments.
const ELLIPSIS: &str = "\u{2026}";

/// VS Code `updateNameFromFirstLine`: the first line's first 400 UTF-16 units, trimmed, runs
/// of whitespace collapsed and U+202E removed, cut to 40 units (not inside a surrogate
/// pair). `None` when that holds no word (the default word pattern), so the editor keeps
/// its `Untitled-N` name.
pub fn untitled_name(first_line: &str) -> Option<String> {
    let candidate = utf16_prefix(first_line, FIRST_LINE_NAME_CANDIDATE_MAX_LENGTH);
    let collapsed = candidate
        .split(char::is_whitespace)
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .replace('\u{202E}', "");
    let name = utf16_prefix(&collapsed, FIRST_LINE_NAME_MAX_LENGTH);
    has_word(name).then(|| name.to_string())
}

/// The longest prefix of `s` at most `units` UTF-16 units long.
fn utf16_prefix(s: &str, units: usize) -> &str {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        n += c.len_utf16();
        if n > units {
            return &s[..i];
        }
    }
    s
}

/// VS Code's `DEFAULT_WORD_REGEXP` finds a match: a number like `-1.5`, or a run of chars
/// that are neither whitespace nor ``~!@#$%^&*()-=+[{]}\|;:'",.<>/?``.
fn has_word(s: &str) -> bool {
    const SEPARATORS: &str = "`~!@#$%^&*()-=+[{]}\\|;:'\",.<>/?";
    let chars: Vec<char> = s.chars().collect();
    let word = chars
        .iter()
        .any(|&c| !c.is_whitespace() && !SEPARATORS.contains(c));
    // `-?\d*\.\d\w*`: a decimal like `.5`, all separators otherwise.
    word || chars
        .windows(2)
        .any(|w| w[0] == '.' && w[1].is_ascii_digit())
}

/// VS Code `tildify`: `path` with the home directory written as `~`.
pub fn tildify(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|h| path.strip_prefix(h).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// VS Code `shorten` (`labels.ts`): for each path the shortest run of its segments that no
/// other path contains, with `…` for the segments left out.
pub fn shorten(paths: &[String], separator: &str) -> Vec<String> {
    let mut out = vec![String::new(); paths.len()];
    let mut matched;
    for (i, path) in paths.iter().enumerate() {
        let mut sep = separator;
        if path.is_empty() {
            out[i] = format!(".{sep}");
            continue;
        }
        matched = true;
        let (prefix, rest) = if let Some(end) = scheme_prefix_len(path) {
            sep = "/";
            path.split_at(end)
        } else if path.starts_with("\\\\") {
            path.split_at(2)
        } else if path.starts_with(sep) {
            path.split_at(sep.len())
        } else if path.starts_with('~') {
            path.split_at(1)
        } else {
            ("", path.as_str())
        };
        let segments: Vec<&str> = rest.split(sep).collect();
        let mut len = 1;
        while matched && len <= segments.len() {
            let mut start = segments.len() - len;
            loop {
                if !matched {
                    break;
                }
                matched = false;
                let mut subpath = segments[start..start + len].join(sep);
                for (j, other) in paths.iter().enumerate() {
                    if matched {
                        break;
                    }
                    if j != i && !other.is_empty() && other.contains(&subpath) {
                        let is_last = start + len == segments.len();
                        let suffix = if start > 0 && other.contains(sep) {
                            format!("{sep}{subpath}")
                        } else {
                            subpath.clone()
                        };
                        matched = !is_last || other.ends_with(&suffix);
                    }
                }
                if !matched {
                    let mut result = String::new();
                    let (mut start, mut len) = (start, len);
                    if segments[0].ends_with(':') || !prefix.is_empty() {
                        if start == 1 {
                            start = 0;
                            len += 1;
                            subpath = format!("{}{sep}{subpath}", segments[0]);
                        }
                        if start > 0 {
                            result = format!("{}{sep}", segments[0]);
                        }
                        result = format!("{prefix}{result}");
                    }
                    if start > 0 {
                        result.push_str(&format!("{ELLIPSIS}{sep}"));
                    }
                    result.push_str(&subpath);
                    if start + len < segments.len() {
                        if start + len == segments.len() - 1
                            && segments[segments.len() - 1].is_empty()
                        {
                            result.push_str(sep);
                        } else {
                            result.push_str(&format!("{sep}{ELLIPSIS}"));
                        }
                    }
                    out[i] = result;
                }
                if start == 0 {
                    break;
                }
                start -= 1;
            }
            len += 1;
        }
        if matched {
            out[i] = path.clone();
        }
    }
    out
}

/// Length of a `scheme://` prefix (`/^[^:/\\?#]+?:\/\//`).
fn scheme_prefix_len(path: &str) -> Option<usize> {
    let colon = path.find(':')?;
    let scheme = &path[..colon];
    (!scheme.is_empty()
        && !scheme.contains(['/', '\\', '?', '#'])
        && path[colon..].starts_with("://"))
    .then_some(colon + 3)
}

/// VS Code `shortenTabLabels` (`workbench.editor.labelFormat: default`): tabs whose names
/// are unique get no description; tabs sharing a name get the shortest distinguishing part
/// of their descriptions. `tabs` holds each tab's name and medium description.
pub fn tab_descriptions(tabs: &[(String, Option<String>)]) -> Vec<String> {
    let mut out = vec![String::new(); tabs.len()];
    let mut by_name: Vec<(&str, Vec<usize>)> = Vec::new();
    for (i, (name, description)) in tabs.iter().enumerate() {
        if description.is_none() {
            continue;
        }
        match by_name.iter_mut().find(|(n, _)| n == name) {
            Some((_, ixs)) => ixs.push(i),
            None => by_name.push((name, vec![i])),
        }
    }
    for (_, ixs) in by_name {
        if ixs.len() == 1 {
            continue;
        }
        let mut distinct: Vec<String> = Vec::new();
        for &i in &ixs {
            let d = tabs[i].1.clone().unwrap_or_default();
            if !distinct.contains(&d) {
                distinct.push(d);
            }
        }
        if distinct.len() == 1 {
            continue;
        }
        let short = shorten(&distinct, "/");
        for &i in &ixs {
            let d = tabs[i].1.as_deref().unwrap_or_default();
            let k = distinct
                .iter()
                .position(|x| x == d)
                .expect("collected above");
            out[i] = short[k].clone();
        }
    }
    out
}
